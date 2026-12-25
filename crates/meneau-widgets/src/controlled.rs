//! A disposable projection of an application's editor. All offsets crossing
//! this boundary use the original document's UTF-8 coordinates.
use crate::{FieldLayout, TextArea};
use meneau_editor::{
    ControlledEditor, DocumentSnapshot, EditRejection, RawByteOffset, RawSelection, TextBuffer,
};
use meneau_kernel::{Point, Rect};
use std::ops::Range;

/// Bounded, read-only staging buffer for TextArea, CodeViewport and WrappedViewport.
/// Rebuild after the owner accepts an edit. No history or edits live here.
pub struct ControlledTextArea {
    buffer: TextBuffer,
    start: RawByteOffset,
    focused: bool,
}
impl ControlledTextArea {
    /// Project an explicit byte window. Use this for horizontal paging on very long lines.
    pub fn new(
        doc: &impl DocumentSnapshot,
        view: &ControlledEditor,
        range: Range<RawByteOffset>,
    ) -> Result<Self, EditRejection> {
        view.check(doc)?;
        if range.start > range.end || range.end > doc.byte_len() {
            return Err(EditRejection::InvalidBoundary);
        }
        let slice = doc
            .read(range.clone())
            .ok_or(EditRejection::InvalidBoundary)?;
        if slice.start != range.start || slice.text.len() != range.end.0 - range.start.0 {
            return Err(EditRejection::InvalidBoundary);
        }
        let mut buffer = TextBuffer::new(doc.document_id(), slice.text.to_owned());
        let s = view.selection();
        let contains = |p| range.start <= p && p <= range.end;
        let local =
            |p: RawByteOffset| RawByteOffset(p.clamp(range.start, range.end).0 - range.start.0);
        if !buffer.select_to(local(s.anchor), false) || !buffer.select_to(local(s.focus), true) {
            return Err(EditRejection::InvalidBoundary);
        }
        let mut focused = contains(s.focus);
        if let Some(ime) = view.composition() {
            focused = contains(s.range().start);
            if focused {
                buffer.set_preedit_at(
                    &ime.preedit,
                    ime.cursor.as_ref().map_or(ime.preedit.len(), |r| r.end),
                );
            }
        }
        Ok(Self {
            buffer,
            start: range.start,
            focused,
        })
    }
    /// Project a nonempty logical line window without its trailing separator.
    /// Reject windows exceeding the explicit byte budget before fetching text.
    pub fn lines(
        doc: &impl DocumentSnapshot,
        view: &ControlledEditor,
        lines: Range<usize>,
        max_bytes: usize,
    ) -> Result<Self, EditRejection> {
        view.check(doc)?;
        if lines.is_empty() || lines.end > doc.line_count() {
            return Err(EditRejection::InvalidBoundary);
        }
        let start = doc
            .line_start(lines.start)
            .ok_or(EditRejection::InvalidBoundary)?;
        let end = if lines.end == doc.line_count() {
            doc.byte_len()
        } else {
            let next = doc
                .line_start(lines.end)
                .ok_or(EditRejection::InvalidBoundary)?;
            [1, 2]
                .into_iter()
                .filter_map(|n| next.0.checked_sub(n).map(RawByteOffset))
                .find(|&p| doc.read(p..p).is_some())
                .ok_or(EditRejection::InvalidBoundary)?
        };
        if end.0.saturating_sub(start.0) > max_bytes {
            return Err(EditRejection::RejectedByOwner);
        }
        Self::new(doc, view, start..end)
    }
    /// Local read-only geometry source. Map hits back with absolute().
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }
    /// Whether the active caret belongs to this page.
    pub fn contains_caret(&self) -> bool {
        self.focused
    }
    /// Absolute source position for a local hit. Composition must finish first.
    pub fn absolute(&self, local: RawByteOffset) -> Option<RawByteOffset> {
        if !self.buffer.preedit().is_empty() || self.buffer.read(local..local).is_none() {
            return None;
        }
        Some(RawByteOffset(self.start.0 + local.0))
    }
    /// A standard wrapped field for this page.
    pub fn field(&self, bounds: Rect, line_height: f32) -> TextArea<'_> {
        TextArea::new(&self.buffer, bounds, line_height)
    }
    /// Convert a measured pointer hit into a selection suitable for ControlledEditor::select.
    pub fn hit(
        &self,
        layout: &FieldLayout,
        p: Point,
        hit: impl Fn(&str, f32) -> RawByteOffset,
    ) -> Option<RawSelection> {
        self.absolute(layout.hit(p, hit)?).map(RawSelection::caret)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use meneau_editor::{DocumentId, EditorViewId, MountId};
    #[test]
    fn paged_reversed_selection_and_pointer_origins() {
        let b = TextBuffer::new(DocumentId(1), "x\r\n中y\r\nfoo".into());
        let v = ControlledEditor::new(
            &b,
            EditorViewId(1),
            MountId(3),
            RawSelection {
                anchor: RawByteOffset(10),
                focus: RawByteOffset(6),
            },
        )
        .unwrap();
        assert!(ControlledTextArea::lines(&b, &v, 1..2, 3).is_err());
        let page = ControlledTextArea::lines(&b, &v, 1..2, 4).unwrap();
        assert_eq!(page.buffer().text(), "中y");
        assert_eq!(page.buffer().selected(), "y");
        assert_eq!(page.absolute(RawByteOffset(3)), Some(RawByteOffset(6)));
        assert_eq!(page.absolute(RawByteOffset(1)), None);
        let layout = page
            .field(Rect::new(0., 0., 100., 30.), 20.)
            .layout(|s| s.len() as f32);
        assert_eq!(
            page.hit(&layout, Point::new(1., 1.), |_, _| RawByteOffset(0))
                .unwrap()
                .focus
                .0,
            3
        );
    }
}
