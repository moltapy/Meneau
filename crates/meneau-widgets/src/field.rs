//! Form field layout using the host's text measurement function.
use meneau_editor::{RawByteOffset, TextBuffer};
use meneau_kernel::{Color, NodeDesc, Point, Rect, Typography, WidgetKind};
use meneau_view::{Node, ViewBuilder};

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
                    if pen > cut && measure(&text[cut..next.0]) > w {
                        ranges.push(cut..pen);
                        cut = pen;
                    }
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
        let mut out = FieldLayout {
            rows: vec![],
            caret: None,
            width: w,
            height: h,
            line: self.line,
        };
        for (i, r) in ranges.into_iter().enumerate().skip(first).take(count) {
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
            out.rows.push(FieldRow {
                start: RawByteOffset(r.start),
                text: text[r].to_owned(),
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
        for row in &layout.rows {
            let mut label = NodeDesc::new(WidgetKind::Text).at(row.rect);
            label.props.ink = ink;
            label.props.text = row.text.as_str().into();
            label.props.typography = Some(self.ty.clone().into());
            label.props.highlight = row.selection.map(|r| (r, self.selection));
            children.push(ui.node(label, []));
        }
        ui.node(d, children)
    }
}
