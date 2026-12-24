//! A small application-owned document for form fields and editable panes.
use crate::*;
use std::collections::VecDeque;
use unicode_segmentation::UnicodeSegmentation;
/// Keyboard navigation in a logical document.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Motion {
    /// Previous grapheme.
    Left,
    /// Next grapheme.
    Right,
    /// Previous logical row.
    Up,
    /// Next logical row.
    Down,
    /// Logical line start.
    Home,
    /// Logical line end.
    End,
    /// Document start.
    First,
    /// Document end.
    Last,
}
struct Change {
    at: usize,
    old: String,
    new: String,
    before: RawSelection,
    after: RawSelection,
}
impl Change {
    fn bytes(&self) -> usize {
        self.old.len() + self.new.len()
    }
}
/// Editable UTF-8 with bounded delta history and incremental logical line offsets.
/// Keep one instance per independent input in application state.
pub struct TextBuffer {
    id: DocumentId,
    revision: Revision,
    text: String,
    selection: RawSelection,
    preedit: String,
    starts: Vec<usize>,
    undo: VecDeque<Change>,
    redo: Vec<Change>,
    bytes: usize,
}
impl Default for TextBuffer {
    fn default() -> Self {
        Self::new(DocumentId(0), String::new())
    }
}
impl DocumentSnapshot for TextBuffer {
    fn document_id(&self) -> DocumentId {
        self.id
    }
    fn revision(&self) -> Revision {
        self.revision
    }
    fn byte_len(&self) -> RawByteOffset {
        RawByteOffset(self.text.len())
    }
    fn line_count(&self) -> usize {
        self.starts.len()
    }
    fn line_start(&self, i: usize) -> Option<RawByteOffset> {
        self.starts.get(i).copied().map(RawByteOffset)
    }
    fn offset_to_line(&self, at: RawByteOffset) -> Option<usize> {
        (at <= self.byte_len()).then(|| self.starts.partition_point(|n| *n <= at.0) - 1)
    }
    fn line_prefix(&self, line: usize, bytes: usize) -> Option<TextSlice<'_>> {
        let start = self.line_start(line)?;
        let text = self.line(line)?;
        Some(TextSlice {
            start,
            text: &text[..floor_boundary(text, bytes)],
        })
    }
    fn read(&self, r: Range<RawByteOffset>) -> Option<TextSlice<'_>> {
        if !is_boundary(&self.text, r.start) || !is_boundary(&self.text, r.end) {
            return None;
        }
        Some(TextSlice {
            start: r.start,
            text: self.text.get(r.start.0..r.end.0)?,
        })
    }
}
impl TextBuffer {
    /// Open text without changing its line endings.
    pub fn new(id: DocumentId, text: String) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Self {
            id,
            text,
            starts,
            revision: Revision(0),
            selection: RawSelection::default(),
            preedit: String::new(),
            undo: VecDeque::new(),
            redo: vec![],
            bytes: 0,
        }
    }
    /// Authoritative text, excluding any IME overlay.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Selected logical range.
    pub fn selection(&self) -> RawSelection {
        self.selection
    }
    /// Borrow the current selection without copying the rest of the text.
    pub fn selected(&self) -> &str {
        let r = self.selection.range();
        &self.text[r.start.0..r.end.0]
    }
    /// Logical row of the active cursor.
    pub fn row(&self) -> usize {
        self.offset_to_line(self.selection.focus)
            .unwrap_or_default()
    }
    /// Read a logical line without its terminator.
    pub fn line(&self, row: usize) -> Option<&str> {
        let start = *self.starts.get(row)?;
        let end = self.starts.get(row + 1).copied().unwrap_or(self.text.len());
        Some(self.text[start..end].trim_end_matches(['\r', '\n']))
    }
    /// Pending IME content.
    pub fn preedit(&self) -> &str {
        &self.preedit
    }
    /// Update the overlay without modifying the document revision.
    pub fn set_preedit(&mut self, t: &str) {
        self.preedit.clear();
        self.preedit.push_str(t)
    }
    /// Preview the replacement at the current selection.
    pub fn displayed(&self) -> String {
        let mut s = self.text.clone();
        if !self.preedit.is_empty() {
            let r = self.selection.range();
            s.replace_range(r.start.0..r.end.0, &self.preedit)
        }
        s
    }
    /// Move or extend the selection at a checked grapheme boundary.
    pub fn select_to(&mut self, at: RawByteOffset, extend: bool) -> bool {
        if !is_boundary(&self.text, at) {
            return false;
        }
        self.selection.focus = at;
        if !extend {
            self.selection.anchor = at
        }
        self.preedit.clear();
        true
    }
    /// Select the entire document.
    pub fn select_all(&mut self) {
        self.selection = RawSelection {
            anchor: RawByteOffset(0),
            focus: self.byte_len(),
        };
        self.preedit.clear()
    }
    /// Logical cursor navigation. Horizontal motion collapses an existing selection first.
    pub fn navigate(&mut self, m: Motion, extend: bool) {
        let row = self.row();
        let p = self.selection.focus;
        let r = self.selection.range();
        let start = self.starts[row];
        let at = match m {
            Motion::Left | Motion::Right => {
                let right = matches!(m, Motion::Right);
                if !extend && !r.is_empty() {
                    if right { r.end } else { r.start }
                } else {
                    step(&self.text, p, right).unwrap_or(p)
                }
            }
            Motion::First => RawByteOffset(0),
            Motion::Last => self.byte_len(),
            Motion::Home => RawByteOffset(start),
            Motion::End => RawByteOffset(start + self.line(row).unwrap_or_default().len()),
            Motion::Up | Motion::Down => {
                let n = self.text[start..p.0].graphemes(true).count();
                let dest = if matches!(m, Motion::Up) {
                    row.saturating_sub(1)
                } else {
                    (row + 1).min(self.line_count() - 1)
                };
                let line = self.line(dest).unwrap_or_default();
                let col = line
                    .grapheme_indices(true)
                    .nth(n)
                    .map_or(line.len(), |p| p.0);
                RawByteOffset(self.starts[dest] + col)
            }
        };
        self.select_to(at, extend);
    }
    /// Delete the selection, or one extended grapheme, preserving the prior caret on undo.
    pub fn delete(&mut self, forward: bool) -> bool {
        let mut r = self.selection.range();
        if r.is_empty() {
            let Ok(other) = step(&self.text, r.start, forward) else {
                return false;
            };
            if forward {
                r.end = other
            } else {
                r.start = other
            }
        }
        self.replace(r, "")
    }
    /// Replace the current selection and consume preedit.
    pub fn insert(&mut self, t: &str) -> bool {
        self.replace(self.selection.range(), t)
    }
    /// Checked replacement for one editing transaction.
    pub fn replace(&mut self, r: Range<RawByteOffset>, t: &str) -> bool {
        let request = EditRequest {
            document: self.id,
            view: EditorViewId(self.id.0),
            expected_revision: self.revision,
            intent: EditIntent::ReplaceRange(r.clone(), t.to_owned()),
        };
        if request.validate(self).is_err() || r.is_empty() && t.is_empty() {
            return false;
        }
        let before = self.selection;
        let at = r.start.0;
        let old = self.text[at..r.end.0].to_owned();
        self.splice(at, r.end.0, t);
        let mut pos = at + t.len();
        while pos < self.text.len() && !is_boundary(&self.text, RawByteOffset(pos)) {
            pos += 1
        }
        self.selection = RawSelection::caret(RawByteOffset(pos));
        let change = Change {
            at,
            old,
            new: t.into(),
            before,
            after: self.selection,
        };
        self.redo.clear();
        self.bytes += change.bytes();
        self.undo.push_back(change);
        while self.undo.len() > 256 || self.bytes > 8 * 1024 * 1024 {
            let Some(old) = self.undo.pop_front() else {
                break;
            };
            self.bytes -= old.bytes();
        }
        true
    }
    fn splice(&mut self, start: usize, end: usize, t: &str) {
        let left = self.starts.partition_point(|v| *v <= start);
        let right = self.starts.partition_point(|v| *v <= end);
        if t.len() != end - start {
            for v in &mut self.starts[right..] {
                *v = *v - (end - start) + t.len()
            }
        }
        self.starts.splice(
            left..right,
            t.match_indices('\n').map(|(i, _)| start + i + 1),
        );
        self.text.replace_range(start..end, t);
        self.revision.0 += 1;
        self.preedit.clear()
    }
    /// Reverse the last edit including the directional selection.
    pub fn undo(&mut self) -> bool {
        let Some(c) = self.undo.pop_back() else {
            return false;
        };
        self.splice(c.at, c.at + c.new.len(), &c.old);
        self.selection = c.before;
        self.bytes -= c.bytes();
        self.redo.push(c);
        true
    }
    /// Replay an undone change.
    pub fn redo(&mut self) -> bool {
        let Some(c) = self.redo.pop() else {
            return false;
        };
        self.splice(c.at, c.at + c.old.len(), &c.new);
        self.selection = c.after;
        self.bytes += c.bytes();
        self.undo.push_back(c);
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries_history_and_line_index() {
        let mut b = TextBuffer::new(DocumentId(1), "甲\r\n👨‍👩‍👧".into());
        b.navigate(Motion::Last, false);
        assert!(b.delete(false));
        assert_eq!(b.text(), "甲\r\n");
        assert!(b.delete(false));
        assert_eq!(b.text(), "甲");
        assert!(b.undo());
        assert_eq!(b.line_count(), 2);
        assert!(b.selected().is_empty());
        b.set_preedit("ni");
        assert_eq!(b.displayed(), "甲\r\nni");
        assert_eq!(b.text(), "甲\r\n");
        b.insert("你");
        assert_eq!(b.text(), "甲\r\n你");
        assert!(b.preedit().is_empty());
        b.navigate(Motion::Up, false);
        b.insert("x\ny\nz");
        assert_eq!(b.line_count(), 4);
        assert_eq!(b.line(2), Some("z"));
        assert_eq!(b.line(3), Some("你"));
        assert!(b.undo());
        assert!(b.redo());
        assert_eq!(b.line(3), Some("你"));
        b.select_all();
        b.insert("a");
        b.insert("\u{301}");
        b.undo();
        assert_eq!(b.text(), "a");
        b.redo();
        assert!(!b.select_to(RawByteOffset(1), false));
    }
}
