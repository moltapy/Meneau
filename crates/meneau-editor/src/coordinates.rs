use crate::*;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

macro_rules! offsets{
 ($($name:ident=>$doc:literal),* $(,)?)=>{$(
 #[doc=$doc]
 #[derive(Clone,Copy,Debug,Default,PartialEq,Eq,PartialOrd,Ord,Hash)]
 pub struct $name(pub usize);
 )*}
}
offsets! {
 RawByteOffset=>"Raw UTF-8 offset including CRLF bytes.",
 LfByteOffset=>"UTF-8 byte offset after folding CRLF to LF.",
 LineByteOffset=>"Line-local raw byte offset.",
 GraphemeOffset=>"Extended grapheme cluster boundary index.",
 Utf16Offset=>"UTF-16 code unit boundary.",
}
/// Position in a shaped visual line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualPoint {
    /// Row after wrapping.
    pub visual_line: usize,
    /// Logical pixel distance from the left edge.
    pub x_px: f32,
}
/// Accessible position in a stable text run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct A11yTextPos {
    /// Mounted accessible text run.
    pub run_node: SemanticId,
    /// UTF-8 byte offset in this run.
    pub byte_in_run: usize,
}
/// Offset was outside the window or split a character or CRLF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidBoundary;
/// Check an extended grapheme boundary without allocating a list of offsets.
pub fn is_boundary(text: &str, at: RawByteOffset) -> bool {
    text.is_char_boundary(at.0)
        && GraphemeCursor::new(at.0, text.len(), true).is_boundary(text, 0) == Ok(true)
}
/// Clamp a byte budget to the preceding grapheme boundary, including CRLF.
pub fn floor_boundary(text: &str, offset: usize) -> usize {
    let pos = text.floor_char_boundary(offset.min(text.len()));
    let mut cursor = GraphemeCursor::new(pos, text.len(), true);
    if cursor.is_boundary(text, 0) == Ok(true) {
        pos
    } else {
        cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
    }
}
/// Move a byte offset forward to the next valid grapheme boundary.
pub fn ceil_boundary(text: &str, offset: usize) -> usize {
    let pos = text.ceil_char_boundary(offset.min(text.len()));
    let mut cursor = GraphemeCursor::new(pos, text.len(), true);
    if cursor.is_boundary(text, 0) == Ok(true) {
        pos
    } else {
        cursor
            .next_boundary(text, 0)
            .ok()
            .flatten()
            .unwrap_or(text.len())
    }
}
/// Move to the preceding or following whole grapheme.
pub fn step(
    text: &str,
    at: RawByteOffset,
    forward: bool,
) -> Result<RawByteOffset, InvalidBoundary> {
    if !is_boundary(text, at) {
        return Err(InvalidBoundary);
    }
    let mut cursor = GraphemeCursor::new(at.0, text.len(), true);
    let next = if forward {
        cursor.next_boundary(text, 0)
    } else {
        cursor.prev_boundary(text, 0)
    };
    Ok(RawByteOffset(
        next.map_err(|_| InvalidBoundary)?.unwrap_or(at.0),
    ))
}
/// Coordinate map for one bounded read, including original line endings.
pub struct CrlfProjectionMap<'a> {
    slice: TextSlice<'a>,
    folds: Vec<usize>,
    graphemes: Vec<usize>,
}
impl<'a> CrlfProjectionMap<'a> {
    /// Index a single projection window. LF, UTF-16 and grapheme offsets are local.
    pub fn new(slice: TextSlice<'a>) -> Self {
        let folds = slice.text.match_indices("\r\n").map(|(i, _)| i).collect();
        let mut graphemes: Vec<_> = slice.text.grapheme_indices(true).map(|(i, _)| i).collect();
        graphemes.push(slice.text.len());
        Self {
            slice,
            folds,
            graphemes,
        }
    }
    fn absolute(&self, i: usize) -> Result<RawByteOffset, InvalidBoundary> {
        if !is_boundary(self.slice.text, RawByteOffset(i)) {
            return Err(InvalidBoundary);
        }
        self.slice
            .start
            .0
            .checked_add(i)
            .map(RawByteOffset)
            .ok_or(InvalidBoundary)
    }
    fn local(&self, raw: RawByteOffset) -> Result<usize, InvalidBoundary> {
        let i = raw
            .0
            .checked_sub(self.slice.start.0)
            .ok_or(InvalidBoundary)?;
        self.absolute(i)?;
        Ok(i)
    }
    /// Fold raw CRLF pairs without admitting their interior.
    pub fn raw_to_lf(&self, raw: RawByteOffset) -> Result<LfByteOffset, InvalidBoundary> {
        let i = self.local(raw)?;
        Ok(LfByteOffset(i - self.folds.partition_point(|&cr| cr < i)))
    }
    /// Expand LF to the original raw document coordinate.
    pub fn lf_to_raw(&self, lf: LfByteOffset) -> Result<RawByteOffset, InvalidBoundary> {
        let mut i = lf.0;
        for &cr in &self.folds {
            if cr >= i {
                break;
            }
            i = i.checked_add(1).ok_or(InvalidBoundary)?
        }
        self.absolute(i)
    }
    /// Resolve a complete grapheme.
    pub fn grapheme_to_raw(&self, g: GraphemeOffset) -> Result<RawByteOffset, InvalidBoundary> {
        self.absolute(*self.graphemes.get(g.0).ok_or(InvalidBoundary)?)
    }
    /// Convert an absolute boundary to a local grapheme.
    pub fn raw_to_grapheme(&self, raw: RawByteOffset) -> Result<GraphemeOffset, InvalidBoundary> {
        self.graphemes
            .binary_search(&self.local(raw)?)
            .map(GraphemeOffset)
            .map_err(|_| InvalidBoundary)
    }
    /// Count UTF-16 units in original text.
    pub fn raw_to_utf16(&self, raw: RawByteOffset) -> Result<Utf16Offset, InvalidBoundary> {
        Ok(Utf16Offset(
            self.slice.text[..self.local(raw)?].encode_utf16().count(),
        ))
    }
    /// Reject surrogate interiors and partial graphemes.
    pub fn utf16_to_raw(&self, u: Utf16Offset) -> Result<RawByteOffset, InvalidBoundary> {
        let mut count = 0;
        for (i, ch) in self.slice.text.char_indices() {
            if count == u.0 {
                return self.absolute(i);
            }
            count += ch.len_utf16();
        }
        if count == u.0 {
            return self.absolute(self.slice.text.len());
        }
        Err(InvalidBoundary)
    }
    /// Translate AccessKit character indices to byte positions using this run's graphemes.
    pub fn accessible(
        &self,
        run_node: SemanticId,
        index: GraphemeOffset,
    ) -> Result<A11yTextPos, InvalidBoundary> {
        let byte_in_run = self.local(self.grapheme_to_raw(index)?)?;
        Ok(A11yTextPos {
            run_node,
            byte_in_run,
        })
    }
    /// Reject a position from a different run.
    pub fn from_accessible(
        &self,
        run: SemanticId,
        p: A11yTextPos,
    ) -> Result<RawByteOffset, InvalidBoundary> {
        if p.run_node != run {
            return Err(InvalidBoundary);
        }
        self.absolute(p.byte_in_run)
    }
    /// Use actual glyph boundary positions supplied by the shaper, including RTL order.
    pub fn hit(
        &self,
        row: usize,
        positions: &[f32],
        point: VisualPoint,
    ) -> Result<RawByteOffset, InvalidBoundary> {
        if point.visual_line != row
            || positions.len() != self.graphemes.len()
            || !point.x_px.is_finite()
            || positions.iter().any(|x| !x.is_finite())
        {
            return Err(InvalidBoundary);
        }
        let (i, _) = positions
            .iter()
            .enumerate()
            .min_by(|(_, x), (_, y)| {
                (**x - point.x_px)
                    .abs()
                    .total_cmp(&(**y - point.x_px).abs())
            })
            .ok_or(InvalidBoundary)?;
        self.grapheme_to_raw(GraphemeOffset(i))
    }
}
