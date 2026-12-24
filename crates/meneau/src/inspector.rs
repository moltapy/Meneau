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
    }
    struct History {
        samples: VecDeque<Sample>,
        selected: usize,
        paused: bool,
        skipped: u64,
        closed: bool,
    }
    impl History {
        fn view(&self, ui: &mut ViewBuilder<'_, Action>, z: f32) -> Node {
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
            let mut root = NodeDesc::new(WidgetKind::Container).at(r(0., 0., 840., 552.).scale(z));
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
            let mut d = WindowDesc::new("Meneau Inspector", (840, 552));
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
            let z = (size.width / 840.).min(size.height / 552.);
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
            self.smoke && !self.history.samples.is_empty()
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
                selected: 0,
                paused: false,
                skipped: 0,
                closed: false,
            },
        };
        desktop::run(app, AppExitPolicy::OnLastWindowClosed)
    }
}
