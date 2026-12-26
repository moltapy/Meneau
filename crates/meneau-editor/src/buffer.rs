//! A small application-owned document for form fields and editable panes.
use crate::*;
mod commands;
mod lines;
pub use commands::LineEdit;
use lines::Lines;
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
    previous: Revision,
    current: Revision,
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
    preedit_cursor: usize,
    starts: Lines,
    state: Revision,
    saved: Revision,
    history_budget: usize,
    limit: usize,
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
        self.starts.get(i).map(RawByteOffset)
    }
    fn offset_to_line(&self, at: RawByteOffset) -> Option<usize> {
        (at <= self.byte_len()).then(|| self.starts.row(at.0))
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
        let starts = Lines::new(&text);
        Self {
            id,
            text,
            starts,
            revision: Revision(0),
            state: Revision(0),
            saved: Revision(0),
            history_budget: 8 * 1024 * 1024,
            limit: usize::MAX,
            selection: RawSelection::default(),
            preedit: String::new(),
            preedit_cursor: 0,
            undo: VecDeque::new(),
            redo: vec![],
            bytes: 0,
        }
    }
    /// Cap future edits in raw UTF-8 bytes. Never truncate text or prevent undo.
    pub fn set_byte_limit(&mut self, limit: usize) {
        self.limit = limit.max(self.text.len());
    }
    /// Mark the current history position as saved after a successful write.
    pub fn mark_saved(&mut self) {
        self.saved = self.state;
    }
    /// Compare history positions in constant time. Undoing to the save point
    /// clears this flag. Retyping identical bytes creates a distinct edit.
    pub fn is_modified(&self) -> bool {
        self.saved != self.state
    }
    /// Set the maximum retained delta payload in bytes. Shrinking drops redo
    /// and evicts old entries. One change larger than the budget clears history.
    pub fn set_history_budget(&mut self, bytes: usize) {
        if bytes < self.history_budget {
            self.redo.clear();
        }
        self.history_budget = bytes;
        self.trim_history();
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
        let start = self.starts.get(row)?;
        let end = self.starts.get(row + 1).unwrap_or(self.text.len());
        let raw = &self.text[start..end];
        Some(
            raw.strip_suffix("\r\n")
                .or_else(|| raw.strip_suffix('\n'))
                .unwrap_or(raw),
        )
    }
    /// Pending IME content.
    pub fn preedit(&self) -> &str {
        &self.preedit
    }
    /// Update the overlay without modifying the document revision.
    pub fn set_preedit(&mut self, t: &str) {
        self.set_preedit_at(t, t.len());
    }
    /// Replace the IME overlay, keeping its active UTF-8 byte offset separate
    /// from the document selection. Clamp invalid offsets to the previous cluster.
    pub fn set_preedit_at(&mut self, t: &str, offset: usize) {
        self.preedit.clear();
        self.preedit.push_str(t);
        self.preedit_cursor = crate::floor_boundary(t, offset.min(t.len()));
    }
    /// Active caret byte offset in the current composition, zero when inactive.
    pub fn preedit_cursor(&self) -> usize {
        self.preedit_cursor.min(self.preedit.len())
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
        let start = self.starts.get(row).unwrap_or_default();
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
                RawByteOffset(self.starts.get(dest).unwrap_or_default() + col)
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
    /// Commit a checked proposal against this buffer's shared history. Broadcast
    /// the result to every view, including the origin, using ControlledEditor::observe.
    pub fn apply_pending(
        &mut self,
        view: &ControlledEditor,
        pending: PendingEdit,
    ) -> Result<EditCommit, EditRejection> {
        let req = pending.resolve(view, self)?;
        let (replaced, inserted_bytes) = match &req.intent {
            EditIntent::ReplaceRange(r, t) => (r.clone(), t.len()),
            EditIntent::Undo | EditIntent::Redo => {
                let undo = matches!(req.intent, EditIntent::Undo);
                let c = if undo {
                    self.undo.back()
                } else {
                    self.redo.last()
                }
                .ok_or(EditRejection::RejectedByOwner)?;
                let (removed, inserted) = if undo {
                    (c.new.len(), c.old.len())
                } else {
                    (c.old.len(), c.new.len())
                };
                (RawByteOffset(c.at)..RawByteOffset(c.at + removed), inserted)
            }
        };
        let old = self.selection;
        self.selection = view.selection();
        let changed = match req.intent {
            EditIntent::ReplaceRange(r, t) => self.replace(r, &t),
            EditIntent::Undo => self.undo(),
            EditIntent::Redo => self.redo(),
        };
        if !changed {
            self.selection = old;
            return Err(EditRejection::RejectedByOwner);
        }
        let first = self.starts.row(replaced.start.0);
        let last = self.starts.row(replaced.start.0 + inserted_bytes);
        Ok(EditCommit {
            document: self.id,
            old_revision: req.expected_revision,
            new_revision: self.revision,
            delta: TextDelta {
                replaced,
                inserted_bytes,
            },
            affected_lines: first..last + 1,
            origin_view: req.view,
            origin_selection: self.selection,
        })
    }
    /// Checked replacement for one editing transaction.
    pub fn replace(&mut self, r: Range<RawByteOffset>, t: &str) -> bool {
        if r.start > r.end
            || r.end.0 > self.text.len()
            || t.len()
                > self
                    .limit
                    .max(self.text.len())
                    .saturating_sub(self.text.len() - (r.end.0 - r.start.0))
        {
            return false;
        }
        let request = EditRequest {
            document: self.id,
            view: EditorViewId(self.id.0),
            expected_revision: self.revision,
            intent: EditIntent::ReplaceRange(r.clone(), t.to_owned()),
        };
        if request.validate(self).is_err() || r.is_empty() && t.is_empty() {
            return false;
        }
        let EditIntent::ReplaceRange(_, new) = request.intent else {
            return false;
        };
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
            new,
            previous: self.state,
            current: self.revision,
            before,
            after: self.selection,
        };
        self.state = self.revision;
        self.redo.clear();
        self.bytes += change.bytes();
        self.undo.push_back(change);
        self.trim_history();
        true
    }
    fn trim_history(&mut self) {
        while self.undo.len() > 256 || self.bytes > self.history_budget {
            let Some(old) = self.undo.pop_front() else {
                break;
            };
            self.bytes -= old.bytes();
        }
    }
    fn splice(&mut self, start: usize, end: usize, t: &str) {
        self.starts.splice(start, end, t);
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
        self.state = c.previous;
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
        self.state = c.current;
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
    fn preserve_standalone_carriage_returns_in_line_coordinates() {
        let mut b = TextBuffer::new(DocumentId(1), "a\r\r\nb\r".into());
        assert_eq!(b.line(0), Some("a\r"));
        b.navigate(Motion::End, false);
        assert_eq!(b.selection().focus, RawByteOffset(2));
        b.navigate(Motion::Last, false);
        assert_eq!(b.line(1), Some("b\r"));
        b.navigate(Motion::End, false);
        assert_eq!(b.selection().focus, b.byte_len());
    }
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
