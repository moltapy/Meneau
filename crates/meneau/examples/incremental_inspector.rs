//! Press F12 to inspect the animated swatch. Use --smoke to check native presentation.
//! With --nodes 10000, F10 changes only paint and F11 changes layout.
#[path = "support/capture.rs"]
mod capture;
use meneau::{PresentationOutcome, prelude::*, window::WindowView};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

struct Swatch {
    width: Signal<Pixels>,
    color: Memo<Color>,
    grid: Option<(FocusId, Signal<u8>)>,
}

impl View for Swatch {
    fn view(&self, ui: &Ui<Self>) -> Node {
        if let Some((focus, _)) = &self.grid {
            // 6 outer nodes + 100 rows + 9,894 cells. Check the mounted
            // Taffy tree via FrameReport, independently of the command count.
            let rows = (0..100).map(|i| {
                div()
                    .flex_row()
                    .gap(1.)
                    .children((0..if i == 99 { 93 } else { 99 }).map(move |j| {
                        let band = ((i as f32 * 0.14).sin() + (j as f32 * 0.13).cos()) * 0.25 + 0.5;
                        div().w(6.).h(5.).bg(Color::rgb(
                            28,
                            55 + (band * 110.) as u8,
                            87 + (band * 85.) as u8,
                        ))
                    }))
            });
            return div()
                .size_full()
                .p(28.)
                .gap(32.)
                .flex_row()
                .items_center()
                .bg(Color::rgb(15, 24, 41))
                .track_focus(*focus)
                .on_key_down(ui.action_with(|this, event: &KeyDownEvent, tx| {
                    let mut cx = tx.entity_context();
                    match event.key {
                        InputKey::Function(10) => {
                            if let Some((_, hue)) = &this.grid {
                                hue.update(cx.app(), |value| *value = value.wrapping_add(1));
                            }
                        }
                        InputKey::Function(11) => {
                            this.width.update(cx.app(), |value| {
                                *value = if *value == px(220.) {
                                    px(310.)
                                } else {
                                    px(220.)
                                }
                            });
                        }
                        _ => {}
                    }
                }))
                .child(div().flex_col().gap(1.).children(rows))
                .child(
                    div()
                        .flex_col()
                        .gap(22.)
                        .child(
                            text("10,000 layout nodes")
                                .size(30.)
                                .weight(650)
                                .color(Color::WHITE),
                        )
                        .child(
                            div()
                                .w(self.width.clone())
                                .h(96.)
                                .rounded(12.)
                                .bg(self.color.clone()),
                        )
                        .child(
                            text("F10  Paint     F11  Layout     F12  Inspect")
                                .size(15.)
                                .color(Color::rgb(185, 206, 224)),
                        ),
                )
                .into_node();
        }
        div()
            .size_full()
            .flex_col()
            .justify_center()
            .items_center()
            .gap(16.)
            .bg(Color::rgb(19, 28, 47))
            .child(
                text("Incremental paint")
                    .color(Color::WHITE)
                    .size(28.)
                    .weight(650),
            )
            .child(
                div()
                    .w(self.width.clone())
                    .h(px(86.))
                    .rounded(16.)
                    .bg(self.color.clone()),
            )
            .child(
                text("F12   /   Arrows to browse   /   Enter to pin   /   End for live")
                    .size(15.)
                    .color(Color::rgb(185, 206, 224)),
            )
            .into_node()
    }
}

fn toggle(window: &mut meneau::WindowUpdate<'_>) {
    for state in [KeyState::Pressed, KeyState::Released] {
        window.dispatch(WindowInput::from_platform(InputEvent::Key {
            key: InputKey::Function(12),
            modifiers: Modifiers::NONE,
            state,
            repeat: false,
        }));
    }
}

fn mount(
    app: &mut AppContext,
    hue: Signal<u8>,
    width: Signal<Pixels>,
    focus: Option<FocusId>,
) -> Entity<Swatch> {
    let grid = focus.map(|id| (id, hue.clone()));
    let color = app.memo(move |cx| match hue.get(cx).unwrap_or(0) % 3 {
        0 => Color::rgb(88, 214, 188),
        1 => Color::rgb(255, 183, 95),
        _ => Color::rgb(141, 161, 255),
    });
    app.new_entity(|_| Swatch { width, color, grid })
}

fn capture(dir: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = AppContext::new();
    let mut window = WindowContext::new(Size::new(1152., 680.), 1.);
    let focus = FocusId::new();
    window.focus(focus);
    let hue = app.signal(0u8);
    let width = app.signal(px(220.));
    let root = mount(&mut app, hue, width, Some(focus));
    let mut host = WindowHost::new(app, window, AnyView::from_view(root), false);
    let mut fonts = CosmicTextEngine::new();
    host.prepare(&mut fonts)?;
    let mounted = host.last_frame_report().ok_or("missing initial frame")?;
    let nodes = mounted.nodes_laid_out;
    assert_eq!(nodes, 10000);
    assert!(mounted.layout_passes > 0);
    let keys = (0..31)
        .map(|i| InputKey::Function(if i == 20 { 11 } else { 10 }))
        .chain([
            InputKey::Function(12),
            InputKey::ArrowLeft,
            InputKey::Enter,
            InputKey::End,
        ]);
    for (i, key) in keys.enumerate() {
        let damage = host.frame().damage;
        host.presentation_outcome(PresentationOutcome::Presented { damage });
        host.input_batch(
            InputBatchId(i as u64 + 1),
            InputEvent::Key {
                key,
                modifiers: Modifiers::NONE,
                state: KeyState::Pressed,
                repeat: false,
            },
            &mut fonts,
        )?;
        host.prepare(&mut fonts)?;
    }
    assert!(host.inspector_visible());
    let history = host.inspector_history();
    assert_eq!(history.len(), 30);
    let layout = history
        .iter()
        .find(|f| {
            f.report.fallback == Some(FallbackReason::LayoutChanged) && f.report.layout_passes > 0
        })
        .ok_or("missing layout fallback")?;
    let frame = history.latest().ok_or("missing paint frame")?;
    let before = history.iter().rev().nth(1).ok_or("missing pinned frame")?;
    let diff = history.diff(before.frame_id, frame.frame_id)?;
    assert!(!diff.commands.is_empty());
    let r = &frame.report;
    assert_eq!(r.fallback, None);
    assert_eq!(r.paint_slots_changed, 1);
    assert_eq!(
        [
            r.views_rebuilt,
            r.layout_passes,
            r.nodes_laid_out,
            r.scene_bytes_copied,
            r.full_scene_clones
        ],
        [0; 5]
    );
    assert!(!r.damage.is_none());
    let path = frame
        .trace
        .iter()
        .find(|t| !t.memos.is_empty() && t.slot.is_some())
        .ok_or("missing Memo path")?;
    let slot = path.slot.ok_or("missing slot")?;
    let metadata = format!(
        concat!(
            r#"{{"layout_nodes":{},"history_len":{},"selected_frames":[{},{}],"#,
            r#""frame_report":{{"views_rebuilt":{},"nodes_laid_out":{},"layout_passes":{},"text_lines_shaped":{},"paint_slots_changed":{},"scene_bytes_copied":{},"full_scene_clones":{},"fallback":null}},"#,
            r#""damage":"{:?}","fallback":"{:?}","fallback_frame":{},"#,
            r#""trace":{{"source":{:?},"memos":{:?},"paint_slot":[{},{},{}]}},"#,
            r#""command_diff_count":{},"semantic_diff_count":{}}}"#
        ),
        nodes,
        history.len(),
        before.frame_id,
        frame.frame_id,
        r.views_rebuilt,
        r.nodes_laid_out,
        r.layout_passes,
        r.text_lines_shaped,
        r.paint_slots_changed,
        r.scene_bytes_copied,
        r.full_scene_clones,
        r.damage,
        layout.report.fallback.ok_or("missing fallback")?,
        layout.frame_id,
        path.source,
        path.memos,
        slot.namespace(),
        slot.index(),
        slot.generation(),
        diff.commands.len(),
        diff.semantics.len()
    );
    let diff_label = format!(
        "Frame {} -> {}   SceneCommand {}    A11yTree {}",
        before.frame_id,
        frame.frame_id,
        diff.commands.len(),
        diff.semantics.len()
    );
    let layers = host.frame().layers;
    assert_eq!(layers.len(), 2);
    assert!(
        layers[1]
            .scene
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == diff_label)
    );
    capture::save(
        &mut host,
        &mut fonts,
        (1152, 680),
        dir,
        "inspector",
        &metadata,
    )?;
    println!("{metadata}");
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut smoke = false;
    let mut large = false;
    let mut dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--nodes" if args.next().as_deref() == Some("10000") => large = true,
            "--smoke" if dir.is_none() => smoke = true,
            "--capture" if !smoke => dir = Some(args.next().ok_or("expected a directory")?),
            _ => return Err("expected [--nodes 10000] [--smoke | --capture DIR]".into()),
        }
    }
    if let Some(dir) = dir {
        return capture(dir.as_ref());
    }
    let inputs = Rc::new(RefCell::new(None::<(Signal<u8>, Signal<Pixels>)>));
    let controls = inputs.clone();
    let stage = Rc::new(Cell::new(0u8));
    let observed = stage.clone();
    let update = stage.clone();
    let keys = stage.clone();
    let start = Instant::now();
    let mut next = start;
    let mut tick = 0u8;
    Application::new()
        .title("Meneau   /   Live Inspector")
        .size(
            if large { 1152 } else { 880 },
            if large { 680 } else { 560 },
        )
        .on_frame_observed(move |frame| {
            if !smoke {
                return;
            }
            let r = frame.report;
            println!(
                "present={} fallback={:?} slots={} views={} layout={} copied={} nodes={}",
                frame.stats.frame,
                r.fallback,
                r.paint_slots_changed,
                r.views_rebuilt,
                r.layout_passes,
                r.scene_bytes_copied,
                r.nodes_laid_out
            );
            match observed.get() {
                0 if !frame.scene.is_empty() => {
                    if large {
                        assert_eq!(r.nodes_laid_out, 10000);
                    }
                    observed.set(1)
                }
                3 if r.paint_slots_changed == 1
                    && r.fallback.is_none()
                    && r.views_rebuilt == 0
                    && r.layout_passes == 0
                    && r.scene_bytes_copied == 0 =>
                {
                    observed.set(4)
                }
                3 if r.fallback == Some(FallbackReason::InteractionChanged) => {
                    // An OS focus or cursor-enter event coincided with the first
                    // paint update; trigger one more paint-only signal change.
                    observed.set(2)
                }
                6 if r.fallback == Some(FallbackReason::LayoutChanged) && r.layout_passes > 0 => {
                    observed.set(7)
                }
                _ => {}
            }
        })
        .on_update(move |app, cx| {
            // Let the user control individual updates with F10/F11 in the big grid.
            if large && !smoke {
                return;
            }
            if smoke && (update.get() == 7 || start.elapsed() > Duration::from_secs(15)) {
                cx.handle.quit();
                return;
            }
            cx.deadline = Some(cx.now + Duration::from_millis(if smoke { 30 } else { 400 }));
            let values = controls.borrow();
            let Some((hue, width)) = values.as_ref() else {
                return;
            };
            if smoke {
                match update.get() {
                    2 => {
                        hue.update(app, |value| *value = value.wrapping_add(1));
                        update.set(3);
                    }
                    4 => {
                        width.set(px(310.), app);
                        update.set(5);
                    }
                    _ => {}
                }
            } else if cx.now >= next {
                next = cx.now + Duration::from_millis(400);
                tick = tick.wrapping_add(1);
                hue.set(tick, app);
                if tick.is_multiple_of(6) {
                    width.set(px(if tick.is_multiple_of(12) { 220. } else { 310. }), app);
                }
            }
        })
        .on_window_update(move |window| {
            if smoke && matches!(keys.get(), 1 | 5) {
                toggle(window);
                assert_eq!(window.inspector_visible(), keys.get() == 1);
                println!("F12 visible={}", window.inspector_visible());
                keys.set(keys.get() + 1);
            }
        })
        .run_view(move |window, app| {
            let hue = app.signal(0u8);
            let width = app.signal(px(220.));
            *inputs.borrow_mut() = Some((hue.clone(), width.clone()));
            let focus = large.then(FocusId::new);
            if let Some(id) = focus {
                window.focus(id);
            }
            mount(app, hue, width, focus)
        })?;
    if smoke && stage.get() != 7 {
        return Err(format!("presentation stalled at stage {}", stage.get()).into());
    }
    Ok(())
}
