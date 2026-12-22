//! A 100,000-line virtual text viewport.
//!
//! Only the visible lines plus a small overscan are shaped. The document is
//! generated on demand, so there is no 100k-element layout tree. Use the mouse
//! wheel, PageUp/PageDown, Home/End, or the arrow keys to scroll. Run with
//! `--stats` for a timing overlay, `--smoke` for a short scrolling smoke test,
//! or `--bench` for a 60-frame warmup plus 600 measured frames.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::error::Error;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use meneau_config::TextConfig;
use meneau_core::{Color, Point, Rect, Scene, SceneCommand, SceneTextRun};
use meneau_text::{
    CosmicTextEngine, FontWeight, LineLayout, ShapedLine, TextEngine, TextError, TextStyle,
};
use meneau_window::{
    Frame, FrameStats, InputEvent, InputKey, KeyState, RedrawHandle, ScrollDelta, Viewport,
    WindowOptions, WindowView,
};

const TOTAL_LINES: usize = 100_000;
const OVERSCAN: usize = 8;
const WHEEL_LINES: f32 = 3.0;
const SMOKE_SCROLL_LINES: f32 = 7.0;
const BENCH_WARMUP: u32 = 60;
const BENCH_SAMPLES: u32 = 600;
const BENCH_SCROLL_LINES: f32 = 3.0;
const BENCH_START_LINE: usize = 50_000;

const BACKGROUND: Color = Color::rgb(11, 13, 17);
const PANEL: Color = Color::rgb(22, 25, 31);
const GUTTER: Color = Color::rgb(17, 20, 26);
const CODE_TEXT: Color = Color::rgb(215, 221, 231);
const MUTED: Color = Color::rgb(124, 134, 149);
const COMMENT: Color = Color::rgb(112, 151, 124);
const FUNCTION: Color = Color::rgb(124, 177, 255);
const STRING: Color = Color::rgb(224, 187, 128);
const ACCENT: Color = Color::rgb(82, 157, 255);
const NUMBER: Color = Color::rgb(88, 98, 113);

fn main() -> Result<(), Box<dyn Error>> {
    let mut smoke = false;
    let mut show_stats = false;
    let mut bench = false;
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--smoke" => smoke = true,
            "--stats" => show_stats = true,
            "--bench" => bench = true,
            _ => {}
        }
    }
    if bench {
        smoke = false;
        show_stats = false;
    }

    let samples = bench.then(|| Rc::new(RefCell::new(Vec::new())));
    let view = VirtualTextView::new(smoke, show_stats, samples.clone());
    let title = if bench {
        "Meneau — virtual text benchmark"
    } else {
        "Meneau — virtual text"
    };
    meneau_window::run(view, WindowOptions::new(title).with_size(1100, 720))?;
    println!("meneau window closed");

    if let Some(samples) = samples {
        print_bench(&samples.borrow());
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct LineRangeViewport {
    total: usize,
    line_height: f32,
    viewport_height: f32,
    overscan: usize,
}

impl LineRangeViewport {
    fn visible_range(&self, scroll: f32) -> Range<usize> {
        if self.total == 0 || self.line_height <= 0.0 || self.viewport_height <= 0.0 {
            return 0..0;
        }
        let scroll = scroll.max(0.0);
        let start = ((scroll / self.line_height).floor() as usize).min(self.total);
        let end =
            (((scroll + self.viewport_height) / self.line_height).ceil() as usize).min(self.total);
        start..end
    }

    fn shape_range(&self, scroll: f32) -> Range<usize> {
        let vis = self.visible_range(scroll);
        vis.start.saturating_sub(self.overscan)..(vis.end + self.overscan).min(self.total)
    }

    fn line_top(&self, index: usize) -> f32 {
        index as f32 * self.line_height
    }
}

#[derive(Clone)]
struct Styles {
    code: TextStyle,
    gutter: TextStyle,
    title: TextStyle,
    subtitle: TextStyle,
    footer: TextStyle,
}

#[derive(Clone, Copy)]
struct Metrics {
    header: Rect,
    footer: Rect,
    content: Rect,
    gutter: Rect,
    code: Rect,
    scrollbar: Rect,
    scale: f32,
    line_height: f32,
    capacity: usize,
    max_scroll_lines: f32,
}

#[derive(Default)]
struct ShapeCache {
    style_key: Option<(TextStyle, TextStyle)>,
    code: HashMap<usize, (Arc<str>, Arc<ShapedLine>)>,
    numbers: HashMap<usize, (Arc<str>, Arc<ShapedLine>)>,
    shaped: usize,
    hits: usize,
}

impl ShapeCache {
    fn prepare_range(
        &mut self,
        range: Range<usize>,
        fonts: &mut CosmicTextEngine,
        code_style: &TextStyle,
        number_style: &TextStyle,
    ) -> Result<(), TextError> {
        let style_key = (code_style.clone(), number_style.clone());
        if self.style_key.as_ref() != Some(&style_key) {
            self.clear();
            self.style_key = Some(style_key);
        }
        self.code.retain(|index, _| range.contains(index));
        self.numbers.retain(|index, _| range.contains(index));
        self.shaped = 0;
        self.hits = 0;

        for index in range {
            match self.code.entry(index) {
                Entry::Occupied(_) => self.hits += 1,
                Entry::Vacant(entry) => {
                    let text: Arc<str> = Arc::from(line_text(index));
                    let line = Arc::new(fonts.shape_line(&text, code_style)?);
                    entry.insert((text, line));
                    self.shaped += 1;
                }
            }
            if let Entry::Vacant(entry) = self.numbers.entry(index) {
                let number: Arc<str> = Arc::from(format!("{:>6}", index + 1));
                let line = Arc::new(fonts.shape_line(&number, number_style)?);
                entry.insert((number, line));
            }
        }
        Ok(())
    }

    fn clear(&mut self) {
        self.code.clear();
        self.numbers.clear();
        self.style_key = None;
        self.shaped = 0;
        self.hits = 0;
    }
}

struct BenchState {
    warmup_left: u32,
    samples_left: u32,
    samples: Rc<RefCell<Vec<FrameStats>>>,
    finished: bool,
}

struct VirtualTextView {
    scene: Scene,
    base_scene: Scene,
    cache: ShapeCache,
    metrics: Option<Metrics>,
    styles: Option<Styles>,
    scroll_lines: f32,
    dirty: bool,
    redraw: Option<RedrawHandle>,
    closed: bool,
    frames_left: Option<u32>,
    show_stats: bool,
    stats: Option<FrameStats>,
    stats_ready: bool,
    bench: Option<BenchState>,
}

impl VirtualTextView {
    fn new(
        smoke: bool,
        show_stats: bool,
        bench_samples: Option<Rc<RefCell<Vec<FrameStats>>>>,
    ) -> Self {
        let bench = bench_samples.map(|samples| BenchState {
            warmup_left: BENCH_WARMUP,
            samples_left: BENCH_SAMPLES,
            samples,
            finished: false,
        });
        let scroll_lines = if bench.is_some() {
            BENCH_START_LINE as f32
        } else {
            0.0
        };
        Self {
            scene: Scene::new(),
            base_scene: Scene::new(),
            cache: ShapeCache::default(),
            metrics: None,
            styles: None,
            scroll_lines,
            dirty: true,
            redraw: None,
            closed: false,
            frames_left: smoke.then_some(2),
            show_stats,
            stats: None,
            stats_ready: false,
            bench,
        }
    }

    fn rebuild(&mut self, fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        let Some(metrics) = self.metrics else {
            return Ok(());
        };
        let Some(styles) = self.styles.as_ref() else {
            return Ok(());
        };

        self.scroll_lines = self.scroll_lines.clamp(0.0, metrics.max_scroll_lines);
        let scroll = self.scroll_lines * metrics.line_height;
        let viewport = LineRangeViewport {
            total: TOTAL_LINES,
            line_height: metrics.line_height,
            viewport_height: metrics.content.height,
            overscan: OVERSCAN,
        };
        let shape_range = viewport.shape_range(scroll);
        let visible_range = viewport.visible_range(scroll);
        self.cache
            .prepare_range(shape_range, fonts, &styles.code, &styles.gutter)?;

        let first_line = if visible_range.is_empty() {
            0
        } else {
            visible_range.start + 1
        };
        let last_line = visible_range.end;
        let shaped = self.cache.shaped;
        let hits = self.cache.hits;

        let mut scene = self.base_scene.clone();
        if metrics.max_scroll_lines > 0.0 {
            let track_height = metrics.scrollbar.height;
            let content_height = TOTAL_LINES as f32 * metrics.line_height;
            let thumb_height = (track_height * metrics.content.height / content_height)
                .max(24.0 * metrics.scale)
                .min(track_height);
            let travel = (track_height - thumb_height).max(0.0);
            let ratio = self.scroll_lines / metrics.max_scroll_lines;
            scene.push(SceneCommand::FillRect {
                rect: Rect::new(
                    metrics.scrollbar.x,
                    metrics.scrollbar.y + travel * ratio,
                    metrics.scrollbar.width,
                    thumb_height,
                ),
                color: ACCENT.with_alpha(210),
                radius: [metrics.scrollbar.width * 0.5, metrics.scrollbar.width * 0.5],
            });
        }

        scene.push_clip(metrics.code);
        for index in visible_range.clone() {
            let y = metrics.content.y + viewport.line_top(index) - scroll;
            let (text, line) = self
                .cache
                .code
                .get(&index)
                .expect("visible line was shaped");
            push_shaped_line(
                &mut scene,
                Arc::clone(text),
                Arc::clone(line),
                Point::new(metrics.code.x, y),
                line_color(index),
            );
        }
        scene.pop_clip();

        scene.push_clip(metrics.gutter);
        for index in visible_range {
            let y = metrics.content.y + viewport.line_top(index) - scroll;
            let (number_text, number) = self
                .cache
                .numbers
                .get(&index)
                .expect("visible line number was shaped");
            let x = metrics.gutter.right() - number.width - 4.0 * metrics.scale;
            push_shaped_line(
                &mut scene,
                Arc::clone(number_text),
                Arc::clone(number),
                Point::new(x, y),
                NUMBER,
            );
        }
        scene.pop_clip();

        let footer_text = format!(
            "line {first_line}-{last_line} / {TOTAL_LINES} · top {} · shaped +{shaped} · reused {hits}",
            format_scroll(self.scroll_lines)
        );
        let timing_text = if self.show_stats {
            self.stats
                .map(stats_text)
                .unwrap_or_else(|| "waiting for the first frame statistics...".to_string())
        } else {
            "wheel / PgUp / PgDn / Home / End / Esc · 只 shape 可见行 + overscan".to_string()
        };

        let mut push_ui = |text: &str,
                           style: &TextStyle,
                           x: f32,
                           y: f32,
                           color: Color|
         -> Result<(), TextError> {
            let text_arc: Arc<str> = Arc::from(text);
            let line = Arc::new(fonts.shape_line(text, style)?);
            push_shaped_line(&mut scene, text_arc, line, Point::new(x, y), color);
            Ok(())
        };
        push_ui(
            "Meneau · virtual_text",
            &styles.title,
            metrics.header.x + 34.0 * metrics.scale,
            metrics.header.y + 8.0 * metrics.scale,
            CODE_TEXT,
        )?;
        push_ui(
            "100,000 lines · clipped partial lines · smooth scrolling",
            &styles.subtitle,
            metrics.header.x + 34.0 * metrics.scale,
            metrics.header.y + 35.0 * metrics.scale,
            MUTED,
        )?;
        push_ui(
            &footer_text,
            &styles.footer,
            metrics.footer.x + 16.0 * metrics.scale,
            metrics.footer.y + 7.0 * metrics.scale,
            MUTED,
        )?;
        push_ui(
            &timing_text,
            &styles.footer,
            metrics.footer.x + 16.0 * metrics.scale,
            metrics.footer.y + 24.0 * metrics.scale,
            MUTED,
        )?;

        self.scene = scene;
        Ok(())
    }

    fn scroll_by_lines(&mut self, delta: f32) {
        if !delta.is_finite() {
            return;
        }
        let Some(metrics) = self.metrics else {
            return;
        };
        let next = (self.scroll_lines + delta).clamp(0.0, metrics.max_scroll_lines);
        if (next - self.scroll_lines).abs() > f32::EPSILON {
            self.scroll_lines = next;
            self.dirty = true;
        }
    }

    fn scroll_to_end(&mut self) {
        if let Some(metrics) = self.metrics
            && (self.scroll_lines - metrics.max_scroll_lines).abs() > f32::EPSILON
        {
            self.scroll_lines = metrics.max_scroll_lines;
            self.dirty = true;
        }
    }

    fn scroll_to_start(&mut self) {
        if self.scroll_lines.abs() > f32::EPSILON {
            self.scroll_lines = 0.0;
            self.dirty = true;
        }
    }
}

impl WindowView for VirtualTextView {
    fn opened(&mut self, redraw: RedrawHandle) {
        self.redraw = Some(redraw);
    }

    fn resize(
        &mut self,
        viewport: Viewport,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        let scale = viewport.scale_factor.max(f64::EPSILON) as f32;
        let width = viewport.width as f32;
        let height = viewport.height as f32;
        if width <= 0.0 || height <= 0.0 {
            self.metrics = None;
            self.dirty = true;
            return Ok(());
        }

        let margin = 20.0 * scale;
        let gap = 12.0 * scale;
        let header_height = 62.0 * scale;
        let footer_height = 46.0 * scale;
        let radius = 12.0 * scale;

        let inner_w = (width - margin * 2.0).max(0.0);
        let body_y = margin + header_height + gap;
        let body_h = (height - margin * 2.0 - header_height - footer_height - gap * 2.0).max(0.0);
        let header = Rect::new(margin, margin, inner_w, header_height);
        let body = Rect::new(margin, body_y, inner_w, body_h);
        let footer = Rect::new(margin, body_y + body_h + gap, inner_w, footer_height);

        let pad_x = 14.0 * scale;
        let pad_y = 8.0 * scale;
        let content = Rect::new(
            body.x + pad_x,
            body.y + pad_y,
            (body.width - 2.0 * pad_x).max(0.0),
            (body.height - 2.0 * pad_y).max(0.0),
        );
        let gutter_width = 54.0 * scale;
        let scrollbar_width = 7.0 * scale;
        let gutter = Rect::new(content.x, content.y, gutter_width, content.height);
        let code_x = gutter.right() + 12.0 * scale;
        let code_width = (content.right() - scrollbar_width - 10.0 * scale - code_x).max(0.0);
        let code = Rect::new(code_x, content.y, code_width, content.height);
        let scrollbar = Rect::new(
            content.right() - scrollbar_width,
            content.y,
            scrollbar_width,
            content.height,
        );

        let mut code_style = TextStyle::from_config(&TextConfig::code());
        code_style.font_size = 13.0 * scale;
        code_style.line_height = 21.0 * scale;
        let line_height = code_style.line_height;

        let mut gutter_style = TextStyle::from_config(&TextConfig::code());
        gutter_style.font_size = 11.0 * scale;
        gutter_style.line_height = line_height;

        let mut title_style = TextStyle::from_config(&TextConfig::ui());
        title_style.font_size = 18.0 * scale;
        title_style.line_height = 24.0 * scale;
        title_style.weight = FontWeight::BOLD;

        let mut subtitle_style = TextStyle::from_config(&TextConfig::ui());
        subtitle_style.font_size = 11.0 * scale;
        subtitle_style.line_height = 16.0 * scale;

        let mut footer_style = TextStyle::from_config(&TextConfig::ui());
        footer_style.font_size = 10.0 * scale;
        footer_style.line_height = 14.0 * scale;
        footer_style.letter_spacing = 0.1 * scale;

        let capacity = ((content.height / line_height).floor() as usize).min(TOTAL_LINES);
        let max_scroll_lines = if capacity == 0 {
            0.0
        } else {
            (TOTAL_LINES as f32 * line_height - content.height).max(0.0) / line_height
        };

        let mut base_scene = Scene::new();
        for (rect, color, r) in [
            (Rect::new(0.0, 0.0, width, height), BACKGROUND, 0.0),
            (header, PANEL, radius),
            (body, PANEL, radius),
            (footer, PANEL, radius),
        ] {
            base_scene.push(SceneCommand::FillRect {
                rect,
                color,
                radius: [r, r],
            });
        }
        base_scene.push(SceneCommand::FillRect {
            rect: Rect::new(
                header.x + 18.0 * scale,
                header.y + 14.0 * scale,
                4.0 * scale,
                34.0 * scale,
            ),
            color: ACCENT,
            radius: [2.0 * scale, 2.0 * scale],
        });
        base_scene.push(SceneCommand::FillRect {
            rect: Rect::new(
                body.x + 10.0 * scale,
                content.y,
                (gutter_width + 8.0 * scale).max(0.0),
                content.height,
            ),
            color: GUTTER,
            radius: [6.0 * scale, 6.0 * scale],
        });
        base_scene.push(SceneCommand::FillRect {
            rect: Rect::new(
                code.x - 7.0 * scale,
                content.y,
                (1.0 * scale).max(1.0),
                content.height,
            ),
            color: MUTED.with_alpha(38),
            radius: [0.0, 0.0],
        });
        base_scene.push(SceneCommand::FillRect {
            rect: scrollbar,
            color: MUTED.with_alpha(32),
            radius: [scrollbar_width * 0.5, scrollbar_width * 0.5],
        });

        self.metrics = Some(Metrics {
            header,
            footer,
            content,
            gutter,
            code,
            scrollbar,
            scale,
            line_height,
            capacity,
            max_scroll_lines,
        });
        self.styles = Some(Styles {
            code: code_style,
            gutter: gutter_style,
            title: title_style,
            subtitle: subtitle_style,
            footer: footer_style,
        });
        self.base_scene = base_scene;
        self.scroll_lines = self.scroll_lines.min(max_scroll_lines);
        self.cache.clear();
        self.stats_ready = false;
        self.dirty = true;
        Ok(())
    }

    fn prepare(&mut self, fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        if self.dirty {
            self.rebuild(fonts)?;
            self.dirty = false;
        }
        Ok(())
    }

    fn input(
        &mut self,
        event: meneau_window::WindowInput,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        let event = event.into_platform();
        if self.bench.is_some() {
            if let InputEvent::Key {
                key: InputKey::Escape,
                state: KeyState::Pressed,
                ..
            } = event
            {
                self.closed = true;
            }
            return Ok(());
        }

        match event {
            InputEvent::Scroll(delta) => match delta {
                ScrollDelta::Lines { y, .. } => {
                    // Positive deltas move content down, toward the start.
                    self.scroll_by_lines(-y * WHEEL_LINES);
                }
                ScrollDelta::Pixels { y, .. } => {
                    if let Some(metrics) = self.metrics {
                        // The window converts physical scrolling to logical
                        // pixels; the line grid is measured in physical pixels.
                        let logical_line_height = metrics.line_height / metrics.scale;
                        self.scroll_by_lines(-y / logical_line_height);
                    }
                }
                _ => {}
            },
            InputEvent::Key {
                key,
                state: KeyState::Pressed,
                ..
            } => match key {
                InputKey::ArrowDown => self.scroll_by_lines(1.0),
                InputKey::ArrowUp => self.scroll_by_lines(-1.0),
                InputKey::PageDown => {
                    if let Some(metrics) = self.metrics {
                        let page = metrics.capacity.saturating_sub(1).max(1);
                        self.scroll_by_lines(page as f32);
                    }
                }
                InputKey::PageUp => {
                    if let Some(metrics) = self.metrics {
                        let page = metrics.capacity.saturating_sub(1).max(1);
                        self.scroll_by_lines(-(page as f32));
                    }
                }
                InputKey::Home => self.scroll_to_start(),
                InputKey::End => self.scroll_to_end(),
                InputKey::Escape => self.closed = true,
                InputKey::ArrowLeft
                | InputKey::ArrowRight
                | InputKey::Backspace
                | InputKey::Delete
                | InputKey::Tab
                | InputKey::Enter
                | InputKey::Space
                | InputKey::Function(_)
                | InputKey::Character(_) => {}
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }

    fn frame(&mut self) -> Frame<'_> {
        Frame::new(&self.scene)
    }

    fn frame_stats(
        &mut self,
        stats: FrameStats,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        self.stats = Some(stats);
        if let Some(bench) = self.bench.as_mut() {
            let mut request = false;
            if bench.warmup_left > 0 {
                bench.warmup_left -= 1;
            } else if bench.samples_left > 0 {
                bench.samples.borrow_mut().push(stats);
                bench.samples_left -= 1;
            }
            if bench.warmup_left == 0 && bench.samples_left == 0 {
                bench.finished = true;
            } else {
                request = true;
            }
            if request {
                self.scroll_by_lines(BENCH_SCROLL_LINES);
                if let Some(redraw) = &self.redraw {
                    redraw.request_redraw();
                }
            }
            return Ok(());
        }

        if self.show_stats && self.frames_left.is_some() {
            eprintln!("{stats}");
        }
        if self.show_stats && !self.stats_ready {
            self.stats_ready = true;
            self.dirty = true;
            if let Some(redraw) = &self.redraw {
                redraw.request_redraw();
            }
        }
        Ok(())
    }

    fn should_close(&mut self) -> bool {
        if self.closed {
            return true;
        }
        if let Some(bench) = &self.bench {
            return bench.finished;
        }
        match self.frames_left {
            Some(0) => true,
            Some(remaining) => {
                self.frames_left = Some(remaining - 1);
                self.scroll_by_lines(SMOKE_SCROLL_LINES);
                if let Some(redraw) = &self.redraw {
                    redraw.request_redraw();
                }
                false
            }
            None => false,
        }
    }
}

fn push_shaped_line(
    scene: &mut Scene,
    text: Arc<str>,
    line: Arc<ShapedLine>,
    origin: Point,
    color: Color,
) {
    let width = line.width.max(1.0);
    let line_height = line.line_height.max(1.0);
    let font_size = line.style.font_size;
    let weight = line.style.weight.value();
    let italic = line.style.italic;
    let letter_spacing = line.style.letter_spacing;
    let layout = LineLayout::single(Arc::clone(&text), 0, 0, 1.0, line);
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

fn line_text(index: usize) -> String {
    match index % 12 {
        0 => format!("fn line_{index}(input: &str) -> usize {{"),
        1 => format!("    let value = input.len() + {index};"),
        2 => "    // 中文注释：检查边界与错误路径".to_string(),
        3 => format!("    if value > {} {{", 1024 + index % 512),
        4 => format!("        println!(\"line {index} = {{value}}\");"),
        5 => "        return value;".to_string(),
        6 => "    }".to_string(),
        7 => "    value".to_string(),
        8 => "}".to_string(),
        9 => format!(
            "const LABEL_{}: &str = \"混合文本 / Meneau 🚀\";",
            index % 97
        ),
        10 => {
            "// TODO: 这里稍后接入 tree-sitter 高亮；这一行故意写得很长，用于验证横向裁剪不会覆盖滚动条。再重复一遍：这里稍后接入 tree-sitter 高亮。".to_string()
        }
        _ => format!("// segment {index}: 100k 行中的普通一行，宽度控制在视口内。"),
    }
}

fn line_color(index: usize) -> Color {
    match index % 12 {
        0 | 8 => FUNCTION,
        2 | 10 | 11 => COMMENT,
        9 => STRING,
        _ => CODE_TEXT,
    }
}

fn format_scroll(lines: f32) -> String {
    if (lines - lines.round()).abs() < 0.005 {
        format!("{lines:.0}")
    } else {
        format!("{lines:.2}")
    }
}

fn stats_text(stats: FrameStats) -> String {
    format!(
        "prepare {} · acquire {} · build {} · encode {} · total {} ms · {} glyphs · {} draws",
        format_ms(stats.prepare),
        format_ms(stats.acquire),
        format_ms(stats.build),
        format_ms(stats.encode),
        format_ms(stats.total),
        stats.render.glyphs,
        stats.render.draw_calls
    )
}

fn format_ms(duration: Duration) -> String {
    let millis = duration.as_secs_f64() * 1000.0;
    if millis < 0.01 {
        format!("{millis:.3}")
    } else {
        format!("{millis:.2}")
    }
}

type PhaseSelector = fn(FrameStats) -> Duration;

fn print_bench(samples: &[FrameStats]) {
    println!(
        "virtual_text benchmark: {} samples, {} warmup frames, {} lines/frame",
        samples.len(),
        BENCH_WARMUP,
        BENCH_SCROLL_LINES
    );
    if samples.is_empty() {
        println!("no samples collected");
        return;
    }

    println!("acquire includes the Fifo/vsync wait; cpu = prepare + build + encode");
    let phases: [(&str, PhaseSelector); 7] = [
        ("total", |stats| stats.total),
        ("cpu", |stats| stats.prepare + stats.build + stats.encode),
        ("prepare", |stats| stats.prepare),
        ("acquire", |stats| stats.acquire),
        ("build", |stats| stats.build),
        ("encode", |stats| stats.encode),
        ("present", |stats| stats.present),
    ];
    println!(
        "{:<8} {:>8} {:>8} {:>8} {:>8}",
        "phase", "p50", "p95", "p99", "max"
    );
    for (name, select) in phases {
        let mut values: Vec<f64> = samples
            .iter()
            .map(|stats| duration_ms(select(*stats)))
            .collect();
        values.sort_by(f64::total_cmp);
        println!(
            "{:<8} {:>8.2} {:>8.2} {:>8.2} {:>8.2}",
            name,
            percentile(&values, 0.50),
            percentile(&values, 0.95),
            percentile(&values, 0.99),
            values.last().copied().unwrap_or(0.0)
        );
    }
}

fn duration_ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() as f64 * fraction).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[index]
}
