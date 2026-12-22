//! Opens a Meneau window and paints a small UI built from `Scene` and shaped
//! text.
//!
//! The footer is a real IME probe: it accepts preedit and commit events, draws
//! the composition string, and reports a physical-pixel cursor area to the
//! platform. Run with `--stats` to paint per-frame timings and renderer counts.
//! Run with `--smoke` to close automatically after a few frames.

use std::error::Error;
use std::sync::Arc;

use meneau_config::TextConfig;
use meneau_core::{Color, Rect, Scene, SceneCommand, SceneTextRun};
use meneau_text::{
    Affinity, CosmicTextEngine, FontWeight, LineLayout, TextEngine, TextError, TextStyle,
};
use meneau_window::{
    Frame, FrameStats, ImeEvent, InputEvent, InputKey, KeyState, RedrawHandle, Viewport,
    WindowOptions, WindowView,
};

/// Keep the probe from growing past the footer at narrow widths.
const MAX_INPUT_CHARS: usize = 40;

fn main() -> Result<(), Box<dyn Error>> {
    let mut smoke = false;
    let mut show_stats = false;
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--smoke" => smoke = true,
            "--stats" => show_stats = true,
            _ => {}
        }
    }
    meneau_window::run(
        DemoView::new(smoke, show_stats),
        WindowOptions::new("Meneau — window slice").with_size(1100, 720),
    )?;
    println!("meneau window closed");
    Ok(())
}

struct DemoView {
    scene: Scene,
    frames_left: Option<u32>,
    closed: bool,
    redraw: Option<RedrawHandle>,
    viewport: Option<Viewport>,
    committed: String,
    preedit: String,
    preedit_cursor: Option<(usize, usize)>,
    ime_area: Option<Rect>,
    show_stats: bool,
    stats: Option<FrameStats>,
    stats_ready: bool,
}

impl DemoView {
    fn new(smoke: bool, show_stats: bool) -> Self {
        Self {
            scene: Scene::new(),
            frames_left: smoke.then_some(2),
            closed: false,
            redraw: None,
            viewport: None,
            committed: String::new(),
            preedit: String::new(),
            preedit_cursor: None,
            ime_area: None,
            show_stats,
            stats: None,
            stats_ready: false,
        }
    }

    fn rebuild(&mut self, fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        let Some(viewport) = self.viewport else {
            self.ime_area = None;
            return Ok(());
        };
        let scale = viewport.scale_factor.max(f64::EPSILON) as f32;
        let width = viewport.width as f32;
        let height = viewport.height as f32;
        if width <= 0.0 || height <= 0.0 {
            self.ime_area = None;
            return Ok(());
        }

        let margin = 24.0 * scale;
        let gap = 16.0 * scale;
        let header_height = 78.0 * scale;
        let footer_height = 64.0 * scale;
        let sidebar_width = (190.0 * scale).min(width * 0.35);
        let radius = 14.0 * scale;

        let background = Color::rgb(12, 14, 19);
        let panel = Color::rgb(24, 27, 34);
        let input_panel = Color::rgb(18, 21, 27);
        let accent = Color::rgb(82, 157, 255);
        let text = Color::rgb(226, 230, 238);
        let muted = Color::rgb(130, 139, 154);
        let green = Color::rgb(142, 202, 155);

        let inner_w = (width - margin * 2.0).max(0.0);
        let body_y = margin + header_height + gap;
        let body_h = (height - margin * 2.0 - header_height - footer_height - gap * 2.0).max(0.0);
        let header = Rect::new(margin, margin, inner_w, header_height);
        let sidebar = Rect::new(margin, body_y, sidebar_width, body_h);
        let main = Rect::new(
            margin + sidebar_width + gap,
            body_y,
            (inner_w - sidebar_width - gap).max(0.0),
            body_h,
        );
        let footer = Rect::new(margin, body_y + body_h + gap, inner_w, footer_height);

        let mut scene = Scene::new();
        let fill = |scene: &mut Scene, rect: Rect, color: Color, r: f32| {
            scene.push(SceneCommand::FillRect {
                rect,
                color,
                radius: [r, r],
            });
        };
        fill(
            &mut scene,
            Rect::new(0.0, 0.0, width, height),
            background,
            0.0,
        );
        fill(&mut scene, header, panel, radius);
        fill(&mut scene, sidebar, panel, radius);
        fill(&mut scene, main, panel, radius);
        fill(&mut scene, footer, panel, radius);
        fill(
            &mut scene,
            Rect::new(
                header.x + 22.0 * scale,
                header.y + 18.0 * scale,
                4.0 * scale,
                42.0 * scale,
            ),
            accent,
            2.0 * scale,
        );

        let input = Rect::new(
            footer.x + 72.0 * scale,
            footer.y + 10.0 * scale,
            (footer.width - 90.0 * scale).max(40.0 * scale),
            (footer.height - 20.0 * scale).max(24.0 * scale),
        );
        fill(&mut scene, input, input_panel, 9.0 * scale);

        let mut ui = TextStyle::from_config(&TextConfig::ui());
        ui.font_size = 27.0 * scale;
        ui.line_height = 32.0 * scale;
        ui.weight = FontWeight::BOLD;
        let mut subtitle = TextStyle::from_config(&TextConfig::ui());
        subtitle.font_size = 13.0 * scale;
        subtitle.line_height = 18.0 * scale;
        let mut label = TextStyle::from_config(&TextConfig::ui());
        label.font_size = 11.0 * scale;
        label.line_height = 16.0 * scale;
        label.weight = FontWeight::BOLD;
        label.letter_spacing = 1.0 * scale;
        let mut code = TextStyle::from_config(&TextConfig::code());
        code.font_size = 13.0 * scale;
        code.line_height = 21.0 * scale;
        let mut input_style = TextStyle::from_config(&TextConfig::code());
        input_style.font_size = 14.0 * scale;
        input_style.line_height = 22.0 * scale;
        input_style.letter_spacing = 0.5 * scale;

        let committed_line = fonts.shape_line(&self.committed, &input_style)?;
        let preedit_line = fonts.shape_line(&self.preedit, &input_style)?;
        let value_x = input.x + 12.0 * scale;
        let value_y = input.y + (input.height - input_style.line_height).max(0.0) * 0.5;
        let committed_width = committed_line.width;
        let cursor_byte = match self.preedit_cursor {
            Some((begin, end)) if end >= begin && end <= self.preedit.len() => end,
            Some((begin, _)) if begin <= self.preedit.len() => begin,
            _ => self.preedit.len(),
        };
        let cursor_offset = preedit_line.x_at_byte(&self.preedit, cursor_byte, Affinity::After);
        let cursor_x = value_x + committed_width + cursor_offset;
        let input_area = Rect::new(
            cursor_x,
            value_y,
            (2.0 * scale).max(1.5),
            input_style.line_height,
        );

        let push_text = |scene: &mut Scene,
                         fonts: &mut CosmicTextEngine,
                         text: &str,
                         style: &TextStyle,
                         x: f32,
                         y: f32,
                         color: Color|
         -> Result<(), TextError> {
            let line = fonts.shape_line(text, style)?;
            let text_arc: Arc<str> = Arc::from(text);
            let w = line.width.max(1.0);
            let h = line.line_height.max(1.0);
            let layout = LineLayout::single(Arc::clone(&text_arc), 0, 0, 1.0, Arc::new(line));
            let mut run = SceneTextRun::new(Rect::new(x, y, w, h), text_arc, color);
            run.layout = Some(layout);
            run.font_size = style.font_size;
            run.line_height = style.line_height;
            run.weight = style.weight.value();
            run.italic = style.italic;
            run.letter_spacing = style.letter_spacing;
            scene.push_text(run);
            Ok(())
        };

        push_text(
            &mut scene,
            fonts,
            "Meneau",
            &ui,
            header.x + 38.0 * scale,
            header.y + 13.0 * scale,
            text,
        )?;
        push_text(
            &mut scene,
            fonts,
            "A real window frame from Scene",
            &subtitle,
            header.x + 39.0 * scale,
            header.y + 47.0 * scale,
            muted,
        )?;

        push_text(
            &mut scene,
            fonts,
            "EXPLORER",
            &label,
            sidebar.x + 18.0 * scale,
            sidebar.y + 17.0 * scale,
            muted,
        )?;
        let files = ["src", "  main.rs", "  scene.rs", "  text.rs", "  layout.rs"];
        for (index, file) in files.iter().enumerate() {
            push_text(
                &mut scene,
                fonts,
                file,
                &code,
                sidebar.x + 18.0 * scale,
                sidebar.y + (46.0 + index as f32 * 23.0) * scale,
                if index == 1 { text } else { muted },
            )?;
        }

        push_text(
            &mut scene,
            fonts,
            "main.rs",
            &subtitle,
            main.x + 22.0 * scale,
            main.y + 17.0 * scale,
            muted,
        )?;
        let source = [
            ("use meneau_core::{Scene, SceneCommand};", green),
            ("", text),
            ("fn main() {", text),
            ("    let mut scene = Scene::new();", text),
            ("    renderer.render(&scene, &mut fonts);", text),
            ("}", text),
        ];
        for (index, (line, color)) in source.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            push_text(
                &mut scene,
                fonts,
                line,
                &code,
                main.x + 22.0 * scale,
                main.y + (50.0 + index as f32 * 23.0) * scale,
                *color,
            )?;
        }

        if let Some(stats) = self.stats.filter(|_| self.show_stats) {
            let mut metrics = TextStyle::from_config(&TextConfig::code());
            metrics.font_size = 11.0 * scale;
            metrics.line_height = 17.0 * scale;
            metrics.letter_spacing = 0.2 * scale;
            let stats_y = main.y + (50.0 + source.len() as f32 * 23.0 + 14.0) * scale;
            fill(
                &mut scene,
                Rect::new(
                    main.x + 22.0 * scale,
                    stats_y - 9.0 * scale,
                    (main.width - 44.0 * scale).max(0.0),
                    (1.0 * scale).max(1.0),
                ),
                muted.with_alpha(45),
                0.0,
            );
            for (index, line) in stats_lines(stats).iter().enumerate() {
                push_text(
                    &mut scene,
                    fonts,
                    line,
                    &metrics,
                    main.x + 22.0 * scale,
                    stats_y + index as f32 * metrics.line_height,
                    muted,
                )?;
            }
        }

        push_text(
            &mut scene,
            fonts,
            "IME",
            &label,
            footer.x + 18.0 * scale,
            footer.y + (footer.height - label.line_height).max(0.0) * 0.5,
            muted,
        )?;

        if self.committed.is_empty() && self.preedit.is_empty() {
            push_text(
                &mut scene,
                fonts,
                "在这里输入中文…",
                &input_style,
                value_x,
                value_y,
                muted,
            )?;
        } else {
            if !self.committed.is_empty() {
                push_text(
                    &mut scene,
                    fonts,
                    &self.committed,
                    &input_style,
                    value_x,
                    value_y,
                    text,
                )?;
            }
            if !self.preedit.is_empty() {
                let preedit_x = value_x + committed_width;
                push_text(
                    &mut scene,
                    fonts,
                    &self.preedit,
                    &input_style,
                    preedit_x,
                    value_y,
                    accent,
                )?;
                fill(
                    &mut scene,
                    Rect::new(
                        preedit_x,
                        value_y + input_style.line_height - 2.0 * scale,
                        preedit_line.width,
                        (2.0 * scale).max(1.0),
                    ),
                    accent.with_alpha(120),
                    1.0 * scale,
                );
            }
        }

        fill(&mut scene, input_area, accent, 0.0);

        self.scene = scene;
        self.ime_area = Some(input_area);
        Ok(())
    }
}

impl WindowView for DemoView {
    fn opened(&mut self, redraw: RedrawHandle) {
        self.redraw = Some(redraw);
    }

    fn resize(
        &mut self,
        viewport: Viewport,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        self.viewport = Some(viewport);
        self.stats_ready = false;
        self.rebuild(fonts)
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
            self.closed = true;
        }
        Ok(())
    }

    fn frame(&mut self) -> Frame<'_> {
        Frame::new(&self.scene)
    }

    fn frame_stats(
        &mut self,
        stats: FrameStats,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        if self.show_stats && self.frames_left.is_some() {
            eprintln!("{stats}");
        }
        self.stats = Some(stats);
        if self.show_stats && !self.stats_ready {
            self.stats_ready = true;
            self.rebuild(fonts)?;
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

    fn wants_ime(&self) -> bool {
        true
    }

    fn ime_event(
        &mut self,
        event: ImeEvent,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        match event {
            ImeEvent::Enabled => {}
            ImeEvent::Preedit { text, cursor } => {
                self.preedit = sanitize_line(&text);
                self.preedit_cursor = cursor;
            }
            ImeEvent::Commit(text) => {
                self.committed.push_str(&sanitize_line(&text));
                trim_input(&mut self.committed);
                self.preedit.clear();
                self.preedit_cursor = None;
            }
            ImeEvent::Disabled => {
                self.preedit.clear();
                self.preedit_cursor = None;
            }
            _ => {}
        }
        self.rebuild(fonts)
    }

    fn ime_cursor_area(&self) -> Option<meneau_window::DeviceRect> {
        self.ime_area
            .map(|r| meneau_window::DeviceRect::from_logical(r, 1.))
    }
}

fn stats_lines(stats: FrameStats) -> [String; 3] {
    [
        format!(
            "frame {} · {}x{} · {} ms",
            stats.frame,
            stats.width,
            stats.height,
            format_ms(stats.total)
        ),
        format!(
            "prepare {} · acquire {} · build {} · encode {} · present {} ms",
            format_ms(stats.prepare),
            format_ms(stats.acquire),
            format_ms(stats.build),
            format_ms(stats.encode),
            format_ms(stats.present)
        ),
        format!(
            "scene {}/{} · {} rects · {} glyphs · {} draws · atlas +{} ({} B) · {} hits",
            stats.scene_commands,
            stats.scene_text_runs,
            stats.render.rects,
            stats.render.glyphs,
            stats.render.draw_calls,
            stats.render.atlas_uploads,
            stats.render.atlas_upload_bytes,
            stats.render.glyph_cache_hits
        ),
    ]
}

fn format_ms(duration: std::time::Duration) -> String {
    let millis = duration.as_secs_f64() * 1000.0;
    if millis < 0.01 {
        format!("{millis:.3}")
    } else {
        format!("{millis:.2}")
    }
}

fn sanitize_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

fn trim_input(text: &mut String) {
    let excess = text.chars().count().saturating_sub(MAX_INPUT_CHARS);
    if excess == 0 {
        return;
    }
    if let Some((index, _)) = text.char_indices().nth(excess) {
        text.drain(..index);
    }
}
