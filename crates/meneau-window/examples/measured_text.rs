//! Sizes labels from real shaped text instead of hand-computed widths.
//!
//! Each chip measures its shaped line box and adds padding. Press Space to
//! replace one chip with longer text and watch the row and its neighbours
//! reflow. Run with `--smoke` to close after a few frames.

use std::error::Error;
use std::sync::Arc;

use meneau_config::TextConfig;
use meneau_core::{Color, Rect, Scene, SceneCommand, SceneTextRun};
use meneau_text::{
    CosmicTextEngine, FontWeight, LineLayout, ShapedLine, TextEngine, TextError, TextStyle,
};
use meneau_window::{
    Frame, InputEvent, InputKey, KeyState, RedrawHandle, Viewport, WindowOptions, WindowView,
};

const APP_BG: Color = Color::rgb(12, 14, 19);
const CHIP_BG: Color = Color::rgb(29, 34, 43);
const CHIP_ACTIVE: Color = Color::rgb(38, 48, 62);
const TITLE: Color = Color::rgb(232, 236, 244);
const MUTED: Color = Color::rgb(140, 150, 166);
const ACCENT: Color = Color::rgb(86, 156, 255);
const GREEN: Color = Color::rgb(133, 201, 157);

fn main() -> Result<(), Box<dyn Error>> {
    let smoke = std::env::args()
        .skip(1)
        .any(|argument| argument == "--smoke");
    meneau_window::run(
        MeasuredTextView::new(smoke),
        WindowOptions::new("Meneau — measured text").with_size(960, 520),
    )?;
    println!("measured text closed");
    Ok(())
}

struct MeasuredTextView {
    scene: Scene,
    long_label: bool,
    frames_left: Option<u32>,
    redraw: Option<RedrawHandle>,
    viewport: Option<Viewport>,
}

impl MeasuredTextView {
    fn new(smoke: bool) -> Self {
        Self {
            scene: Scene::new(),
            long_label: false,
            frames_left: smoke.then_some(1),
            redraw: None,
            viewport: None,
        }
    }

    fn rebuild(&mut self, fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        let Some(viewport) = self.viewport else {
            return Ok(());
        };
        let width = viewport.width as f32;
        let height = viewport.height as f32;
        if width <= 0.0 || height <= 0.0 {
            self.scene = Scene::new();
            return Ok(());
        }
        let scale = viewport.scale_factor.max(f64::EPSILON) as f32;

        let title_style = ui_style(scale, 30.0, 38.0, FontWeight::SEMI_BOLD);
        let subtitle_style = ui_style(scale, 14.0, 20.0, FontWeight::NORMAL);
        let chip_style = ui_style(scale, 15.0, 22.0, FontWeight::MEDIUM);
        let footer_style = ui_style(scale, 12.0, 18.0, FontWeight::NORMAL);

        let long = if self.long_label {
            "auto-sized to the text"
        } else {
            "auto"
        };
        let labels = ["Scene", "ShapedLine", long, "中文", "emoji 🚀"];
        let title_text = "Measured text";
        let subtitle_text = "Each chip sizes directly from its shaped line box";
        let footer_text = if self.long_label {
            "Space: shorten the third chip   ·   resize the window to reflow"
        } else {
            "Space: lengthen the third chip   ·   resize the window to reflow"
        };

        let title_line = fonts.shape_line(title_text, &title_style)?;
        let subtitle_line = fonts.shape_line(subtitle_text, &subtitle_style)?;
        let footer_line = fonts.shape_line(footer_text, &footer_style)?;

        let mut scene = Scene::new();
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, width, height),
            color: APP_BG,
            radius: [0.0, 0.0],
        });

        let margin = 28.0 * scale;
        let row_gap = 18.0 * scale;
        let header_gap = 14.0 * scale;
        let chip_gap = 10.0 * scale;
        let chip_pad = 10.0 * scale;

        let title_rect = Rect::new(margin, margin, title_line.width, title_line.line_height);
        let subtitle_rect = Rect::new(
            title_rect.right() + header_gap,
            margin,
            subtitle_line.width,
            subtitle_line.line_height,
        );
        push_centered_line(&mut scene, title_text, title_line, title_rect, TITLE);
        push_centered_line(
            &mut scene,
            subtitle_text,
            subtitle_line,
            subtitle_rect,
            MUTED,
        );

        let chip_y = margin + title_rect.height.max(subtitle_rect.height) + row_gap;
        let mut chip_x = margin;
        for (index, label) in labels.iter().enumerate() {
            let line = fonts.shape_line(label, &chip_style)?;
            let bg = if index == 2 { CHIP_ACTIVE } else { CHIP_BG };
            let fg = if index == 2 { ACCENT } else { GREEN };
            let rect = Rect::new(
                chip_x,
                chip_y,
                line.width + chip_pad * 2.0,
                line.line_height + chip_pad * 2.0,
            );
            scene.push(SceneCommand::FillRect {
                rect,
                color: bg,
                radius: [9.0 * scale, 9.0 * scale],
            });
            push_centered_line(&mut scene, label, line, rect, fg);
            chip_x = rect.right() + chip_gap;
        }

        let footer_rect = Rect::new(
            margin,
            (height - margin - footer_line.line_height).max(0.0),
            footer_line.width,
            footer_line.line_height,
        );
        push_centered_line(&mut scene, footer_text, footer_line, footer_rect, MUTED);

        self.scene = scene;
        Ok(())
    }
}

impl WindowView for MeasuredTextView {
    fn opened(&mut self, redraw: RedrawHandle) {
        self.redraw = Some(redraw);
    }

    fn resize(
        &mut self,
        viewport: Viewport,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        self.viewport = Some(viewport);
        self.rebuild(fonts)
    }

    fn input(
        &mut self,
        event: meneau_window::WindowInput,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        let event = event.into_platform();
        if let InputEvent::Key {
            key: InputKey::Space,
            state: KeyState::Pressed,
            repeat: false,
            ..
        } = event
        {
            self.long_label = !self.long_label;
            self.rebuild(fonts)?;
        }
        Ok(())
    }

    fn frame(&mut self) -> Frame<'_> {
        Frame::new(&self.scene)
    }

    fn should_close(&mut self) -> bool {
        match self.frames_left {
            Some(0) => true,
            Some(remaining) => {
                self.frames_left = Some(remaining - 1);
                if let Some(redraw) = &self.redraw {
                    redraw.request_redraw();
                }
                false
            }
            None => false,
        }
    }
}

fn push_centered_line(scene: &mut Scene, text: &str, line: ShapedLine, rect: Rect, color: Color) {
    let x = rect.x + (rect.width - line.width).max(0.0) * 0.5;
    let y = rect.y + (rect.height - line.line_height).max(0.0) * 0.5;
    let width = line.width.max(1.0);
    let line_height = line.line_height.max(1.0);
    let font_size = line.style.font_size;
    let weight = line.style.weight.value();
    let italic = line.style.italic;
    let letter_spacing = line.style.letter_spacing;
    let text_arc: Arc<str> = Arc::from(text);
    let layout = LineLayout::single(Arc::clone(&text_arc), 0, 0, 1.0, Arc::new(line));
    scene.push_clip(rect);
    let mut run = SceneTextRun::new(Rect::new(x, y, width, line_height), text_arc, color);
    run.layout = Some(layout);
    run.font_size = font_size;
    run.line_height = line_height;
    run.weight = weight;
    run.italic = italic;
    run.letter_spacing = letter_spacing;
    scene.push_text(run);
    scene.pop_clip();
}

fn ui_style(scale: f32, font_size: f32, line_height: f32, weight: FontWeight) -> TextStyle {
    let config = TextConfig::ui();
    TextStyle {
        family: config.family,
        font_size: font_size * scale,
        line_height: line_height * scale,
        tab_width: config.tab_width,
        letter_spacing: config.letter_spacing * scale,
        weight,
        italic: false,
    }
}
