//! A direct paint binding changes one card for six seconds. Pass --stats for FrameReport.
mod support;
use meneau::prelude::*;
use std::{cell::Cell, rc::Rc, time::Duration};

struct Cards {
    color: Signal<Color>,
    _timer: Rc<Cell<Option<Task<()>>>>,
}
const BLUE: Color = Color::rgb(64, 132, 244);
const GOLD: Color = Color::rgb(226, 143, 70);
impl View for Cards {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let theme = ui.theme();
        div()
            .size_full()
            .flex_col()
            .p(28.)
            .gap(18.)
            .bg(theme.background)
            .child(
                div()
                    .h(52.)
                    .bg(theme.panel)
                    .p(14.)
                    .child(text("Paint-only updates").color(theme.text)),
            )
            .child(
                div()
                    .key("card")
                    .w(280.)
                    .h(160.)
                    .rounded(12.)
                    .bg(self.color.clone()),
            )
            .into_node()
    }
}
fn main() -> Result<(), meneau::window::WindowError> {
    support::desktop("Meneau — Invalidation", 900, 600).run_view(|window, app| {
        let color = app.signal(BLUE);
        let input = color.clone();
        let mut ticks = 0;
        let timer = Rc::new(Cell::new(None));
        let stop = Rc::downgrade(&timer);
        let task = app.interval(
            window.task_scope().unwrap_or(TaskScope::App),
            Duration::from_millis(500),
            move |app| {
                ticks += 1;
                input.set(if ticks % 2 == 0 { BLUE } else { GOLD }, app);
                if ticks == 12
                    && let Some(timer) = stop.upgrade()
                {
                    timer.take();
                }
            },
        );
        timer.set(Some(task));
        app.new_entity(|_| Cards {
            color,
            _timer: timer,
        })
    })
}
