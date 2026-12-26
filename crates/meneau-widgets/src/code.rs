//! View-local editing geometry. The source buffer, history and syntax policy stay external.
use meneau_editor::{
    DocumentSnapshot, RawByteOffset, TextBuffer, ceil_boundary, floor_boundary, is_boundary,
};
use meneau_kernel::{Point, Rect};
use std::borrow::Cow;
mod wrap;
pub use wrap::WrappedViewport;
mod syntax;
pub use syntax::*;

/// Geometry of a code surface. Bounds exclude the line-number gutter.
#[derive(Clone, Copy, Debug)]
pub struct CodeArea {
    bounds: Rect,
    height: f32,
    budget: usize,
}
impl CodeArea {
    /// Use a 4096-byte shaping budget for each visible line.
    pub fn new(bounds: Rect, line_height: f32) -> Self {
        Self {
            bounds,
            height: line_height.max(1.),
            budget: 4096,
        }
    }
    /// Limit the number of source bytes passed to the shaper per line.
    pub fn byte_budget(mut self, bytes: usize) -> Self {
        self.budget = bytes.max(1);
        self
    }
    fn count(self) -> usize {
        (self.bounds.height / self.height).ceil().max(1.) as usize
    }
    fn full(self) -> usize {
        (self.bounds.height / self.height).floor().max(1.) as usize
    }
}
/// An independent scroll position for one view of a document.
#[derive(Default, Clone, Copy, Debug)]
pub struct CodeViewport {
    /// First visible logical line.
    pub first: usize,
    column: usize,
    left: f32,
}
/// A single visible code line with local geometry.
pub struct CodeRow<'a> {
    /// Zero-based source line for stable identity.
    pub index: usize,
    /// Logical byte column in the displayed line, also distinguishing continuations.
    pub column: meneau_editor::LineByteOffset,
    /// Source byte origin. A transient composition has no exact source mapping.
    pub origin: Option<RawByteOffset>,
    /// Text within the horizontal byte window, including transient composition.
    pub text: Cow<'a, str>,
    /// Bounds in editor coordinates.
    pub rect: Rect,
    /// Selection behind this row in editor coordinates.
    pub selection: Option<Rect>,
    /// Whether the active cursor is on this line.
    pub active: bool,
}
/// A read-only projection for one frame.
pub struct CodeLayout<'a> {
    /// Visible rows, including partially visible rows.
    pub rows: Vec<CodeRow<'a>>,
    /// Local caret rectangle suitable for the kernel.
    pub caret: Option<Rect>,
    /// Relative scrollbar offset and extent in the unit interval.
    pub scrollbar: Option<(f32, f32)>,
}
// Retain a grapheme-aligned window around the IME caret, including when the
// user moves back into a long composition to select a different candidate.
fn composition(prefix: &str, b: &TextBuffer, limit: usize) -> (String, usize) {
    let text = b.preedit();
    let cursor = b.preedit_cursor();
    let start = ceil_boundary(text, cursor.saturating_sub(limit));
    let end = floor_boundary(text, start.saturating_add(limit).min(text.len()));
    let mut s = prefix[..floor_boundary(prefix, limit - (end - start))].to_owned();
    let caret = s.len() + cursor - start;
    s.push_str(&text[start..end].replace(['\r', '\n'], " "));
    (s, caret)
}
impl CodeViewport {
    /// Move vertically, keeping the last page filled.
    pub fn scroll(&mut self, b: &TextBuffer, area: CodeArea, lines: isize) {
        self.first = self
            .first
            .saturating_add_signed(lines)
            .min(b.line_count().saturating_sub(area.full()));
    }
    /// Follow the active end with bounded horizontal measurement. The composition
    /// replaces the selected range visually and never alters the source.
    pub fn reveal(&mut self, b: &TextBuffer, area: CodeArea, measure: impl Fn(&str) -> f32) {
        let head = if b.preedit().is_empty() {
            b.selection().focus
        } else {
            b.selection().range().start
        };
        let i = b.offset_to_line(head).unwrap_or_default();
        self.first = self.first.min(i).max((i + 1).saturating_sub(area.full()));
        let line = b.line(i).unwrap_or_default();
        let col = head.0 - b.line_start(i).unwrap_or_default().0;
        let visible = col.saturating_add(b.preedit().len());
        if col < self.column || visible > self.column.saturating_add(area.budget) {
            self.column = if visible <= area.budget {
                0
            } else {
                floor_boundary(line, col.saturating_sub(area.budget / 2))
            };
            self.left = 0.;
        }
        let mut start = floor_boundary(line, self.column);
        if visible.saturating_sub(start) > area.budget {
            start = ceil_boundary(line, visible.saturating_sub(area.budget).min(col));
            self.column = start;
            self.left = 0.;
        }
        let prefix = &line[start..col];
        let x = if b.preedit().is_empty() {
            measure(prefix)
        } else {
            let (display, caret) = composition(prefix, b, area.budget);
            measure(&display[..caret])
        };
        self.left = self
            .left
            .min(x)
            .max(x - (area.bounds.width - 16.).max(0.))
            .max(0.);
    }
    /// Resolve a pointer in the text viewport, including drag positions outside
    /// its bounds. An active preedit must be committed or cancelled first.
    pub fn hit(
        &self,
        b: &TextBuffer,
        area: CodeArea,
        p: Point,
        hit: impl FnOnce(&str, f32) -> usize,
    ) -> Option<RawByteOffset> {
        if !b.preedit().is_empty() {
            return None;
        }
        let row = ((p.y - area.bounds.y) / area.height).floor() as isize;
        let i = self
            .first
            .saturating_add_signed(row)
            .min(b.line_count().saturating_sub(1));
        let line = b.line(i)?;
        let start = floor_boundary(line, self.column);
        let part = &line[start..];
        let part = &part[..floor_boundary(part, area.budget)];
        let x = p.x - area.bounds.x + self.left;
        let byte = if p.x < area.bounds.x { 0 } else { hit(part, x) };
        if !is_boundary(part, RawByteOffset(byte)) {
            return None;
        }
        Some(RawByteOffset(b.line_start(i)?.0 + start + byte))
    }
    /// Compute only visible lines. Composition can replace a selection spanning
    /// multiple source rows. Native preedit is displayed on a single logical line.
    pub fn layout<'a>(
        &self,
        b: &'a TextBuffer,
        area: CodeArea,
        measure: impl Fn(&str) -> f32,
    ) -> CodeLayout<'a> {
        let sel = b.selection().range();
        let composing = !b.preedit().is_empty();
        let active = if composing {
            b.offset_to_line(sel.start).unwrap_or_default()
        } else {
            b.row()
        };
        let last = if composing {
            b.offset_to_line(sel.end).unwrap_or(active)
        } else {
            active
        };
        let hidden = last - active;
        let count = b.line_count() - hidden;
        let first = self.first.min(count.saturating_sub(1));
        let mut caret = None;
        let mut rows = Vec::new();
        for visual in first..first.saturating_add(area.count()).min(count) {
            let i = if visual > active {
                visual + hidden
            } else {
                visual
            };
            let Some(line) = b.line(i) else { continue };
            let offset = b.line_start(i).unwrap_or_default().0;
            let y = area.bounds.y + (visual - first) as f32 * area.height;
            let x = area.bounds.x - self.left;
            let rect = Rect::new(x, y, area.bounds.width + self.left, area.height);
            let start = floor_boundary(line, self.column);
            let mut head = b.selection().focus.0.checked_sub(offset + start);
            let mut text = Cow::Borrowed(&line[start..]);
            if composing && i == active {
                let before = sel.start.0 - offset;
                let end_line = b.line(last).unwrap_or_default();
                let after = sel.end.0 - b.line_start(last).unwrap_or_default().0;
                let (mut display, caret) =
                    composition(&line[start.min(before)..before], b, area.budget);
                head = Some(caret);
                let suffix = &end_line[after..];
                display.push_str(
                    &suffix[..floor_boundary(suffix, area.budget.saturating_sub(display.len()))],
                );
                text = Cow::Owned(display);
            }
            let end = floor_boundary(&text, area.budget);
            match &mut text {
                Cow::Owned(s) => s.truncate(end),
                Cow::Borrowed(s) => *s = &s[..end],
            }
            if active == i
                && let Some(prefix) = head.and_then(|h| text.get(..h))
            {
                let cx = x + measure(prefix);
                if cx >= area.bounds.x - 1. && cx <= area.bounds.right() {
                    caret = Some(Rect::new(cx, y + 2., 1.8, (area.height - 4.).max(1.)));
                }
            }
            let origin = offset + start;
            let selection = (!composing
                && !sel.is_empty()
                && sel.start.0 <= origin + end
                && sel.end.0 > origin)
                .then(|| {
                    let a = measure(&text[..sel.start.0.saturating_sub(origin).min(end)]);
                    let z = measure(&text[..(sel.end.0 - origin).min(end)]);
                    Rect::new(x + a.min(z), y, (z - a).abs().max(6.), area.height)
                });
            rows.push(CodeRow {
                index: i,
                column: meneau_editor::LineByteOffset(start),
                origin: (!(composing && i == active)).then_some(RawByteOffset(origin)),
                text,
                rect,
                selection,
                active: i == active,
            });
        }
        CodeLayout {
            rows,
            caret,
            scrollbar: (count > area.count()).then(|| {
                (
                    first as f32 / count as f32,
                    area.count() as f32 / count as f32,
                )
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau_editor::{DocumentId, Motion};
    fn width(t: &str) -> f32 {
        t.chars().count() as f32 * 8.
    }
    #[test]
    fn ime_replaces_reversed_multiline_selection_without_editing_document() {
        let mut b = TextBuffer::new(DocumentId(1), "ab\r\ncd\r\nef".into());
        b.select_to(RawByteOffset(5), false);
        b.select_to(RawByteOffset(1), true);
        b.set_preedit("猫");
        let mut view = CodeViewport::default();
        let area = CodeArea::new(Rect::new(20., 4., 240., 60.), 20.);
        view.reveal(&b, area, width);
        let l = view.layout(&b, area, width);
        assert_eq!(l.rows.len(), 2);
        assert_eq!(l.rows[0].text, "a猫d");
        assert_eq!(l.rows[1].text, "ef");
        assert!(l.rows[0].selection.is_none());
        assert_eq!(l.caret.unwrap().x, 36.);
        assert!(view.hit(&b, area, Point::new(36., 5.), |_, _| 0).is_none());
        assert_eq!(b.text(), "ab\r\ncd\r\nef");
        b.set_preedit("");
        let l = view.layout(&b, area, width);
        assert_eq!(l.rows[0].selection.unwrap().x, 28.);
        assert_eq!(l.rows[1].selection.unwrap().width, 8.);
        let at = view
            .hit(&b, area, Point::new(28., 30.), |_, x| (x / 8.) as usize)
            .unwrap();
        assert_eq!(at, RawByteOffset(5));
    }
    #[test]
    fn byte_budget_does_not_bisect_a_cluster_or_hide_an_entire_row() {
        let mut b = TextBuffer::new(DocumentId(1), "a👨‍👩‍👧b\nlast".into());
        assert_eq!(b.line_prefix(0, 11).unwrap().text, "a");
        let mut view = CodeViewport::default();
        let area = CodeArea::new(Rect::new(10., 0., 100., 20.), 20.).byte_budget(11);
        assert_eq!(view.layout(&b, area, width).rows[0].text, "a");
        b.navigate(Motion::End, false);
        view.reveal(&b, area, |t| {
            assert!(t.len() <= 11);
            width(t)
        });
        assert!(view.layout(&b, area, width).caret.is_some());
        assert_eq!(view.layout(&b, area, width).rows[0].text, "b");
        view.scroll(&b, area, 100);
        assert_eq!(view.first, 1);
    }
    #[test]
    fn long_line_limits_shaping_and_round_trips_pointer_coordinates() {
        let mut b = TextBuffer::new(DocumentId(1), "a".repeat(1_048_576));
        b.navigate(Motion::Last, false);
        let mut view = CodeViewport::default();
        let area = CodeArea::new(Rect::new(50., 0., 200., 80.), 20.).byte_budget(120);
        let measure = |t: &str| {
            assert!(t.len() <= 120);
            width(t)
        };
        view.reveal(&b, area, measure);
        let layout = view.layout(&b, area, measure);
        let caret = layout.caret.unwrap();
        let at = view.hit(&b, area, Point::new(caret.x, caret.y), |_, x| {
            (x / 8.) as usize
        });
        assert_eq!(at, Some(b.byte_len()));
        assert!(caret.x < 250.);
        b.set_preedit(&"汉".repeat(1000));
        view.reveal(&b, area, measure);
        let rendered = view.layout(&b, area, measure);
        assert_eq!(rendered.rows[0].text.len(), 120);
        assert!(rendered.caret.is_some());
    }
}
