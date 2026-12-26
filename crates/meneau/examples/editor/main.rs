//! Two views of one revisioned document. F2 toggles wrap. Ctrl+Z/Y operates on shared history.
#![forbid(unsafe_code)]
mod document;
use document::Document;
use meneau::{
    desktop::{self, DesktopProgram, Wake},
    editor::*,
    kernel::*,
    text::{Affinity, CosmicTextEngine, TextStyle, WrapEngine, grapheme_indices},
    view::Region,
    window::{
        protocol::*,
        winit::{
            event::{ElementState, Ime, MouseScrollDelta, WindowEvent as Native},
            keyboard::{Key, ModifiersState, NamedKey},
        },
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
const HEIGHT: f32 = 22.;
const CHUNK: usize = 512;
const INK: Color = Color::rgb(218, 233, 242);
struct Run {
    start: RawByteOffset,
    // A preedit can extend past the byte offset of the next document line.
    // Only the runs of its own logical line can contain its cursor.
    composing: bool,
    text: String,
    metrics: Arc<TextRunMetrics>,
    node: accesskit::NodeId,
}
impl Run {
    fn map(&self) -> CrlfProjectionMap<'_> {
        CrlfProjectionMap::new(TextSlice {
            start: self.start,
            text: &self.text,
        })
    }
    fn x(&self, idx: usize) -> f32 {
        self.metrics.positions.get(idx).copied().unwrap_or_else(|| {
            self.metrics.positions.last().copied().unwrap_or(0.)
                + self.metrics.widths.last().copied().unwrap_or(0.)
        })
    }
}
struct View {
    selection: RawSelection,
    first: usize,
    left: usize,
    wrap: bool,
    region: Region<()>,
    ime: Option<ImeCompositionSession>,
    cancelled: bool,
    reset: Option<MountId>,
    mods: ModifiersState,
    scale: f64,
    pointer: Point,
    runs: Vec<Run>,
    dirty: bool,
    blink: bool,
    revision: Option<Revision>,
    reads: usize,
}
impl View {
    fn new(wrap: bool) -> Self {
        Self {
            selection: Default::default(),
            first: 0,
            left: 0,
            wrap,
            region: Region::new(RegionId(1), None),
            ime: None,
            cancelled: false,
            reset: None,
            mods: ModifiersState::empty(),
            scale: 1.,
            pointer: Point::new(0., 0.),
            runs: vec![],
            dirty: true,
            blink: false,
            revision: None,
            reads: 0,
        }
    }
    fn raw(&self, p: accesskit::TextPosition) -> Option<RawByteOffset> {
        let r = self.runs.iter().find(|r| r.node == p.node)?;
        r.map()
            .grapheme_to_raw(GraphemeOffset(p.character_index))
            .ok()
    }
    fn position(&self, p: RawByteOffset) -> Option<(usize, accesskit::TextPosition)> {
        self.runs.iter().enumerate().rev().find_map(|(i, r)| {
            if r.composing != self.ime.is_some()
                || p.0 < r.start.0
                || p.0 > r.start.0 + r.text.len()
            {
                return None;
            }
            Some((
                i,
                accesskit::TextPosition {
                    node: r.node,
                    character_index: r.map().raw_to_grapheme(p).ok()?.0,
                },
            ))
        })
    }
    fn reveal(&mut self, doc: &Document) {
        let p = self.selection.focus;
        let line = doc.offset_to_line(p).unwrap_or_default();
        let col = p.0 - doc.line_start(line).unwrap_or_default().0;
        if line < self.first || line >= self.first + self.runs.len().max(1) {
            self.first = line
        }
        if col < self.left || col >= self.left + CHUNK {
            self.left = col.saturating_sub(32)
        }
        self.dirty = true;
    }
    fn rows(&mut self, doc: &Document, fonts: &mut CosmicTextEngine, rect: Rect) {
        self.runs.clear();
        self.reads = 0;
        let limit = (rect.height / HEIGHT).ceil() as usize + 1;
        let style = TextStyle::default();
        for i in self.first..doc.line_count() {
            if self.runs.len() >= limit {
                break;
            }
            let Some(slice) = doc.window(i, if i == self.first { self.left } else { 0 }, CHUNK)
            else {
                break;
            };
            self.reads += 1;
            let mut text = slice.text.to_owned();
            let mut composing = false;
            if let Some(s) = &self.ime {
                let range = s.selection.range();
                if range.start >= slice.start && range.end.0 <= slice.start.0 + text.len() {
                    composing = true;
                    text.replace_range(
                        range.start.0 - slice.start.0..range.end.0 - slice.start.0,
                        &s.preedit,
                    );
                }
            }
            let width = if self.wrap {
                rect.width.max(1.)
            } else {
                100_000.
            };
            let Ok(wrapped) = fonts.shape_wrapped_line(&text, &style, width) else {
                continue;
            };
            for row in wrapped.rows.into_iter().take(limit - self.runs.len()) {
                let t = &text[row.range.clone()];
                let mut m = TextRunMetrics {
                    lengths: vec![],
                    widths: vec![],
                    positions: vec![],
                };
                for (b, g) in grapheme_indices(t) {
                    let x = row.line.x_at_byte(t, b, Affinity::After);
                    let x2 = row.line.x_at_byte(t, b + g.len(), Affinity::Before);
                    m.positions.push(x);
                    m.widths.push((x2 - x).abs());
                    let Ok(len) = u8::try_from(g.len()) else {
                        m.lengths.clear();
                        break;
                    };
                    m.lengths.push(len);
                }
                self.runs.push(Run {
                    start: RawByteOffset(slice.start.0 + row.range.start),
                    composing,
                    text: t.to_owned(),
                    metrics: Arc::new(m),
                    node: accesskit::NodeId::from(0),
                });
            }
        }
        self.revision = Some(doc.revision());
    }
}
struct Editor {
    doc: Document,
    views: BTreeMap<WindowKey, View>,
    fonts: CosmicTextEngine,
    smoke: bool,
    seen: BTreeSet<WindowKey>,
}
impl Editor {
    fn new(text: String, smoke: bool) -> Self {
        Self {
            doc: Document::new(text),
            views: BTreeMap::from([
                (WindowKey(1), View::new(false)),
                (WindowKey(2), View::new(true)),
            ]),
            fonts: CosmicTextEngine::new(),
            smoke,
            seen: BTreeSet::new(),
        }
    }
    fn apply(&mut self, request: EditRequest) -> Result<(), EditRejection> {
        let anchors: BTreeMap<_, _> = self
            .views
            .iter()
            .filter_map(|(&key, v)| Some((key, self.doc.line_start(v.first)?)))
            .collect();
        let c = self.doc.apply(request)?;
        for (&key, v) in &mut self.views {
            if let Some(mount) = v.ime.as_ref().map(|s| s.mount)
                && !ImeCompositionSession::rebase(&mut v.ime, &c)
            {
                v.reset = Some(mount);
                v.cancelled = true
            }
            if key.0 == c.origin_view.0 {
                v.selection = c.origin_selection;
                v.reveal(&self.doc)
            } else {
                let sel = PositionTransform::map_selection(v.selection, &c.delta);
                v.selection = RawSelection {
                    anchor: self.doc.snap_forward(sel.anchor),
                    focus: self.doc.snap_forward(sel.focus),
                };
                if let Some(&p) = anchors.get(&key) {
                    let anchor = self.doc.snap_forward(PositionTransform::map(p, &c.delta));
                    v.first = self.doc.offset_to_line(anchor).unwrap_or_default();
                }
            }
            v.dirty = true;
        }
        Ok(())
    }
    fn edit(&mut self, key: WindowKey, intent: EditIntent) -> Result<(), EditRejection> {
        self.apply(EditRequest {
            document: self.doc.document_id(),
            view: EditorViewId(key.0),
            expected_revision: self.doc.revision(),
            intent,
        })
    }
}
impl DesktopProgram for Editor {
    fn start(&mut self, proxy: meneau::window::winit::event_loop::EventLoopProxy<Wake>) {
        if !self.smoke {
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(530));
                    if proxy.send_event(Wake::User(1)).is_err() {
                        break;
                    }
                }
            });
        }
    }
    fn wake(&mut self, event: Wake) -> bool {
        if matches!(event, Wake::User(1)) {
            for v in self.views.values_mut() {
                v.blink = true
            }
        }
        false
    }
    fn windows(&self) -> WindowSet {
        self.views
            .keys()
            .map(|&key| {
                (
                    key,
                    WindowDesc::new(
                        format!("Editor {}   ·   F2 wrap   ·   Ctrl+Z / Y", key.0),
                        (740, 530),
                    ),
                )
            })
            .collect()
    }
    fn observe(&mut self, e: WindowEvent) {
        match e {
            WindowEvent::Created(key, _, scale) | WindowEvent::ScaleFactorChanged(key, scale) => {
                if let Some(v) = self.views.get_mut(&key) {
                    v.scale = scale
                }
            }
            WindowEvent::CloseRequested(key) | WindowEvent::CreationFailed(key, _) => {
                self.views.remove(&key);
            }
            _ => {}
        }
    }
    fn project(&mut self, k: &mut Kernel) -> Result<(), ProjectionError> {
        let key = k.window();
        let rect = k.viewport();
        let v = self.views.get_mut(&key).ok_or(ProjectionError::Unmounted)?;
        let blink = std::mem::take(&mut v.blink);
        if !v.dirty {
            if blink
                && v.ime.is_none()
                && let Some(id) = k.focus()
            {
                k.tick_caret_blink(id);
            }
            return Ok(());
        }
        if let Some(m) = v.reset.take() {
            k.cancel_ime(m);
        }
        v.rows(&self.doc, &mut self.fonts, rect);
        v.region.invalidate();
        v.region
            .project(k, Some(DataVersion(self.doc.revision().0)), |ui| {
                let nodes = v
                    .runs
                    .iter()
                    .map(|r| {
                        let mut d = NodeDesc::new(WidgetKind::Text);
                        // Composing soft wraps have virtual offsets. Keep those
                        // keys disjoint from the following real document rows.
                        d.key = Some(if r.composing {
                            !(r.start.0 as u64)
                        } else {
                            r.start.0 as u64
                        });
                        d.style.size.height = taffy::Dimension::length(HEIGHT);
                        d.style.flex_shrink = 0.;
                        d.props.ink = INK;
                        let range = v.selection.range();
                        let start = range.start.max(r.start);
                        let end = range.end.min(RawByteOffset(r.start.0 + r.text.len()));
                        if start < end && v.ime.is_none() {
                            let map = r.map();
                            if let (Ok(a), Ok(b)) =
                                (map.raw_to_grapheme(start), map.raw_to_grapheme(end))
                            {
                                let (x, y) = (r.x(a.0), r.x(b.0));
                                d.props.highlight = Some((
                                    Rect::new(x.min(y), 0., (x - y).abs(), HEIGHT),
                                    Color::rgb(43, 93, 135),
                                ));
                            }
                        }
                        if r.metrics.lengths.len() == r.metrics.widths.len() {
                            d.props.run = Some(r.metrics.clone())
                        }
                        d.props.text = r.text.as_str().into();
                        ui.node(d, [])
                    })
                    .collect::<Vec<_>>();
                let mut d = NodeDesc::new(WidgetKind::Editor);
                d.style.flex_direction = taffy::FlexDirection::Column;
                d.style.size = taffy::Size {
                    width: taffy::Dimension::length(rect.width),
                    height: taffy::Dimension::length(rect.height),
                };
                d.props.fill = Color::rgb(23, 31, 45);
                d.props.ink = INK;
                ui.node(d, nodes)
            })?;
        let root = k.root().ok_or(ProjectionError::Unmounted)?;
        for (run, &id) in v
            .runs
            .iter_mut()
            .zip(&k.node(root).expect("mounted").children)
        {
            run.node = accesskit::NodeId::from(k.node(id).expect("text run").semantic.0.get());
        }
        let (anchor, focus) = if let Some(s) = &v.ime {
            let start = s.selection.range().start.0;
            let cursor = s.cursor.clone().unwrap_or(s.preedit.len()..s.preedit.len());
            (
                RawByteOffset(start + cursor.start),
                RawByteOffset(start + cursor.end),
            )
        } else {
            (v.selection.anchor, v.selection.focus)
        };
        let pos = v.position(focus);
        let sel = pos.and_then(|(_, focus)| {
            Some(accesskit::TextSelection {
                anchor: v.position(anchor)?.1,
                focus,
            })
        });
        if !k.set_text_selection(root, sel) {
            k.set_text_selection(root, None);
        }
        k.set_caret(
            root,
            pos.map(|(i, p)| {
                Rect::new(v.runs[i].x(p.character_index), i as f32 * HEIGHT, 1.5, 20.)
            }),
        );
        v.dirty = false;
        Ok(())
    }
    fn accessible(&mut self, k: &mut Kernel, r: &accesskit::ActionRequest, _: Delivery) {
        use accesskit::{Action, ActionData};
        let key = k.window();
        let Some(v) = self.views.get_mut(&key) else {
            return;
        };
        if v.revision != Some(self.doc.revision()) || v.ime.is_some() {
            return;
        }
        match (&r.action, &r.data) {
            (Action::SetTextSelection, Some(ActionData::SetTextSelection(s))) => {
                if let (Some(anchor), Some(focus)) = (v.raw(s.anchor), v.raw(s.focus)) {
                    v.selection = RawSelection { anchor, focus };
                    v.reveal(&self.doc);
                }
            }
            (Action::ReplaceSelectedText | Action::SetValue, Some(ActionData::Value(t))) => {
                let range = if r.action == Action::SetValue {
                    RawByteOffset(0)..self.doc.byte_len()
                } else {
                    v.selection.range()
                };
                let _ = self.edit(key, EditIntent::ReplaceRange(range, t.to_string()));
            }
            (Action::ScrollDown | Action::ScrollUp, _) => {
                v.first = v
                    .first
                    .saturating_add_signed(if r.action == Action::ScrollDown {
                        1
                    } else {
                        -1
                    })
                    .min(self.doc.line_count() - 1);
                v.dirty = true;
            }
            _ => {}
        }
    }
    fn input(&mut self, k: &mut Kernel, e: &Native, _: Option<Delivery>) {
        let key = k.window();
        let Some(v) = self.views.get_mut(&key) else {
            return;
        };
        let Some(root) = k.root() else { return };
        let mount = k.node(root).expect("mounted").mount;
        let mut range = v.selection.range();
        let intent = match e {
            Native::Resized(_) | Native::ScaleFactorChanged { .. } => {
                v.dirty = true;
                return;
            }
            Native::Focused(true) => {
                k.set_focus(Some(root));
                return;
            }
            Native::Focused(false) | Native::Ime(Ime::Disabled) => {
                if v.ime.take().is_some() {
                    k.finish_ime(mount);
                    v.cancelled = true;
                    v.dirty = true
                }
                return;
            }
            Native::ModifiersChanged(m) => {
                v.mods = m.state();
                return;
            }
            Native::CursorMoved { position, .. } => {
                v.pointer =
                    Point::new((position.x / v.scale) as f32, (position.y / v.scale) as f32);
                return;
            }
            Native::MouseInput {
                state: ElementState::Pressed,
                ..
            } if v.ime.is_none() && v.revision == Some(self.doc.revision()) => {
                let row = (v.pointer.y / HEIGHT) as usize;
                if let Some(r) = v.runs.get(row) {
                    let Ok(line) = self.fonts.shape_line_shared(&r.text, &TextStyle::default())
                    else {
                        return;
                    };
                    let at = RawByteOffset(r.start.0 + line.hit_test(&r.text, v.pointer.x).byte);
                    v.selection.focus = at;
                    if !v.mods.shift_key() {
                        v.selection.anchor = at
                    }
                    v.dirty = true;
                }
                return;
            }
            Native::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y * 3.,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / HEIGHT,
                };
                if self.doc.line_count() == 1 {
                    v.left = v
                        .left
                        .saturating_add_signed(-(dy.round() as isize) * 16)
                        .min(self.doc.text.len().saturating_sub(1))
                } else {
                    v.first = v
                        .first
                        .saturating_add_signed(-(dy.round() as isize))
                        .min(self.doc.line_count() - 1);
                    v.left = 0
                }
                v.dirty = true;
                return;
            }
            Native::KeyboardInput { event, .. }
                if event.state.is_pressed()
                    && event.logical_key == Key::Named(NamedKey::Escape) =>
            {
                if v.ime.take().is_some() {
                    v.cancelled = true;
                    v.dirty = true;
                }
                return;
            }
            Native::Ime(Ime::Preedit(t, cursor)) => {
                if t.is_empty() {
                    if v.ime.take().is_some() {
                        k.finish_ime(mount);
                        v.dirty = true
                    }
                    return;
                }
                if k.begin_ime(mount) {
                    v.cancelled = false;
                    v.ime = Some(ImeCompositionSession {
                        document: self.doc.document_id(),
                        mount,
                        view: EditorViewId(key.0),
                        base_revision: self.doc.revision(),
                        selection: v.selection,
                        preedit: t.clone(),
                        cursor: cursor.map(|(a, b)| a..b),
                    });
                    v.dirty = true
                }
                return;
            }
            Native::Ime(Ime::Commit(t)) => {
                if std::mem::take(&mut v.cancelled) || k.focus() != Some(root) {
                    v.ime = None;
                    k.finish_ime(mount);
                    return;
                }
                if let Some(session) = v.ime.take() {
                    if k.finish_ime(mount)
                        && let Some(req) = session.commit(mount, t.clone())
                    {
                        let _ = self.apply(req);
                    }
                    return;
                }
                EditIntent::ReplaceRange(range, t.clone())
            }
            Native::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && v.ime.is_none() =>
            {
                use meneau::core::Clipboard;
                use meneau::window::SystemClipboard;
                match &event.logical_key {
                    Key::Named(NamedKey::F2) => {
                        v.wrap = !v.wrap;
                        v.dirty = true;
                        return;
                    }
                    Key::Character(key) if v.mods.control_key() => {
                        match key.to_lowercase().as_str() {
                            "a" => {
                                v.selection = RawSelection {
                                    anchor: RawByteOffset(0),
                                    focus: self.doc.byte_len(),
                                };
                                v.dirty = true;
                                return;
                            }
                            "c" | "x" => {
                                if range.is_empty()
                                    || SystemClipboard::new()
                                        .write_text_result(
                                            &self.doc.text[range.start.0..range.end.0],
                                        )
                                        .is_err()
                                    || key.eq_ignore_ascii_case("c")
                                {
                                    return;
                                }
                                EditIntent::ReplaceRange(range, String::new())
                            }
                            "v" => {
                                let Ok(Some(text)) = SystemClipboard::new().read_text_result()
                                else {
                                    return;
                                };
                                EditIntent::ReplaceRange(range, text)
                            }
                            "z" => EditIntent::Undo,
                            "y" => EditIntent::Redo,
                            _ => return,
                        }
                    }
                    Key::Named(
                        NamedKey::ArrowLeft
                        | NamedKey::ArrowRight
                        | NamedKey::Home
                        | NamedKey::End
                        | NamedKey::ArrowUp
                        | NamedKey::ArrowDown,
                    ) => {
                        let next = match event.logical_key {
                            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => {
                                let line = self
                                    .doc
                                    .offset_to_line(v.selection.focus)
                                    .unwrap_or_default();
                                let down = event.logical_key == Key::Named(NamedKey::ArrowDown);
                                let next = line
                                    .saturating_add_signed(if down { 1 } else { -1 })
                                    .min(self.doc.line_count() - 1);
                                let column = v.selection.focus.0
                                    - self.doc.line_start(line).unwrap_or_default().0;
                                let end = self
                                    .doc
                                    .line_start(next + 1)
                                    .and_then(|at| step(&self.doc.text, at, false).ok())
                                    .unwrap_or(self.doc.byte_len());
                                self.doc.snap_forward(RawByteOffset(
                                    (self.doc.line_start(next).unwrap_or_default().0 + column)
                                        .min(end.0),
                                ))
                            }
                            Key::Named(NamedKey::Home) => RawByteOffset(0),
                            Key::Named(NamedKey::End) => self.doc.byte_len(),
                            _ => step(
                                &self.doc.text,
                                v.selection.focus,
                                event.logical_key == Key::Named(NamedKey::ArrowRight),
                            )
                            .unwrap_or(v.selection.focus),
                        };
                        v.selection.focus = next;
                        if !v.mods.shift_key() {
                            v.selection.anchor = next
                        }
                        v.reveal(&self.doc);
                        return;
                    }
                    Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
                        if range.is_empty() {
                            let next = step(
                                &self.doc.text,
                                range.start,
                                event.logical_key == Key::Named(NamedKey::Delete),
                            )
                            .unwrap_or(range.start);
                            range = range.start.min(next)..range.end.max(next);
                        }
                        if range.is_empty() {
                            return;
                        }
                        EditIntent::ReplaceRange(range, String::new())
                    }
                    Key::Named(NamedKey::Enter) => EditIntent::ReplaceRange(range, "\r\n".into()),
                    _ => {
                        let Some(text) = event
                            .text
                            .as_ref()
                            .filter(|s| !s.chars().any(char::is_control))
                        else {
                            return;
                        };
                        EditIntent::ReplaceRange(range, text.to_string())
                    }
                }
            }
            _ => return,
        };
        let _ = self.edit(key, intent);
    }
    fn presented(&mut self, t: &FrameTraceRecord) -> bool {
        self.seen.insert(t.window);
        if self.smoke {
            println!(
                "Editor {:?} {} logical lines, {} reads",
                t.window,
                self.doc.line_count(),
                self.views[&t.window].reads
            )
        }
        self.smoke && self.seen.len() == 2
    }
}
fn sample() -> String {
    (0..100_000).map(|i|format!("{i:06}   编辑器   ·   👩‍💻   ·   Retained document   ·   Independent selection and soft wrapping")).collect::<Vec<_>>().join("\r\n")
}
fn main() -> Result<(), String> {
    let text = if std::env::args().any(|s| s == "--long") {
        "x".repeat(4 * 1024 * 1024)
    } else {
        sample()
    };
    desktop::run(
        Editor::new(text, std::env::args().any(|s| s == "--smoke")),
        AppExitPolicy::OnLastWindowClosed,
    )
}

#[cfg(test)]
mod tests;
