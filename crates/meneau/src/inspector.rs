//! External read-only timeline. Launch with a local endpoint name.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

#[cfg(any(unix, windows))]
fn main() -> Result<(), String> {
    timeline::run()
}
#[cfg(not(any(unix, windows)))]
fn main() -> Result<(), String> {
    Err("Local diagnostic transport unavailable".into())
}

#[cfg(any(unix, windows))]
mod timeline {
    use meneau::{
        desktop::ipc::{Client, Sample},
        desktop::{self, DesktopProgram, Effects, Refresh},
        devtools::TreeSnapshot,
        kernel::*,
        view::{Region, Subscription, ViewBuilder},
        widgets::WidgetExt,
        window::{protocol::*, winit::event::WindowEvent as Native},
    };
    use std::{collections::VecDeque, time::Duration};
    const KEY: WindowKey = WindowKey(1);
    const INK: Color = Color::rgb(29, 45, 61);
    const MUTED: Color = Color::rgb(78, 98, 117);
    const ACCENT: Color = Color::rgb(10, 107, 98);
    const ROWS: usize = 10;
    #[derive(Clone)]
    enum Action {
        Pause,
        Older,
        Newer,
        Select(usize),
        Pick(usize),
        Tree(bool),
        CycleWindow,
        Jump(usize),
    }
    struct History {
        samples: VecDeque<Sample>,
        trees: VecDeque<TreeSnapshot>,
        tree_mode: bool,
        window: usize,
        row: usize,
        selected: usize,
        picked: usize,
        paused: bool,
        skipped: u64,
        closed: bool,
    }
    impl History {
        fn accept_tree(&mut self, tree: TreeSnapshot) {
            if let Some(i) = self.trees.iter().position(|t| t.window == tree.window) {
                if self.window == i {
                    self.row = self.trees[i]
                        .rows
                        .get(self.row)
                        .and_then(|n| tree.rows.iter().position(|v| v.id == n.id))
                        .unwrap_or_default();
                }
                self.trees[i] = tree;
            } else {
                if self.trees.len() == 8 {
                    self.trees.pop_front();
                    if self.window == 0 {
                        self.row = 0;
                    } else {
                        self.window -= 1;
                    }
                }
                self.trees.push_back(tree);
            }
        }
        fn topology(&self, ui: &ViewBuilder<'_, Action>, z: f32) -> Node {
            let r = |x, y, w, h| Rect::new(x, y, w, h).scale(z);
            let label = |s: &str, x, y, w, size: f32, color| {
                ui.text(s)
                    .at(r(x, y, w, size * 1.65))
                    .font_size(size * z)
                    .line_height(size * 1.35 * z)
                    .color(color)
                    .ellipsis()
                    .build()
            };
            let button = |s: &str, x, y, w, disabled: bool, a| {
                ui.button(s)
                    .at(r(x, y, w, 34.))
                    .padding_x(6. * z)
                    .font_size(14. * z)
                    .line_height(20. * z)
                    .rounded(7. * z)
                    .fill(ACCENT)
                    .color(Color::WHITE)
                    .disabled(disabled)
                    .on_click(a)
            };
            let mut nodes = vec![
                label("Widget tree", 26., 18., 300., 24., INK),
                button("Timeline", 1014., 22., 110., false, Action::Tree(false)),
                button(
                    if self.paused { "Resume" } else { "Pause" },
                    898.,
                    22.,
                    100.,
                    self.closed,
                    Action::Pause,
                ),
                button(
                    "Next window",
                    746.,
                    22.,
                    136.,
                    self.trees.len() < 2,
                    Action::CycleWindow,
                ),
            ];
            if let Some(tree) = self.trees.get(self.window)
                && let Some(node) = tree.rows.get(self.row)
            {
                let state = if self.closed {
                    "Disconnected"
                } else if self.paused {
                    "Paused"
                } else {
                    "Live"
                };
                nodes.push(label(
                    &format!(
                        "{}    /    Window {}    /    Snapshot {}    /    {} of {} nodes",
                        state,
                        tree.window.0,
                        tree.frame,
                        tree.rows.len(),
                        tree.total
                    ),
                    26.,
                    62.,
                    700.,
                    14.,
                    MUTED,
                ));
                let page = 14;
                let first = self.row / page * page;
                let end = tree.rows.len().min(first + page);
                nodes.push(label("HIERARCHY", 26., 98., 300., 12., MUTED));
                nodes.push(label(
                    "POSITION                 SIZE",
                    438.,
                    98.,
                    246.,
                    12.,
                    MUTED,
                ));
                for i in first..end {
                    let n = &tree.rows[i];
                    let y = 124. + (i - first) as f32 * 30.;
                    let [x0, y0, w, h] = n.bounds;
                    let indent = 14. + f32::from(n.depth.min(16)) * 13.;
                    let title = format!("{}   #{}", n.label(), n.id);
                    let selected = i == self.row;
                    let children = [
                        label(&title, indent, 2., 405. - indent, 14., INK),
                        label(&format!("{x0}, {y0}"), 412., 2., 116., 14., MUTED),
                        label(&format!("{w} × {h}"), 544., 2., 120., 14., INK),
                    ];
                    nodes.push(
                        ui.row(children)
                            .at(r(26., y, 672., 28.))
                            .key(n.id)
                            .rounded(4. * z)
                            .background(if selected {
                                Color::rgb(203, 239, 228)
                            } else {
                                Color::rgb(244, 247, 250)
                            })
                            .hover_bg(Color::rgb(219, 236, 242))
                            .ink(ACCENT)
                            .selected(selected)
                            .name(&title)
                            .on_click(Action::Jump(i)),
                    );
                }
                nodes.push(button(
                    "Previous",
                    26.,
                    566.,
                    116.,
                    first == 0,
                    Action::Jump(first.saturating_sub(page)),
                ));
                nodes.push(label(
                    &format!("{} – {}   /   {}", first + 1, end, tree.rows.len()),
                    170.,
                    569.,
                    300.,
                    15.,
                    INK,
                ));
                nodes.push(button(
                    "Next",
                    592.,
                    566.,
                    106.,
                    end == tree.rows.len(),
                    Action::Jump(end),
                ));
                nodes.push(label(
                    &format!("{}   #{}", node.label(), node.id),
                    746.,
                    94.,
                    372.,
                    20.,
                    ACCENT,
                ));
                nodes.push(label(
                    &format!("Mount {}    /    {} children", node.mount, node.children),
                    746.,
                    132.,
                    372.,
                    14.,
                    MUTED,
                ));
                let scale =
                    (376. / tree.size[0].max(1) as f32).min(172. / tree.size[1].max(1) as f32);
                let surface = Rect::new(
                    746.,
                    171.,
                    tree.size[0] as f32 * scale,
                    tree.size[1] as f32 * scale,
                );
                nodes.push(
                    ui.panel()
                        .at(surface.scale(z))
                        .background(Color::rgb(228, 235, 243))
                        .decorative()
                        .build(),
                );
                let [x, y, w, h] = node.visible.map(|v| v as f32 * scale);
                if w > 0. && h > 0. {
                    nodes.push(
                        ui.panel()
                            .at(
                                Rect::new(surface.x + x, surface.y + y, w.max(2.), h.max(2.))
                                    .intersect(surface)
                                    .scale(z),
                            )
                            .background(ACCENT)
                            .decorative()
                            .build(),
                    );
                }
                let [x, y, w, h] = node.visible;
                nodes.push(label(
                    &format!("Visible    {x}, {y}    /    {w} × {h}"),
                    746.,
                    355.,
                    380.,
                    14.,
                    INK,
                ));
                nodes.push(label(
                    if node.absolute {
                        "ABSOLUTE    /    WIDTH × HEIGHT"
                    } else {
                        "RELATIVE    /    WIDTH × HEIGHT"
                    },
                    746.,
                    398.,
                    380.,
                    12.,
                    MUTED,
                ));
                for (i, title) in ["Preferred", "Minimum", "Maximum"].into_iter().enumerate() {
                    let [w, h] = node.constraints[i];
                    nodes.push(label(title, 746., 428. + i as f32 * 33., 100., 14., MUTED));
                    nodes.push(label(
                        &format!("{w}  ×  {h}"),
                        852.,
                        428. + i as f32 * 33.,
                        278.,
                        14.,
                        INK,
                    ));
                }
                if let Some(parent) = node.parent
                    && let Some(i) = tree.rows.iter().position(|n| n.id == parent)
                {
                    nodes.push(button(
                        &format!("Parent   #{parent}"),
                        746.,
                        566.,
                        185.,
                        false,
                        Action::Jump(i),
                    ));
                }
            } else {
                nodes.push(label(
                    "Waiting for a workspace snapshot",
                    26.,
                    108.,
                    840.,
                    18.,
                    MUTED,
                ));
            }
            ui.row(nodes)
                .at(r(0., 0., 1152., 628.))
                .background(Color::WHITE)
                .build()
        }
        fn view(&self, ui: &mut ViewBuilder<'_, Action>, z: f32) -> Node {
            if self.tree_mode {
                return self.topology(ui, z);
            }
            let r = Rect::new;
            let mut nodes = Vec::new();
            let mut text = |t: &str, b: Rect, size: f32, ink: Color| {
                nodes.push(
                    ui.text(t)
                        .at(b.scale(z))
                        .color(ink)
                        .font_size(size * z)
                        .line_height(size * 1.35 * z)
                        .ellipsis()
                        .build(),
                );
            };
            text("Frame timeline", r(26., 17., 300., 36.), 24., INK);
            let status = if self.closed {
                "Disconnected"
            } else if self.paused {
                "Paused"
            } else {
                "Live"
            };
            text(
                &format!(
                    "{status}    /    {} frames    /    {} dropped",
                    self.samples.len(),
                    self.skipped
                ),
                r(27., 56., 510., 22.),
                13.,
                MUTED,
            );
            if let Some(s) = self.samples.get(self.selected) {
                let t = &s.timings;
                text(
                    &format!(
                        "Window {}     /     Frame {}     /     {} rejected",
                        s.window.0, s.frame, s.rejected
                    ),
                    r(26., 90., 786., 30.),
                    17.,
                    ACCENT,
                );
                text(
                    &format!(
                        "Projection {} µs       Reconciliation {} µs       Layout {} µs       Commit {} µs",
                        t.projection, t.reconciliation, t.layout, t.commit
                    ),
                    r(26., 123., 786., 26.),
                    14.,
                    INK,
                );
            } else {
                text(
                    "Waiting for the first frame",
                    r(26., 90., 786., 36.),
                    18.,
                    ACCENT,
                );
            }
            for (i, title) in [
                "WINDOW", "FRAME", "REGIONS", "NODES", "LAYOUT", "PAINT", "CPU  µs",
            ]
            .iter()
            .enumerate()
            {
                text(title, r(38. + i as f32 * 110., 161., 102., 22.), 12., MUTED);
            }
            if let Some(sample) = self.samples.get(self.selected)
                && let Some(detail) = &sample.detail
            {
                let id = |v: Option<u64>| v.map_or_else(|| "—".to_owned(), |v| v.to_string());
                let damage = match detail.damage {
                    0 => "partial or idle",
                    1 => "first frame",
                    2 => "resize",
                    3 => "coverage",
                    _ => "other",
                };
                text(
                    &format!("Nodes   /   {} mounted", detail.total),
                    r(852., 19., 295., 32.),
                    19.,
                    INK,
                );
                text(
                    &format!(
                        "Focus {}    Capture {}    IME {}",
                        id(detail.owners[0]),
                        id(detail.owners[1]),
                        id(detail.owners[2])
                    ),
                    r(852., 55., 295., 24.),
                    13.,
                    MUTED,
                );
                text(
                    &format!("Damage   {damage}"),
                    r(852., 84., 290., 24.),
                    14.,
                    ACCENT,
                );
                text(
                    &format!("Last rejected mount   {}", id(detail.rejected)),
                    r(852., 110., 290., 24.),
                    13.,
                    MUTED,
                );
                if sample.viewports.is_empty() {
                    text(
                        "REGION     VERSION     TRANSACTION",
                        r(26., 540., 780., 20.),
                        12.,
                        MUTED,
                    );
                    for (i, v) in detail.regions.iter().enumerate() {
                        text(
                            &format!(
                                "R{}    {} → {}     tx {}    {}",
                                v.region.0,
                                id(v.previous.map(|v| v.0)),
                                id(v.version.map(|v| v.0)),
                                v.transaction.0,
                                if v.projected { "projected" } else { "cached" }
                            ),
                            r(
                                26. + (i % 2) as f32 * 390.,
                                567. + (i / 2) as f32 * 24.,
                                384.,
                                22.,
                            ),
                            14.,
                            INK,
                        );
                    }
                } else {
                    text(
                        "VIEWPORT    /    ENCODE AND GPU EXECUTION",
                        r(26., 534., 780., 20.),
                        12.,
                        MUTED,
                    );
                    for (i, v) in sample.viewports.iter().take(3).enumerate() {
                        let gpu = v.gpu_ns.map_or_else(
                            || "unavailable".to_owned(),
                            |ns| format!("{:.3} µs", ns as f64 / 1000.),
                        );
                        text(
                            &format!(
                                "V{}    ·    frame {}    ·    generation {}    ·    CPU {} µs    ·    GPU {gpu}",
                                v.viewport, v.frame, v.generation, v.cpu_us
                            ),
                            r(26., 555. + i as f32 * 21., 780., 20.),
                            14.,
                            INK,
                        );
                    }
                }
                text(
                    "SAMPLE     /     LAYOUT   +   PAINT",
                    r(852., 340., 282., 20.),
                    12.,
                    MUTED,
                );
                let picked = self.picked.min(detail.nodes.len().saturating_sub(1));
                if let Some(n) = detail.nodes.get(picked) {
                    let [x, y, w, h] = n.rect;
                    text(
                        &format!(
                            "#{}   parent {}    {}, {}    {} × {}",
                            n.id,
                            id(n.parent),
                            x,
                            y,
                            w,
                            h
                        ),
                        r(852., 303., 288., 24.),
                        13.,
                        INK,
                    );
                    let scale = (276. / detail.size[0].max(1) as f32)
                        .min(146. / detail.size[1].max(1) as f32);
                    nodes.push(
                        ui.panel()
                            .at(r(
                                852.,
                                149.,
                                scale * detail.size[0] as f32,
                                scale * detail.size[1] as f32,
                            )
                            .scale(z))
                            .background(Color::rgb(226, 234, 241))
                            .decorative()
                            .build(),
                    );
                    let box_ = r(
                        852. + x as f32 * scale,
                        149. + y as f32 * scale,
                        (w as f32 * scale).max(2.),
                        (h as f32 * scale).max(2.),
                    )
                    .intersect(r(852., 149., 276., 146.));
                    nodes.push(
                        ui.panel()
                            .at(box_.scale(z))
                            .background(ACCENT)
                            .decorative()
                            .build(),
                    );
                }
                for (i, n) in detail.nodes.iter().take(8).enumerate() {
                    nodes.push(
                        ui.button(&format!(
                            "#{}     {}     {}",
                            n.id,
                            if n.layout { "Layout" } else { "—" },
                            if n.paint { "Paint" } else { "—" }
                        ))
                        .at(r(852., 366. + i as f32 * 31., 276., 28.).scale(z))
                        .font_size(13. * z)
                        .selected(i == picked)
                        .on_click(Action::Pick(i)),
                    );
                }
            }
            nodes.push(
                ui.button("Widget tree")
                    .at(r(336., 27., 143., 34.).scale(z))
                    .font_size(14. * z)
                    .padding_x(5. * z)
                    .disabled(self.trees.is_empty())
                    .on_click(Action::Tree(true)),
            );
            for (i, (title, action, disabled)) in [
                (
                    if self.paused { "Resume" } else { "Pause" },
                    Action::Pause,
                    self.closed,
                ),
                ("Older", Action::Older, self.selected == 0),
                (
                    "Newer",
                    Action::Newer,
                    self.selected + 1 >= self.samples.len(),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                nodes.push(
                    ui.button(title)
                        .key(10 + i as u64)
                        .at(r(502. + i as f32 * 105., 27., 97., 34.).scale(z))
                        .font_size(14. * z)
                        .line_height(18. * z)
                        .padding_x(8. * z)
                        .rounded(8)
                        .primary()
                        .fill(ACCENT)
                        .color(Color::WHITE)
                        .disabled(disabled)
                        .on_click(action),
                );
            }
            let start = (self.selected + 1).saturating_sub(ROWS);
            for (i, s) in self.samples.iter().enumerate().skip(start).take(ROWS) {
                let t = &s.timings;
                let us = [t.projection, t.reconciliation, t.layout, t.commit]
                    .into_iter()
                    .fold(0u64, u64::saturating_add);
                let selected = self.selected == i;
                let mut row = NodeDesc::new(WidgetKind::Button).at(r(
                    24.,
                    190. + (i - start) as f32 * 34.,
                    792.,
                    31.,
                )
                .scale(z));
                row.key = Some(100 + i as u64);
                row.props.selected = Some(selected);
                row.props.fill = if selected {
                    Color::rgb(203, 239, 228)
                } else {
                    Color::rgb(244, 247, 250)
                };
                row.props.ink = ACCENT;
                row.props.radius = 5. * z;
                row.props.hover = Some(Color::rgb(220, 240, 241));
                row.props.name = Some(
                    format!(
                        "Window {}, frame {}, {} microseconds",
                        s.window.0, s.frame, us
                    )
                    .into(),
                );
                row.props.action = Some(ui.bind(Action::Select(i)));
                let cells = [
                    s.window.0,
                    s.frame,
                    s.projections.into(),
                    s.reconciled.into(),
                    s.layout.into(),
                    s.painted.into(),
                    us,
                ]
                .into_iter()
                .enumerate()
                .map(|(col, v)| {
                    ui.text(&v.to_string())
                        .at(r(14. + col as f32 * 110., 0., 106., 31.).scale(z))
                        .font_size(14. * z)
                        .line_height(18. * z)
                        .color(INK)
                        .ellipsis()
                        .build()
                })
                .collect::<Vec<_>>();
                nodes.push(ui.node(row, cells));
            }
            let mut root = NodeDesc::new(WidgetKind::Container).at(r(0., 0., 1152., 628.).scale(z));
            root.props.fill = Color::WHITE;
            ui.node(root, nodes)
        }
    }
    struct Inspector {
        open: bool,
        smoke: bool,
        client: Client,
        region: Region<Action>,
        revision: u64,
        scale: f32,
        history: History,
    }
    impl Inspector {
        fn activate(&mut self, k: &Kernel, d: &Delivery) {
            let Some(action) = self.region.take_action(k, d) else {
                return;
            };
            let h = &mut self.history;
            match action {
                Action::Tree(open) => {
                    h.tree_mode = open;
                    if open
                        && let Some(s) = h.samples.get(h.selected)
                        && let Some(i) = h.trees.iter().position(|t| t.window == s.window)
                    {
                        h.window = i;
                        h.row = s
                            .detail
                            .as_ref()
                            .and_then(|d| d.nodes.get(h.picked))
                            .and_then(|n| h.trees[i].rows.iter().position(|r| r.id == n.id))
                            .unwrap_or_default();
                    }
                }
                Action::CycleWindow => {
                    h.window = (h.window + 1) % h.trees.len().max(1);
                    h.row = 0;
                }
                Action::Jump(index) => {
                    if h.trees.get(h.window).is_some_and(|t| index < t.rows.len()) {
                        h.row = index;
                        h.paused = true;
                    }
                }
                Action::Pause => {
                    h.paused = !h.paused;
                    if !h.paused {
                        h.selected = h.samples.len().saturating_sub(1);
                    }
                }
                Action::Older => {
                    h.paused = true;
                    h.selected = h.selected.saturating_sub(1);
                }
                Action::Newer => {
                    h.paused = true;
                    h.selected = (h.selected + 1).min(h.samples.len().saturating_sub(1));
                }
                Action::Pick(i) => {
                    h.paused = true;
                    h.picked = i;
                }
                Action::Select(i) => {
                    h.paused = true;
                    h.selected = i;
                }
            }
            self.revision += 1;
        }
        fn collect(&mut self, _: &mut Kernel, (): ()) -> Refresh {
            let h = &mut self.history;
            let mut changed = false;
            for _ in 0..8 {
                let Some(tree) = self.client.try_tree() else {
                    break;
                };
                h.accept_tree(tree);
                changed = true;
            }
            for _ in 0..120 {
                let Some(s) = self.client.try_next() else {
                    break;
                };
                if h.samples.len() == 120 {
                    h.samples.pop_front();
                }
                h.skipped = s.dropped.saturating_add(self.client.dropped());
                h.samples.push_back(s);
                h.selected = h.samples.len() - 1;
                changed = true;
            }
            if self.client.disconnected() {
                h.closed = true;
                changed = true;
            }
            if changed {
                self.revision += 1;
                Refresh::Project
            } else {
                Refresh::Idle
            }
        }
    }
    impl DesktopProgram for Inspector {
        fn windows(&self) -> WindowSet {
            let mut d = WindowDesc::new("Meneau Inspector", (1152, 628));
            d.resizable = false;
            if self.open {
                WindowSet::from([(KEY, d)])
            } else {
                WindowSet::new()
            }
        }
        fn observe(&mut self, e: WindowEvent) {
            if matches!(
                e,
                WindowEvent::CloseRequested(_) | WindowEvent::CreationFailed(..)
            ) {
                self.open = false;
            }
        }
        fn project(&mut self, k: &mut Kernel) -> Result<(), ProjectionError> {
            let size = k.viewport();
            let z = (size.width / 1152.).min(size.height / 628.);
            if self.scale != z {
                self.scale = z;
                self.region.invalidate();
            }
            self.region
                .project(k, Some(DataVersion(self.revision)), |ui| {
                    self.history.view(ui, z)
                })
                .map(|_| ())
        }
        fn input(&mut self, k: &mut Kernel, _: &Native, d: Option<Delivery>) {
            if let Some(d) = d {
                self.activate(k, &d);
            }
        }
        fn accessible(&mut self, k: &mut Kernel, r: &accesskit::ActionRequest, d: Delivery) {
            if r.action == accesskit::Action::Click {
                self.activate(k, &d);
            }
        }
        fn effects(&mut self, k: &Kernel, fx: &mut Effects<Self>) {
            if let Some(n) = k.root().and_then(|id| k.node(id)) {
                fx.subscribe(
                    n.mount,
                    Subscription::every(1, Duration::from_millis(80), ()).when(
                        k.capture().is_none() && !self.history.paused && !self.history.closed,
                    ),
                    Self::collect,
                );
            }
        }
        fn presented(&mut self, _: &FrameTraceRecord) -> bool {
            self.smoke
                && !self.history.samples.is_empty()
                && (!self.history.tree_mode || !self.history.trees.is_empty())
        }
    }
    pub(super) fn run() -> Result<(), String> {
        let name = std::env::args().nth(1).ok_or("Expected an endpoint name")?;
        let app = Inspector {
            open: true,
            smoke: std::env::args().any(|s| s == "--smoke"),
            client: Client::connect(&name, 120).map_err(|e| e.to_string())?,
            region: Region::new(RegionId(1), None),
            revision: 0,
            scale: 0.,
            history: History {
                samples: VecDeque::new(),
                trees: VecDeque::new(),
                tree_mode: std::env::args().any(|s| s == "--tree"),
                window: 0,
                row: 0,
                selected: 0,
                picked: 0,
                paused: false,
                skipped: 0,
                closed: false,
            },
        };
        desktop::run(app, AppExitPolicy::OnLastWindowClosed)
    }
}
