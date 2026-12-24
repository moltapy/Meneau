//! Workbench shell. The initial benchmark measures only window creation.
#![forbid(unsafe_code)]
use meneau::window::winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};
#[derive(Default)]
struct Shell(Option<Window>);
impl ApplicationHandler for Shell {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.0.is_none() {
            match el.create_window(Window::default_attributes().with_title(title())) {
                Ok(window) => self.0 = Some(window),
                Err(error) => {
                    eprintln!("{error}");
                    el.exit();
                }
            }
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if event == WindowEvent::CloseRequested {
            el.exit();
        }
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    EventLoop::new()?.run_app(&mut Shell::default())?;
    Ok(())
}

fn title() -> &'static str {
    "Workbench"
}
