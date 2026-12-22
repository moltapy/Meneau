//! Desktop-only input arbitration and composition. Nothing here builds UI nodes.
use crate::{InspectorHistory, KeyChord, WindowId};
use meneau_core::{
    Color, Damage, InputEvent, InputKey, KeyState, Rect, Scene, SceneCommand, SceneTextRun,
};
use meneau_ui::runtime::devtools::Timeline;

/// Per-window inspection overlay, independent of the application's display list.
pub struct LiveInspector {
    pub(super) shortcut: Option<KeyChord>,
    pub(super) visible: bool,
    pub(super) dirty: bool,
    pub(super) scene: Scene,
    // Keep old pixels covered even across multiple failed acquisitions.
    timeline: Timeline,
    previous: Damage,
    current: Damage,
    pending: Damage,
}

impl LiveInspector {
    pub(super) fn new(shortcut: Option<Option<KeyChord>>) -> Self {
        Self {
            shortcut: shortcut.unwrap_or_else(|| Some(InputKey::Function(12).into())),
            visible: false,
            dirty: false,
            scene: Scene::new(),
            timeline: Timeline::default(),
            previous: Damage::None,
            current: Damage::None,
            pending: Damage::None,
        }
    }

    pub(super) fn consume(&mut self, event: &InputEvent, history: &InspectorHistory) -> bool {
        let InputEvent::Key {
            key,
            modifiers,
            state,
            repeat,
        } = *event
        else {
            return false;
        };
        if self.visible
            && modifiers == meneau_core::Modifiers::NONE
            && matches!(
                key,
                InputKey::Home
                    | InputKey::End
                    | InputKey::ArrowLeft
                    | InputKey::ArrowRight
                    | InputKey::Enter
                    | InputKey::Escape
            )
        {
            if state == KeyState::Pressed
                && (!repeat || matches!(key, InputKey::ArrowLeft | InputKey::ArrowRight))
            {
                if self.timeline.navigate(key, history) {
                    self.visible = false;
                    self.timeline = Timeline::default();
                }
                self.dirty = true;
            }
            return true;
        }
        if self.shortcut != Some(KeyChord::new(key, modifiers)) {
            return false;
        }
        if state == KeyState::Pressed && !repeat {
            self.visible = !self.visible;
            self.timeline = Timeline::default();
            self.dirty = true;
        }
        true
    }

    pub(super) fn presented(&mut self) {
        self.previous = self.current.clone();
        self.pending = Damage::None;
    }

    pub(super) fn compose(
        &mut self,
        id: WindowId,
        history: &InspectorHistory,
        viewport: Rect,
        scale: f32,
        damage: &mut Damage,
    ) {
        if self.visible || self.dirty {
            self.dirty = false;
            self.scene.clear();
            self.current = if self.visible {
                self.timeline.reconcile(history);
                draw(
                    &mut self.scene,
                    id,
                    history,
                    viewport,
                    scale,
                    &self.timeline,
                )
            } else {
                Damage::None
            };
            self.pending = std::mem::take(&mut self.pending)
                .union(self.previous.clone())
                .union(self.current.clone())
                .normalized(viewport);
        }
        *damage = std::mem::take(damage)
            .union(self.pending.clone())
            .normalized(viewport);
    }
}

fn draw(
    scene: &mut Scene,
    id: WindowId,
    history: &InspectorHistory,
    viewport: Rect,
    s: f32,
    timeline: &Timeline,
) -> Damage {
    let Some(frame) = timeline.selected(history) else {
        return Damage::None;
    };
    let report = &frame.report;
    let accent = Color::rgb(78, 237, 196);
    let warning = Color::rgb(255, 195, 98);
    let ink = Color::rgb(230, 237, 250);
    let mut regions = Vec::new();
    let rects = if report.damage.is_full() {
        std::slice::from_ref(&viewport)
    } else {
        report.damage.rectangles()
    };
    for &r in rects {
        let t = (2. * s).min(r.width).min(r.height);
        // Separate the long and short sides of a viewport highlight so
        // damage normalization need not repaint its entire interior when
        // the overlay is removed.
        let inset = if report.damage.is_full() && r.height > 4. * t + 4. {
            t.ceil() + 1.
        } else {
            0.
        };
        for rect in [
            Rect::new(r.x, r.y, r.width, t),
            Rect::new(r.x, r.bottom() - t, r.width, t),
            Rect::new(r.x, r.y + inset, t, r.height - 2. * inset),
            Rect::new(r.right() - t, r.y + inset, t, r.height - 2. * inset),
        ] {
            scene.push(SceneCommand::FillRect {
                rect,
                color: warning,
                radius: [0.; 2],
            });
            regions.push(rect);
        }
    }
    let mut lines = vec![
        (
            accent,
            format!(
                "Meneau    Window {}    Frame {}    History {}/30",
                id.raw(),
                frame.frame_id,
                history.len()
            ),
        ),
        match report.fallback {
            Some(reason) => (warning, format!("Rebuild    FallbackReason  {reason:?}")),
            None => (accent, "Incremental    FallbackReason  None".to_owned()),
        },
        (
            ink,
            format!(
                "Views rebuilt {}    Layout passes {}    Nodes {}",
                report.views_rebuilt, report.layout_passes, report.nodes_laid_out
            ),
        ),
        (
            ink,
            format!(
                "Paint slots changed {}    Scene bytes copied {}",
                report.paint_slots_changed, report.scene_bytes_copied
            ),
        ),
        (
            ink,
            format!(
                "Damage {}    Commands {}",
                if report.damage.is_full() {
                    "Full".to_owned()
                } else {
                    format!("{} rects", rects.len())
                },
                frame.commands.count
            ),
        ),
    ];
    lines.push((
        ink,
        "Left/Right browse    Home oldest    End live    Enter pin    Esc exit".into(),
    ));
    if let Some(from) = timeline.baseline()
        && let Ok(diff) = history.diff(from, frame.frame_id)
    {
        lines.push((
            warning,
            format!(
                "Frame {from} -> {}   SceneCommand {}    A11yTree {}",
                frame.frame_id,
                diff.commands.len(),
                diff.semantics.len()
            ),
        ));
        for cmd in diff.commands.iter().take(2) {
            lines.push((
                ink,
                format!(
                    "#{}  {} -> {}",
                    cmd.index,
                    cmd.before
                        .map_or_else(|| "new".to_owned(), |c| format!("{c:?}")),
                    cmd.after
                        .map_or_else(|| "removed".to_owned(), |c| format!("{c:?}"))
                ),
            ));
        }
        for node in diff.semantics.iter().take(2) {
            let label = node
                .after
                .as_deref()
                .or(node.before.as_deref())
                .unwrap_or_default();
            lines.push((
                ink,
                format!(
                    "Node #{}  {}",
                    node.index,
                    label.chars().take(68).collect::<String>()
                ),
            ));
        }
    }
    for trace in frame.trace.iter().take(5) {
        let mut path = trace.source.clone();
        for memo in &trace.memos {
            path.push_str(" → ");
            path.push_str(memo);
        }
        if let Some(slot) = trace.slot {
            path.push_str(&format!(
                " → PaintSlotId {}.{}.{}",
                slot.namespace(),
                slot.index(),
                slot.generation()
            ));
        }
        lines.push((accent, path));
    }
    if frame.trace.len() > 5 {
        lines.push((
            ink,
            format!("+ {} more paths in history", frame.trace.len() - 5),
        ));
    }
    let panel = Rect::new(
        10. * s,
        10. * s,
        (viewport.width - 20. * s).clamp(1., 650. * s),
        (20. + 20. * lines.len() as f32) * s,
    );
    scene.push_clip(panel);
    scene.push(SceneCommand::FillRect {
        rect: panel,
        color: Color::rgba(12, 20, 34, 238),
        radius: [7. * s; 2],
    });
    for (i, (color, text)) in lines.into_iter().enumerate() {
        let mut run = SceneTextRun::new(
            Rect::new(
                22. * s,
                (20. + i as f32 * 20.) * s,
                (panel.width - 24. * s).max(1.),
                20. * s,
            ),
            text,
            color,
        );
        run.font_size = 13. * s;
        run.line_height = 20. * s;
        run.weight = if i == 0 { 700 } else { 400 };
        scene.push_text(run);
    }
    scene.pop_clip();
    regions.push(panel);
    Damage::rects(regions)
}
