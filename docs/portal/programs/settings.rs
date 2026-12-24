use meneau::{desktop::SingleWindow, prelude::*, theme::Theme};

#[derive(Default)]
struct Preferences {
    dark: bool,
    level: f32,
}
#[derive(Clone)]
enum Action {
    Theme,
    Level(f32),
    Copy,
}
struct Settings;

impl AppProjection for Settings {
    type State = Preferences;
    type Action = Action;
    fn view(&self, s: &Preferences, ui: &mut ViewBuilder<'_, Action>) -> Node {
        let t = ui.theme();
        ui.column([
            ui.switch("Dark mode", s.dark).on_click(Action::Theme),
            ui.text(&format!("Opacity {:.0}%", s.level * 100.)).build(),
            ui.slider(s.level)
                .name("Opacity")
                .step(0.05)
                .full_width()
                .on_value_change(Action::Level),
            ui.button("Copy value").primary().on_click(Action::Copy),
        ])
        .padding(24)
        .gap(12)
        .background(t.background)
        .full_width()
        .full_height()
        .build()
    }
    fn apply(&mut self, s: &mut Preferences, action: Action, q: &mut CommandQueue<Action>) {
        match action {
            Action::Theme => s.dark = !s.dark,
            Action::Level(v) => s.level = v,
            Action::Copy => q.push_back(Command::Clipboard(format!("{:.0}%", s.level * 100.))),
        }
    }
}

fn main() -> Result<(), String> {
    SingleWindow::new("Preferences", (360, 240), Settings, Preferences::default())
        .dynamic_theme(|s| {
            if s.dark {
                Theme::dark()
            } else {
                Theme::light()
            }
        })
        .run()
}

#[test]
fn copying_is_an_effect() {
    let mut state = Preferences::default();
    let mut queue = CommandQueue::new();
    Settings.apply(&mut state, Action::Level(0.75), &mut queue);
    Settings.apply(&mut state, Action::Copy, &mut queue);
    assert!(matches!(queue.pop_front(), Some(Command::Clipboard(s)) if s == "75%"));
}
