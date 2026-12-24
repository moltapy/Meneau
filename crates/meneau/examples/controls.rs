//! A button and an automatically paused periodic action.
#![forbid(unsafe_code)]
use meneau::{desktop::SingleWindow, prelude::*, view::Subscription};
use std::time::Duration;

struct Counter;
#[derive(Default)]
struct State {
    running: bool,
    ticks: u64,
}
#[derive(Clone)]
enum Action {
    Toggle,
    Tick,
}
impl AppProjection for Counter {
    type State = State;
    type Action = Action;
    fn view(&self, s: &State, ui: &mut ViewBuilder<'_, Action>) -> Node {
        let button = ui
            .button(if s.running { "Pause" } else { "Start" })
            .icon(if s.running {
                Icon::Glyph("Ⅱ", "sans-serif")
            } else {
                Icon::Play
            })
            .height(40)
            .padding_x(20)
            .rounded_full()
            .primary()
            .on_click(Action::Toggle);
        let label = ui
            .text(&format!("{} ticks", s.ticks))
            .font_size(16)
            .semibold()
            .build();
        ui.row([button, label])
            .padding_x(24)
            .padding_y(24)
            .gap(16)
            .center()
            .build()
    }
    fn apply(&mut self, s: &mut State, action: Action, _: &mut CommandQueue<Action>) {
        match action {
            Action::Toggle => s.running = !s.running,
            Action::Tick => s.ticks += 1,
        }
    }
}
fn main() -> Result<(), String> {
    SingleWindow::new("Controls", (420, 140), Counter, State::default())
        .subscriptions(|s| {
            vec![Subscription::every(1, Duration::from_millis(250), Action::Tick).when(s.running)]
        })
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau::desktop::DesktopProgram;
    #[test]
    fn activation_updates_label_once() {
        let mut app = SingleWindow::new("Controls", (420, 140), Counter, State::default());
        let mut k = Kernel::new(WindowKey(1), Size::new(420., 140.));
        app.project(&mut k).unwrap();
        let frame = k.prepare_frame().unwrap();
        k.acknowledge_frame(frame.token);
        let button = k.node(k.root().unwrap()).unwrap().children[0];
        let rect = k.node(button).unwrap().bounds;
        let p = Point::new(rect.x + 6., rect.y + 6.);
        assert_eq!(k.press(p), Some(button));
        let delivery = k.release(p);
        app.input(
            &mut k,
            &meneau::window::winit::event::WindowEvent::Focused(true),
            delivery,
        );
        app.project(&mut k).unwrap();
        let frame = k.prepare_frame().unwrap();
        assert_eq!(frame.trace.diagnostics.regions_reprojected, 1);
        assert_eq!(k.props(button).unwrap().name.as_deref(), Some("Pause"));
    }
}
