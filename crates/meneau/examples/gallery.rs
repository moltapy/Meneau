//! A small, controlled gallery with the same projection on desktop and in tests.
#![forbid(unsafe_code)]
use meneau::{
    desktop::SingleWindow,
    kernel::Color,
    prelude::*,
    test::{Session, Snapshot},
    theme::{Metrics, Theme},
    view::Subscription,
    widgets::{GridAction, GridSort, PopupAnchor},
};
use std::time::Duration;

struct Gallery;
#[derive(Default)]
struct State {
    data: bool,
    dark: bool,
    compact: bool,
    dialog: bool,
    popup: Option<Popup>,
    checked: bool,
    running: bool,
    ticks: u16,
    collapsed: bool,
    selected: usize,
    first: usize,
    sort: GridSort,
    row: Option<u64>,
    order: Vec<usize>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Popup {
    Commands,
    Context,
    Density,
}
#[derive(Clone)]
enum Action {
    Popup(Option<Popup>),
    Page(bool),
    Dark,
    Compact(bool),
    Dialog(bool),
    Check,
    Toggle,
    Tick,
    Select(usize),
    Grid(GridAction),
    Reset,
}
impl State {
    fn count(&self) -> usize {
        [431, 216, 128, 64, 23][self.selected]
    }
    fn lines(i: usize) -> usize {
        (i * 97 + 32) % 503 + 10
    }
    fn theme(&self) -> Theme {
        let mut t = if self.dark {
            Theme::dark()
        } else {
            Theme::light()
        };
        t.metrics = if self.compact {
            Metrics::COMPACT
        } else {
            Metrics::REGULAR
        };
        if !self.dark {
            t.background = Color::rgb(239, 243, 248);
            t.panel = Color::WHITE;
            t.text = Color::rgb(23, 39, 59);
            t.muted = Color::rgb(76, 96, 119);
            t.accent = Color::rgb(12, 106, 89);
            t.on_accent = Color::WHITE;
            t.selected = Color::rgb(214, 243, 233);
            t.on_selected = t.accent;
            t.hover = Color::rgb(232, 240, 245);
            t.border = Color::rgb(206, 218, 229);
        }
        t
    }
}

impl AppProjection for Gallery {
    type Action = Action;
    type State = State;
    fn view(&self, s: &State, ui: &mut ViewBuilder<'_, Action>) -> Node {
        let t = ui.theme();
        let title = |name: &str| ui.text(name).font_size(21).line_height(30).bold().build();
        let note = |name: &str| {
            ui.text(name)
                .color(t.muted)
                .font_size(14)
                .line_height(21)
                .ellipsis()
                .build()
        };
        let header = ui
            .row([
                ui.text("Meneau")
                    .font_size(28)
                    .line_height(38)
                    .bold()
                    .build(),
                ui.badge("0.4   /   Gallery").build(),
                ui.spacer(),
                ui.switch("Dark mode", s.dark).on_click(Action::Dark),
            ])
            .align_center()
            .gap(14)
            .build();
        let nav = ui
            .tabs([
                ui.tab("Controls", !s.data).on_click(Action::Page(false)),
                ui.tab("Collections", s.data).on_click(Action::Page(true)),
            ])
            .build();
        let nav = ui
            .row([
                nav,
                ui.spacer(),
                ui.select(
                    if s.compact { "Compact" } else { "Regular" },
                    s.popup == Some(Popup::Density),
                )
                .width(134)
                .on_click(Action::Popup(Some(Popup::Density))),
                ui.menu_button("Actions", s.popup == Some(Popup::Commands))
                    .primary()
                    .on_click(Action::Popup(Some(Popup::Commands))),
            ])
            .align_center()
            .gap(10)
            .build();
        let (left, right) = if s.data {
            let files = ["Workspace", "  src", "  tests", "  examples", "  docs"];
            let left = ui.column([
                title("Project tree"),
                note("Use arrow keys to move and Enter to open."),
                ui.tree_view(0..if s.collapsed { 1 } else { files.len() }, |i| {
                    ui.tree_item(
                        files[i],
                        u16::from(i != 0),
                        (i == 0).then_some(!s.collapsed),
                        s.selected == i,
                    )
                    .key(i as u64)
                    .on_click(Action::Select(i))
                })
                .build(),
            ]);
            let count = s.count();
            let index = |i: usize| s.order.get(i).copied().unwrap_or(i);
            let right = ui.column([
                title(files[s.selected].trim()),
                note("Sort by column or select a row."),
                ui.table(&["Module", "Lines"], count)
                    .page(s.first, 6)
                    .sorted(s.sort)
                    .selected(s.row)
                    .build(
                        |i| index(i) as u64,
                        |i, c| {
                            let id = index(i);
                            let label = if c == 0 {
                                format!("Module {:03}", id + 1)
                            } else {
                                State::lines(id).to_string()
                            };
                            ui.text(&label).ellipsis().build()
                        },
                        Action::Grid,
                    ),
            ]);
            (left, right)
        } else {
            let left = ui.column([
                title("Appearance"),
                note("Change density across the entire window."),
                ui.radio_group([
                    ui.radio("Regular", !s.compact)
                        .on_click(Action::Compact(false)),
                    ui.radio("Compact", s.compact)
                        .on_click(Action::Compact(true)),
                ])
                .gap(8)
                .build(),
                ui.divider(),
                ui.checkbox("Show a completion message", s.checked)
                    .on_click(Action::Check),
                ui.button("Reset settings")
                    .ghost()
                    .on_click(Action::Dialog(true)),
            ]);
            let percent = s.ticks / 2;
            let mut content = vec![
                title("Background task"),
                note("A timer runs only while the task is active."),
                ui.row([
                    ui.text(&format!("{percent}%"))
                        .font_size(38)
                        .line_height(48)
                        .bold()
                        .build(),
                    ui.spacer(),
                    ui.badge(if s.running {
                        "Running"
                    } else if percent == 100 {
                        "Complete"
                    } else {
                        "Ready"
                    })
                    .build(),
                ])
                .align_center()
                .build(),
                ui.progress(s.ticks as f32 / 200.)
                    .name("Completion")
                    .build(),
                ui.row([
                    ui.button(if s.running { "Pause" } else { "Start task" })
                        .icon(if s.running { Icon::Pause } else { Icon::Play })
                        .primary()
                        .rounded_full()
                        .height(40)
                        .padding_x(20)
                        .transition()
                        .on_context_menu(Action::Popup(Some(Popup::Context)))
                        .on_click(Action::Toggle),
                    ui.button("Clear")
                        .disabled(s.ticks == 0)
                        .on_click(Action::Reset),
                ])
                .gap(12)
                .align_center()
                .build(),
            ];
            if s.checked && percent == 100 {
                content.push(ui.toast("All entries processed.").build());
            }
            (left, ui.column(content))
        };
        let cards = ui
            .grid(
                2,
                [
                    left,
                    right.on_context_menu(Action::Popup(Some(Popup::Context))),
                ]
                .map(|c| {
                    c.background(t.panel)
                        .rounded(18)
                        .padding(24)
                        .gap(16)
                        .build()
                }),
            )
            .gap(18)
            .grow()
            .build();
        let mut body = vec![
            header,
            nav,
            cards,
            note(
                "Right-click the right panel for actions.   Shift+F10 opens a context menu.   Escape closes it.",
            ),
        ];
        if let Some(which) = s.popup {
            let options = match which {
                Popup::Density => ui
                    .list_box([
                        ui.option("Regular", !s.compact)
                            .on_click(Action::Compact(false)),
                        ui.option("Compact", s.compact)
                            .on_click(Action::Compact(true)),
                    ])
                    .name("Density")
                    .width(158),
                _ => ui
                    .menu([
                        ui.menu_item(if s.running {
                            "Pause task"
                        } else {
                            "Start task"
                        })
                        .icon(if s.running { Icon::Pause } else { Icon::Play })
                        .on_click(Action::Toggle),
                        ui.menu_item("Clear progress")
                            .disabled(s.ticks == 0)
                            .on_click(Action::Reset),
                        ui.divider(),
                        ui.menu_item(if s.dark { "Light mode" } else { "Dark mode" })
                            .on_click(Action::Dark),
                        ui.menu_item("Reset settings")
                            .on_click(Action::Dialog(true)),
                    ])
                    .name("Actions")
                    .width(214),
            };
            let anchor = if which == Popup::Context {
                PopupAnchor::Context
            } else {
                PopupAnchor::Opener
            };
            body.push(
                options
                    .key(901)
                    .padding(8)
                    .gap(4)
                    .popup(anchor)
                    .on_dismiss(Action::Popup(None)),
            );
        }
        if s.dialog {
            let dialog = ui
                .dialog(
                    "Reset settings",
                    [
                        title("Reset settings?"),
                        note("Restore the default appearance and stop the task."),
                        ui.row([
                            ui.button("Cancel").on_click(Action::Dialog(false)),
                            ui.button("Reset").primary().on_click(Action::Reset),
                        ])
                        .gap(12)
                        .build(),
                    ],
                )
                .padding(24)
                .gap(16)
                .width(440)
                .on_dismiss(Action::Dialog(false));
            body.push(ui.backdrop(dialog).build());
        }
        ui.column(body)
            .padding(28)
            .gap(18)
            .background(t.background)
            .full_width()
            .full_height()
            .build()
    }
    fn apply(&mut self, s: &mut State, a: Action, _: &mut CommandQueue<Action>) {
        if !matches!(a, Action::Tick) {
            s.popup = None;
        }
        match a {
            Action::Popup(p) => s.popup = p,
            Action::Page(v) => s.data = v,
            Action::Dark => s.dark = !s.dark,
            Action::Compact(v) => s.compact = v,
            Action::Dialog(v) => s.dialog = v,
            Action::Check => s.checked = !s.checked,
            Action::Grid(GridAction::Page(first)) => s.first = first,
            Action::Grid(GridAction::Select(id)) => s.row = Some(id),
            Action::Grid(GridAction::Sort(sort)) => {
                s.sort = sort;
                s.order = (0..s.count()).collect();
                if sort.column == 1 {
                    s.order.sort_by_key(|&i| State::lines(i));
                }
                if sort.descending {
                    s.order.reverse();
                }
                s.first = 0;
            }
            Action::Grid(_) => {}
            Action::Select(i) => {
                s.selected = i;
                s.row = None;
                s.order.clear();
                s.sort = GridSort::default();
                s.first = 0;
                if i == 0 {
                    s.collapsed = !s.collapsed;
                }
            }
            Action::Reset if s.dialog => *s = State::default(),
            Action::Reset => {
                s.running = false;
                s.ticks = 0;
            }
            Action::Toggle => {
                if s.ticks >= 200 {
                    s.ticks = 0;
                }
                s.running = !s.running;
            }
            Action::Tick if s.running => {
                s.ticks += 1;
                s.running = s.ticks < 200;
            }
            Action::Tick => {}
        }
    }
}

fn opener(k: &Kernel, popup: Popup) -> Option<meneau::kernel::NodeId> {
    use meneau::kernel::accesskit::HasPopup;
    let mut nodes = vec![k.root()?];
    while let Some(id) = nodes.pop() {
        let p = k.props(id)?;
        if matches!(
            (p.opens, popup),
            (Some(HasPopup::Menu), Popup::Commands) | (Some(HasPopup::Listbox), Popup::Density)
        ) || (popup == Popup::Context && p.context_action.is_some())
        {
            return Some(id);
        }
        nodes.extend(k.node(id)?.children.iter().copied());
    }
    None
}
fn preview(s: &State) -> Result<Snapshot, String> {
    let mut session = Session::new(WindowKey(1), 920, 580);
    let mut region = Region::new(RegionId(1), None);
    region.set_theme(s.theme());
    if let Some(popup) = s.popup {
        let before = State {
            data: s.data,
            compact: s.compact,
            dark: s.dark,
            ..State::default()
        };
        region
            .refresh(&mut session.kernel, &Gallery, &before)
            .map_err(|e| format!("{e:?}"))?;
        session.present(true);
        let k = &mut session.kernel;
        if let Some(trigger) = opener(k, popup) {
            k.set_focus(Some(trigger));
        }
        region.invalidate();
    }
    region
        .refresh(&mut session.kernel, &Gallery, s)
        .map_err(|e| format!("{e:?}"))?;
    session.snapshot().map_err(|e| format!("{e:?}"))
}
fn main() -> Result<(), String> {
    let s = State {
        data: std::env::args().any(|a| a == "--collections"),
        ..State::default()
    };
    if let Some(file) =
        std::env::args().find_map(|s| s.strip_prefix("--preview=").map(str::to_owned))
    {
        let mut s = s;
        if std::env::args().any(|a| a == "--menu") {
            s.popup = Some(Popup::Commands);
        }
        return preview(&s)?.save_png(file).map_err(|e| e.to_string());
    }
    SingleWindow::new("Meneau Gallery", (920, 580), Gallery, s)
        .dynamic_theme(State::theme)
        .subscriptions(|s| {
            vec![Subscription::every(1, Duration::from_millis(80), Action::Tick).when(s.running)]
        })
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau::{
        core::InputKey,
        kernel::{Delivery, accesskit},
    };
    fn apply(k: &mut Kernel, r: &mut Region<Action>, s: &mut State, d: Delivery) {
        assert!(r.dispatch(k, &d, &mut Gallery, s, &mut CommandQueue::new()));
        r.set_theme(s.theme());
        r.refresh(k, &Gallery, s).unwrap();
        let f = k.prepare_frame().unwrap();
        assert!(k.acknowledge_frame(f.token));
    }
    fn live() -> (Session, Region<Action>, State) {
        let mut session = Session::new(WindowKey(1), 920, 580);
        let mut r = Region::new(RegionId(1), None);
        let s = State::default();
        r.set_theme(s.theme());
        r.refresh(&mut session.kernel, &Gallery, &s).unwrap();
        session.present(true);
        (session, r, s)
    }
    fn popup_bounds(k: &Kernel) -> Rect {
        k.node(k.node(k.focus().unwrap()).unwrap().parent.unwrap())
            .unwrap()
            .bounds
    }
    #[test]
    fn floating_menu_skips_disabled_and_closes_without_click_through() {
        let (mut session, mut r, mut s) = live();
        let k = &mut session.kernel;
        let trigger = opener(k, Popup::Commands).unwrap();
        let b = k.node(trigger).unwrap().bounds;
        let pt = Point::new(b.x + 4., b.y + 4.);
        k.press(pt).unwrap();
        let d = k.release(pt).unwrap();
        apply(k, &mut r, &mut s, d);
        assert_eq!(s.popup, Some(Popup::Commands));
        assert_eq!(popup_bounds(k).right(), b.right());
        assert!(!k.interactive(trigger));
        assert!(k.key(&InputKey::ArrowDown, false).is_none());
        assert_eq!(
            k.props(k.focus().unwrap()).unwrap().name.as_deref(),
            Some("Dark mode")
        );
        let outside = Point::new(778., 47.);
        k.press(outside).unwrap();
        let d = k.release(outside).unwrap();
        apply(k, &mut r, &mut s, d);
        assert_eq!(k.focus(), Some(trigger));
        assert!(s.popup.is_none() && !s.dark);
        let d = k.key(&InputKey::Enter, false).unwrap();
        apply(k, &mut r, &mut s, d);
        let d = k.key(&InputKey::End, false);
        assert!(d.is_none());
        let d = k.key(&InputKey::Enter, false).unwrap();
        apply(k, &mut r, &mut s, d);
        assert!(s.dialog && s.popup.is_none());
        assert!(k.dismiss_popup().is_none());
        let d = k.key(&InputKey::Escape, false).unwrap();
        apply(k, &mut r, &mut s, d);
        assert_eq!(k.focus(), Some(trigger));
    }
    #[test]
    fn select_commits_only_on_activation_and_restores_focus() {
        let (mut session, mut r, mut s) = live();
        let k = &mut session.kernel;
        let trigger = opener(k, Popup::Density).unwrap();
        k.set_focus(Some(trigger));
        let d = k.key(&InputKey::ArrowDown, false).unwrap();
        apply(k, &mut r, &mut s, d);
        assert_eq!(s.popup, Some(Popup::Density));
        assert!(k.key(&InputKey::ArrowDown, false).is_none());
        assert!(!s.compact);
        let d = k.key(&InputKey::Enter, false).unwrap();
        apply(k, &mut r, &mut s, d);
        assert!(s.compact && s.popup.is_none());
        assert_eq!(k.focus(), Some(trigger));
        let d = k.key(&InputKey::Space, false).unwrap();
        apply(k, &mut r, &mut s, d);
        assert_eq!(k.props(k.focus().unwrap()).unwrap().selected, Some(true));
        let d = k.key(&InputKey::Tab, false).unwrap();
        apply(k, &mut r, &mut s, d);
        assert_eq!(k.focus(), Some(trigger));
    }
    #[test]
    fn context_pointer_keyboard_and_accessibility_share_a_guarded_binding() {
        use meneau::window::{
            pointer::PointerAdapter,
            winit::{
                dpi::PhysicalPosition,
                event::{DeviceId, ElementState, MouseButton, WindowEvent},
            },
        };
        let (mut session, mut r, mut s) = live();
        let k = &mut session.kernel;
        let mut pointer = PointerAdapter::default();
        let device_id = DeviceId::dummy();
        let mut event = |k: &mut Kernel, e| k.pointer(&pointer.convert(&e, 2.).unwrap());
        event(
            k,
            WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(1740., 980.),
            },
        );
        let d = event(
            k,
            WindowEvent::MouseInput {
                device_id,
                state: ElementState::Pressed,
                button: MouseButton::Right,
            },
        )
        .unwrap();
        let owner = d.target;
        assert!(d.context);
        apply(k, &mut r, &mut s, d.clone());
        assert!(r.take_action(k, &d).is_none());
        let bounds = popup_bounds(k);
        assert_eq!(bounds.right(), 870.);
        assert_eq!(bounds.bottom(), 490.);
        let close = k.key(&InputKey::Escape, false).unwrap();
        apply(k, &mut r, &mut s, close);
        assert_eq!(k.focus(), Some(owner));
        let key = k.key(&InputKey::Function(10), true).unwrap();
        let request = accesskit::ActionRequest {
            action: accesskit::Action::ShowContextMenu,
            target_tree: accesskit::TreeId::ROOT,
            target_node: accesskit::NodeId(k.node(owner).unwrap().semantic.0.get()),
            data: None,
        };
        let a = k.accessibility_action(&request).unwrap();
        assert_eq!(a.action, key.action);
        assert!(a.context && key.context);
        assert!(r.take_action(k, &d).is_none());
        apply(k, &mut r, &mut s, a);
        assert_ne!(popup_bounds(k), bounds);
        assert!(k.accessibility_action(&request).is_none());
    }
    #[test]
    fn keyboard_and_pointer_change_the_live_projection() {
        use meneau::core::InputKey;
        let mut session = Session::new(WindowKey(1), 920, 580);
        let mut region = Region::new(RegionId(1), None);
        let mut s = State::default();
        let k = &mut session.kernel;
        region.set_theme(s.theme());
        region.refresh(k, &Gallery, &s).unwrap();
        let f = k.prepare_frame().unwrap();
        k.acknowledge_frame(f.token);
        let p = Point::new(778., 47.);
        k.press(p).unwrap();
        let d = k.release(p).unwrap();
        let mut q = CommandQueue::new();
        assert!(region.dispatch(k, &d, &mut Gallery, &mut s, &mut q));
        assert!(s.dark);
        region.set_theme(s.theme());
        region.refresh(k, &Gallery, &s).unwrap();
        k.key(&InputKey::Tab, false);
        let d = k.key(&InputKey::ArrowRight, false).unwrap();
        assert!(region.dispatch(k, &d, &mut Gallery, &mut s, &mut q));
        assert!(s.data);
    }
    #[test]
    fn state_roundtrip_restores_pixels_and_semantics() {
        let mut s = State::default();
        let first = preview(&s).unwrap();
        let mut q = CommandQueue::new();
        for a in [
            Action::Dark,
            Action::Compact(true),
            Action::Page(true),
            Action::Select(1),
            Action::Page(false),
            Action::Dialog(true),
        ] {
            Gallery.apply(&mut s, a, &mut q);
            let next = preview(&s).unwrap();
            assert_ne!(first.image.pixels(), next.image.pixels());
        }
        Gallery.apply(&mut s, Action::Reset, &mut q);
        let last = preview(&s).unwrap();
        assert_eq!(first.semantics, last.semantics);
        assert!(first.image.pixels() == last.image.pixels());
    }
}
