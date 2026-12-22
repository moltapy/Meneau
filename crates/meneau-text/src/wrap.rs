use std::ops::Range;

use meneau_core::Rect;

use crate::{Affinity, Hit, ShapedLine, TextEngine, TextError, TextStyle};

/// A backend that can wrap one logical line to a width.
///
/// This is deliberately separate from [`TextEngine`]. A backend may shape a
/// line without knowing how an editor lays out its viewport, and an editor may
/// use a backend that has no wrapping support. The editor still owns the
/// whole-buffer mapping, folding, virtual-line cache, and the decision to wrap
/// only lines that are visible or near the viewport.
///
/// `meneau-text` rejects line endings here: callers pass one logical line, not
/// a document or paragraph containing `\n`/`\r`.
pub trait WrapEngine: TextEngine {
    /// Shapes one logical line and wraps it to `width`.
    ///
    /// `width` is a finite, positive logical-pixel width. Wrapping uses word
    /// boundaries and falls back to grapheme boundaries for an unbreakable
    /// word. A single grapheme wider than `width` can still overflow its row;
    /// silently splitting it would violate grapheme safety.
    ///
    /// The returned rows cover the source text with absolute UTF-8 byte
    /// ranges. A byte offset that is a visual-row boundary belongs to the
    /// following row, except the end of the text, which belongs to the final
    /// row. Whitespace can be dropped at a wrap boundary by the shaper; it is
    /// still included in the row range so editing offsets remain stable.
    fn shape_wrapped_line(
        &mut self,
        text: &str,
        style: &TextStyle,
        width: f32,
    ) -> Result<WrappedLine, TextError>;
}

/// One visual row produced by wrapping a logical line.
#[derive(Clone, Debug, PartialEq)]
pub struct WrappedRow {
    /// Absolute byte range in the original logical line.
    ///
    /// The range is contiguous and includes whitespace dropped at the wrap
    /// boundary. It is always on UTF-8 character boundaries.
    pub range: Range<usize>,
    /// Top of the row box, relative to the wrapped block.
    pub top: f32,
    /// The shaped row. Glyph byte ranges are rebased to this row's `range`.
    pub line: ShapedLine,
}

impl WrappedRow {
    /// Returns the bottom edge of the row box.
    pub fn bottom(&self) -> f32 {
        self.top + self.line.line_height
    }

    /// Returns the row height.
    pub fn height(&self) -> f32 {
        self.line.line_height
    }
}

/// A logical line split into visual rows.
///
/// The block does not own its source text. Keep the original line next to the
/// block and pass it to [`WrappedLine::hit_test`] and
/// [`WrappedLine::cursor_rect`], just as with [`ShapedLine`].
#[derive(Clone, Debug, PartialEq)]
pub struct WrappedLine {
    /// Width of the widest visual row, in logical pixels.
    pub width: f32,
    /// Sum of the visual row heights, in logical pixels.
    pub height: f32,
    /// Rows in top-to-bottom order.
    pub rows: Vec<WrappedRow>,
}

impl WrappedLine {
    /// Returns the row containing `y`, measured from the block top.
    ///
    /// The vertical range is half-open, matching layout and hit-testing rules.
    /// A position exactly on a row boundary belongs to the following row;
    /// `y == height` is outside the block.
    pub fn row_at_y(&self, y: f32) -> Option<usize> {
        if !y.is_finite() || y < 0.0 || y >= self.height {
            return None;
        }
        self.rows
            .iter()
            .position(|row| y >= row.top && y < row.bottom())
    }

    /// Returns the row containing an absolute byte offset.
    ///
    /// A boundary between rows belongs to the following row. The end of the
    /// text belongs to the final row. Returns `None` for an offset past the
    /// end of the text.
    pub fn row_at_byte(&self, byte: usize) -> Option<usize> {
        let last = self.rows.len().checked_sub(1)?;
        if byte > self.rows[last].range.end {
            return None;
        }
        self.rows.iter().enumerate().position(|(index, row)| {
            byte >= row.range.start
                && (byte < row.range.end || (index == last && byte == row.range.end))
        })
    }

    /// Maps a point to an absolute byte offset in the original logical line.
    ///
    /// `x` is row-local and is clamped to the row's horizontal extent. `y` is
    /// measured from the block top. Returns `None` when `y` is outside the
    /// block or when `text` does not match the ranges used to build it.
    pub fn hit_test(&self, text: &str, x: f32, y: f32) -> Option<WrappedHit> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let index = self.row_at_y(y)?;
        let row = self.rows.get(index)?;
        let local_text = text.get(row.range.clone())?;
        let hit = row.line.hit_test(local_text, x);
        Some(WrappedHit {
            row: index,
            hit: Hit {
                byte: row.range.start.saturating_add(hit.byte),
                affinity: hit.affinity,
            },
        })
    }

    /// Returns the row index for a byte offset, respecting boundary affinity.
    ///
    /// With [`Affinity::After`], a boundary between two rows stays at the end
    /// of the preceding non-empty row instead of jumping to the start of the
    /// following row.
    pub fn row_at_byte_with_affinity(&self, byte: usize, affinity: Affinity) -> Option<usize> {
        let last = self.rows.len().checked_sub(1)?;
        if byte > self.rows[last].range.end {
            return None;
        }
        if affinity == Affinity::After
            && let Some(index) = self
                .rows
                .iter()
                .position(|row| byte == row.range.end && row.range.end > row.range.start)
        {
            return Some(index);
        }
        self.row_at_byte(byte)
    }

    /// Returns a caret rectangle at an absolute byte offset.
    ///
    /// The rectangle is relative to the block's top-left corner. With
    /// [`Affinity::Before`], a byte at a row boundary is drawn at the start of
    /// the following row; with [`Affinity::After`], it stays at the end of the
    /// preceding non-empty row. Returns `None` for an out-of-range byte,
    /// mismatched text, or a non-positive/non-finite caret width.
    pub fn cursor_rect(
        &self,
        text: &str,
        byte: usize,
        affinity: Affinity,
        cursor_width: f32,
    ) -> Option<Rect> {
        let index = self.row_at_byte_with_affinity(byte, affinity)?;
        let row = self.rows.get(index)?;
        let local_text = text.get(row.range.clone())?;
        let local_byte = byte.saturating_sub(row.range.start);
        let caret = row
            .line
            .cursor_rect(local_text, local_byte, affinity, cursor_width)?;
        Some(Rect::new(
            caret.x,
            row.top + caret.y,
            caret.width,
            caret.height,
        ))
    }

    /// Returns the text slice for a row.
    ///
    /// Returns `None` when `row` is out of range or `text` does not match the
    /// ranges used to build this block.
    pub fn row_text<'a>(&self, text: &'a str, row: usize) -> Option<&'a str> {
        text.get(self.rows.get(row)?.range.clone())
    }
}

/// The result of hitting a wrapped block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrappedHit {
    /// Index of the visual row that was hit.
    pub row: usize,
    /// Absolute byte offset and affinity in the original logical line.
    pub hit: Hit,
}
