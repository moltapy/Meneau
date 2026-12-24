//! A controlled range and keyboard toolbar adjust the active subscription.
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
    Reset,
    Toggle,
    Tick,
}
impl AppProjection for Counter {
    type State = State;
    type Action = Action;
    fn view(&self, s: &State, ui: &mut ViewBuilder<'_, Action>) -> Node {
        let button = ui
            .button(if s.running { "Pause" } else { "Start" })
            .icon(if s.running { Icon::Pause } else { Icon::Play })
            .height(40)
            .padding_x(20)
            .rounded_full()
            .primary()
            .on_click(Action::Toggle);
        let t = ui.theme();
        let label = ui
            .text(&format!("{:04}", s.ticks))
            .font_size(32)
            .line_height(40)
            .bold()
            .build();
        let header = ui
            .row([
                label,
                ui.text("ticks").color(t.muted).build(),
                ui.spacer(),
                button,
            ])
            .gap(10)
            .align_center()
            .build();
        let slider = ui
            .slider(s.speed)
            .name("Timer speed")
            .step(0.1)
            .grow()
            .on_value_change(Action::Speed);
        let tools = ui
            .toolbar(
                "Speed presets",
                [
                    ui.icon_button(Icon::Minus, "Slower")
                        .disabled(s.speed == 0.)
                        .on_click(Action::Speed(s.speed - 0.1)),
                    ui.icon_button(Icon::Add, "Faster")
                        .disabled(s.speed == 1.)
                        .on_click(Action::Speed(s.speed + 0.1)),
                ],
            )
            .build();
        let delay = interval(s).as_millis();
        let speed = ui
            .row([
                ui.text(&format!("{delay} ms")).width(64).semibold().build(),
                slider,
                tools,
            ])
            .align_center()
            .gap(14)
            .build();
        let caption = ui
            .row([
                ui.text("Timer interval").color(t.muted).build(),
                ui.spacer(),
                ui.button("Reset")
                    .ghost()
                    .color(t.accent)
                    .on_click(Action::Reset),
            ])
            .align_center()
            .build();
        ui.column([header, ui.divider(), caption, speed])
            .gap(10)
            .padding(24)
            .background(t.background)
            .full_width()
            .full_height()
            .build()
    }
    fn apply(&mut self, s: &mut State, action: Action, _: &mut CommandQueue<Action>) {
        match action {
            Action::Speed(value) => s.speed = value.clamp(0., 1.),
            Action::Reset => *s = State::default(),
            Action::Toggle => s.running = !s.running,
            Action::Tick => s.ticks += 1,
        }
    }
}
fn interval(s: &State) -> Duration {
    Duration::from_millis(250 - (s.speed * 200.).round() as u64)
}
fn main() -> Result<(), String> {
    #[cfg(feature = "ui-testing")]
    if let Some(file) =
        std::env::args().find_map(|arg| arg.strip_prefix("--preview=").map(str::to_owned))
    {
        use meneau::desktop::DesktopProgram;
        let mut session = meneau::test::Session::new(WindowKey(1), 460, 206);
        let mut app = SingleWindow::new(
            "Controls",
            (460, 206),
            Counter,
            State {
                speed: 0.6,
                ticks: 42,
                running: true,
            },
        )
        .theme(meneau::theme::Theme::dark());
        app.project(&mut session.kernel)
            .map_err(|e| format!("{e:?}"))?;
        return session
            .snapshot()
            .map_err(|e| format!("{e:?}"))?
            .save_png(file)
            .map_err(|e| e.to_string());
    }
    SingleWindow::new("Controls", (460, 206), Counter, State::default())
        .theme(meneau::theme::Theme::dark())
        .subscriptions(|s| vec![Subscription::every(1, interval(s), Action::Tick).when(s.running)])
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau::desktop::DesktopProgram;
    #[test]
    fn activation_updates_label_once() {
        let mut app = SingleWindow::new("Controls", (460, 206), Counter, State::default());
        let mut k = Kernel::new(WindowKey(1), Size::new(460., 206.));
        app.project(&mut k).unwrap();
        let frame = k.prepare_frame().unwrap();
        k.acknowledge_frame(frame.token);
        k.key(&meneau::core::InputKey::Tab, false);
        let button = k.focus().unwrap();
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
        let mut app = SingleWindow::new("Controls", (460, 206), Counter, State::default());
        let mut k = Kernel::new(WindowKey(1), Size::new(460., 206.));
        app.project(&mut k).unwrap();
        let f = k.prepare_frame().unwrap();
        k.acknowledge_frame(f.token);
        k.key(&InputKey::Tab, false);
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
