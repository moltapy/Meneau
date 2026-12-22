//! Measures the presented-frame and input-to-present loop in a real window.
//!
//! The scene animates a card with damage-tracked repaints while a static header
//! exercises shaped text. Run with `--gate` to collect 300 frames and print
//! percentiles plus sustained cadence and late-frame counts. Press arrow keys
//! while it runs to add input latency samples; Space toggles automatic motion,
//! Escape closes.
//!
//! `input_to_present` starts when winit delivers an input event and ends when
//! the frame is submitted with `Queue::present`. It does not include OS queueing
//! or compositor display latency. `since_last_frame` is present-to-present
//! spacing, including surface acquire and present throttling.
//!
//! Use `--full` to compare against full repaints, `--auto` to let the window
//! diff scene fills instead of supplying damage from the view, `--stats` to
//! print every frame, and `--json` to print each frame as a single JSON object.
//! `--gate` exits with a nonzero status when the collected budgets fail.
//!
//! Automatic mode intentionally falls back to a full repaint whenever text or
//! clip commands change. The card animation only changes fill rectangles, so
//! it should stay on the partial path.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use meneau_config::TextConfig;
use meneau_core::{Color, Damage, Point, Rect, Scene, SceneCommand, SceneTextRun};
use meneau_text::{CosmicTextEngine, LineLayout, ShapedLine, TextEngine, TextError, TextStyle};
use meneau_window::{
    Frame, FrameStats, InputEvent, InputKey, KeyState, RedrawHandle, Viewport, WindowOptions,
    WindowView,
};

const BACKGROUND: Color = Color::rgb(16, 20, 28);
const HEADER: Color = Color::rgb(24, 30, 41);
const GRID: Color = Color::rgb(34, 42, 56);
const CARD: Color = Color::rgb(64, 132, 244);
const CARD_INNER: Color = Color::rgb(32, 46, 70);
const ACCENT: Color = Color::rgb(122, 210, 255);
const MUTED: Color = Color::rgb(132, 146, 168);

const HEADER_HEIGHT: f32 = 48.0;
const CARD_WIDTH: f32 = 220.0;
const CARD_HEIGHT: f32 = 128.0;
const CARD_PADDING: f32 = 6.0;
const GATE_FRAMES: u32 = 300;
const GATE_WARMUP: u32 = 12;
/// M0 frame-work budget from the report: p99 at or below half a 60 Hz frame.
const TARGET_WORK: Duration = Duration::from_micros(8_300);
/// One 60 Hz refresh plus Windows scheduling/present-return tolerance for p99.
const TARGET_LATENCY: Duration = Duration::from_micros(20_000);
/// An interval above 1.5 refreshes is a missed presentation, not phase jitter.
const TARGET_LATE: Duration = Duration::from_micros(25_000);
/// Sustained cadence gate; 300 frames should span about five seconds.
const TARGET_FPS: f64 = 59.5;

fn main() -> Result<(), Box<dyn Error>> {
    let mut gate = false;
    let mut show_stats = false;
    let mut json = false;
    let mut full = false;
    let mut automatic = false;
    let failed = Arc::new(AtomicBool::new(false));
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--gate" => gate = true,
            "--stats" => show_stats = true,
            "--json" => json = true,
            "--full" => full = true,
            "--auto" => automatic = true,
            _ => {}
        }
    }
    meneau_window::run(
        FrameGate::new(gate, show_stats, json, full, automatic, failed.clone()),
        WindowOptions::new("Meneau — frame gate").with_size(1080, 680),
    )?;
    if failed.load(Ordering::Relaxed) {
        return Err("frame gate failed one or more budgets".into());
    }
    if json {
        // Keep stdout machine-readable when --json is set.
        eprintln!("frame gate example closed");
    } else {
        println!("frame gate example closed");
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Sample {
    total: Duration,
    work: Duration,
    interval: Option<Duration>,
    input: Option<Duration>,
}

struct FrameGate {
    viewport: Viewport,
    scene: Scene,
    title: Option<Arc<ShapedLine>>,
    status: Option<Arc<ShapedLine>>,
    card: Rect,
    damage: Damage,
    velocity: (f32, f32),
    running: bool,
    full_repaint: bool,
    automatic: bool,
    gate: bool,
    show_stats: bool,
    json: bool,
    frames_left: Option<u32>,
    warmup_left: u32,
    samples: Vec<Sample>,
    failed: Arc<AtomicBool>,
    closed: bool,
    redraw: Option<RedrawHandle>,
}

impl FrameGate {
    fn new(
        gate: bool,
        show_stats: bool,
        json: bool,
        full_repaint: bool,
        automatic: bool,
        failed: Arc<AtomicBool>,
    ) -> Self {
        Self {
            viewport: Viewport {
                width: 0,
                height: 0,
                scale_factor: 1.0,
            },
            scene: Scene::new(),
            title: None,
            status: None,
            card: Rect::new(0.0, 0.0, CARD_WIDTH, CARD_HEIGHT),
            damage: Damage::Full,
            velocity: (9.0, 5.5),
            running: gate,
            full_repaint,
            automatic,
            gate,
            show_stats,
            json,
            frames_left: gate.then_some(GATE_FRAMES + GATE_WARMUP),
            warmup_left: if gate { GATE_WARMUP } else { 0 },
            samples: Vec::new(),
            failed,
            closed: false,
            redraw: None,
        }
    }

    fn bounds(&self) -> Rect {
        let width = self.viewport.width.max(1) as f32;
        let height = self.viewport.height.max(1) as f32;
        Rect::new(
            28.0,
            HEADER_HEIGHT + 28.0,
            (width - 56.0).max(CARD_WIDTH),
            (height - HEADER_HEIGHT - 56.0).max(CARD_HEIGHT),
        )
    }

    fn clamp_card(&self, card: Rect) -> Rect {
        let bounds = self.bounds();
        let x = card
            .x
            .clamp(bounds.x, (bounds.right() - card.width).max(bounds.x));
        let y = card
            .y
            .clamp(bounds.y, (bounds.bottom() - card.height).max(bounds.y));
        Rect::new(x, y, card.width, card.height)
    }

    fn move_card(&mut self, next: Rect) {
        let next = self.clamp_card(next);
        if next == self.card {
            return;
        }
        let old = self.card;
        self.card = next;
        self.damage = if self.full_repaint {
            Damage::Full
        } else if self.automatic {
            Damage::None
        } else {
            Damage::rects([expanded(old), expanded(next)])
        };
        self.build_scene();
    }

    fn step(&mut self) {
        let bounds = self.bounds();
        let mut x = self.card.x + self.velocity.0;
        let mut y = self.card.y + self.velocity.1;
        if x < bounds.x || x + CARD_WIDTH > bounds.right() {
            self.velocity.0 = -self.velocity.0;
            x = self.card.x + self.velocity.0;
        }
        if y < bounds.y || y + CARD_HEIGHT > bounds.bottom() {
            self.velocity.1 = -self.velocity.1;
            y = self.card.y + self.velocity.1;
        }
        self.move_card(Rect::new(x, y, CARD_WIDTH, CARD_HEIGHT));
    }

    fn rebuild_text(
        &mut self,
        viewport: Viewport,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        let scale = viewport.scale_factor.max(f64::EPSILON) as f32;
        let mut title_style = TextStyle::from_config(&TextConfig::ui());
        title_style.font_size = 18.0 * scale;
        title_style.line_height = 24.0 * scale;
        title_style.weight = meneau_text::FontWeight::BOLD;
        self.title = Some(Arc::new(
            fonts.shape_line("Meneau frame gate", &title_style)?,
        ));

        let mut status_style = TextStyle::from_config(&TextConfig::ui());
        status_style.font_size = 13.0 * scale;
        status_style.line_height = 18.0 * scale;
        self.status = Some(Arc::new(fonts.shape_line(
            "arrow keys add input · Space pauses · Escape closes",
            &status_style,
        )?));
        Ok(())
    }

    fn build_scene(&mut self) {
        let width = self.viewport.width.max(1) as f32;
        let height = self.viewport.height.max(1) as f32;
        let mut scene = Scene::new();
        fill(
            &mut scene,
            Rect::new(0.0, 0.0, width, height),
            BACKGROUND,
            0.0,
        );
        fill(
            &mut scene,
            Rect::new(0.0, 0.0, width, HEADER_HEIGHT),
            HEADER,
            0.0,
        );
        fill(
            &mut scene,
            Rect::new(0.0, HEADER_HEIGHT - 1.0, width, 1.0),
            GRID,
            0.0,
        );

        let scale = self.viewport.scale_factor.max(f64::EPSILON) as f32;
        if let Some(title) = &self.title {
            push_shaped_line(
                &mut scene,
                "Meneau frame gate",
                title,
                Point::new(24.0, 12.0 * scale),
                Color::rgb(232, 238, 248),
            );
        }
        if let Some(status) = &self.status {
            push_shaped_line(
                &mut scene,
                "arrow keys add input · Space pauses · Escape closes",
                status,
                Point::new(220.0 * scale, 15.0 * scale),
                MUTED,
            );
        }

        let mut x = 40.0;
        while x < width {
            fill(
                &mut scene,
                Rect::new(x, HEADER_HEIGHT, 1.0, 10.0),
                GRID,
                0.0,
            );
            fill(
                &mut scene,
                Rect::new(x, height - 10.0, 1.0, 10.0),
                GRID,
                0.0,
            );
            x += 72.0;
        }

        fill(&mut scene, self.card, CARD, 14.0);
        fill(
            &mut scene,
            Rect::new(self.card.x + 14.0, self.card.y + 14.0, 96.0, 4.0),
            ACCENT,
            2.0,
        );
        fill(
            &mut scene,
            Rect::new(
                self.card.x + 14.0,
                self.card.y + 30.0,
                CARD_WIDTH - 28.0,
                CARD_HEIGHT - 44.0,
            ),
            CARD_INNER,
            10.0,
        );
        for index in 0..3 {
            fill(
                &mut scene,
                Rect::new(
                    self.card.x + 30.0,
                    self.card.y + 48.0 + index as f32 * 18.0,
                    (CARD_WIDTH - 98.0) * (1.0 - index as f32 * 0.2),
                    7.0,
                ),
                if index == 0 { ACCENT } else { MUTED },
                3.5,
            );
        }
        self.scene = scene;
    }

    fn finish_gate(&mut self) {
        let frame_total: Vec<Duration> = self.samples.iter().map(|sample| sample.total).collect();
        let work: Vec<Duration> = self.samples.iter().map(|sample| sample.work).collect();
        let intervals: Vec<Duration> = self
            .samples
            .iter()
            .filter_map(|sample| sample.interval)
            .collect();
        let input: Vec<Duration> = self
            .samples
            .iter()
            .filter_map(|sample| sample.input)
            .collect();
        let late = intervals
            .iter()
            .filter(|interval| **interval > TARGET_LATE)
            .count();
        let elapsed: f64 = intervals
            .iter()
            .map(|interval| interval.as_secs_f64())
            .sum();
        let fps = if elapsed > 0.0 {
            intervals.len() as f64 / elapsed
        } else {
            0.0
        };
        gate_line(
            self.json,
            format_args!(
                "gate frames {} | input samples {} | cadence {fps:.2} fps | late frames {late} (>{:.2}ms)",
                self.samples.len(),
                input.len(),
                milliseconds(TARGET_LATE),
            ),
        );
        print_duration_line(self.json, "frame total", &frame_total);
        print_duration_line(self.json, "frame work", &work);
        print_duration_line(self.json, "frame interval", &intervals);
        print_duration_line(self.json, "input to present", &input);
        if input.is_empty() {
            gate_line(self.json, format_args!("gate input-to-present: NO SAMPLES"));
        }
        gate_line(
            self.json,
            format_args!(
                "gate targets: work p99 <= {:.2}ms | latency p99 <= {:.2}ms | no interval > {:.2}ms | fps >= {:.1}",
                milliseconds(TARGET_WORK),
                milliseconds(TARGET_LATENCY),
                milliseconds(TARGET_LATE),
                TARGET_FPS,
            ),
        );
        gate_line(
            self.json,
            format_args!(
                "gate result: work {} | interval {} | input {} | cadence {}",
                verdict(&work, TARGET_WORK),
                verdict(&intervals, TARGET_LATENCY),
                verdict(&input, TARGET_LATENCY),
                cadence_verdict(fps, late),
            ),
        );
        let passed = p99_within(&work, TARGET_WORK)
            && p99_within(&intervals, TARGET_LATENCY)
            && (input.is_empty() || p99_within(&input, TARGET_LATENCY))
            && fps >= TARGET_FPS
            && late == 0;
        if !passed {
            self.failed.store(true, Ordering::Relaxed);
        }
        self.samples.clear();
    }
}

fn expanded(rect: Rect) -> Rect {
    Rect::new(
        rect.x - CARD_PADDING,
        rect.y - CARD_PADDING,
        rect.width + CARD_PADDING * 2.0,
        rect.height + CARD_PADDING * 2.0,
    )
}

fn fill(scene: &mut Scene, rect: Rect, color: Color, radius: f32) {
    scene.push(SceneCommand::FillRect {
        rect,
        color,
        radius: [radius, radius],
    });
}

fn push_shaped_line(
    scene: &mut Scene,
    text: &str,
    line: &Arc<ShapedLine>,
    origin: Point,
    color: Color,
) {
    let text: Arc<str> = Arc::from(text);
    let layout = LineLayout::single(Arc::clone(&text), 0, 0, 1.0, Arc::clone(line));
    let mut run = SceneTextRun::new(
        Rect::new(
            origin.x,
            origin.y,
            line.width.max(1.0),
            line.line_height.max(1.0),
        ),
        text,
        color,
    );
    run.layout = Some(layout);
    run.font_size = line.style.font_size;
    run.line_height = line.line_height;
    run.weight = line.style.weight.value();
    run.italic = line.style.italic;
    run.letter_spacing = line.style.letter_spacing;
    scene.push_text(run);
}

fn gate_line(json: bool, arguments: std::fmt::Arguments<'_>) {
    if json {
        eprintln!("{arguments}");
    } else {
        println!("{arguments}");
    }
}

fn print_duration_line(json: bool, label: &str, samples: &[Duration]) {
    if samples.is_empty() {
        gate_line(json, format_args!("{label}: no samples"));
        return;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    gate_line(
        json,
        format_args!(
            "{label} ms: p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}",
            milliseconds(percentile(&sorted, 0.50)),
            milliseconds(percentile(&sorted, 0.95)),
            milliseconds(percentile(&sorted, 0.99)),
            milliseconds(*sorted.last().expect("non-empty")),
        ),
    );
}

fn percentile(sorted: &[Duration], fraction: f64) -> Duration {
    let rank = ((sorted.len() as f64 * fraction).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[rank]
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn verdict(samples: &[Duration], target: Duration) -> &'static str {
    if samples.is_empty() {
        return "n/a";
    }
    if p99_within(samples, target) {
        "PASS"
    } else {
        "FAIL"
    }
}

fn p99_within(samples: &[Duration], target: Duration) -> bool {
    if samples.is_empty() {
        return false;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    percentile(&sorted, 0.99) <= target
}

fn cadence_verdict(fps: f64, late: usize) -> &'static str {
    if fps >= TARGET_FPS && late == 0 {
        "PASS"
    } else {
        "FAIL"
    }
}

impl WindowView for FrameGate {
    fn opened(&mut self, redraw: RedrawHandle) {
        self.redraw = Some(redraw);
    }

    fn resize(
        &mut self,
        viewport: Viewport,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        let first = self.viewport.width == 0 || self.viewport.height == 0;
        self.viewport = viewport;
        let center = Rect::new(
            (viewport.width as f32 - CARD_WIDTH) * 0.5,
            (viewport.height as f32 - CARD_HEIGHT) * 0.5,
            CARD_WIDTH,
            CARD_HEIGHT,
        );
        self.card = self.clamp_card(center);
        if first {
            self.damage = Damage::Full;
        }
        self.rebuild_text(viewport, fonts)?;
        self.build_scene();
        Ok(())
    }

    fn prepare(&mut self, _fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        if self.running || self.gate {
            self.step();
            if let Some(redraw) = &self.redraw {
                redraw.request_redraw();
            }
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
                key: InputKey::Space,
                state: KeyState::Pressed,
                ..
            } => {
                self.running = !self.running;
                if let Some(redraw) = &self.redraw {
                    redraw.request_redraw();
                }
            }
            InputEvent::Key {
                key,
                state: KeyState::Pressed,
                ..
            } => {
                let mut next = self.card;
                match key {
                    InputKey::ArrowLeft => next.x -= 18.0,
                    InputKey::ArrowRight => next.x += 18.0,
                    InputKey::ArrowUp => next.y -= 18.0,
                    InputKey::ArrowDown => next.y += 18.0,
                    _ => return Ok(()),
                }
                if !self.gate {
                    self.running = false;
                }
                self.move_card(next);
            }
            _ => {}
        }
        Ok(())
    }

    fn frame(&mut self) -> Frame<'_> {
        let frame = Frame::new(&self.scene);
        if self.automatic && !self.full_repaint {
            frame.with_automatic_damage()
        } else {
            frame.with_damage(self.damage.clone())
        }
    }

    fn frame_stats(
        &mut self,
        stats: FrameStats,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        if self.gate {
            if self.warmup_left > 0 {
                self.warmup_left -= 1;
            } else {
                self.samples.push(Sample {
                    total: stats.total,
                    work: stats.prepare + stats.build + stats.encode,
                    interval: stats.since_last_frame,
                    input: stats.input_to_present,
                });
            }
        }
        if self.show_stats {
            eprintln!("{stats}");
        }
        if self.json {
            println!("{}", stats.to_json());
        }
        Ok(())
    }

    fn should_close(&mut self) -> bool {
        if self.closed {
            return true;
        }
        match self.frames_left {
            Some(0) => true,
            Some(1) => {
                if self.gate {
                    self.finish_gate();
                }
                true
            }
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
