//! Form field layout using the host's text measurement function.
use meneau_editor::{RawByteOffset, TextBuffer};
use meneau_kernel::{Color, NodeDesc, Point, Rect, TextRunMetrics, Typography, WidgetKind};
use meneau_view::{Node, ViewBuilder};
use std::sync::Arc;

/// A controlled single-line input or wrapped text area. The document stays with the caller.
pub struct TextArea<'a> {
    name: Option<&'a str>,
    buffer: &'a TextBuffer,
    bounds: Rect,
    line: f32,
    wrap: bool,
    ty: Typography,
    ink: Option<Color>,
    selection: Color,
}
/// Visible source range and position of one row.
pub struct FieldRow {
    /// Start in the projected string including preedit.
    pub start: RawByteOffset,
    /// Single line of visible text.
    pub text: String,
    /// Position relative to the field.
    pub rect: Rect,
    /// Selection relative to this row.
    pub selection: Option<Rect>,
}
/// Application-rebuildable geometry, independent of the platform.
pub struct FieldLayout {
    /// Local caret for Kernel::set_caret or the host IME adapter.
    pub caret: Option<Rect>,
    /// Visible rows only.
    pub rows: Vec<FieldRow>,
    runs: Vec<Arc<TextRunMetrics>>,
    value: Arc<str>,
    width: f32,
    height: f32,
    line: f32,
}
impl FieldLayout {
    /// Hit testing uses the same row and shaping policy as drawing.
    /// Commit or cancel the IME overlay before mapping back to the document.
    pub fn hit(&self, p: Point, hit: impl Fn(&str, f32) -> RawByteOffset) -> Option<RawByteOffset> {
        let row = self
            .rows
            .get(((p.y / self.line) as usize).min(self.rows.len().saturating_sub(1)))?;
        let local = hit(&row.text, p.x - row.rect.x);
        meneau_editor::is_boundary(&row.text, local).then_some(RawByteOffset(row.start.0 + local.0))
    }
    /// Logical clipping rectangle relative to the field.
    pub fn clip(&self) -> Rect {
        Rect::new(0., 0., self.width, self.height)
    }
}
impl<'a> TextArea<'a> {
    /// Create a wrapping field with an explicit viewport and logical line height.
    pub fn new(buffer: &'a TextBuffer, bounds: Rect, line: f32) -> Self {
        Self {
            name: None,
            buffer,
            bounds,
            line: line.max(1.),
            wrap: true,
            ty: Typography::default(),
            ink: None,
            selection: Color::rgba(60, 130, 230, 70),
        }
    }
    /// Persistent accessible name independent of the editable contents.
    pub fn named(mut self, name: &'a str) -> Self {
        self.name = Some(name);
        self
    }
    /// Disable wrapping and follow the caret horizontally.
    pub fn single_line(mut self) -> Self {
        self.wrap = false;
        self
    }
    /// Font settings used by the supplied measure function.
    pub fn typography(mut self, ty: Typography) -> Self {
        self.ty = ty;
        self
    }
    /// Set text and selection colors for a transparent field on a custom surface.
    /// By default the field paints the current theme’s panel and text together.
    pub fn colors(mut self, ink: Color, selection: Color) -> Self {
        self.ink = Some(ink);
        self.selection = selection;
        self
    }
    /// Measure grapheme-safe rows and follow the active end of the selection.
    pub fn layout(&self, measure: impl Fn(&str) -> f32) -> FieldLayout {
        let b = self.buffer;
        let text = b.displayed();
        let sel = b.selection().range();
        let focus = if b.preedit().is_empty() {
            b.selection().focus.0
        } else {
            sel.start.0 + b.preedit_cursor()
        };
        let w = self.bounds.width.max(1.);
        let h = self.bounds.height.max(1.);
        let mut ranges = vec![];
        // Reuse the advances measured for wrapping when publishing character geometry.
        let mut advances = vec![];
        let mut start = 0;
        for line in text.split('\n') {
            let part = line.strip_suffix('\r').unwrap_or(line);
            let end = start + part.len();
            if self.wrap {
                let mut cut = start;
                let mut pen = start;
                while pen < end {
                    let Ok(next) = meneau_editor::step(&text, RawByteOffset(pen), true) else {
                        break;
                    };
                    if next.0 <= pen || next.0 > end {
                        break;
                    }
                    let mut right = measure(&text[cut..next.0]);
                    if pen > cut && right > w {
                        ranges.push(cut..pen);
                        cut = pen;
                        right = measure(&text[cut..next.0]);
                    }
                    advances.push((next.0, right));
                    pen = next.0;
                }
                ranges.push(cut..end);
            } else {
                ranges.push(start..end);
                break;
            }
            start += line.len() + 1;
        }
        let current = ranges
            .partition_point(|r| r.start <= focus)
            .saturating_sub(1);
        let count = ((h / self.line).floor() as usize).max(1);
        let first = (current + 1).saturating_sub(count);
        let last = first.saturating_add(count - 1).min(ranges.len() - 1);
        let mut out = FieldLayout {
            value: text[ranges[first].start..ranges[last].end].into(),
            rows: vec![],
            runs: vec![],
            caret: None,
            width: w,
            height: h,
            line: self.line,
        };
        let mut advances = advances
            .into_iter()
            .skip_while(|(end, _)| *end <= ranges[first].start);
        for (i, r) in ranges.iter().enumerate().skip(first).take(count) {
            let y = (i - first) as f32 * self.line;
            let x_at = |p: usize| measure(&text[r.start..p.clamp(r.start, r.end)]);
            let x = if self.wrap {
                0.
            } else {
                (w - 2. - x_at(focus)).min(0.)
            };
            if i == current {
                out.caret = Some(Rect::new(
                    x + x_at(focus),
                    y + 2.,
                    1.5,
                    (self.line - 4.).max(1.),
                ))
            }
            let selection = (!sel.is_empty()
                && b.preedit().is_empty()
                && sel.start.0 < r.end
                && sel.end.0 > r.start)
                .then(|| {
                    let a = x_at(sel.start.0);
                    let b = x_at(sel.end.0);
                    Rect::new(a.min(b), 0., (b - a).abs(), self.line)
                });
            let mut metrics = TextRunMetrics {
                lengths: vec![],
                widths: vec![],
                positions: vec![],
            };
            let mut pos = r.start;
            let mut advance = 0.;
            let mut push = |len: usize, right: f32| {
                metrics.positions.push(advance);
                metrics.widths.push((right - advance).abs());
                metrics.lengths.push(len as u8);
                advance = right;
            };
            let mut single_x = 0.;
            while pos < r.end {
                let (end, right) = if self.wrap {
                    let Some(next) = advances.next() else { break };
                    next
                } else {
                    let Ok(next) = meneau_editor::step(&text, RawByteOffset(pos), true) else {
                        break;
                    };
                    single_x += measure(&text[pos..next.0]);
                    (next.0, single_x)
                };
                // AccessKit lengths are bytes stored in u8. Keep every scalar
                // intact even for an exceptionally long combining sequence.
                while end - pos > u8::MAX as usize {
                    let split = text.floor_char_boundary(pos + u8::MAX as usize);
                    push(split - pos, right);
                    pos = split;
                }
                push(end - pos, right);
                pos = end;
            }
            if i < last && ranges[i + 1].start > r.end {
                // A hard break (including CRLF) is one unpainted character.
                push(ranges[i + 1].start - r.end, x_at(r.end));
            }
            out.runs.push(Arc::new(metrics));
            out.rows.push(FieldRow {
                start: RawByteOffset(r.start),
                text: text[r.clone()].to_owned(),
                rect: Rect::new(x, y, w - x, self.line),
                selection,
            });
        }
        out
    }
    /// Build a focusable clipped editor from this field's measured rows.
    /// Pass the layout caret to the mounted editor when it becomes active.
    pub fn build<A>(&self, ui: &ViewBuilder<'_, A>, layout: &FieldLayout, key: u64) -> Node {
        let mut d = NodeDesc::new(WidgetKind::Editor).at(self.bounds);
        d.key = Some(key);
        d.props.name = self.name.map(Into::into);
        if !self.wrap {
            d.props.role = Some(meneau_kernel::accesskit::Role::TextInput);
        }
        let ink = self.ink.unwrap_or_else(|| {
            let theme = ui.theme();
            d.props.fill = theme.panel;
            theme.text
        });
        d.props.ink = ink;
        let mut children = vec![];
        for (index, (row, run)) in layout.rows.iter().zip(&layout.runs).enumerate() {
            let mut label = NodeDesc::new(WidgetKind::Text).at(row.rect);
            label.props.ink = ink;
            label.props.text = row.text.as_str().into();
            if let Some(next) = layout.rows.get(index + 1) {
                let base = layout.rows[0].start.0;
                let range = row.start.0.saturating_sub(base)..next.start.0.saturating_sub(base);
                if let Some(value) = layout.value.get(range)
                    && value.len() > row.text.len()
                {
                    label.set_text_value(value);
                }
            }
            label.props.run = Some(run.clone());
            label.props.typography = Some(self.ty.clone().into());
            label.props.highlight = row.selection.map(|r| (r, self.selection));
            children.push(ui.node(label, []));
        }
        d.set_text_value(layout.value.clone());
        if !layout.rows.is_empty() && layout.rows.len() == layout.runs.len() {
            let position = |byte: usize| {
                let i = layout
                    .rows
                    .partition_point(|row| row.start.0 <= byte)
                    .saturating_sub(1);
                let mut remaining = byte.saturating_sub(layout.rows[i].start.0);
                let index = layout.runs[i]
                    .lengths
                    .iter()
                    .take_while(|&&len| {
                        if remaining < usize::from(len) {
                            return false;
                        }
                        remaining -= usize::from(len);
                        true
                    })
                    .count();
                (i, index)
            };
            let selection = self.buffer.selection();
            let (anchor, focus) = if self.buffer.preedit().is_empty() {
                (selection.anchor.0, selection.focus.0)
            } else {
                let cursor = selection.range().start.0 + self.buffer.preedit_cursor();
                (cursor, cursor)
            };
            d.set_run_selection(position(anchor), position(focus));
        }
        ui.node(d, children)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau_editor::DocumentId;

    #[test]
    fn run_lengths_include_hard_breaks_and_empty_lines_only() {
        let text = "abc\r\n\n中";
        let b = TextBuffer::new(DocumentId(1), text.into());
        let layout = TextArea::new(&b, Rect::new(0., 0., 2., 100.), 20.)
            .layout(|s| s.chars().count() as f32);
        assert_eq!(&*layout.value, text);
        assert_eq!(layout.runs.len(), 4);
        assert_eq!(layout.runs[0].lengths, [1, 1]);
        assert_eq!(layout.runs[1].lengths, [1, 2]);
        assert_eq!(layout.runs[2].lengths, [1]);
        assert_eq!(layout.runs[3].lengths, [3]);
        assert_eq!(layout.runs[1].widths, [1., 0.]);
    }

    #[test]
    fn oversized_combining_sequences_remain_valid_utf8() {
        let text = format!("a{}中", "\u{301}".repeat(300));
        let b = TextBuffer::new(DocumentId(1), text.clone());
        let layout = TextArea::new(&b, Rect::new(0., 0., 300., 30.), 20.)
            .single_line()
            .layout(|_| 1.);
        let mut pos = 0;
        for &length in &layout.runs[0].lengths {
            pos += usize::from(length);
            assert!(text.is_char_boundary(pos));
        }
        assert_eq!(pos, text.len());
    }
}
