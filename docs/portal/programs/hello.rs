use meneau::{desktop::SingleWindow, prelude::*};

struct Counter;
#[derive(Clone)]
enum Action {
    Add,
    Reset,
}

impl AppProjection for Counter {
    type State = u32;
    type Action = Action;

    fn view(&self, count: &u32, ui: &mut ViewBuilder<'_, Action>) -> Node {
        ui.row([
            ui.button("Add")
                .icon(Icon::Add)
                .primary()
                .on_click(Action::Add),
            ui.text(&count.to_string()).font_size(22).build(),
            ui.button("Reset")
                .disabled(*count == 0)
                .on_click(Action::Reset),
        ])
        .gap(16)
        .padding(24)
        .align_center()
        .build()
    }

    fn apply(&mut self, count: &mut u32, action: Action, _: &mut CommandQueue<Action>) {
        *count = match action {
            Action::Add => count.saturating_add(1),
            Action::Reset => 0,
        };
    }
}

fn main() -> Result<(), String> {
    SingleWindow::new("Counter", (360, 112), Counter, 0).run()
}
