use meneau_core::Size;

use crate::{FontId, TextStyle};

/// Which side of a grapheme boundary a hit or cursor belongs to.
///
/// The affinity matters when a line contains bidirectional runs or when a
/// byte offset sits inside a multi-code-point grapheme. It lets the editor
/// keep a stable caret side while moving through the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Affinity {
    /// The position is before the grapheme that starts at the byte offset.
    Before,
    /// The position is after the grapheme that ends at the byte offset.
    After,
}

/// The result of mapping a horizontal position to a text position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// A byte offset in the original line.
    pub byte: usize,
    /// Which side of the grapheme boundary was hit.
    pub affinity: Affinity,
}

/// One shaped glyph.
///
/// Coordinates are in line-local logical pixels. `x` includes the backend's
/// horizontal offset, and `y` is the top of the glyph relative to the
/// baseline (negative above it). The cluster range refers to the original
/// UTF-8 line, so callers must not map it through expanded tabs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    /// The font selected for this glyph, including fallback fonts.
    pub font: FontId,
    /// The backend glyph identifier inside [`ShapedGlyph::font`].
    pub glyph_id: u16,
    /// The font size used for this glyph, in logical pixels.
    pub font_size: f32,
    /// Start byte of the source cluster, inclusive.
    pub start: usize,
    /// End byte of the source cluster, exclusive.
    pub end: usize,
    /// Left edge of the glyph in line-local logical pixels.
    ///
    /// This is the backend pen position plus its horizontal offset, so the ink
    /// can extend slightly outside the advance box. A right-to-left line is
    /// rebased so that its leftmost pen position is `x = 0` and the right end
    /// of its advance boxes is [`ShapedLine::width`].
    pub x: f32,
    /// Top edge of the glyph relative to the baseline, in logical pixels.
    pub y: f32,
    /// Advance width of the glyph, in logical pixels.
    pub width: f32,
    /// Whether this glyph belongs to a right-to-left run.
    pub rtl: bool,
    /// The Unicode bidirectional embedding level.
    pub level: u8,
    /// Whether the font lacks an italic face and needs synthetic skew during rasterization.
    pub fake_italic: bool,
}

/// An immutable shaped line.
///
/// The line owns its glyphs but not its source text. Keeping the text with
/// the editor avoids duplicating every visible line; geometry queries take
/// the original line as an argument so grapheme snapping can use it.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapedLine {
    /// The style used to shape the line.
    pub style: TextStyle,
    /// Total advance width of the line, in logical pixels.
    ///
    /// This is the backend's advance width, so it is not the inked extent of
    /// the glyphs: a glyph may hang outside its advance box and a soft-wrapped
    /// row leaves trailing whitespace out of its glyph list. Glyph positions
    /// are relative to the line origin and the row's advance boxes span
    /// `0.0..=width`, which is what hit testing, the visual-row cache, and the
    /// renderers rely on.
    pub width: f32,
    /// Distance from the top of the line box to the baseline.
    pub ascent: f32,
    /// Distance from the baseline to the bottom of the line box.
    pub descent: f32,
    /// Height of the line box, in logical pixels.
    pub line_height: f32,
    /// Whether the paragraph direction is right-to-left.
    pub rtl: bool,
    /// Glyphs in visual order.
    pub glyphs: Vec<ShapedGlyph>,
}

impl ShapedLine {
    /// Returns the line box size.
    pub fn size(&self) -> Size {
        Size::new(self.width, self.line_height)
    }

    /// Returns whether the line has no glyphs.
    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }
}
