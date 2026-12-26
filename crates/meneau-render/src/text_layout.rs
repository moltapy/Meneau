//! Subpixel quantization and in-scene text layout helpers.

#[cfg(any(feature = "gpu", feature = "software"))]
use crate::types::rotate_rect_about;
#[cfg(any(feature = "gpu", feature = "software"))]
use meneau_core::{Color, Point, Rect};

/// Horizontal subpixel phases cached per glyph. Four phases keep the
/// quantization error within an eighth of a pixel while limiting atlas growth.
#[cfg(any(feature = "gpu", feature = "software"))]
pub(crate) const SUBPIXEL_PHASES: u8 = 4;

/// Splits a pen position into an integer pixel origin and a quantized
/// horizontal subpixel phase. The remainder is rounded to the nearest of
/// [`SUBPIXEL_PHASES`] buckets; a phase that rounds up carries into the origin.
#[cfg(any(feature = "gpu", feature = "software"))]
pub(crate) fn subpixel_origin(x: f32) -> (f32, u8) {
    let base = x.floor();
    let fraction = x - base;
    let scaled = (fraction * f32::from(SUBPIXEL_PHASES)).round();
    if scaled >= f32::from(SUBPIXEL_PHASES) {
        (base + 1.0, 0)
    } else {
        (base, scaled as u8)
    }
}

/// Returns whether a [`meneau_core::SceneTextRun`] has any visible color
/// (either its base color or at least one styled span).
#[cfg(any(feature = "gpu", feature = "software"))]
pub(crate) fn scene_text_has_visible_color(run: &meneau_core::SceneTextRun) -> bool {
    run.color.a > 0
        || run
            .spans
            .iter()
            .any(|span| span.color.is_some_and(|c| c.a > 0))
        || run
            .spans
            .iter()
            .any(|span| span.background.is_some_and(|c| c.a > 0))
}

#[cfg(any(feature = "software", feature = "gpu"))]
pub(crate) struct RunSpans<'a> {
    run: &'a meneau_core::SceneTextRun,
    ordered: bool,
}
#[cfg(any(feature = "software", feature = "gpu"))]
impl<'a> RunSpans<'a> {
    pub fn new(run: &'a meneau_core::SceneTextRun) -> Self {
        Self {
            run,
            ordered: run
                .spans
                .windows(2)
                .all(|s| s[0].range.end <= s[1].range.start),
        }
    }
    fn at(&self, byte: usize) -> Option<&meneau_core::TextStyleSpan> {
        let spans = &self.run.spans;
        if self.ordered {
            spans
                .get(spans.partition_point(|s| s.range.end <= byte))
                .filter(|s| s.range.contains(&byte))
        } else {
            spans.iter().rev().find(|s| s.range.contains(&byte))
        }
    }
    pub fn ink(&self, byte: usize) -> (Color, meneau_text::FontWeight) {
        let span = self.at(byte);
        (
            span.and_then(|s| s.color).unwrap_or(self.run.color),
            meneau_text::FontWeight::new(span.and_then(|s| s.weight).unwrap_or(self.run.weight)),
        )
    }
}

#[cfg(any(feature = "software", feature = "gpu"))]
pub(crate) fn has_decorations(run: &meneau_core::SceneTextRun) -> bool {
    run.decoration == meneau_core::TextDecoration::Wavy
        || run.rotation == meneau_core::QuarterTurn::None
            && (run.underline
                || run.strikethrough
                || run.spans.iter().any(|s| {
                    s.background.is_some_and(|c| c.a > 0)
                        || s.underline == Some(true)
                        || s.strikethrough == Some(true)
                }))
}

/// Upper bound on wavy underline segments emitted for a single shaped row so
/// huge line widths cannot trigger runaway per-frame allocations.
#[cfg(any(feature = "gpu", feature = "software"))]
pub(crate) const MAX_WAVY_SEGMENTS: usize = 4096;

/// Collects coalesced highlight rectangles for any styled spans with a visible
/// `background` color on one shaped row.
#[cfg(any(feature = "gpu", feature = "software"))]
pub(crate) fn span_background_rects(
    run: &meneau_core::SceneTextRun,
    line: &meneau_text::ShapedLine,
    origin: Point,
    row_byte_offset: usize,
    line_height: f32,
    clip_rect: Rect,
) -> Vec<(Rect, Color)> {
    let mut out = Vec::new();
    if run.decoration == meneau_core::TextDecoration::Wavy && run.color.a > 0 {
        let unit = if line.style.font_size.is_finite() {
            (line.style.font_size / 14.0).max(1.0)
        } else {
            1.0
        };
        let y = origin.y + (line.ascent + 2.0 * unit).min(line.line_height - 2.0 * unit);
        let span_width = line.width.min(run.bounds.width);
        if span_width.is_finite() && span_width > 0.0 && y.is_finite() {
            let unit_f64 = f64::from(unit);
            let total_steps = (f64::from(span_width) / unit_f64).ceil();
            if total_steps.is_finite() && total_steps > 0.0 {
                let (start_f64, end_f64) = if run.rotation == meneau_core::QuarterTurn::None
                    && clip_rect.x.is_finite()
                    && clip_rect.width.is_finite()
                    && clip_rect.width > 0.0
                {
                    let vis_start = ((f64::from(clip_rect.x) - f64::from(origin.x)) / unit_f64)
                        .floor()
                        .clamp(0.0, total_steps);
                    let vis_end = ((f64::from(clip_rect.right()) - f64::from(origin.x)) / unit_f64)
                        .ceil()
                        .clamp(vis_start, total_steps);
                    (vis_start, vis_end)
                } else {
                    (0.0, total_steps)
                };
                let count = ((end_f64 - start_f64).max(0.0) as usize).min(MAX_WAVY_SEGMENTS);
                let pivot = run.pivot.unwrap_or(origin);
                for offset in 0..count {
                    let idx_f64 = start_f64 + offset as f64;
                    let x = (idx_f64 * unit_f64) as f32;
                    let dy = (idx_f64 * std::f64::consts::FRAC_PI_4).sin() as f32 * unit;
                    let rect = Rect::new(origin.x + x, y + dy, unit, unit * 1.5);
                    out.push((rotate_rect_about(rect, run.rotation, pivot), run.color));
                }
            }
        }
    }
    let spans = RunSpans::new(run);
    if run.rotation == meneau_core::QuarterTurn::None {
        let thickness = (line.style.font_size / 15.).round().max(1.);
        for (struck, y) in [(false, line.ascent + thickness), (true, line.ascent * 0.62)] {
            let base = if struck {
                run.strikethrough
            } else {
                run.underline
            };
            let mut start = None;
            for g in &line.glyphs {
                let byte = row_byte_offset + g.start;
                let span = spans.at(byte);
                if !span
                    .and_then(|s| if struck { s.strikethrough } else { s.underline })
                    .unwrap_or(base)
                {
                    start = None;
                    continue;
                }
                let color = span.and_then(|s| s.color).unwrap_or(run.color);
                let x = origin.x + g.x;
                let end = x + g.width;
                if let Some(index) = start {
                    let (prev, ink): &mut (Rect, Color) = &mut out[index];
                    if *ink == color && (prev.right() - x).abs() < 0.5 {
                        prev.width = end - prev.x;
                        continue;
                    }
                }
                start = Some(out.len());
                out.push((
                    Rect::new(x, (origin.y + y).round(), g.width, thickness),
                    color,
                ));
            }
        }
    }
    if !run.spans.iter().any(|s| s.background.is_some()) {
        return out;
    }
    let decorations = out.len();
    let pad_x = (line_height * 0.08).clamp(1.0, 2.0);
    let pad_y = (line_height * 0.06).clamp(0.5, 2.0);
    let row_h = line.line_height.max(line_height);
    let ry = origin.y + pad_y;
    let rh = (row_h - pad_y * 2.0).max(1.0);
    let max_x_bound = if run.bounds.width > 0.0 {
        run.bounds.right()
    } else {
        f32::INFINITY
    };

    let mut current: Option<(Color, f32, f32)> = None;
    let flush = |cur: Option<(Color, f32, f32)>, out: &mut Vec<(Rect, Color)>| {
        if let Some((color, x0, x1)) = cur
            && x1 > x0
        {
            let rx0 = (origin.x + x0 - pad_x).max(run.bounds.x);
            let rx1 = (origin.x + x1 + pad_x).min(max_x_bound);
            if rx1 > rx0 {
                out.push((Rect::new(rx0, ry, rx1 - rx0, rh), color));
            }
        }
    };

    for glyph in &line.glyphs {
        let abs_byte = row_byte_offset.saturating_add(glyph.start);
        let bg = spans
            .at(abs_byte)
            .and_then(|span| span.background)
            .filter(|c| c.a > 0);
        let gx0 = glyph.x;
        let gx1 = glyph.x + glyph.width.max(0.0);
        match (current, bg) {
            (Some((cur_color, min_x, max_x)), Some(next_color)) if cur_color == next_color => {
                current = Some((cur_color, min_x.min(gx0), max_x.max(gx1)));
            }
            (prev, Some(next_color)) => {
                flush(prev, &mut out);
                current = Some((next_color, gx0, gx1));
            }
            (prev, None) => {
                flush(prev, &mut out);
                current = None;
            }
        }
    }
    flush(current, &mut out);
    out.rotate_left(decorations);
    out
}

#[cfg(any(feature = "gpu", feature = "software"))]
pub(crate) use meneau_text::scene_text_style;

#[cfg(all(test, any(feature = "gpu", feature = "software")))]
mod tests {
    use super::*;
    use meneau_core::{SceneTextRun, TextDecoration};
    use meneau_text::{ShapedLine, TextStyle};

    #[test]
    fn wavy_underline_segments_are_clipped_and_capped() {
        let mut run = SceneTextRun::new(
            Rect::new(0.0, 0.0, 1_000_000.0, 20.0),
            "wide",
            Color::rgb(255, 0, 0),
        );
        run.decoration = TextDecoration::Wavy;
        let line = ShapedLine {
            style: TextStyle::default(),
            width: 1_000_000.0,
            ascent: 12.0,
            descent: 4.0,
            line_height: 20.0,
            rtl: false,
            glyphs: Vec::new(),
        };

        // Unbounded clip still respects MAX_WAVY_SEGMENTS cap.
        let capped = span_background_rects(
            &run,
            &line,
            Point::new(0.0, 0.0),
            0,
            20.0,
            Rect::new(0.0, 0.0, 1_000_000.0, 100.0),
        );
        assert_eq!(capped.len(), MAX_WAVY_SEGMENTS);

        // Visible clip window on a scrolled wide line emits only visible segments.
        let clipped = span_background_rects(
            &run,
            &line,
            Point::new(-50_000.0, 0.0),
            0,
            20.0,
            Rect::new(0.0, 0.0, 120.0, 100.0),
        );
        assert!(!clipped.is_empty() && clipped.len() <= 130);
        assert!(
            clipped
                .iter()
                .all(|(r, _)| r.right() >= 0.0 && r.x <= 120.0)
        );
    }
}
