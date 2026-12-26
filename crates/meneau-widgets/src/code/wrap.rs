//! Lazy soft wrapping. A view keeps a source anchor rather than a document-wide row map.
use super::*;
use meneau_editor::{LineByteOffset, step};

#[derive(Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Pos {
    line: usize,
    byte: usize,
}

/// Independent soft wrap scroll anchor. The document always retains its original line endings.
#[derive(Default, Clone, Copy)]
pub struct WrappedViewport {
    top: Pos,
    preferred: Option<f32>,
    last: Option<RawByteOffset>,
}
struct Flow<'a, F> {
    b: &'a TextBuffer,
    area: CodeArea,
    measure: F,
    head: Pos,
    preview: Option<String>,
    hidden: usize,
}
impl<'a, F: Fn(&str) -> f32> Flow<'a, F> {
    fn new(b: &'a TextBuffer, area: CodeArea, measure: F) -> Self {
        let sel = b.selection().range();
        let composing = !b.preedit().is_empty();
        let at = if composing {
            sel.start
        } else {
            b.selection().focus
        };
        let line = b.offset_to_line(at).unwrap_or_default();
        let mut byte = at.0 - b.line_start(line).unwrap_or_default().0;
        let mut hidden = 0;
        let preview = composing.then(|| {
            let last = b.offset_to_line(sel.end).unwrap_or(line);
            hidden = last - line;
            let prefix = &b.line(line).unwrap_or_default()[..byte];
            let suffix = &b.line(last).unwrap_or_default()
                [sel.end.0 - b.line_start(last).unwrap_or_default().0..];
            let mut text = prefix
                [ceil_boundary(prefix, prefix.len().saturating_sub(area.budget))..]
                .to_owned();
            let (preedit, caret) = composition("", b, area.budget);
            byte = text.len() + caret;
            text.push_str(&preedit);
            text.push_str(&suffix[..floor_boundary(suffix, area.budget)]);
            byte = ceil_boundary(&text, byte);
            text
        });
        Self {
            b,
            area,
            measure,
            head: Pos { line, byte },
            preview,
            hidden,
        }
    }
    fn text(&self, line: usize) -> &str {
        if line == self.head.line
            && let Some(text) = &self.preview
        {
            return text;
        }
        self.b.line(line).unwrap_or_default()
    }
    fn next_line(&self, line: usize) -> usize {
        line + 1
            + if line == self.head.line {
                self.hidden
            } else {
                0
            }
    }
    // Fixed source checkpoints bound jumps to the tail of a very long line.
    fn block(&self, line: &str, byte: usize) -> usize {
        let point = byte.min(line.len().saturating_sub(1));
        let mut start = floor_boundary(line, point / self.area.budget * self.area.budget);
        if start > byte {
            start = floor_boundary(line, byte);
        }
        start
    }
    fn end(&self, p: Pos) -> usize {
        let line = self.text(p.line);
        if p.byte >= line.len() {
            return line.len();
        }
        let budget = self.area.budget;
        let limit = (p.byte / budget * budget).saturating_add(budget);
        let mut end = floor_boundary(line, limit);
        if end <= p.byte {
            end = floor_boundary(line, limit.saturating_add(budget));
            if end <= p.byte {
                end = step(line, RawByteOffset(p.byte), true).map_or(line.len(), |n| n.0);
            }
        }
        if end - p.byte > budget {
            let capped = floor_boundary(line, p.byte.saturating_add(budget));
            if capped > p.byte {
                end = capped;
            } else {
                return step(line, RawByteOffset(p.byte), true).map_or(line.len(), |n| n.0);
            }
        }
        let slice = &line[p.byte..end];
        let width = (self.area.bounds.width - 2.).max(1.);
        let fits = |n| (self.measure)(&slice[..n]) <= width;
        let mut high = ceil_boundary(slice, 128.min(slice.len()));
        let mut low = 0;
        loop {
            let measured = (self.measure)(&slice[..high]);
            if measured > width || !measured.is_finite() {
                // Typing often crosses the edge by just one or two graphemes.
                // Check those prefixes before shaping several unrelated halves.
                // Keep the original search interval if neither prefix fits.
                if high == slice.len() && measured - width <= self.area.height {
                    let mut right = high;
                    for _ in 0..2 {
                        let left = floor_boundary(slice, right - 1);
                        if left <= low {
                            break;
                        }
                        if fits(left) {
                            low = left;
                            high = right;
                            break;
                        }
                        right = left;
                    }
                }
                break;
            }
            if high == slice.len() {
                return end;
            }
            low = high;
            high = ceil_boundary(slice, high.saturating_mul(2).min(slice.len()));
        }
        while high > low + 1 {
            let mid = floor_boundary(slice, low + (high - low) / 2);
            let mid = if mid == low {
                ceil_boundary(slice, low + 1)
            } else {
                mid
            };
            if mid >= high {
                break;
            }
            if fits(mid) {
                low = mid;
            } else {
                high = mid;
            }
        }
        // Avoid splitting a word if a useful whitespace break is nearby.
        // Fall back to a grapheme break for identifiers, CJK and narrow views.
        if low > 0
            && slice[..low].ends_with(|c: char| c.is_ascii_alphanumeric())
            && slice[low..].starts_with(|c: char| c.is_ascii_alphanumeric())
            && let Some(i) = slice[..low].rfind([' ', '\t'])
            && i + 1 >= low - low / 3
            && is_boundary(slice, RawByteOffset(i + 1))
        {
            return p.byte + i + 1;
        }
        p.byte + if low == 0 { high } else { low }
    }
    fn next(&self, p: Pos, end: usize) -> Option<Pos> {
        if end < self.text(p.line).len() {
            Some(Pos {
                line: p.line,
                byte: end,
            })
        } else {
            let line = self.next_line(p.line);
            (line < self.b.line_count()).then_some(Pos { line, byte: 0 })
        }
    }
    fn forward(&self, mut p: Pos, n: usize) -> Pos {
        for _ in 0..n {
            let Some(next) = self.next(p, self.end(p)) else {
                break;
            };
            p = next;
        }
        p
    }
    // Seek within a source checkpoint and collect only as much previous context
    // as needed. Positions at a soft break belong to the following visual row.
    fn back(&self, mut p: Pos, mut rows: usize) -> Pos {
        p.line = p.line.min(self.b.line_count() - 1);
        if p.line > self.head.line && p.line <= self.head.line + self.hidden {
            p = self.head;
        }
        loop {
            let line = self.text(p.line);
            p.byte = p.byte.min(line.len());
            let mut start = self.block(line, p.byte);
            let mut offsets = vec![start];
            while start < p.byte {
                let z = self.end(Pos {
                    line: p.line,
                    byte: start,
                });
                if z > p.byte || z >= line.len() {
                    break;
                }
                offsets.push(z);
                start = z;
            }
            if rows < offsets.len() {
                return Pos {
                    line: p.line,
                    byte: offsets[offsets.len() - rows - 1],
                };
            }
            rows -= offsets.len();
            if offsets[0] != 0 {
                p.byte = offsets[0] - 1;
            } else if p.line == 0 {
                return Pos::default();
            } else {
                p.line -= 1;
                if p.line <= self.head.line + self.hidden && p.line > self.head.line {
                    p.line = self.head.line;
                }
                p.byte = self.text(p.line).len();
            }
        }
    }
    fn at(&self, p: Pos, x: f32, hit: impl FnOnce(&str, f32) -> usize) -> Option<RawByteOffset> {
        let end = self.end(p);
        let t = &self.text(p.line)[p.byte..end];
        let col = hit(t, x.max(0.));
        if !is_boundary(t, RawByteOffset(col)) {
            return None;
        }
        Some(RawByteOffset(self.b.line_start(p.line)?.0 + p.byte + col))
    }
}
impl WrappedViewport {
    /// Follow the active cursor or IME insertion, keeping the existing top if visible.
    pub fn reveal(&mut self, b: &TextBuffer, area: CodeArea, measure: impl Fn(&str) -> f32) {
        let f = Flow::new(b, area, measure);
        self.top = f.back(self.top, 0);
        if self.top > f.head {
            self.top = f.back(f.head, 0);
        } else {
            let mut p = self.top;
            for _ in 0..area.full() {
                if p.line > f.head.line {
                    break;
                }
                let Some(next) = f.next(p, f.end(p)) else {
                    return;
                };
                if next > f.head {
                    return;
                }
                p = next;
            }
            self.top = f.back(f.head, area.full() - 1);
        }
    }
    /// Scroll by visual rows. Do not change the selection.
    pub fn scroll(
        &mut self,
        b: &TextBuffer,
        area: CodeArea,
        rows: isize,
        measure: impl Fn(&str) -> f32,
    ) {
        let f = Flow::new(b, area, measure);
        self.top = if rows < 0 {
            f.back(self.top, rows.unsigned_abs())
        } else {
            let p = f.forward(f.back(self.top, 0), rows as usize);
            let last = f.forward(p, area.full() - 1);
            if f.next(last, f.end(last)).is_none() {
                f.back(last, area.full() - 1)
            } else {
                p
            }
        };
    }
    /// Resolve a pointer with the same shaped width and hit tester used for drawing.
    pub fn hit(
        &self,
        b: &TextBuffer,
        area: CodeArea,
        p: Point,
        measure: impl Fn(&str) -> f32,
        hit: impl FnOnce(&str, f32) -> usize,
    ) -> Option<RawByteOffset> {
        if !b.preedit().is_empty() {
            return None;
        }
        let f = Flow::new(b, area, measure);
        let delta = ((p.y - area.bounds.y) / area.height).floor() as isize;
        let pos = if delta < 0 {
            f.back(self.top, 1)
        } else {
            f.forward(f.back(self.top, 0), (delta as usize).min(area.count()))
        };
        f.at(pos, p.x - area.bounds.x, hit)
    }
    /// Move up or down by a visual row, optionally extending a directional selection.
    pub fn vertical(
        &mut self,
        b: &mut TextBuffer,
        area: CodeArea,
        down: bool,
        extend: bool,
        measure: impl Fn(&str) -> f32,
        hit: impl FnOnce(&str, f32) -> usize,
    ) -> bool {
        if !b.preedit().is_empty() {
            return false;
        }
        let f = Flow::new(b, area, &measure);
        let here = f.back(f.head, 0);
        if self.last != Some(b.selection().focus) {
            self.preferred = None;
        }
        let x = *self
            .preferred
            .get_or_insert_with(|| measure(&f.text(here.line)[here.byte..f.head.byte]));
        let dest = if down {
            f.forward(here, 1)
        } else {
            f.back(here, 1)
        };
        if dest == here {
            return false;
        }
        let Some(mut target) = f.at(dest, x, hit) else {
            return false;
        };
        let end = f.end(dest);
        if end < f.text(dest.line).len()
            && target.0 == b.line_start(dest.line).unwrap_or_default().0 + end
        {
            target = step(b.text(), target, false).unwrap_or(target);
        }
        self.last = Some(target);
        b.select_to(target, extend)
    }
    /// Build only the visible visual rows. The scrollbar is estimated from source
    /// line positions and the fractional byte window within a wrapped line.
    pub fn layout<'a>(
        &self,
        b: &'a TextBuffer,
        area: CodeArea,
        measure: impl Fn(&str) -> f32,
    ) -> CodeLayout<'a> {
        let f = Flow::new(b, area, &measure);
        let first = f.back(self.top, 0);
        let mut p = first;
        let mut rows = Vec::new();
        let mut caret = None;
        let sel = b.selection().range();
        let frac = |pos: Pos| {
            (pos.line as f32 + pos.byte as f32 / f.text(pos.line).len().max(1) as f32)
                / b.line_count() as f32
        };
        let mut bottom = 1.;
        for i in 0..area.count() {
            let end = f.end(p);
            let next = f.next(p, end);
            let active = p <= f.head && next.is_none_or(|n| f.head < n);
            let x = area.bounds.x;
            let y = area.bounds.y + area.height * i as f32;
            let origin = b.line_start(p.line).unwrap_or_default().0 + p.byte;
            let preview = p.line == f.head.line && f.preview.is_some();
            let text = if preview {
                Cow::Owned(f.text(p.line)[p.byte..end].to_owned())
            } else {
                Cow::Borrowed(&b.line(p.line).unwrap_or_default()[p.byte..end])
            };
            if active {
                let cx = x + measure(&text[..f.head.byte - p.byte]);
                caret = Some(Rect::new(
                    cx.min(area.bounds.right() - 1.),
                    y + 2.,
                    1.8,
                    (area.height - 4.).max(1.),
                ));
            }
            let selection = (f.preview.is_none()
                && !sel.is_empty()
                && sel.end.0 > origin
                && (sel.start.0 < origin + text.len()
                    || sel.start.0 == origin + text.len() && end == f.text(p.line).len()))
            .then(|| {
                let a = measure(&text[..sel.start.0.saturating_sub(origin)]);
                let z = measure(&text[..(sel.end.0 - origin).min(text.len())]);
                Rect::new(x + a.min(z), y, (z - a).abs().max(6.), area.height)
            });
            rows.push(CodeRow {
                index: p.line,
                column: LineByteOffset(p.byte),
                origin: (!preview).then_some(RawByteOffset(origin)),
                text,
                rect: Rect::new(x, y, area.bounds.width, area.height),
                selection,
                active,
            });
            let Some(next) = next else {
                bottom = 1.;
                break;
            };
            bottom = frac(next);
            p = next;
        }
        let top = frac(first);
        CodeLayout {
            rows,
            caret,
            scrollbar: (top > 0. || bottom < 1.).then_some((top, (bottom - top).max(0.))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau_editor::{DocumentId, Motion};
    use meneau_kernel::Color;
    fn area() -> CodeArea {
        CodeArea::new(Rect::new(10., 10., 34., 40.), 20.)
    }
    fn width(t: &str) -> f32 {
        t.chars().count() as f32 * 8.
    }
    fn hit(t: &str, x: f32) -> usize {
        (x / 8.).round().min(t.len() as f32) as usize
    }
    #[test]
    fn visual_navigation_preserves_columns_and_selection() {
        let mut b = TextBuffer::new(DocumentId(1), "abcdefghij\r\nklmn".into());
        let mut v = WrappedViewport::default();
        b.select_to(RawByteOffset(3), false);
        for target in [7, 10, 15] {
            assert!(v.vertical(&mut b, area(), true, true, width, hit));
            v.reveal(&b, area(), width);
            assert_eq!(b.selection().focus, RawByteOffset(target));
            assert_eq!(b.selection().anchor, RawByteOffset(3));
            let frame = v.layout(&b, area(), width);
            let caret = frame.caret.unwrap();
            assert_eq!(
                v.hit(&b, area(), Point::new(caret.x, caret.y), width, hit),
                Some(RawByteOffset(target))
            );
        }
        assert_eq!(b.selected(), "defghij\r\nklm");
        assert!(v.vertical(&mut b, area(), false, false, width, hit));
        assert_eq!(b.selection().focus, RawByteOffset(10));
        v.scroll(&b, area(), -50, width);
        assert_eq!(v.layout(&b, area(), width).rows[0].text, "abcd");
    }
    #[test]
    fn a_small_wrap_overflow_probes_only_the_last_two_clusters() {
        let b = TextBuffer::new(DocumentId(1), "你".repeat(32));
        let area = CodeArea::new(Rect::new(0., 0., 302., 80.), 20.);
        let calls = std::cell::Cell::new(0);
        let f = Flow::new(&b, area, |text: &str| {
            calls.set(calls.get() + 1);
            text.chars().count() as f32 * 10.
        });
        assert_eq!(f.end(Pos::default()), 90);
        assert_eq!(calls.get(), 3);
    }
    #[test]
    fn ime_cursor_follows_intermediate_clusters_without_editing() {
        let mut b = TextBuffer::new(DocumentId(2), "abc".into());
        b.select_to(RawByteOffset(1), false);
        let mut v = WrappedViewport::default();
        b.set_preedit_at("你好世界", 4);
        assert_eq!(b.preedit_cursor(), 3);
        let first = v.layout(&b, area(), width).caret.unwrap();
        b.set_preedit("你好世界");
        let last = v.layout(&b, area(), width).caret.unwrap();
        assert!(first.y < last.y);
        b.set_preedit_at("你好世界", 0);
        v.reveal(&b, area(), width);
        let head = v.layout(&b, area(), width).caret.unwrap();
        assert!(head.x < first.x);
        let code = CodeViewport::default();
        let rect = code.layout(&b, area(), width).caret.unwrap();
        assert_eq!(head.x, rect.x);
        assert_eq!(b.text(), "abc");
    }
    #[test]
    fn unicode_breaks_and_ime_never_split_source_clusters() {
        let mut b = TextBuffer::new(DocumentId(2), "abc👨‍👩‍👧d\r\nhello\nz".into());
        let mut v = WrappedViewport::default();
        let a = area().byte_budget(6);
        let l = v.layout(&b, a, width);
        assert_eq!(l.rows[0].text, "abc");
        assert_eq!(l.rows[1].text, "👨‍👩‍👧");
        b.select_to(RawByteOffset(b.line_start(1).unwrap().0 + 2), false);
        b.select_to(RawByteOffset(2), true);
        b.set_preedit("中国人");
        v.reveal(&b, area(), width);
        let l = v.layout(&b, area(), width);
        assert_eq!(l.rows[0].text, "ab中国");
        assert_eq!(l.rows[1].text, "人llo");
        assert_eq!(l.caret.unwrap().x, 18.);
        assert!(
            l.rows
                .iter()
                .all(|r| r.origin.is_none() && r.selection.is_none())
        );
        assert!(v.hit(&b, a, Point::new(11., 20.), width, hit).is_none());
        assert!(!b.is_modified());
    }
    #[test]
    fn tail_seek_and_lexing_do_not_walk_a_megabyte_line() {
        let mut b = TextBuffer::new(DocumentId(3), "x".repeat(1_048_576));
        b.navigate(Motion::Last, false);
        let mut v = WrappedViewport::default();
        let a = area().byte_budget(64);
        let calls = std::cell::Cell::new(0);
        let measure = |t: &str| {
            assert!(t.len() <= 64);
            calls.set(calls.get() + 1);
            width(t)
        };
        v.reveal(&b, a, measure);
        let layout = v.layout(&b, a, measure);
        assert_eq!(layout.rows.len(), 2);
        assert_eq!(layout.rows[0].column, LineByteOffset(1_048_568));
        assert!(layout.caret.is_some() && calls.get() < 400);
        let mut bytes = 0;
        let colors = layout.highlight(&b, a, |s, map| {
            bytes += s.text.len();
            assert!(map.push(&b, s.start..b.byte_len(), Color::WHITE));
        });
        assert_eq!(bytes, 64);
        for r in &layout.rows {
            assert_eq!(
                r.highlighted(&b, &colors, Color::BLACK),
                vec![("xxxx", Color::WHITE)]
            );
        }
    }
    #[test]
    fn lexer_colors_across_soft_breaks_and_ignores_invalid_tokens() {
        let b = TextBuffer::new(DocumentId(7), "// a long note\nlet".into());
        let layout = WrappedViewport::default().layout(&b, area(), width);
        let mut calls = 0;
        let colors = layout.colorize(&b, area(), |s| {
            calls += 1;
            vec![(s, Color::WHITE)]
        });
        assert_eq!(calls, 1);
        assert_eq!(
            layout.rows[1].highlighted(&b, &colors, Color::BLACK),
            vec![(" lon", Color::WHITE)]
        );
        let wrong = layout.colorize(&b, area(), |_| vec![("bad", Color::WHITE)]);
        assert_eq!(
            layout.rows[0].highlighted(&b, &wrong, Color::BLACK),
            vec![("// a", Color::BLACK)]
        );
    }
    #[test]
    fn prefer_a_word_break_but_keep_the_whitespace_selectable() {
        let b = TextBuffer::new(DocumentId(11), "hello world".into());
        let area = CodeArea::new(Rect::new(0., 0., 66., 40.), 20.);
        let v = WrappedViewport::default();
        let l = v.layout(&b, area, width);
        assert_eq!(l.rows[0].text, "hello ");
        assert_eq!(l.rows[1].text, "world");
        assert_eq!(
            v.hit(&b, area, Point::new(0., 21.), width, hit),
            Some(RawByteOffset(6))
        );
    }
    #[test]
    fn scrolling_reconstructs_every_cluster_across_checkpoint_edges() {
        for budget in [1, 3, 7, 11, 64] {
            let text = "x猫👩‍💻a\u{301}🦀y".repeat(6);
            let b = TextBuffer::new(DocumentId(1), text.clone());
            let mut v = WrappedViewport::default();
            let a = CodeArea::new(Rect::new(0., 0., 27., 20.), 20.).byte_budget(budget);
            let mut rebuilt = String::new();
            let mut positions = Vec::new();
            for _ in 0..=text.len() {
                let row = v.layout(&b, a, width).rows.remove(0);
                assert_eq!(row.column.0, rebuilt.len());
                positions.push(row.column);
                rebuilt.push_str(&row.text);
                if rebuilt.len() >= text.len() {
                    break;
                }
                v.scroll(&b, a, 1, width);
            }
            assert_eq!(rebuilt, text);
            for column in positions.into_iter().rev() {
                assert_eq!(v.layout(&b, a, width).rows[0].column, column);
                v.scroll(&b, a, -1, width);
            }
        }
    }
    #[test]
    fn stale_highlights_and_invalid_ranges_are_inert() {
        let mut b = TextBuffer::new(DocumentId(1), "ab猫defgh".into());
        let mut colors = Highlights::new(&b);
        assert!(!colors.push(&b, RawByteOffset(0)..RawByteOffset(3), Color::BLACK));
        assert!(colors.push(&b, RawByteOffset(1)..RawByteOffset(7), Color::WHITE));
        assert!(!colors.push(&b, RawByteOffset(2)..RawByteOffset(8), Color::BLACK));
        let v = WrappedViewport::default();
        let l = v.layout(&b, area(), width);
        assert_eq!(
            l.rows[0].highlighted(&b, &colors, Color::BLACK),
            vec![("a", Color::BLACK), ("b猫d", Color::WHITE)]
        );
        assert_eq!(
            l.rows[1].highlighted(&b, &colors, Color::BLACK),
            vec![("e", Color::WHITE), ("fgh", Color::BLACK)]
        );
        b.insert("!");
        assert_eq!(
            v.layout(&b, area(), width).rows[0].highlighted(&b, &colors, Color::BLACK),
            vec![("!ab猫", Color::BLACK)]
        );
    }
}
