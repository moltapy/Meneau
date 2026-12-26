//! Revision-checked color ranges shared by wrapped and unwrapped rows.
use super::*;
use meneau_editor::{DocumentId, Revision, TextSlice};
use meneau_kernel::Color;
use std::ops::Range;

/// Sparse syntax data in source order, independent of wrapping and scroll position.
pub struct Highlights {
    document: DocumentId,
    revision: Revision,
    spans: Vec<(Range<RawByteOffset>, Color)>,
}
impl Highlights {
    /// Start collecting ranges against a single snapshot.
    pub fn new(source: &impl DocumentSnapshot) -> Self {
        Self {
            document: source.document_id(),
            revision: source.revision(),
            spans: Vec::new(),
        }
    }
    /// Append one nonempty, non-overlapping range. Reject stale results or ranges
    /// that split a grapheme. Adjacent ranges sharing a color are coalesced.
    pub fn push(
        &mut self,
        source: &impl DocumentSnapshot,
        range: Range<RawByteOffset>,
        color: Color,
    ) -> bool {
        if !self.matches(source) || range.start >= range.end || source.read(range.clone()).is_none()
        {
            return false;
        }
        if let Some((last, c)) = self.spans.last_mut() {
            if last.end > range.start {
                return false;
            }
            if last.end == range.start && *c == color {
                last.end = range.end;
                return true;
            }
        }
        self.spans.push((range, color));
        true
    }
    fn matches(&self, source: &impl DocumentSnapshot) -> bool {
        source.document_id() == self.document && source.revision() == self.revision
    }
}
impl CodeLayout<'_> {
    /// Adapt a simple lexer that returns consecutive text fragments and colors.
    /// Tokens must partition the input in order. Unmatched bytes retain the default color.
    pub fn colorize(
        &self,
        b: &TextBuffer,
        area: CodeArea,
        mut lex: impl for<'t> FnMut(&'t str) -> Vec<(&'t str, Color)>,
    ) -> Highlights {
        self.highlight(b, area, |slice, map| {
            let mut remaining = slice.text;
            let mut start = slice.start;
            for (token, color) in lex(slice.text) {
                let Some(rest) = remaining.strip_prefix(token) else {
                    break;
                };
                let end = RawByteOffset(start.0 + token.len());
                map.push(b, start..end, color);
                remaining = rest;
                start = end;
            }
        })
    }
    /// Visit each visible source window once, including context on both sides of
    /// soft breaks. Never pass a transient IME replacement to a source lexer.
    pub fn highlight(
        &self,
        b: &TextBuffer,
        area: CodeArea,
        mut lex: impl FnMut(TextSlice<'_>, &mut Highlights),
    ) -> Highlights {
        let mut colors = Highlights::new(b);
        let mut until = 0;
        for row in &self.rows {
            let Some(origin) = row.origin else {
                continue;
            };
            if row.text.is_empty() {
                continue;
            }
            let Some(line) = b.line(row.index) else {
                continue;
            };
            let base = origin.0 - row.column.0;
            let mut pos = row.column.0 / area.budget * area.budget;
            let end = row.column.0 + row.text.len();
            while pos < end {
                let a = floor_boundary(line, pos);
                pos = pos.saturating_add(area.budget);
                let z = floor_boundary(line, pos);
                if base + z <= until || a == z {
                    continue;
                }
                until = base + z;
                lex(
                    TextSlice {
                        start: RawByteOffset(base + a),
                        text: &line[a..z],
                    },
                    &mut colors,
                );
            }
        }
        colors
    }
}
impl CodeRow<'_> {
    /// Clip sorted spans to this row and supply the default foreground in gaps.
    /// A stale map or an IME overlay falls back to the original unstyled text.
    pub fn highlighted(
        &self,
        b: &impl DocumentSnapshot,
        colors: &Highlights,
        default: Color,
    ) -> Vec<(&str, Color)> {
        let text = self.text.as_ref();
        let Some(origin) = self.origin.filter(|_| colors.matches(b)) else {
            return vec![(text, default)];
        };
        let mut result = Vec::new();
        let mut offset = 0;
        let first = colors.spans.partition_point(|(r, _)| r.end <= origin);
        for (span, color) in &colors.spans[first..] {
            let start = span.start.0.saturating_sub(origin.0);
            if start >= text.len() {
                break;
            }
            let end = (span.end.0 - origin.0).min(text.len());
            let Some(token) = text.get(start..end) else {
                return vec![(text, default)];
            };
            if start > offset {
                result.push((&text[offset..start], default));
            }
            result.push((token, *color));
            offset = end;
        }
        if offset < text.len() {
            result.push((&text[offset..], default));
        }
        result
    }
}
