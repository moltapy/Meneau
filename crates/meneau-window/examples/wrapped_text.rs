//! Wrapped-text layout probe.
//!
//! Shapes three logical lines, wraps each to the current column width, paints
//! the visual rows, and maps clicks back to absolute bytes in the source line.
//! Run with `--smoke` to close after a few frames.
//!
//! Controls: `[` / `]` change the wrap width, click places a caret, Escape
//! closes.

use std::error::Error;
use std::sync::Arc;

use meneau_config::TextConfig;
use meneau_core::{Color, CursorIcon, Point, Rect, Scene, SceneCommand, SceneTextRun};
use meneau_text::{
    Affinity, CosmicTextEngine, LineLayout, ShapedLine, TextEngine, TextError, TextStyle,
    WrapEngine, WrappedLine,
};
use meneau_window::{
    Frame, FrameStats, InputEvent, InputKey, KeyState, PointerButton, PointerEvent, RedrawHandle,
    Viewport, WindowOptions, WindowView,
};

const PARAGRAPHS: [&str; 3] = [
    "Soft wrapping turns one logical line into visual rows. The editor keeps the original byte ranges, so a caret, selection, or language-server edit still addresses the document rather than a rendered line.",
    "中文与 emoji 混排：窗棂、排版、换行都不应拆开组合字符或 ZWJ 序列。改变窗口宽度，文本会重新断行；点击任意位置放置光标。",
    "https://example.com/path/with/a/very/long/unbreakable/segment/that/falls/back/to/grapheme/wrapping",
];

fn main() -> Result<(), Box<dyn Error>> {
    let smoke = std::env::args().any(|argument| argument == "--smoke");
    meneau_window::run(
        WrapDemo::new(smoke),
        WindowOptions::new("Meneau — Wrapped text").with_size(1080, 760),
    )?;
    println!("wrapped text example closed");
    Ok(())
}

struct Block {
    text: &'static str,
    wrapped: WrappedLine,
    origin: Point,
}

#[derive(Clone, Copy)]
struct Caret {
    block: usize,
    byte: usize,
    affinity: Affinity,
}

struct WrapDemo {
    viewport: Option<Viewport>,
    scene: Scene,
    blocks: Vec<Block>,
    content: Rect,
    column_step: i32,
    pointer_inside: bool,
    caret: Option<Caret>,
    caret_rect: Option<Rect>,
    dirty: bool,
    redraw: Option<RedrawHandle>,
    smoke_frames: Option<u32>,
    closed: bool,
}

impl WrapDemo {
    fn new(smoke: bool) -> Self {
        Self {
            viewport: None,
            scene: Scene::new(),
            blocks: Vec::new(),
            content: Rect::ZERO,
            column_step: 0,
            pointer_inside: false,
            caret: None,
            caret_rect: None,
            dirty: true,
            redraw: None,
            smoke_frames: smoke.then_some(2),
            closed: false,
        }
    }

    fn rebuild(&mut self, fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        let Some(viewport) = self.viewport else {
            return Ok(());
        };
        let width = viewport.width as f32;
        let height = viewport.height as f32;
        if width <= 0.0 || height <= 0.0 {
            return Ok(());
        }
        let scale = viewport.scale_factor.max(f64::EPSILON) as f32;
        let background = Color::rgb(10, 12, 17);
        let panel = Color::rgb(16, 19, 26);
        let stripe = Color::rgb(21, 25, 34);
        let text_color = Color::rgb(228, 232, 240);
        let muted = Color::rgb(132, 143, 160);
        let accent = Color::rgb(92, 166, 255);
        let margin = 28.0 * scale;
        let gutter = 58.0 * scale;
        let title_height = 36.0 * scale;
        let hint_height = 20.0 * scale;
        let content_top = margin + title_height + hint_height + 24.0 * scale;
        let footer_height = 28.0 * scale;

        let mut title_style = TextStyle::from_config(&TextConfig::ui());
        title_style.font_size = 27.0 * scale;
        title_style.line_height = 34.0 * scale;
        title_style.weight = meneau_text::FontWeight::BOLD;
        let mut hint_style = TextStyle::from_config(&TextConfig::ui());
        hint_style.font_size = 13.0 * scale;
        hint_style.line_height = 18.0 * scale;
        let mut body_style = TextStyle::from_config(&TextConfig::ui());
        body_style.font_size = 16.0 * scale;
        body_style.line_height = 23.0 * scale;
        let mut row_style = TextStyle::from_config(&TextConfig::code());
        row_style.font_size = 11.0 * scale;
        row_style.line_height = 15.0 * scale;

        let available = (width - margin * 2.0 - gutter).max(1.0);
        let base = (available * 0.68).clamp(220.0 * scale, 720.0 * scale);
        let proposed = base + self.column_step as f32 * 42.0 * scale;
        let min_width = (160.0 * scale).min(available);
        let wrap_width = proposed.clamp(min_width, available);
        let content_x = margin + gutter;

        let mut blocks = Vec::with_capacity(PARAGRAPHS.len());
        let mut y = content_top;
        for paragraph in PARAGRAPHS {
            let wrapped = fonts.shape_wrapped_line(paragraph, &body_style, wrap_width)?;
            blocks.push(Block {
                text: paragraph,
                origin: Point::new(content_x, y),
                wrapped,
            });
            let block_height = blocks
                .last()
                .map(|block| block.wrapped.height)
                .unwrap_or(0.0);
            y += block_height + 19.0 * scale;
        }
        let content_height = (y - content_top - 19.0 * scale).max(0.0);
        let content = Rect::new(
            content_x - 11.0 * scale,
            content_top - 11.0 * scale,
            wrap_width + 22.0 * scale,
            content_height + 22.0 * scale,
        );

        let root_clip = Rect::new(0.0, 0.0, width, height);
        let text_clip = Rect::new(
            content.x,
            content.y,
            content.width,
            (height - footer_height - content.y).max(0.0),
        );
        let mut scene = Scene::new();
        scene.push(SceneCommand::FillRect {
            rect: root_clip,
            color: background,
            radius: [0.0, 0.0],
        });
        scene.push(SceneCommand::FillRect {
            rect: content,
            color: panel,
            radius: [3.0 * scale, 3.0 * scale],
        });

        let mut row_labels: Vec<(String, ShapedLine, Point)> = Vec::new();
        let mut row_index = 0usize;
        for block in &blocks {
            for row in &block.wrapped.rows {
                let top = block.origin.y + row.top;
                if row_index % 2 == 1 {
                    scene.push(SceneCommand::FillRect {
                        rect: Rect::new(
                            content_x - 7.0 * scale,
                            top,
                            content.width - 8.0 * scale,
                            row.height(),
                        ),
                        color: stripe,
                        radius: [0.0, 0.0],
                    });
                }
                let label_text = format!("{row_index:02}");
                let label = fonts.shape_line(&label_text, &row_style)?;
                let label_x = content_x - 10.0 * scale - label.width;
                if top + label.line_height >= text_clip.y
                    && top <= text_clip.bottom()
                    && !label.is_empty()
                {
                    row_labels.push((label_text, label, Point::new(label_x, top + 3.0 * scale)));
                }
                row_index += 1;
            }
        }

        let guide_x = content_x + wrap_width + 5.0 * scale;
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(
                guide_x,
                content.y,
                1.0,
                (height - footer_height - content.y).max(0.0),
            ),
            color: accent.with_alpha(70),
            radius: [0.0, 0.0],
        });
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(content_x - gutter + 1.0, content.y, 1.0, content.height),
            color: Color::rgb(32, 38, 50),
            radius: [0.0, 0.0],
        });

        let title_text = "Wrapped text";
        let hint_text = "Word wrap → grapheme fallback · [ / ] adjust width · click places a caret · Esc closes";
        let title = fonts.shape_line(title_text, &title_style)?;
        let hint = fonts.shape_line(hint_text, &hint_style)?;
        let caret_label = self
            .caret
            .and_then(|caret| blocks.get(caret.block).map(|block| (caret, block)))
            .map(|(caret, block)| format!(" · caret {} / {}", caret.byte, block.text.len()))
            .unwrap_or_default();
        let status_text = format!(
            "wrap {:.0}px · {} visual rows{}",
            wrap_width, row_index, caret_label
        );
        let status = fonts.shape_line(&status_text, &hint_style)?;

        let title_origin = Point::new(margin, margin);
        let hint_origin = Point::new(margin, margin + title_style.line_height + 2.0 * scale);
        let footer_origin = Point::new(margin, (height - margin - hint_style.line_height).max(0.0));

        self.caret_rect = self.caret.and_then(|caret| {
            let block = blocks.get(caret.block)?;
            let rect =
                block
                    .wrapped
                    .cursor_rect(block.text, caret.byte, caret.affinity, 2.0 * scale)?;
            Some(Rect::new(
                block.origin.x + rect.x,
                block.origin.y + rect.y,
                rect.width,
                rect.height,
            ))
        });
        if let Some(caret) = self.caret_rect {
            scene.push(SceneCommand::FillRect {
                rect: caret,
                color: accent,
                radius: [0.0, 0.0],
            });
        }

        push_shaped_line(&mut scene, title_text, title, title_origin, text_color);
        push_shaped_line(&mut scene, hint_text, hint, hint_origin, muted);
        push_shaped_line(&mut scene, &status_text, status, footer_origin, accent);
        for (label_text, label, origin) in row_labels {
            push_shaped_line(&mut scene, &label_text, label, origin, muted);
        }

        let clip = Rect::new(content.x, content.y, content.width, content.height.max(0.0));
        scene.push_clip(clip);
        for block in &blocks {
            for row in &block.wrapped.rows {
                let origin = Point::new(block.origin.x, block.origin.y + row.top);
                if origin.y + row.line.line_height < clip.y || origin.y > clip.bottom() {
                    continue;
                }
                let slice = block.text.get(row.range.clone()).unwrap_or("x");
                push_shaped_line(
                    &mut scene,
                    if slice.is_empty() { "x" } else { slice },
                    row.line.clone(),
                    origin,
                    Color::rgb(214, 220, 231),
                );
            }
        }
        scene.pop_clip();

        self.scene = scene;
        self.blocks = blocks;
        self.content = content;
        self.dirty = false;
        Ok(())
    }

    fn place_caret(&mut self, position: Point) -> bool {
        if position.x < self.content.x
            || position.x > self.content.right()
            || position.y < self.content.y
            || position.y > self.content.bottom()
        {
            return false;
        }
        for (index, block) in self.blocks.iter().enumerate() {
            let top = block.origin.y;
            let bottom = top + block.wrapped.height;
            if position.y < top || position.y >= bottom {
                continue;
            }
            let local = Point::new(position.x - block.origin.x, position.y - top);
            if let Some(hit) = block.wrapped.hit_test(block.text, local.x, local.y) {
                self.caret = Some(Caret {
                    block: index,
                    byte: hit.hit.byte,
                    affinity: hit.hit.affinity,
                });
                self.dirty = true;
                return true;
            }
        }
        false
    }
}

impl WindowView for WrapDemo {
    fn opened(&mut self, redraw: RedrawHandle) {
        self.redraw = Some(redraw);
    }

    fn resize(
        &mut self,
        viewport: Viewport,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        self.viewport = Some(viewport);
        self.dirty = true;
        self.rebuild(fonts)
    }

    fn prepare(&mut self, fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        if self.dirty {
            self.rebuild(fonts)?;
        }
        Ok(())
    }

    fn input(
        &mut self,
        event: meneau_window::WindowInput,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        let event = event.into_platform();
        match event {
            InputEvent::Key {
                key: InputKey::Escape,
                state: KeyState::Pressed,
                ..
            } => self.closed = true,
            InputEvent::Key {
                key: InputKey::Character('['),
                state: KeyState::Pressed,
                ..
            } => {
                self.column_step = (self.column_step - 1).max(-5);
                self.dirty = true;
            }
            InputEvent::Key {
                key: InputKey::Character(']'),
                state: KeyState::Pressed,
                ..
            } => {
                self.column_step = (self.column_step + 1).min(10);
                self.dirty = true;
            }
            InputEvent::Key { .. }
            | InputEvent::Text(_)
            | InputEvent::Scroll(_)
            | InputEvent::FileDrop(_) => {}
            InputEvent::Pointer(pointer) => match pointer {
                PointerEvent::Moved { position, .. }
                | PointerEvent::Pressed { position, .. }
                | PointerEvent::Released { position, .. } => {
                    self.pointer_inside = position.x >= self.content.x
                        && position.x <= self.content.right()
                        && position.y >= self.content.y
                        && position.y <= self.content.bottom();
                    if matches!(
                        pointer,
                        PointerEvent::Pressed {
                            button: PointerButton::Left,
                            ..
                        }
                    ) {
                        self.place_caret(position);
                    }
                }
                PointerEvent::Left { .. } => self.pointer_inside = false,
                PointerEvent::Cancelled { .. } => self.pointer_inside = false,
                _ => self.pointer_inside = false,
            },
            _ => {}
        }
        Ok(())
    }

    fn cursor_icon(&self) -> CursorIcon {
        if self.pointer_inside {
            CursorIcon::Text
        } else {
            CursorIcon::Default
        }
    }

    fn frame(&mut self) -> Frame<'_> {
        Frame::new(&self.scene)
    }

    fn frame_stats(
        &mut self,
        _stats: FrameStats,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        if let Some(frames) = &mut self.smoke_frames {
            *frames = frames.saturating_sub(1);
            if *frames > 0
                && let Some(redraw) = &self.redraw
            {
                redraw.request_redraw();
            }
        }
        Ok(())
    }

    fn should_close(&mut self) -> bool {
        self.closed || self.smoke_frames == Some(0)
    }
}

fn push_shaped_line(scene: &mut Scene, text: &str, line: ShapedLine, origin: Point, color: Color) {
    if line.is_empty() {
        return;
    }
    let text: Arc<str> = Arc::from(text);
    let width = line.width.max(1.0);
    let line_height = line.line_height.max(1.0);
    let font_size = line.style.font_size;
    let weight = line.style.weight.value();
    let italic = line.style.italic;
    let letter_spacing = line.style.letter_spacing;
    let layout = LineLayout::single(Arc::clone(&text), 0, 0, 1.0, Arc::new(line));
    let mut run = SceneTextRun::new(
        Rect::new(origin.x, origin.y, width, line_height),
        text,
        color,
    );
    run.layout = Some(layout);
    run.font_size = font_size;
    run.line_height = line_height;
    run.weight = weight;
    run.italic = italic;
    run.letter_spacing = letter_spacing;
    scene.push_text(run);
}
