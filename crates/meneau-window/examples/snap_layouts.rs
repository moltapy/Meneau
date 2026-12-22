//! Minimal custom title bar with a Windows Snap Layouts maximize button.
//!
//! Run on Windows 11 with `cargo run -p meneau-window --example snap_layouts`.
//! Hover the blue button at the top-right to open the system flyout; click it
//! to maximize or restore. Escape or the window close button exits.
//!
//! The button rectangle is in physical client pixels and is refreshed on every
//! resize, including DPI changes. On other platforms the option is a no-op and
//! the example still runs with a plain custom chrome window.

use meneau_core::{Color, Rect, Scene, SceneCommand};
use meneau_text::{CosmicTextEngine, TextError};
use meneau_window::{
    Frame, InputEvent, InputKey, KeyState, RedrawHandle, Viewport, WindowOptions, WindowView,
};

const BUTTON_WIDTH: f32 = 48.0;
const BUTTON_HEIGHT: f32 = 40.0;

struct Probe {
    viewport: Viewport,
    scene: Scene,
    redraw: Option<RedrawHandle>,
    close: bool,
}

impl WindowView for Probe {
    fn opened(&mut self, redraw: RedrawHandle) {
        self.redraw = Some(redraw);
    }

    fn resize(
        &mut self,
        viewport: Viewport,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        self.viewport = viewport;
        if let Some(redraw) = &self.redraw {
            redraw.set_snap_layout_button(Some(self.button()));
        }
        self.build();
        Ok(())
    }

    fn input(
        &mut self,
        event: meneau_window::WindowInput,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        let event = event.into_platform();
        if let InputEvent::Key {
            key: InputKey::Escape,
            state: KeyState::Pressed,
            ..
        } = event
        {
            self.close = true;
        }
        Ok(())
    }

    fn frame(&mut self) -> Frame<'_> {
        Frame::new(&self.scene)
    }

    fn should_close(&mut self) -> bool {
        self.close
    }
}

impl Probe {
    fn button(&self) -> Rect {
        let scale = self.viewport.scale_factor.max(f64::EPSILON) as f32;
        Rect::new(
            self.viewport.width as f32 - BUTTON_WIDTH * scale,
            0.0,
            BUTTON_WIDTH * scale,
            BUTTON_HEIGHT * scale,
        )
    }

    fn build(&mut self) {
        let mut scene = Scene::new();
        let width = self.viewport.width as f32;
        let height = self.viewport.height as f32;
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, width, height),
            color: Color::rgb(18, 22, 30),
            radius: [0.0, 0.0],
        });
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, width, BUTTON_HEIGHT),
            color: Color::rgb(32, 40, 54),
            radius: [0.0, 0.0],
        });
        scene.push(SceneCommand::FillRect {
            rect: self.button(),
            color: Color::rgb(64, 132, 244),
            radius: [0.0, 0.0],
        });
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(280.0, 180.0, 80.0, 40.0),
            color: Color::rgb(220, 226, 238),
            radius: [8.0, 8.0],
        });
        self.scene = scene;
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    meneau_window::run(
        Probe {
            viewport: Viewport {
                width: 0,
                height: 0,
                scale_factor: 1.0,
            },
            scene: Scene::new(),
            redraw: None,
            close: false,
        },
        WindowOptions::new("Meneau snap probe")
            .with_size(640, 400)
            .with_decorations(false)
            .with_undecorated_shadow(true)
            .with_snap_layouts(true),
    )?;
    Ok(())
}
