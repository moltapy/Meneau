//! Demonstrates damage-tracked partial repaints.
//!
//! A small card moves across a static shell. Each move reports the union of the
//! old and new card rectangles through [`Frame::with_damage`], so the renderer
//! clears and repaints only those two regions while the retained offscreen
//! target keeps everything else intact.
//!
//! Controls: arrow keys move the card, Space toggles automatic motion, Escape
//! closes. Run with `--stats` to print damage and renderer counts. Run with
//! `--smoke` to step a few frames and exit automatically.

use std::error::Error;

use meneau_core::{Color, Damage, Rect, Scene, SceneCommand};
use meneau_text::{CosmicTextEngine, TextError};
use meneau_window::{
    Frame, FrameStats, InputEvent, InputKey, KeyState, RedrawHandle, Viewport, WindowOptions,
    WindowView,
};

const BACKGROUND: Color = Color::rgb(18, 22, 30);
const HEADER: Color = Color::rgb(25, 31, 43);
const RAIL: Color = Color::rgb(22, 27, 37);
const GRID: Color = Color::rgb(31, 38, 52);
const CARD: Color = Color::rgb(66, 133, 244);
const CARD_INNER: Color = Color::rgb(35, 48, 72);
const ACCENT: Color = Color::rgb(122, 210, 255);
const MUTED: Color = Color::rgb(91, 111, 140);

const HEADER_HEIGHT: f32 = 44.0;
const RAIL_WIDTH: f32 = 56.0;
const CARD_WIDTH: f32 = 178.0;
const CARD_HEIGHT: f32 = 108.0;
const CARD_PADDING: f32 = 6.0;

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
        DamageDemo::new(smoke, show_stats),
        WindowOptions::new("Meneau — damage tracking").with_size(860, 560),
    )?;
    println!("damage example closed");
    Ok(())
}

struct DamageDemo {
    viewport: Viewport,
    scene: Scene,
    card: Rect,
    damage: Damage,
    velocity: (f32, f32),
    running: bool,
    smoke: bool,
    show_stats: bool,
    frames_left: Option<u32>,
    closed: bool,
    redraw: Option<RedrawHandle>,
}

impl DamageDemo {
    fn new(smoke: bool, show_stats: bool) -> Self {
        Self {
            viewport: Viewport {
                width: 0,
                height: 0,
                scale_factor: 1.0,
            },
            scene: Scene::new(),
            card: Rect::new(0.0, 0.0, CARD_WIDTH, CARD_HEIGHT),
            damage: Damage::Full,
            velocity: (7.0, 4.5),
            running: false,
            smoke,
            show_stats,
            frames_left: smoke.then_some(3),
            closed: false,
            redraw: None,
        }
    }

    fn bounds(&self) -> Rect {
        let width = self.viewport.width.max(1) as f32;
        let height = self.viewport.height.max(1) as f32;
        let left = RAIL_WIDTH + 24.0;
        let top = HEADER_HEIGHT + 24.0;
        let right = (width - 24.0).max(left + CARD_WIDTH);
        let bottom = (height - 24.0).max(top + CARD_HEIGHT);
        Rect::new(left, top, right - left, bottom - top)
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
        self.damage = Damage::rects([expanded(old), expanded(next)]);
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
            Rect::new(0.0, HEADER_HEIGHT, RAIL_WIDTH, height - HEADER_HEIGHT),
            RAIL,
            0.0,
        );
        fill(
            &mut scene,
            Rect::new(RAIL_WIDTH - 1.0, HEADER_HEIGHT, 1.0, height - HEADER_HEIGHT),
            GRID,
            0.0,
        );
        fill(
            &mut scene,
            Rect::new(0.0, HEADER_HEIGHT - 1.0, width, 1.0),
            GRID,
            0.0,
        );

        let mut x = RAIL_WIDTH + 40.0;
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
            x += 64.0;
        }
        let mut y = HEADER_HEIGHT + 32.0;
        while y < height {
            fill(&mut scene, Rect::new(RAIL_WIDTH, y, 10.0, 1.0), GRID, 0.0);
            fill(&mut scene, Rect::new(width - 10.0, y, 10.0, 1.0), GRID, 0.0);
            y += 48.0;
        }

        fill(
            &mut scene,
            Rect::new(RAIL_WIDTH + 20.0, HEADER_HEIGHT + 20.0, 132.0, 3.0),
            MUTED,
            1.5,
        );
        fill(
            &mut scene,
            Rect::new(RAIL_WIDTH + 20.0, HEADER_HEIGHT + 31.0, 84.0, 3.0),
            GRID,
            1.5,
        );

        fill(&mut scene, self.card, CARD, 12.0);
        fill(
            &mut scene,
            Rect::new(
                self.card.x + 12.0,
                self.card.y + 12.0,
                CARD_WIDTH - 24.0,
                3.0,
            ),
            ACCENT,
            1.5,
        );
        fill(
            &mut scene,
            Rect::new(
                self.card.x + 12.0,
                self.card.y + 26.0,
                CARD_WIDTH - 52.0,
                CARD_HEIGHT - 38.0,
            ),
            CARD_INNER,
            8.0,
        );
        for index in 0..3 {
            fill(
                &mut scene,
                Rect::new(
                    self.card.x + 26.0,
                    self.card.y + 40.0 + index as f32 * 16.0,
                    (CARD_WIDTH - 86.0) * (1.0 - index as f32 * 0.18),
                    6.0,
                ),
                if index == 0 { ACCENT } else { MUTED },
                3.0,
            );
        }

        self.scene = scene;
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

impl WindowView for DamageDemo {
    fn opened(&mut self, redraw: RedrawHandle) {
        self.redraw = Some(redraw);
    }

    fn resize(
        &mut self,
        viewport: Viewport,
        _fonts: &mut CosmicTextEngine,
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
        self.build_scene();
        Ok(())
    }

    fn prepare(&mut self, _fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        if self.running || self.smoke {
            self.step();
            if self.running
                && let Some(redraw) = &self.redraw
            {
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
                let step = 22.0;
                let mut next = self.card;
                match key {
                    InputKey::ArrowLeft => next.x -= step,
                    InputKey::ArrowRight => next.x += step,
                    InputKey::ArrowUp => next.y -= step,
                    InputKey::ArrowDown => next.y += step,
                    _ => return Ok(()),
                }
                self.running = false;
                self.move_card(next);
            }
            _ => {}
        }
        Ok(())
    }

    fn frame(&mut self) -> Frame<'_> {
        Frame::new(&self.scene).with_damage(self.damage.clone())
    }

    fn frame_stats(
        &mut self,
        stats: FrameStats,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        if self.show_stats || self.smoke {
            eprintln!(
                "frame {} damage {} rects / {} px | draws {} | {}",
                stats.frame,
                stats.render.damage_rects,
                stats.render.damage_pixels,
                stats.render.draw_calls,
                stats
            );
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
}
