//! A button and an automatically paused periodic action.
#![forbid(unsafe_code)]
use meneau::{desktop::SingleWindow, prelude::*, view::Subscription};
use std::time::Duration;

struct Counter;
#[derive(Default)]
struct State {
    running: bool,
    ticks: u64,
    speed: f32,
}
#[derive(Clone)]
enum Action {
    Speed(f32),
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
        let delay = interval(s).as_millis();
        let slider = ui
            .slider(s.speed)
            .name("Timer speed")
            .step(0.1)
            .on_value_change(Action::Speed);
        let speed = ui
            .row([slider, ui.text(&format!("{delay} ms")).build()])
            .align_center()
            .gap(12)
            .build();
        ui.column([button, label, speed])
            .padding_x(24)
            .padding_y(14)
            .gap(8)
            .center()
            .build()
    }
    fn apply(&mut self, s: &mut State, action: Action, _: &mut CommandQueue<Action>) {
        match action {
            Action::Speed(value) => s.speed = value,
            Action::Toggle => s.running = !s.running,
            Action::Tick => s.ticks += 1,
        }
    }
}
fn interval(s: &State) -> Duration {
    Duration::from_millis(250 - (s.speed * 200.).round() as u64)
}
fn main() -> Result<(), String> {
    SingleWindow::new("Controls", (420, 170), Counter, State::default())
        .subscriptions(|s| vec![Subscription::every(1, interval(s), Action::Tick).when(s.running)])
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau::desktop::DesktopProgram;
    #[test]
    fn activation_updates_label_once() {
        let mut app = SingleWindow::new("Controls", (420, 170), Counter, State::default());
        let mut k = Kernel::new(WindowKey(1), Size::new(420., 170.));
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

    #[test]
    fn range_value_reaches_the_model_and_invalidates_the_view() {
        use meneau::{core::InputKey, kernel::accesskit as a, window::winit::event::WindowEvent};
        let mut app = SingleWindow::new("Controls", (420, 170), Counter, State::default());
        let mut k = Kernel::new(WindowKey(1), Size::new(420., 170.));
        app.project(&mut k).unwrap();
        let f = k.prepare_frame().unwrap();
        k.acknowledge_frame(f.token);
        k.key(&InputKey::Tab, false);
        k.key(&InputKey::Tab, false);
        let id = k.focus().unwrap();
        let target = a::NodeId(k.node(id).unwrap().semantic.0.get());
        let d = k.key(&InputKey::ArrowRight, false).unwrap();
        assert_eq!(k.props(id).unwrap().slider.unwrap().fraction, 0.);
        app.input(&mut k, &WindowEvent::Focused(true), Some(d.clone()));
        app.project(&mut k).unwrap();
        assert_eq!(k.props(id).unwrap().slider.unwrap().fraction, 0.1);
        let req = a::ActionRequest {
            action: a::Action::SetValue,
            target_tree: a::TreeId::ROOT,
            target_node: target,
            data: Some(a::ActionData::NumericValue(0.75)),
        };
        let change = k.accessibility_action(&req).unwrap();
        app.accessible(&mut k, &req, change);
        app.project(&mut k).unwrap();
        app.input(&mut k, &WindowEvent::Focused(true), Some(d));
        app.project(&mut k).unwrap();
        assert_eq!(k.props(id).unwrap().slider.unwrap().fraction, 0.75);
    }
}
