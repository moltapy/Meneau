use meneau_core::Rect;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use crate::{Affinity, Hit, ShapedGlyph, ShapedLine};

impl ShapedLine {
    /// Maps a horizontal position to a grapheme boundary.
    ///
    /// `x` is clamped to the line's horizontal range. The returned byte is
    /// always a grapheme boundary in `text`, never a position inside a
    /// combining sequence or an emoji ZWJ sequence.
    pub fn hit_test(&self, text: &str, x: f32) -> Hit {
        if text.is_empty() || self.glyphs.is_empty() {
            return Hit {
                byte: 0,
                affinity: Affinity::Before,
            };
        }

        let x = if x.is_finite() { x } else { 0.0 };
        let x = x.clamp(0.0, self.width.max(0.0));

        let mut best: Option<(f32, usize, Affinity)> = None;
        let mut index = 0;
        while index < self.glyphs.len() {
            let (start, end) = (self.glyphs[index].start, self.glyphs[index].end);
            let mut span: Option<ClusterSpan> = None;
            let mut next = index;
            while next < self.glyphs.len()
                && self.glyphs[next].start == start
                && self.glyphs[next].end == end
            {
                include_glyph(&mut span, &self.glyphs[next]);
                next += 1;
            }
            let Some(span) = span else {
                index = next;
                continue;
            };
            let left = span.left;
            let right = span.right;
            let width = right - left;
            let Some(cluster) = text.get(start..end) else {
                consider(&mut best, (left - x).abs(), start, Affinity::Before);
                consider(&mut best, (right - x).abs(), end, Affinity::After);
                index = next;
                continue;
            };
            let total = cluster.graphemes(true).count();
            if total == 0 {
                consider(&mut best, (left - x).abs(), start, Affinity::Before);
                consider(&mut best, (right - x).abs(), end, Affinity::After);
                index = next;
                continue;
            }

            for (grapheme_index, (offset, _)) in cluster.grapheme_indices(true).enumerate() {
                let fraction = grapheme_index as f32 / total as f32;
                let candidate_x = if span.rtl {
                    right - width * fraction
                } else {
                    left + width * fraction
                };
                consider(
                    &mut best,
                    (candidate_x - x).abs(),
                    start + offset,
                    Affinity::Before,
                );
            }
            let end_x = if span.rtl { left } else { right };
            consider(&mut best, (end_x - x).abs(), end, Affinity::After);
            index = next;
        }

        match best {
            Some((_, byte, affinity)) => finish_hit(text, byte, affinity),
            None => Hit {
                byte: 0,
                affinity: Affinity::Before,
            },
        }
    }

    /// Returns the horizontal caret position at a byte offset.
    ///
    /// Offsets inside a grapheme are snapped to the grapheme's start
    /// ([`Affinity::Before`]) or end ([`Affinity::After`]). Byte offsets
    /// inside a glyph cluster are interpolated by grapheme count, which keeps
    /// ligatures and fallback runs usable before a renderer is available.
    pub fn x_at_byte(&self, text: &str, byte: usize, affinity: Affinity) -> f32 {
        if text.is_empty() || self.glyphs.is_empty() {
            return 0.0;
        }
        let byte = snap_to_grapheme(text, byte, affinity);

        let mut start_key: Option<(usize, usize)> = None;
        let mut end_key: Option<(usize, usize)> = None;
        let mut inside_key: Option<(usize, usize)> = None;
        let mut max_glyph_end = 0usize;

        for glyph in &self.glyphs {
            max_glyph_end = max_glyph_end.max(glyph.end);
            if !is_valid_glyph(glyph) {
                continue;
            }
            if glyph.start == byte {
                if affinity == Affinity::Before {
                    start_key = Some((glyph.start, glyph.end));
                    break;
                }
                start_key = Some((glyph.start, glyph.end));
            }
            if glyph.end == byte {
                if affinity == Affinity::After {
                    end_key = Some((glyph.start, glyph.end));
                    break;
                }
                end_key = Some((glyph.start, glyph.end));
            }
            if inside_key.is_none() && glyph.start < byte && byte < glyph.end {
                inside_key = Some((glyph.start, glyph.end));
            }
        }

        match affinity {
            Affinity::Before => {
                if let Some((start, end)) = start_key
                    && let Some(span) = self.cluster_span(start, end)
                {
                    return glyph_start_edge(&span);
                }
                if let Some((start, end)) = end_key
                    && let Some(span) = self.cluster_span(start, end)
                {
                    return glyph_end_edge(&span);
                }
            }
            Affinity::After => {
                if let Some((start, end)) = end_key
                    && let Some(span) = self.cluster_span(start, end)
                {
                    return glyph_end_edge(&span);
                }
                if let Some((start, end)) = start_key
                    && let Some(span) = self.cluster_span(start, end)
                {
                    return glyph_start_edge(&span);
                }
            }
        }

        if let Some((start, end)) = inside_key
            && let Some(span) = self.cluster_span(start, end)
        {
            return x_inside_cluster(text, &span, start, end, byte);
        }

        if byte == 0 {
            return if self.rtl { self.width } else { 0.0 };
        }
        if byte >= text.len() || byte >= max_glyph_end {
            return if self.rtl { 0.0 } else { self.width };
        }
        0.0
    }

    /// Returns a caret rectangle at a byte offset.
    ///
    /// The caret is centered on the boundary, has the line height, and starts
    /// at the top of the line box. Returns `None` for an out-of-range byte or
    /// a non-positive/non-finite caret width.
    pub fn cursor_rect(
        &self,
        text: &str,
        byte: usize,
        affinity: Affinity,
        cursor_width: f32,
    ) -> Option<Rect> {
        if byte > text.len() || !cursor_width.is_finite() || cursor_width <= 0.0 {
            return None;
        }
        let x = self.x_at_byte(text, byte, affinity);
        let left = (x - cursor_width * 0.5).max(0.0);
        Some(Rect::new(left, 0.0, cursor_width, self.line_height))
    }
}

fn consider(
    best: &mut Option<(f32, usize, Affinity)>,
    distance: f32,
    byte: usize,
    affinity: Affinity,
) {
    if !distance.is_finite() {
        return;
    }
    match best {
        Some((best_distance, _, _)) if distance >= *best_distance => {}
        _ => *best = Some((distance, byte, affinity)),
    }
}

fn finish_hit(text: &str, byte: usize, affinity: Affinity) -> Hit {
    Hit {
        byte: snap_to_grapheme(text, byte, affinity),
        affinity,
    }
}

#[derive(Clone, Copy, Debug)]
struct ClusterSpan {
    left: f32,
    right: f32,
    rtl: bool,
}

impl ShapedLine {
    fn cluster_span(&self, start: usize, end: usize) -> Option<ClusterSpan> {
        let mut span: Option<ClusterSpan> = None;
        for glyph in &self.glyphs {
            if glyph.start == start && glyph.end == end {
                include_glyph(&mut span, glyph);
            }
        }
        span
    }
}

fn is_valid_glyph(glyph: &ShapedGlyph) -> bool {
    glyph.x.is_finite() && glyph.width.is_finite() && glyph.width >= 0.0
}

fn include_glyph(span: &mut Option<ClusterSpan>, glyph: &ShapedGlyph) {
    if !is_valid_glyph(glyph) {
        return;
    }
    let left = glyph.x;
    let right = glyph.x + glyph.width;
    match span {
        Some(span) => {
            span.left = span.left.min(left);
            span.right = span.right.max(right);
            span.rtl |= glyph.rtl;
        }
        None => {
            *span = Some(ClusterSpan {
                left,
                right,
                rtl: glyph.rtl,
            });
        }
    }
}

fn glyph_start_edge(span: &ClusterSpan) -> f32 {
    if span.rtl { span.right } else { span.left }
}

fn glyph_end_edge(span: &ClusterSpan) -> f32 {
    if span.rtl { span.left } else { span.right }
}

fn x_inside_cluster(text: &str, span: &ClusterSpan, start: usize, end: usize, byte: usize) -> f32 {
    let Some(cluster) = text.get(start..end) else {
        return glyph_start_edge(span);
    };
    let prefix = text.get(start..byte).unwrap_or_default();
    let total = cluster.graphemes(true).count().max(1);
    let before = prefix.graphemes(true).count().min(total);
    let fraction = before as f32 / total as f32;
    let width = span.right - span.left;
    if span.rtl {
        span.right - width * fraction
    } else {
        span.left + width * fraction
    }
}

/// Snaps a byte offset to a grapheme boundary in `text` in `O(1)` local time.
pub(crate) fn snap_to_grapheme(text: &str, byte: usize, affinity: Affinity) -> usize {
    let mut byte = byte.min(text.len());
    if byte == 0 || byte == text.len() {
        return byte;
    }
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    if byte == 0 {
        return 0;
    }
    let mut cursor = GraphemeCursor::new(byte, text.len(), true);
    if matches!(cursor.is_boundary(text, 0), Ok(true)) {
        return byte;
    }
    if affinity == Affinity::After {
        cursor
            .next_boundary(text, 0)
            .ok()
            .flatten()
            .unwrap_or(text.len())
    } else {
        cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FontId, ShapedGlyph, TextStyle};
    use std::collections::HashSet;

    fn font() -> FontId {
        FontId(fontdb::ID::dummy())
    }

    fn glyph(start: usize, end: usize, x: f32, width: f32) -> ShapedGlyph {
        ShapedGlyph {
            font: font(),
            glyph_id: 1,
            font_size: 14.0,
            start,
            end,
            x,
            y: -10.0,
            width,
            rtl: false,
            level: 0,
            fake_italic: false,
        }
    }

    fn line(glyphs: Vec<ShapedGlyph>, width: f32) -> ShapedLine {
        ShapedLine {
            style: TextStyle::default(),
            width,
            ascent: 16.0,
            descent: 4.0,
            line_height: 20.0,
            rtl: false,
            glyphs,
        }
    }

    fn abc() -> ShapedLine {
        line(
            vec![
                glyph(0, 1, 0.0, 10.0),
                glyph(1, 2, 10.0, 10.0),
                glyph(2, 3, 20.0, 10.0),
            ],
            30.0,
        )
    }

    fn grapheme_boundaries(text: &str) -> HashSet<usize> {
        let mut boundaries = HashSet::new();
        for (start, grapheme) in text.grapheme_indices(true) {
            boundaries.insert(start);
            boundaries.insert(start + grapheme.len());
        }
        boundaries
    }

    #[test]
    fn hit_test_clamps_to_line_edges() {
        let line = abc();
        assert_eq!(
            line.hit_test("abc", -100.0),
            Hit {
                byte: 0,
                affinity: Affinity::Before
            }
        );
        assert_eq!(
            line.hit_test("abc", 100.0),
            Hit {
                byte: 3,
                affinity: Affinity::After
            }
        );
    }

    #[test]
    fn hit_test_uses_nearest_glyph_edge() {
        let line = abc();
        assert_eq!(line.hit_test("abc", 1.0).byte, 0);
        assert_eq!(line.hit_test("abc", 4.9).byte, 0);
        assert_eq!(line.hit_test("abc", 5.1).byte, 1);
        assert_eq!(line.hit_test("abc", 15.1).byte, 2);
        assert_eq!(line.hit_test("abc", 25.1).byte, 3);
    }

    #[test]
    fn hit_test_is_monotonic() {
        let line = abc();
        let mut previous = 0;
        for step in 0..=100 {
            let hit = line.hit_test("abc", step as f32 * 0.3);
            assert!(hit.byte >= previous, "{hit:?} went backwards");
            previous = hit.byte;
        }
    }

    #[test]
    fn hit_test_never_lands_inside_a_grapheme() {
        let text = "a\u{0301}b";
        let line = line(vec![glyph(0, 3, 0.0, 10.0), glyph(3, 4, 10.0, 10.0)], 20.0);
        let boundaries = grapheme_boundaries(text);
        for step in 0..=100 {
            let hit = line.hit_test(text, step as f32 * 0.2);
            assert!(
                boundaries.contains(&hit.byte),
                "hit {:?} is not a grapheme boundary in {boundaries:?}",
                hit
            );
        }
    }

    #[test]
    fn hit_test_can_land_between_graphemes_inside_a_ligature() {
        let line = line(vec![glyph(0, 2, 0.0, 10.0)], 10.0);
        assert_eq!(line.hit_test("fi", 5.0).byte, 1);
        assert_eq!(line.x_at_byte("fi", 1, Affinity::Before), 5.0);
    }

    #[test]
    fn hit_test_interpolates_across_glyphs_in_one_cluster() {
        let line = line(vec![glyph(0, 2, 0.0, 5.0), glyph(0, 2, 5.0, 5.0)], 10.0);
        assert_eq!(line.hit_test("fi", 5.0).byte, 1);
        assert_eq!(line.x_at_byte("fi", 0, Affinity::Before), 0.0);
        assert_eq!(line.x_at_byte("fi", 1, Affinity::Before), 5.0);
        assert_eq!(line.x_at_byte("fi", 2, Affinity::After), 10.0);
    }

    #[test]
    fn right_to_left_glyph_edges_are_swapped() {
        let mut glyph = glyph(0, 2, 0.0, 10.0);
        glyph.rtl = true;
        glyph.level = 1;
        let line = line(vec![glyph], 10.0);

        assert_eq!(
            line.hit_test("\u{05d0}", 1.0),
            Hit {
                byte: 2,
                affinity: Affinity::After
            }
        );
        assert_eq!(
            line.hit_test("\u{05d0}", 9.0),
            Hit {
                byte: 0,
                affinity: Affinity::Before
            }
        );
        assert_eq!(line.x_at_byte("\u{05d0}", 0, Affinity::Before), 10.0);
        assert_eq!(line.x_at_byte("\u{05d0}", 2, Affinity::After), 0.0);
        assert_eq!(line.hit_test("\u{05d0}", -100.0).byte, 2);
        assert_eq!(line.hit_test("\u{05d0}", 100.0).byte, 0);
    }

    #[test]
    fn x_at_byte_returns_cluster_edges() {
        let line = abc();
        assert_eq!(line.x_at_byte("abc", 0, Affinity::Before), 0.0);
        assert_eq!(line.x_at_byte("abc", 1, Affinity::Before), 10.0);
        assert_eq!(line.x_at_byte("abc", 2, Affinity::After), 20.0);
        assert_eq!(line.x_at_byte("abc", 3, Affinity::After), 30.0);
    }

    #[test]
    fn x_at_byte_interpolates_inside_a_cluster() {
        let text = "a\u{0301}";
        let line = line(vec![glyph(0, text.len(), 0.0, 10.0)], 10.0);
        assert_eq!(line.x_at_byte(text, 1, Affinity::Before), 0.0);
        assert_eq!(line.x_at_byte(text, 1, Affinity::After), 10.0);
    }

    #[test]
    fn cursor_rect_is_centered_and_sized() {
        let line = abc();
        let rect = line
            .cursor_rect("abc", 1, Affinity::Before, 2.0)
            .expect("valid caret");
        assert_eq!(rect, Rect::new(9.0, 0.0, 2.0, 20.0));
        assert_eq!(
            line.cursor_rect("abc", 0, Affinity::Before, 2.0),
            Some(Rect::new(0.0, 0.0, 2.0, 20.0))
        );
    }

    #[test]
    fn empty_line_and_invalid_caret_width_are_handled() {
        let line = line(Vec::new(), 0.0);
        assert_eq!(
            line.hit_test("", 10.0),
            Hit {
                byte: 0,
                affinity: Affinity::Before
            }
        );
        assert_eq!(line.x_at_byte("", 0, Affinity::Before), 0.0);
        assert!(line.cursor_rect("", 0, Affinity::Before, 2.0).is_some());
        assert!(line.cursor_rect("", 0, Affinity::Before, 0.0).is_none());
        assert!(line.cursor_rect("", 1, Affinity::Before, 2.0).is_none());
    }

    #[test]
    fn x_at_byte_handles_large_multi_glyph_clusters_in_linear_time() {
        let count = 2_000usize;
        let text = "ab";
        let mut glyphs = Vec::with_capacity(count + 1);
        for i in 0..count {
            glyphs.push(glyph(0, 1, i as f32 * 0.5, 0.5));
        }
        glyphs.push(glyph(1, 2, 1000.0, 10.0));
        let shaped = line(glyphs, 1010.0);
        assert_eq!(shaped.x_at_byte(text, 0, Affinity::Before), 0.0);
        assert_eq!(shaped.x_at_byte(text, 1, Affinity::Before), 1000.0);
        assert_eq!(shaped.x_at_byte(text, 1, Affinity::After), 1000.0);
        assert_eq!(shaped.x_at_byte(text, 2, Affinity::After), 1010.0);
    }
}
