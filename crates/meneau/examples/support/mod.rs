//! Desktop examples wait for an actual presentation before smoke exit.
use meneau::prelude::*;
use std::{cell::Cell, rc::Rc, time::Duration};

pub fn desktop(title: &str, width: u32, height: u32) -> Application {
    let app = Application::new().title(title).size(width, height);
    let stats = std::env::args().any(|arg| arg == "--stats");
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let frames = Rc::new(Cell::new(0u32));
    let presented = frames.clone();
    let app = app.on_frame_observed(move |frame| {
        if stats {
            println!("{:?}", frame.report);
        }
        if !frame.scene.is_empty() {
            presented.set(presented.get() + 1);
        }
    });
    if !smoke {
        return app;
    }
    app.on_update(move |app, update| {
        if frames.get() >= 1 {
            update.handle.quit();
        } else {
            update.deadline = Some(update.now + Duration::from_millis(50));
            app.request_redraw();
        }
    })
}
