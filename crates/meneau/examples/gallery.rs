//! A small, controlled gallery with the same projection on desktop and in tests.
#![forbid(unsafe_code)]
use meneau::{
    desktop::SingleWindow,
    kernel::Color,
    prelude::*,
    test::{Session, Snapshot},
    theme::{Metrics, Theme},
    view::Subscription,
    widgets::{GridAction, GridSort},
};
use std::time::Duration;

struct Gallery;
#[derive(Default)]
struct State {
    data: bool,
    dark: bool,
    compact: bool,
    dialog: bool,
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
#[derive(Clone)]
enum Action {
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
                [left, right].map(|c| {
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
                "Tab moves between groups.   Arrow keys select tabs and radio options.   Escape dismisses the dialog.",
            ),
        ];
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
        match a {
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

fn preview(s: &State) -> Result<Snapshot, String> {
    let mut session = Session::new(WindowKey(1), 920, 580);
    let mut region = Region::new(RegionId(1), None);
    region.set_theme(s.theme());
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
