//! Nested panes, virtual files, a command palette and transactional native tear-off.
#![forbid(unsafe_code)]
use meneau::{
    desktop::{self, DesktopProgram, Wake},
    kernel::*,
    view::{Axis, DockOp, PaneGraph, PaneNode, Region, TabId, ViewBuilder},
    widgets::{self, DockDrag, DockResize, VirtualListSource, WidgetExt},
    window::{
        SystemTray, TrayConfig, TrayEvent, TrayMenuEntry,
        protocol::*,
        winit::{
            event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent as Native},
            event_loop::EventLoopProxy,
            keyboard::{Key, NamedKey},
        },
    },
};
use std::collections::{BTreeMap, BTreeSet};
const MAIN: WindowKey = WindowKey(1);
const PREVIEW: WindowKey = WindowKey(2);
const FILES: usize = 12_000;

#[derive(Clone, Copy, Debug)]
struct PendingDetach {
    source: WindowKey,
    pane: PaneId,
    tab: TabId,
    target: WindowKey,
}
struct Workspace {
    graphs: BTreeMap<WindowKey, PaneGraph>,
    pending: Option<PendingDetach>,
    shown: BTreeSet<WindowKey>,
    revision: u64,
    error: Option<String>,
}
impl Workspace {
    fn new() -> Self {
        let mut graph = PaneGraph::single(PaneId(1), TabId(1));
        graph
            .apply(DockOp::SplitPane(
                PaneId(1),
                Axis::Horizontal,
                PaneId(4),
                PaneId(2),
                TabId(2),
            ))
            .expect("split");
        graph
            .apply(DockOp::SplitPane(
                PaneId(2),
                Axis::Vertical,
                PaneId(5),
                PaneId(3),
                TabId(3),
            ))
            .expect("split");
        graph
            .apply(DockOp::ResizeSplit(PaneId(4), vec![0.27, 0.73]))
            .expect("ratios");
        graph
            .apply(DockOp::ResizeSplit(PaneId(5), vec![0.72, 0.28]))
            .expect("ratios");
        graph.panes.insert(
            PaneId(2),
            PaneNode::Tabs(vec![TabId(2), TabId(4)], TabId(2)),
        );
        Self {
            graphs: BTreeMap::from([(MAIN, graph)]),
            pending: None,
            shown: BTreeSet::from([MAIN]),
            revision: 1,
            error: None,
        }
    }
    fn detach(&mut self) {
        if self.pending.is_some() {
            return;
        }
        if self.graphs.contains_key(&PREVIEW) {
            self.shown.insert(PREVIEW);
            return;
        }
        let Some(pane) = self
            .graphs
            .get(&MAIN)
            .and_then(|g| g.pane_for_tab(TabId(4)))
        else {
            return;
        };
        self.pending = Some(PendingDetach {
            source: MAIN,
            pane,
            tab: TabId(4),
            target: PREVIEW,
        });
        self.shown.insert(PREVIEW);
        self.revision += 1;
    }
    fn observe(&mut self, e: WindowEvent) -> bool {
        match e {
            WindowEvent::Created(key, _, _) if self.pending.is_some_and(|p| p.target == key) => {
                let Some(p) = self.pending.take() else {
                    return false;
                };
                if let Some(graph) = self.graphs.get_mut(&p.source)
                    && graph.apply(DockOp::CloseTab(p.pane, p.tab)).is_ok()
                {
                    self.graphs.insert(key, PaneGraph::single(PaneId(6), p.tab));
                    self.revision += 1;
                    return true;
                }
                self.shown.remove(&key);
                self.error = Some("Source changed during detach".into());
            }
            WindowEvent::CreationFailed(key, error) => {
                if self.pending.is_some_and(|p| p.target == key) {
                    self.pending = None
                }
                self.shown.remove(&key);
                self.error = Some(error);
                self.revision += 1;
            }
            WindowEvent::CloseRequested(key) => {
                self.shown.remove(&key);
            }
            _ => {}
        }
        false
    }
}
fn label(tab: TabId) -> &'static str {
    match tab.0 {
        1 => "Explorer",
        2 => "Workspace",
        3 => "Output",
        _ => "Preview",
    }
}
const DARK: Color = Color::rgb(21, 26, 36);
const PANEL: Color = Color::rgb(32, 40, 54);
const ACTIVE: Color = Color::rgb(32, 97, 113);
const INK: Color = Color::rgb(222, 233, 240);
type Ui<'a> = ViewBuilder<'a, u64>;
fn item(
    ui: &mut Ui<'_>,
    text: &str,
    key: u64,
    height: f32,
    action: Option<u64>,
    color: Color,
) -> Node {
    let mut d = NodeDesc::new(if action.is_some() {
        WidgetKind::Button
    } else {
        WidgetKind::Text
    });
    d.key = Some(key);
    d.props.text = text.into();
    d.props.fill = color;
    d.props.ink = INK;
    d.props.radius = 4.;
    d.props.hover = action.map(|_| Color::rgb(48, 86, 115));
    d.props.action = action.map(|a| ui.bind(a));
    d.style.size.height = taffy::Dimension::length(height);
    d.style.flex_shrink = 0.;
    ui.node(d, [])
}
#[derive(Default)]
struct Files {
    collapsed: BTreeSet<usize>,
}
impl Files {
    fn source(&self, mut index: usize) -> usize {
        for &start in &self.collapsed {
            if index > start { index += 99 } else { break }
        }
        index
    }
    fn toggle(&mut self, key: usize) {
        if !self.collapsed.insert(key) {
            self.collapsed.remove(&key);
        }
    }
}
impl VirtualListSource<u64> for Files {
    fn row_count(&self) -> usize {
        FILES - self.collapsed.len() * 99
    }
    fn item_key(&self, i: usize) -> u64 {
        100 + self.source(i) as u64
    }
    fn summary(&self, i: usize) -> Option<String> {
        let i = self.source(i);
        (i < FILES).then(|| {
            if i.is_multiple_of(100) {
                format!(
                    "  {}  Module {:03}",
                    if self.collapsed.contains(&i) {
                        "▸"
                    } else {
                        "▾"
                    },
                    i / 100 + 1
                )
            } else {
                format!("      source_{i:05}.rs")
            }
        })
    }
    fn project_item(&self, i: usize, ui: &mut Ui<'_>) -> Node {
        let key = self.item_key(i);
        item(
            ui,
            &self.summary(i).unwrap_or_default(),
            key,
            22.,
            Some(key),
            if self.source(i).is_multiple_of(100) {
                ACTIVE
            } else {
                PANEL
            },
        )
    }
}
struct Projection<'a> {
    files: &'a Files,
    graph: &'a PaneGraph,
    first: usize,
    selected: u64,
    palette: bool,
    status: &'a str,
}
impl Projection<'_> {
    fn pane(&self, ui: &mut Ui<'_>, pane: PaneId, w: f32, h: f32) -> Node {
        match &self.graph.panes[&pane] {
            PaneNode::Split(axis, children, ratios) => {
                let vertical = *axis == Axis::Vertical;
                let items = children
                    .iter()
                    .zip(ratios)
                    .map(|(&child, &ratio)| {
                        let (width, height) = if vertical {
                            (w, h * ratio)
                        } else {
                            (w * ratio, h)
                        };
                        self.pane(ui, child, width, height)
                    })
                    .collect();
                widgets::split(ui, self.graph, pane, items, Color::rgb(49, 61, 79))
                    .unwrap_or_else(|_| ui.label("Invalid split"))
            }
            PaneNode::Tabs(tabs, active) => {
                let strip = ui
                    .tabs(tabs.iter().map(|tab| {
                        ui.tab(label(*tab), tab == active)
                            .key(tab.0)
                            .height(34)
                            .grow()
                            .padding_x(6)
                            .fill(if tab == active { ACTIVE } else { PANEL })
                            .hover_bg(Color::rgb(48, 86, 115))
                            .color(INK)
                            .rounded(4)
                            .on_click(tab.0)
                    }))
                    .height(34)
                    .build();
                let mut nodes = vec![strip];
                match active.0 {
                    1 => nodes.extend(widgets::project_rows(
                        self.files,
                        ui,
                        self.first,
                        ((h - 34.).max(0.) / 22.) as usize,
                        0,
                    )),
                    3 => nodes.push(item(ui, self.status, 10, 28., None, PANEL)),
                    _ => {
                        nodes.push(item(
                            ui,
                            &format!("    source_{:05}.rs", self.selected),
                            10,
                            40.,
                            None,
                            DARK,
                        ));
                        nodes.push(item(ui, "    Ctrl+P    Commands", 11, 30., Some(10), PANEL));
                        if self.palette {
                            nodes.push(item(
                                ui,
                                "    Open preview in a new window",
                                12,
                                32.,
                                Some(11),
                                ACTIVE,
                            ));
                            nodes.push(item(
                                ui,
                                "    Jump to module 100",
                                13,
                                32.,
                                Some(12),
                                PANEL,
                            ));
                        } else {
                            nodes.push(item(
                                ui,
                                "    Drag tabs between panels. Drag Preview outside or press F4.",
                                12,
                                30.,
                                None,
                                DARK,
                            ));
                        }
                    }
                }
                ui.column(nodes)
                    .key(pane.0)
                    .full_width()
                    .full_height()
                    .background(DARK)
                    .build()
            }
            _ => ui.label("Unknown pane"),
        }
    }
}
struct Workbench {
    #[cfg(all(feature = "devtools", any(windows, unix)))]
    observer: Option<meneau::desktop::ipc::Server>,
    files: Files,
    model: Workspace,
    views: BTreeMap<WindowKey, Region<u64>>,
    first: usize,
    selected: u64,
    palette: bool,
    drag: Option<DockDrag>,
    refocus: Option<TabId>,
    undo: Option<(PaneGraph, PaneGraph, TabId)>,
    shift: bool,
    resize: Option<DockResize>,
    cursor: Point,
    outside: bool,
    ctrl: bool,
    scale: f64,
    tray: Option<SystemTray>,
    commands: Vec<WindowCommand>,
    smoke: bool,
    tray_smoke: bool,
    probe: Option<EventLoopProxy<Wake>>,
    reopened: bool,
    seen: BTreeSet<WindowKey>,
}
impl Workbench {
    fn commit_resize(&mut self, k: &mut Kernel, drag: DockResize) {
        if let Some(graph) = self.model.graphs.get_mut(&k.window())
            && let Some(op) = drag.finish(k, graph)
            && graph.apply(op).is_ok()
        {
            self.model.revision += 1;
        }
    }
    fn nudge(&mut self, k: &mut Kernel, id: NodeId, vertical: Option<bool>, pixels: f32) {
        if let Some(graph) = self.model.graphs.get(&k.window())
            && let Some(mut drag) = DockResize::begin(k, graph, id, self.cursor)
            && vertical.is_none_or(|v| v == drag.vertical())
            && drag.nudge(k, pixels)
        {
            self.commit_resize(k, drag);
        }
    }
    fn commit_drop(&mut self, op: DockOp) {
        let tab = match op {
            DockOp::MoveTab(_, t, _) | DockOp::ReorderTab(_, t, _) => t,
            _ => return,
        };
        if self.model.pending.is_none()
            && let Some(g) = self.model.graphs.get_mut(&MAIN)
            && let Ok(before) = g.apply(op)
        {
            self.undo = Some((before, g.clone(), tab));
            self.refocus = Some(tab);
            self.model.revision += 1;
        }
    }
    fn undo_drop(&mut self) {
        if self.model.pending.is_some() || self.drag.is_some() || self.resize.is_some() {
            return;
        }
        if let Some((before, after, tab)) = self.undo.take()
            && let Some(g) = self.model.graphs.get_mut(&MAIN)
            && *g == after
        {
            self.refocus =
                before
                    .pane_for_tab(tab)
                    .and_then(|pane| match before.panes.get(&pane)? {
                        PaneNode::Tabs(_, active) => Some(*active),
                        _ => None,
                    });
            *g = before;
            self.model.revision += 1;
        }
    }
    fn activate_delivery(&mut self, k: &Kernel, delivery: Option<Delivery>) -> bool {
        let Some(action) =
            delivery.and_then(|d| self.views.get_mut(&k.window())?.take_action(k, &d))
        else {
            return false;
        };
        self.activate(action);
        true
    }
    fn activate(&mut self, action: u64) {
        match action {
            1..=4 => {
                let tab = TabId(action);
                if let Some(g) = self.model.graphs.get_mut(&MAIN)
                    && let Some(pane) = g.pane_for_tab(tab)
                {
                    let _ = g.apply(DockOp::ActivateTab(pane, tab));
                } else {
                    return;
                }
            }
            10 => self.palette = !self.palette,
            11 => {
                self.model.detach();
                self.palette = false
            }
            12 => {
                self.first = 9900 - 99 * self.files.collapsed.range(..9900).count();
                self.palette = false
            }
            n if n >= 100 && n.is_multiple_of(100) => {
                self.files.toggle((n - 100) as usize);
                self.first = self.first.min(self.files.row_count() - 1);
            }
            n if n >= 100 => self.selected = n - 100,
            _ => return,
        }
        self.model.revision += 1
    }
}
impl DesktopProgram for Workbench {
    fn windows(&self) -> WindowSet {
        self.model
            .shown
            .iter()
            .map(|&key| {
                (
                    key,
                    if key == MAIN {
                        WindowDesc::new("Workbench", (1040, 660))
                    } else {
                        WindowDesc::new("Preview", (540, 360))
                    },
                )
            })
            .collect()
    }
    fn observe(&mut self, e: WindowEvent) {
        if let WindowEvent::Created(MAIN, _, scale) | WindowEvent::ScaleFactorChanged(MAIN, scale) =
            &e
        {
            self.scale = *scale
        }
        if let WindowEvent::Destroyed(key) = &e {
            self.views.remove(key);
            if self.tray_smoke
                && self.model.shown.is_empty()
                && self.tray.is_some()
                && let Some(proxy) = &self.probe
            {
                println!("Tray live with zero windows");
                self.reopened = true;
                let _ = proxy.send_event(Wake::Tray(TrayEvent::Activate));
            }
        }
        if self.model.observe(e) {
            self.commands.push(WindowCommand(
                CommandId(self.model.revision),
                PREVIEW,
                NativeAction::Focus,
            ));
        }
    }
    fn commands(&mut self) -> Vec<WindowCommand> {
        std::mem::take(&mut self.commands)
    }
    fn project(&mut self, k: &mut Kernel) -> Result<(), ProjectionError> {
        let key = k.window();
        let r = k.viewport();
        let Some(graph) = self.model.graphs.get(&key) else {
            return Err(ProjectionError::Unmounted);
        };
        let status = format!(
            "   {}  ·  {} files  ·  first row {}  ·  Ctrl+Z undoes a tab move",
            self.model.error.as_deref().unwrap_or("Ready"),
            FILES,
            self.first + 1
        );
        let p = Projection {
            files: &self.files,
            graph,
            first: self.first,
            selected: self.selected,
            palette: self.palette,
            status: &status,
        };
        let view = self
            .views
            .entry(key)
            .or_insert_with(|| Region::new(RegionId(1), None));
        let root = view.project(k, Some(DataVersion(self.model.revision)), |ui| {
            p.pane(ui, graph.root.expect("nonempty graph"), r.width, r.height)
        })?;
        if key == MAIN
            && let Some(tab) = self.refocus.take()
            && let Some(id) = DockDrag::find(k, graph, root, tab)
        {
            k.set_focus(Some(id));
        }
        Ok(())
    }
    fn overlay(&self, k: &Kernel, scene: &mut core::Scene) {
        if k.window() == MAIN
            && !self.outside
            && let Some(drag) = &self.drag
            && let Some(graph) = self.model.graphs.get(&MAIN)
            && let Some(target) = drag.preview(k, graph, self.cursor)
        {
            let rect = target.highlight;
            scene.push(core::SceneCommand::FillRect {
                rect,
                color: Color::rgba(75, 205, 202, 50),
                radius: [4.; 2],
            });
            scene.push(core::SceneCommand::FillRect {
                rect: Rect::new(rect.x, rect.y, rect.width, 3.),
                color: Color::rgb(113, 228, 219),
                radius: [1.; 2],
            });
        }
    }
    fn input(&mut self, k: &mut Kernel, event: &Native, delivery: Option<Delivery>) {
        if k.window() == MAIN {
            if let Native::CursorMoved { position, .. } = event {
                self.cursor = Point::new(
                    (position.x / self.scale) as f32,
                    (position.y / self.scale) as f32,
                );
            }
            if self.resize.is_some() {
                match event {
                    Native::MouseInput {
                        button: MouseButton::Left,
                        state: ElementState::Released,
                        ..
                    } => {
                        if let Some(drag) = self.resize.take() {
                            self.commit_resize(k, drag);
                        }
                        return;
                    }
                    Native::CursorMoved { .. } if k.capture().is_some() => {
                        if let Some(drag) = &mut self.resize {
                            drag.update(k, self.cursor);
                        }
                        return;
                    }
                    Native::CursorLeft { .. } | Native::MouseWheel { .. } => return,
                    Native::KeyboardInput { event, .. }
                        if event.logical_key != Key::Named(NamedKey::Escape) =>
                    {
                        return;
                    }
                    Native::ModifiersChanged(_) => {}
                    _ => {
                        if let Some(drag) = self.resize.take() {
                            drag.cancel(k);
                        }
                    }
                }
            }
            if let Native::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Pressed,
                ..
            } = event
                && let Some(id) = k.capture()
                && let Some(graph) = self.model.graphs.get(&MAIN)
            {
                self.resize = DockResize::begin(k, graph, id, self.cursor);
                if self.resize.is_some() {
                    self.drag = None;
                    return;
                }
            }
        }
        match event {
            Native::Resized(_) | Native::ScaleFactorChanged { .. } => {
                if k.window() == MAIN {
                    self.drag = None;
                }
                if let Some(v) = self.views.get_mut(&k.window()) {
                    v.invalidate()
                }
            }
            Native::MouseWheel { delta, .. } => {
                let delta = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y * 3.,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 22.,
                };
                self.first = (self.first as isize - delta.round() as isize)
                    .clamp(0, self.files.row_count() as isize - 1)
                    as usize;
                self.model.revision += 1;
            }
            Native::ModifiersChanged(m) => {
                self.ctrl = m.state().control_key();
                self.shift = m.state().shift_key();
            }
            Native::KeyboardInput { event, .. } if event.state.is_pressed() => match &event
                .logical_key
            {
                Key::Character(c) if self.ctrl && c.eq_ignore_ascii_case("p") => self.activate(10),
                Key::Character(c)
                    if self.ctrl
                        && !self.shift
                        && !event.repeat
                        && k.window() == MAIN
                        && c.eq_ignore_ascii_case("z") =>
                {
                    self.undo_drop()
                }
                Key::Named(key @ (NamedKey::PageUp | NamedKey::PageDown))
                    if self.ctrl
                        && self.shift
                        && !event.repeat
                        && self.drag.is_none()
                        && k.window() == MAIN =>
                {
                    if let Some(g) = self.model.graphs.get(&MAIN)
                        && let Some((_, tab)) =
                            k.focus().and_then(|id| DockDrag::identify(k, g, id))
                        && let Some(op) = g.move_to_adjacent(tab, *key == NamedKey::PageDown)
                    {
                        self.commit_drop(op);
                    }
                }
                Key::Named(NamedKey::Enter | NamedKey::Space | NamedKey::Home | NamedKey::End) => {
                    self.activate_delivery(k, delivery);
                }
                Key::Named(
                    key @ (NamedKey::ArrowUp
                    | NamedKey::ArrowDown
                    | NamedKey::ArrowLeft
                    | NamedKey::ArrowRight),
                ) => {
                    if !self.activate_delivery(k, delivery)
                        && let Some(id) = k.focus()
                    {
                        let vertical = matches!(key, NamedKey::ArrowUp | NamedKey::ArrowDown);
                        let distance = if matches!(key, NamedKey::ArrowUp | NamedKey::ArrowLeft) {
                            -12.
                        } else {
                            12.
                        };
                        self.nudge(k, id, Some(vertical), distance);
                    }
                }
                Key::Named(NamedKey::F4) => self.activate(11),
                Key::Named(NamedKey::Escape) => {
                    self.drag = None;
                    self.palette = false;
                    self.model.revision += 1
                }
                _ => {}
            },
            Native::CursorLeft { .. } if k.window() == MAIN => self.outside = true,
            Native::CursorMoved { .. } if k.window() == MAIN => {
                self.outside = !k.viewport().contains(self.cursor.x, self.cursor.y);
            }
            Native::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if k.window() == MAIN => {
                self.drag = self
                    .model
                    .graphs
                    .get(&MAIN)
                    .and_then(|g| DockDrag::begin(k, g));
            }
            Native::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if k.window() == MAIN
                    && let Some(drag) = self.drag.take()
                    && let Some(g) = self.model.graphs.get(&MAIN)
                {
                    if self.outside && drag.source(k, g).is_some_and(|(_, tab)| tab == TabId(4)) {
                        self.activate(11);
                        return;
                    }
                    if !self.outside
                        && let Some(target) = drag.preview(k, g, self.cursor)
                    {
                        self.commit_drop(target.operation);
                        return;
                    }
                }
                self.activate_delivery(k, delivery);
            }
            Native::Focused(false) if k.window() == MAIN => {
                self.drag = None;
                self.shift = false;
                self.ctrl = false;
            }
            _ => {}
        }
    }
    fn accessible(&mut self, k: &mut Kernel, r: &accesskit::ActionRequest, d: Delivery) {
        if matches!(
            r.action,
            accesskit::Action::Increment | accesskit::Action::Decrement
        ) {
            self.nudge(
                k,
                d.target,
                None,
                if r.action == accesskit::Action::Increment {
                    12.
                } else {
                    -12.
                },
            );
        }
        if r.action == accesskit::Action::Click {
            self.activate_delivery(k, Some(d));
        }
    }
    fn start(&mut self, proxy: EventLoopProxy<Wake>) {
        if self.smoke {
            self.model.detach();
            return;
        }
        if self.tray_smoke {
            self.probe = Some(proxy.clone());
        }
        let cfg = TrayConfig::new("Meneau Workbench", [45, 164, 158, 255].repeat(256), 16, 16)
            .with_menu(vec![
                TrayMenuEntry::Item {
                    id: 1,
                    label: "Open Workbench".into(),
                    default: true,
                },
                TrayMenuEntry::Item {
                    id: 2,
                    label: "Quit".into(),
                    default: false,
                },
            ]);
        match SystemTray::spawn(cfg, move |e| {
            let _ = proxy.send_event(Wake::Tray(e));
        }) {
            Ok(tray) => self.tray = Some(tray),
            Err(error) => {
                if self.tray_smoke {
                    eprintln!("Tray unavailable: {error}")
                }
                self.model.error = Some(error.to_string())
            }
        }
    }
    fn keep_alive(&self) -> bool {
        self.tray.is_some()
    }
    fn wake(&mut self, w: Wake) -> bool {
        match w {
            Wake::User(1) if self.tray_smoke => {
                self.model.shown.clear();
            }
            Wake::Tray(TrayEvent::MenuItem(2)) => return true,
            Wake::Tray(TrayEvent::Activate | TrayEvent::MenuItem(1)) => {
                self.model.shown.insert(MAIN);
            }
            _ => {}
        }
        false
    }
    #[cfg(all(feature = "devtools", any(windows, unix)))]
    fn inspect(&mut self, k: &Kernel, t: &FrameTraceRecord) {
        if let Some(server) = &self.observer {
            server.observe_workspace(k, t);
        }
    }
    fn presented(&mut self, t: &FrameTraceRecord) -> bool {
        if self.smoke {
            println!(
                "Presented {:?}, {} nodes",
                t.window, t.diagnostics.nodes_reconciled
            );
        }
        if self.tray_smoke {
            if self.reopened {
                println!("Reopened main window after tray activation");
                return true;
            }
            if self.tray.is_none() {
                return true;
            }
            if self.seen.insert(t.window)
                && let Some(proxy) = &self.probe
            {
                let _ = proxy.send_event(Wake::User(1));
            }
            return false;
        }
        self.seen.insert(t.window);
        self.smoke && self.seen.len() == 2
    }
}
fn workbench(smoke: bool) -> Result<Workbench, String> {
    Ok(Workbench {
        #[cfg(all(feature = "devtools", any(windows, unix)))]
        observer: std::env::args()
            .find_map(|arg| arg.strip_prefix("--inspect=").map(str::to_owned))
            .map(|name| meneau::desktop::ipc::Server::listen(&name, 120))
            .transpose()
            .map_err(|e| e.to_string())?,
        files: Files::default(),
        model: Workspace::new(),
        views: BTreeMap::new(),
        first: 0,
        selected: 1,
        palette: false,
        drag: None,
        refocus: None,
        undo: None,
        shift: false,
        resize: None,
        cursor: Point::new(0., 0.),
        outside: false,
        ctrl: false,
        scale: 1.,
        tray: None,
        commands: vec![],
        smoke,
        tray_smoke: std::env::args().any(|s| s == "--tray-smoke"),
        probe: None,
        reopened: false,
        seen: BTreeSet::new(),
    })
}
#[cfg(feature = "ui-testing")]
fn preview_drop(mut app: Workbench) -> Result<meneau::test::Snapshot, String> {
    use meneau::window::winit::{dpi::PhysicalPosition, event::DeviceId};
    let mut session = meneau::test::Session::new(MAIN, 1040, 660);
    app.project(&mut session.kernel)
        .map_err(|e| format!("{e:?}"))?;
    session.present(true);
    let k = &mut session.kernel;
    let device_id = DeviceId::dummy();
    let id = DockDrag::find(
        k,
        &app.model.graphs[&MAIN],
        k.root().ok_or("missing root")?,
        TabId(4),
    )
    .ok_or("missing preview tab")?;
    let b = k.node(id).ok_or("missing preview bounds")?.bounds;
    app.cursor = Point::new(b.x + b.width * 0.5, b.y + b.height * 0.5);
    k.press(app.cursor).ok_or("no capture")?;
    app.input(
        k,
        &Native::MouseInput {
            device_id,
            state: ElementState::Pressed,
            button: MouseButton::Left,
        },
        None,
    );
    app.input(
        k,
        &Native::CursorMoved {
            device_id,
            position: PhysicalPosition::new(560., 550.),
        },
        None,
    );
    app.drag
        .as_ref()
        .and_then(|drag| drag.preview(k, &app.model.graphs[&MAIN], app.cursor))
        .ok_or("no drop target")?;
    session
        .snapshot_with_overlay(|k, scene| app.overlay(k, scene))
        .map_err(|e| format!("{e:?}"))
}
fn main() -> Result<(), String> {
    let smoke = std::env::args().any(|s| s == "--smoke");
    let app = workbench(smoke)?;
    #[cfg(feature = "ui-testing")]
    if let Some(path) =
        std::env::args().find_map(|s| s.strip_prefix("--preview=").map(str::to_owned))
    {
        return preview_drop(app)?.save_png(path).map_err(|e| e.to_string());
    }
    let policy = if !smoke && SystemTray::is_supported() {
        AppExitPolicy::ExplicitOnly
    } else {
        AppExitPolicy::OnLastWindowClosed
    };
    desktop::run(app, policy)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn divider_drags_patch_nested_layout_without_projecting_or_mutating_the_model() {
        let mut model = Workspace::new();
        let graph = model.graphs.get_mut(&MAIN).unwrap();
        let files = Files::default();
        let mut region = Region::new(RegionId(1), None);
        let mut k = Kernel::new(MAIN, Size::new(1000., 600.));
        let commit = |k: &mut Kernel| {
            let f = k.prepare_frame().unwrap();
            k.acknowledge_frame(f.token);
            f.trace.diagnostics
        };
        let root = region
            .project(&mut k, Some(DataVersion(1)), |ui| {
                Projection {
                    files: &files,
                    graph,
                    first: 0,
                    selected: 0,
                    palette: false,
                    status: "Ready",
                }
                .pane(ui, graph.root.unwrap(), 1000., 600.)
            })
            .unwrap();
        commit(&mut k);
        let saved = graph.clone();
        let left = k.node(root).unwrap().children[0];
        let start = Point::new(270., 50.);
        let id = k.press(start).unwrap();
        let mut drag = DockResize::begin(&k, graph, id, start).unwrap();
        assert!(drag.update(&mut k, Point::new(340., 50.)));
        let d = commit(&mut k);
        assert_eq!((d.regions_reprojected, d.nodes_reconciled), (0, 0));
        assert_eq!(k.node(left).unwrap().bounds.width, 340.);
        assert_eq!(graph, &saved);
        assert!(drag.cancel(&mut k));
        k.release(start);
        commit(&mut k);
        assert_eq!(k.node(left).unwrap().bounds.width, 270.);
        let start = Point::new(500., 432.);
        let id = k.press(start).unwrap();
        let mut drag = DockResize::begin(&k, graph, id, start).unwrap();
        assert!(drag.vertical());
        let end = Point::new(500., 396.);
        assert!(drag.update(&mut k, end));
        k.release(end);
        commit(&mut k);
        let op = drag.finish(&mut k, graph).unwrap();
        graph.apply(op).unwrap();
        let PaneNode::Split(_, _, r) = &graph.panes[&PaneId(5)] else {
            unreachable!()
        };
        assert!((r[0] - 0.66).abs() < 0.001);
        assert_eq!(k.node(left).unwrap().bounds.width, 270.);
    }
    fn commit(app: &mut Workbench, k: &mut Kernel) {
        app.project(k).unwrap();
        let f = k.prepare_frame().unwrap();
        assert!(k.acknowledge_frame(f.token));
    }
    fn tab_node(k: &Kernel, graph: &PaneGraph, tab: TabId) -> NodeId {
        DockDrag::find(k, graph, k.root().unwrap(), tab).unwrap()
    }
    #[cfg(feature = "ui-testing")]
    #[test]
    fn drop_overlay_changes_only_the_target_and_leaves_retained_pixels_intact() {
        let mut app = workbench(false).unwrap();
        let mut session = meneau::test::Session::new(MAIN, 1040, 660);
        commit(&mut app, &mut session.kernel);
        press(&mut app, &mut session.kernel, TabId(4));
        app.cursor = Point::new(560., 550.);
        let original = session.snapshot().unwrap();
        let drag = session
            .snapshot_with_overlay(|k, scene| app.overlay(k, scene))
            .unwrap();
        assert_ne!(drag.image.pixel(560, 550), original.image.pixel(560, 550));
        assert_eq!(drag.image.pixel(560, 280), original.image.pixel(560, 280));
        assert_eq!(original.semantics, drag.semantics);
        assert!(session.snapshot().unwrap().image.pixels() == original.image.pixels());
    }
    fn press(app: &mut Workbench, k: &mut Kernel, tab: TabId) {
        let id = tab_node(k, &app.model.graphs[&MAIN], tab);
        let b = k.node(id).unwrap().bounds;
        app.cursor = Point::new(b.x + b.width * 0.5, b.y + 15.);
        assert_eq!(k.press(app.cursor), Some(id));
        app.input(k, &mouse(ElementState::Pressed), None);
        assert!(app.drag.is_some());
    }
    fn mouse(state: ElementState) -> Native {
        Native::MouseInput {
            device_id: meneau::window::winit::event::DeviceId::dummy(),
            state,
            button: MouseButton::Left,
        }
    }
    fn release(app: &mut Workbench, k: &mut Kernel) {
        let d = k.release(app.cursor);
        app.input(k, &mouse(ElementState::Released), d);
        commit(app, k);
    }
    #[test]
    fn drop_moves_refocuses_and_detaches_from_the_new_owner() {
        let mut app = workbench(false).unwrap();
        let mut k = Kernel::new(MAIN, Size::new(1000., 600.));
        commit(&mut app, &mut k);
        let before = app.model.graphs[&MAIN].clone();
        press(&mut app, &mut k, TabId(4));
        let p = Point::new(500., 536.);
        app.cursor = p;
        let target = app.drag.as_ref().unwrap().preview(&k, &before, p).unwrap();
        assert_eq!(
            target.operation,
            DockOp::MoveTab(PaneId(2), TabId(4), PaneId(3))
        );
        assert!(target.highlight.contains(p.x, p.y));
        let f = k.prepare_frame().unwrap();
        assert_eq!(f.trace.diagnostics.regions_reprojected, 0);
        assert!(k.acknowledge_frame(f.token));
        assert_eq!(app.model.graphs[&MAIN], before);
        release(&mut app, &mut k);
        let g = &app.model.graphs[&MAIN];
        assert_eq!(k.focus(), Some(tab_node(&k, g, TabId(4))));
        assert_eq!(g.pane_for_tab(TabId(4)), Some(PaneId(3)));
        press(&mut app, &mut k, TabId(3));
        release(&mut app, &mut k);
        assert!(matches!(
            app.model.graphs[&MAIN].panes[&PaneId(3)],
            PaneNode::Tabs(_, TabId(3))
        ));
        app.model.detach();
        assert_eq!(app.model.pending.unwrap().pane, PaneId(3));
        assert!(
            app.model
                .observe(WindowEvent::Created(PREVIEW, (500, 340), 1.))
        );
        assert_eq!(app.model.graphs[&MAIN].pane_for_tab(TabId(4)), None);
        assert_eq!(
            app.model.graphs[&PREVIEW].pane_for_tab(TabId(4)),
            Some(PaneId(6))
        );
    }
    #[test]
    fn cancelled_or_reprojected_drag_cannot_move_tabs() {
        let mut app = workbench(false).unwrap();
        let mut k = Kernel::new(MAIN, Size::new(1000., 600.));
        commit(&mut app, &mut k);
        let saved = app.model.graphs[&MAIN].clone();
        press(&mut app, &mut k, TabId(2));
        k.blur();
        app.input(&mut k, &Native::Focused(false), None);
        assert!(app.drag.is_none());
        press(&mut app, &mut k, TabId(2));
        app.model.revision += 1;
        commit(&mut app, &mut k);
        app.cursor = Point::new(120., 200.);
        assert!(
            app.drag
                .as_ref()
                .unwrap()
                .preview(&k, &saved, app.cursor)
                .is_none()
        );
        release(&mut app, &mut k);
        assert_eq!(app.model.graphs[&MAIN], saved);
    }
    #[test]
    fn adjacent_move_collapses_empty_panes_and_wraps() {
        let mut app = workbench(false).unwrap();
        let mut k = Kernel::new(MAIN, Size::new(1000., 600.));
        commit(&mut app, &mut k);
        let op = app.model.graphs[&MAIN]
            .move_to_adjacent(TabId(1), false)
            .unwrap();
        assert_eq!(op, DockOp::MoveTab(PaneId(1), TabId(1), PaneId(3)));
        app.commit_drop(op);
        commit(&mut app, &mut k);
        let g = &app.model.graphs[&MAIN];
        g.validate().unwrap();
        assert_eq!(g.root, Some(PaneId(5)));
        assert_eq!(k.focus(), Some(tab_node(&k, g, TabId(1))));
        assert_eq!(
            g.move_to_adjacent(TabId(1), true),
            Some(DockOp::MoveTab(PaneId(3), TabId(1), PaneId(2)))
        );
    }
    #[test]
    fn keyboard_tab_navigation_resolves_the_current_binding() {
        let mut app = workbench(false).unwrap();
        let mut k = Kernel::new(MAIN, Size::new(1000., 600.));
        commit(&mut app, &mut k);
        let id = tab_node(&k, &app.model.graphs[&MAIN], TabId(2));
        assert!(k.set_focus(Some(id)));
        for (key, active) in [
            (core::InputKey::End, TabId(4)),
            (core::InputKey::Home, TabId(2)),
            (core::InputKey::ArrowRight, TabId(4)),
        ] {
            let d = k.key(&key, false);
            assert!(app.activate_delivery(&k, d.clone()));
            commit(&mut app, &mut k);
            assert!(!app.activate_delivery(&k, d));
            assert!(
                matches!(app.model.graphs[&MAIN].panes[&PaneId(2)],PaneNode::Tabs(_,t) if t==active)
            );
            assert_eq!(
                k.focus(),
                Some(tab_node(&k, &app.model.graphs[&MAIN], active))
            );
        }
    }
    #[test]
    fn undo_restores_collapsed_splits_but_never_duplicates_a_detached_tab() {
        let mut app = workbench(false).unwrap();
        let saved = app.model.graphs.clone();
        app.commit_drop(DockOp::MoveTab(PaneId(1), TabId(1), PaneId(2)));
        assert_ne!(app.model.graphs, saved);
        app.undo_drop();
        assert_eq!(app.model.graphs, saved);
        app.commit_drop(DockOp::MoveTab(PaneId(2), TabId(4), PaneId(3)));
        app.model.detach();
        app.undo_drop();
        assert_eq!(
            app.model.graphs[&MAIN].pane_for_tab(TabId(4)),
            Some(PaneId(3))
        );
        assert!(
            app.model
                .observe(WindowEvent::Created(PREVIEW, (500, 340), 1.))
        );
        app.undo_drop();
        assert_eq!(app.model.graphs[&MAIN].pane_for_tab(TabId(4)), None);
    }
    #[test]
    fn tree_keys_survive_collapse() {
        let mut files = Files::default();
        let key = files.item_key(100);
        files.toggle(0);
        assert_eq!(files.row_count(), FILES - 99);
        assert_eq!(key, files.item_key(1));
        files.toggle(100);
        assert_eq!(files.item_key(2), 300);
        assert!(files.summary(files.row_count()).is_none());
    }
    #[test]
    fn reorder_is_atomic_and_rejects_a_detached_target() {
        let mut model = Workspace::new();
        let graph = model.graphs.get_mut(&MAIN).unwrap();
        let before = graph.clone();
        assert_eq!(
            graph
                .apply(DockOp::ReorderTab(PaneId(2), TabId(4), TabId(2)))
                .unwrap(),
            before
        );
        let saved = graph.clone();
        assert_eq!(
            graph.panes[&PaneId(2)],
            PaneNode::Tabs(vec![TabId(4), TabId(2)], TabId(4))
        );
        assert!(
            graph
                .apply(DockOp::ReorderTab(PaneId(2), TabId(4), TabId(99)))
                .is_err()
        );
        assert_eq!(graph, &saved);
    }
    #[test]
    fn pending_rollback_and_transfer() {
        let mut m = Workspace::new();
        let before = m.graphs.clone();
        m.detach();
        assert_eq!(before, m.graphs);
        m.observe(WindowEvent::CreationFailed(PREVIEW, "test".into()));
        assert_eq!(before, m.graphs);
        assert!(!m.shown.contains(&PREVIEW));
        m.detach();
        assert!(m.observe(WindowEvent::Created(PREVIEW, (300, 200), 1.)));
        assert!(!m.observe(WindowEvent::Created(PREVIEW, (300, 200), 1.)));
        assert_eq!(m.graphs.len(), 2);
        for graph in m.graphs.values() {
            graph.validate().unwrap()
        }
        assert_eq!(m.graphs[&PREVIEW], PaneGraph::single(PaneId(6), TabId(4)));
    }
}
