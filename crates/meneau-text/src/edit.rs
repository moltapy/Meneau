//! Grapheme-aware editing state for single-line and multiline documents.
//!
//! [`TextEdit`] owns the text, selection, and IME composition state. It does
//! not shape or paint text; [`ShapedLine`](crate::ShapedLine) maps its byte
//! offsets to pixels. The state machine keeps every selection boundary on a
//! grapheme boundary. [`TextEdit::new`] sanitizes input to one line, while
//! [`TextEdit::multiline`] preserves normalized `\n` separators and exposes
//! line/column navigation. Both modes share selection, word movement, IME
//! behavior, and a bounded undo history. Consecutive single-character
//! insertions at one caret are coalesced into a typing run; callers can group
//! larger operations with [`TextEdit::begin_undo_group`].

use std::collections::VecDeque;
use std::ops::Range;

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use crate::Affinity;
use crate::layout::snap_to_grapheme;

/// An editable document with selection and IME state.
///
/// All byte offsets accepted by this type are clamped to grapheme boundaries.
/// Use [`TextEdit::text`] with a typed line to map offsets to pixels. A
/// single-line edit replaces line endings with spaces; a multiline edit
/// normalizes them to `\n` and keeps them as line separators. Edits are
/// recorded in a bounded undo history; consecutive printable single-character
/// insertions at the same caret collapse into one typing run, while explicit
/// groups and structural edits create separate steps.
#[derive(Clone, Debug)]
pub struct TextEdit {
    text: String,
    selection: TextSelection,
    composition: Option<Composition>,
    composition_origin: Option<CompositionOrigin>,
    history: EditHistory,
    multiline: bool,
}

impl PartialEq for TextEdit {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && self.selection == other.selection
            && self.composition == other.composition
            && self.multiline == other.multiline
    }
}

impl Eq for TextEdit {}

/// The state overwritten when the current IME composition started.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CompositionOrigin {
    range: Range<usize>,
    removed: String,
    before: TextSelection,
}

/// One reversible document replacement.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HistoryEntry {
    range: Range<usize>,
    removed: String,
    inserted: String,
    has_newline: bool,
    before: TextSelection,
    after: TextSelection,
}

/// One undo step. Explicit groups batch several replacements into one step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct HistoryGroup {
    entries: Vec<HistoryEntry>,
    auto_typing: bool,
}

/// Bounded undo and redo stacks.
///
/// Both stacks are deques so that trimming the oldest group past the limit is
/// a constant-time pop from the front instead of a memmove of the whole stack
/// on every keystroke.
#[derive(Clone, Debug, PartialEq, Eq)]
struct EditHistory {
    undo: VecDeque<HistoryGroup>,
    redo: VecDeque<HistoryGroup>,
    pending: Option<HistoryGroup>,
    depth: usize,
    limit: usize,
}

impl Default for EditHistory {
    fn default() -> Self {
        Self {
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            pending: None,
            depth: 0,
            limit: DEFAULT_UNDO_LIMIT,
        }
    }
}

/// Default number of undo groups retained by [`TextEdit`].
pub const DEFAULT_UNDO_LIMIT: usize = 100;

/// An editable text selection, stored as anchor and focus byte offsets.
///
/// The anchor is the fixed end created by a drag or Shift movement; the focus
/// is the moving caret end. `anchor == focus` is a collapsed selection. A
/// reversed selection has `focus < anchor`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextSelection {
    anchor: usize,
    focus: usize,
}

impl TextSelection {
    /// Creates a selection from anchor and focus byte offsets.
    ///
    /// Offsets are not validated here; use [`TextEdit::set_selection`] to
    /// clamp them to a grapheme boundary in the current text.
    pub const fn new(anchor: usize, focus: usize) -> Self {
        Self { anchor, focus }
    }

    /// Creates a collapsed selection at `offset`.
    pub const fn caret(offset: usize) -> Self {
        Self {
            anchor: offset,
            focus: offset,
        }
    }

    /// Returns the fixed end of the selection.
    pub const fn anchor(self) -> usize {
        self.anchor
    }

    /// Returns the moving caret end of the selection.
    pub const fn focus(self) -> usize {
        self.focus
    }

    /// Returns the smaller byte offset.
    pub fn start(self) -> usize {
        self.anchor.min(self.focus)
    }

    /// Returns the larger byte offset.
    pub fn end(self) -> usize {
        self.anchor.max(self.focus)
    }

    /// Returns the selected byte range.
    pub fn range(self) -> Range<usize> {
        self.start()..self.end()
    }

    /// Returns the selected byte length.
    pub fn len(self) -> usize {
        self.end() - self.start()
    }

    /// Returns `true` when the selection has no selected bytes.
    pub const fn is_empty(self) -> bool {
        self.anchor == self.focus
    }

    /// Returns `true` when the focus is before the anchor.
    pub const fn is_reversed(self) -> bool {
        self.focus < self.anchor
    }
}

/// The current IME composition range.
///
/// `range` covers the preedit text already present in the document. `cursor`
/// is an optional byte range inside the preedit, used to draw the IME caret or
/// candidate anchor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Composition {
    range: Range<usize>,
    cursor: Option<Range<usize>>,
}

impl Composition {
    /// Returns the byte range of the preedit in the document.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// Returns the IME cursor or selection range inside the preedit.
    pub fn cursor(&self) -> Option<Range<usize>> {
        self.cursor.clone()
    }
}

impl TextEdit {
    /// Creates a single-line editor with `text` and the caret at the end.
    ///
    /// Line endings are converted to spaces and other control characters are
    /// removed, because this editor represents one display line.
    pub fn new(text: impl Into<String>) -> Self {
        Self::with_mode(text.into(), false)
    }

    /// Creates a multiline editor with `text` and the caret at the end.
    ///
    /// `\r\n` and `\r` are normalized to `\n`; `\n` and tab are preserved and
    /// other control characters are removed.
    pub fn multiline(text: impl Into<String>) -> Self {
        Self::with_mode(text.into(), true)
    }

    fn with_mode(text: String, multiline: bool) -> Self {
        let text = sanitize(&text, multiline);
        Self {
            selection: TextSelection::caret(text.len()),
            text,
            composition: None,
            composition_origin: None,
            history: EditHistory::default(),
            multiline,
        }
    }

    /// Returns whether this editor preserves line separators.
    pub const fn is_multiline(&self) -> bool {
        self.multiline
    }

    /// Returns the document text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text and places the caret at the end.
    ///
    /// This clears any active composition and discards undo and redo state.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = sanitize(&text.into(), self.multiline);
        self.selection = TextSelection::caret(self.text.len());
        self.composition = None;
        self.composition_origin = None;
        self.history = EditHistory {
            limit: self.history.limit,
            ..EditHistory::default()
        };
    }

    /// Returns the number of undo groups retained.
    pub const fn undo_limit(&self) -> usize {
        self.history.limit
    }

    /// Changes the undo limit and trims the oldest groups.
    ///
    /// A limit of `0` disables recording and clears existing history. The
    /// default is [`DEFAULT_UNDO_LIMIT`].
    pub fn set_undo_limit(&mut self, limit: usize) {
        self.history.limit = limit;
        self.history.trim();
        if limit == 0 {
            self.history.undo.clear();
            self.history.redo.clear();
            self.history.pending = None;
            self.history.depth = 0;
        }
    }

    /// Returns whether [`TextEdit::undo`] has a step to revert.
    pub fn can_undo(&self) -> bool {
        self.history
            .pending
            .as_ref()
            .is_some_and(|group| !group.entries.is_empty())
            || !self.history.undo.is_empty()
    }

    /// Returns whether [`TextEdit::redo`] has a step to reapply.
    pub fn can_redo(&self) -> bool {
        !self.history.redo.is_empty()
    }

    /// Starts one undo group.
    ///
    /// All document changes until the matching [`TextEdit::end_undo_group`]
    /// become one undo step. Groups may nest; only the outermost boundary
    /// commits a step. Calling this without a matching end commits the group
    /// before the next [`TextEdit::undo`]. Starting a group also stops
    /// automatic coalescing with the preceding typing run.
    pub fn begin_undo_group(&mut self) {
        if self.history.limit == 0 {
            return;
        }
        self.history.break_typing();
        if self.history.depth == 0 {
            self.history.pending = Some(HistoryGroup::default());
        }
        self.history.depth += 1;
    }

    /// Ends the current undo group.
    ///
    /// Unbalanced calls are ignored. An empty group is discarded.
    pub fn end_undo_group(&mut self) {
        if self.history.depth == 0 {
            return;
        }
        self.history.depth -= 1;
        if self.history.depth == 0 {
            self.history.finish_pending();
        }
    }

    /// Discards all undo and redo state.
    ///
    /// The document text and selection are unchanged. An open undo group is
    /// discarded.
    pub fn clear_history(&mut self) {
        self.history = EditHistory {
            limit: self.history.limit,
            ..EditHistory::default()
        };
    }

    /// Reverts the most recent undo group, which may be an explicit group or
    /// one coalesced typing run.
    ///
    /// Active IME composition is cancelled first. If the composition replaced
    /// a selection, that cancellation becomes the step this call reverts, so
    /// undo restores the selected text. Returns `false` when there is nothing
    /// to revert.
    pub fn undo(&mut self) -> bool {
        self.cancel_composition_inner(true);
        self.history.finish_pending();
        let Some(group) = self.history.undo.pop_back() else {
            return false;
        };
        for entry in group.entries.iter().rev() {
            let start = entry.range.start;
            self.text
                .replace_range(start..start + entry.inserted.len(), &entry.removed);
        }
        if let Some(entry) = group.entries.first() {
            self.selection = snap_selection_after(&self.text, entry.before);
        }
        self.history.redo.push_back(group);
        true
    }

    /// Reapplies the most recently undone group.
    ///
    /// If an IME composition is active, it is discarded and the original text
    /// and selection are restored without consuming the redo stack; `true`
    /// reports that the composition state changed. Otherwise returns `false`
    /// when there is nothing to reapply. Any new document edit clears the redo
    /// stack.
    pub fn redo(&mut self) -> bool {
        if self.composition.is_some() {
            return self.abort_composition();
        }
        self.history.finish_pending();
        let Some(group) = self.history.redo.pop_back() else {
            return false;
        };
        for entry in &group.entries {
            let start = entry.range.start;
            self.text
                .replace_range(start..start + entry.removed.len(), &entry.inserted);
        }
        if let Some(entry) = group.entries.last() {
            self.selection = snap_selection_after(&self.text, entry.after);
        }
        let mut group = group;
        group.auto_typing = false;
        self.history.push_group(group);
        true
    }

    /// Returns the document byte length.
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Returns `true` when the document is empty.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Returns the current selection.
    pub const fn selection(&self) -> TextSelection {
        self.selection
    }

    /// Sets the selection, clamping both ends to grapheme boundaries.
    ///
    /// This aborts any active composition without deleting the pre-composition
    /// selection.
    pub fn set_selection(&mut self, anchor: usize, focus: usize) {
        self.abort_composition();
        self.history.break_typing();
        self.selection = TextSelection::new(
            clamp_boundary(&self.text, anchor),
            clamp_boundary(&self.text, focus),
        );
    }

    /// Selects the whole document.
    pub fn select_all(&mut self) {
        self.set_selection(0, self.text.len());
    }

    /// Selects the word or separator segment containing `byte`.
    ///
    /// The returned range is clamped to grapheme boundaries. An empty
    /// document returns `0..0`.
    pub fn select_word_at(&mut self, byte: usize) -> Range<usize> {
        let range = self.word_range_at(byte);
        self.set_selection(range.start, range.end);
        range
    }

    /// Returns the word or separator segment containing `byte`.
    pub fn word_range_at(&self, byte: usize) -> Range<usize> {
        let byte = clamp_boundary(&self.text, byte);
        if self.text.is_empty() {
            return 0..0;
        }

        let mut last = 0..0;
        for (start, segment) in self.text.split_word_bound_indices() {
            let end = start + segment.len();
            last = start..end;
            if start <= byte && byte < end {
                return start..end;
            }
        }
        last
    }

    /// Returns the selected text, or `None` for a collapsed selection.
    pub fn selected_text(&self) -> Option<&str> {
        if self.selection.is_empty() {
            return None;
        }
        self.text.get(self.selection.range())
    }

    /// Returns `true` when an IME composition is active.
    pub fn is_composing(&self) -> bool {
        self.composition.is_some()
    }

    /// Returns the active composition, if any.
    pub fn composition(&self) -> Option<&Composition> {
        self.composition.as_ref()
    }

    /// Returns the active preedit text.
    pub fn preedit(&self) -> Option<&str> {
        let range = self.composition.as_ref()?.range.clone();
        self.text.get(range)
    }

    /// Inserts `text` at the selection, replacing selected text.
    ///
    /// Returns `true` when the document changed. An active composition is
    /// cancelled before the insertion. A single-character insertion at the
    /// end of the preceding typed character is folded into that undo step;
    /// longer insertions and replacements form new steps.
    pub fn insert_text(&mut self, text: &str) -> bool {
        self.cancel_composition();
        let text = sanitize(text, self.multiline);
        if text.is_empty() {
            return false;
        }
        self.replace_selection(&text);
        true
    }

    /// Inserts one character, replacing selected text.
    pub fn insert_char(&mut self, character: char) -> bool {
        self.insert_text(&character.to_string())
    }

    /// Returns `true` when `byte` lies on a Unicode extended grapheme cluster
    /// boundary within the current document (including `0` and `self.len()`).
    pub fn is_grapheme_boundary(&self, byte: usize) -> bool {
        if byte > self.text.len() || !self.text.is_char_boundary(byte) {
            return false;
        }
        if byte == 0 || byte == self.text.len() {
            return true;
        }
        let mut cursor = GraphemeCursor::new(byte, self.text.len(), true);
        cursor.is_boundary(&self.text, 0).unwrap_or(false)
    }

    /// Iterates over the extended grapheme clusters of `text` with their
    /// starting UTF-8 byte offsets.
    pub fn grapheme_indices(text: &str) -> impl Iterator<Item = (usize, &str)> {
        text.grapheme_indices(true)
    }

    /// Deletes the current non-empty selection without affecting adjacent text.
    ///
    /// Returns `false` when the selection is collapsed.
    pub fn delete_selection(&mut self) -> bool {
        if self.is_composing() {
            return self.abort_composition();
        }
        if self.selection.is_empty() {
            return false;
        }
        let start = self.selection.start();
        self.apply_edit(self.selection.range(), "", TextSelection::caret(start));
        true
    }

    /// Deletes the selection or the grapheme before the caret.
    pub fn backspace(&mut self) -> bool {
        if self.is_composing() {
            return self.abort_composition();
        }
        if !self.selection.is_empty() {
            let start = self.selection.start();
            self.apply_edit(self.selection.range(), "", TextSelection::caret(start));
            return true;
        }
        let start = previous_grapheme(&self.text, self.selection.focus());
        if start == self.selection.focus() {
            return false;
        }
        self.apply_edit(
            start..self.selection.focus(),
            "",
            TextSelection::caret(start),
        );
        true
    }

    /// Deletes the selection or the grapheme after the caret.
    pub fn delete(&mut self) -> bool {
        if self.is_composing() {
            return self.abort_composition();
        }
        if !self.selection.is_empty() {
            let start = self.selection.start();
            self.apply_edit(self.selection.range(), "", TextSelection::caret(start));
            return true;
        }
        let end = next_grapheme_end(&self.text, self.selection.focus());
        if end == self.selection.focus() {
            return false;
        }
        let start = self.selection.focus();
        self.apply_edit(start..end, "", TextSelection::caret(start));
        true
    }

    /// Deletes the selection or the previous word run.
    pub fn delete_word_backward(&mut self) -> bool {
        if self.is_composing() {
            return self.abort_composition();
        }
        if !self.selection.is_empty() {
            let start = self.selection.start();
            self.apply_edit(self.selection.range(), "", TextSelection::caret(start));
            return true;
        }
        let focus = self.selection.focus();
        let start = word_left_target(&self.text, focus);
        if start == focus {
            return false;
        }
        self.apply_edit(start..focus, "", TextSelection::caret(start));
        true
    }

    /// Deletes the selection or the next word run.
    pub fn delete_word_forward(&mut self) -> bool {
        if self.is_composing() {
            return self.abort_composition();
        }
        if !self.selection.is_empty() {
            let start = self.selection.start();
            self.apply_edit(self.selection.range(), "", TextSelection::caret(start));
            return true;
        }
        let start = self.selection.focus();
        let end = word_right_target(&self.text, start);
        if end == start {
            return false;
        }
        self.apply_edit(start..end, "", TextSelection::caret(start));
        true
    }

    /// Deletes the selection or all text from the start of the current line up
    /// to the caret (macOS `Cmd+Backspace`).
    pub fn delete_to_line_start(&mut self) -> bool {
        if self.is_composing() {
            return self.abort_composition();
        }
        if !self.selection.is_empty() {
            let start = self.selection.start();
            self.apply_edit(self.selection.range(), "", TextSelection::caret(start));
            return true;
        }
        let focus = self.selection.focus();
        let line = self.line_index(focus);
        let start = self.line_start(line).unwrap_or(0);
        if start == focus {
            return false;
        }
        self.apply_edit(start..focus, "", TextSelection::caret(start));
        true
    }

    /// Deletes the selection or all text from the caret to the end of the
    /// current line (macOS/Emacs `Ctrl+K`).
    pub fn delete_to_line_end(&mut self) -> bool {
        if self.is_composing() {
            return self.abort_composition();
        }
        if !self.selection.is_empty() {
            let start = self.selection.start();
            self.apply_edit(self.selection.range(), "", TextSelection::caret(start));
            return true;
        }
        let start = self.selection.focus();
        let line = self.line_index(start);
        let end = self.line_end(line).unwrap_or(self.text.len());
        if end == start {
            return false;
        }
        self.apply_edit(start..end, "", TextSelection::caret(start));
        true
    }

    /// Replaces `range` with sanitized `replacement`, recording `before` as the
    /// selection restored on undo and setting `after` as the post-edit selection.
    ///
    /// Returns `false` without mutating the document when `range` is invalid or
    /// does not lie on Unicode grapheme boundaries, or when the replacement is
    /// a no-op.
    pub fn replace_range_with_selection(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        before: TextSelection,
        after: TextSelection,
    ) -> bool {
        self.abort_composition();
        if range.start > range.end
            || range.end > self.text.len()
            || !self.is_grapheme_boundary(range.start)
            || !self.is_grapheme_boundary(range.end)
        {
            return false;
        }
        let inserted = sanitize(replacement, self.multiline);
        let Some(removed) = self.text.get(range.clone()).map(str::to_owned) else {
            return false;
        };
        if removed == inserted {
            return false;
        }
        let before = snap_selection_after(&self.text, before);
        self.text.replace_range(range.clone(), &inserted);
        let after = snap_selection_after(&self.text, after);
        self.selection = after;
        let has_newline = inserted.contains('\n');
        self.history.record_structural(HistoryEntry {
            range,
            removed,
            inserted,
            has_newline,
            before,
            after,
        });
        true
    }

    /// Copies the selected text without changing the document.
    pub fn copy_selection(&self) -> Option<&str> {
        self.selected_text()
    }

    /// Removes and returns the selected text.
    ///
    /// Returns `None` for a collapsed selection or while IME composition is
    /// active; composition stays owned by the IME.
    pub fn cut_selection(&mut self) -> Option<String> {
        if self.composition.is_some() {
            return None;
        }
        if self.selection.is_empty() {
            return None;
        }
        let range = self.selection.range();
        let text = self.text.get(range.clone())?.to_owned();
        let start = self.selection.start();
        self.apply_edit(range, "", TextSelection::caret(start));
        Some(text)
    }

    /// Inserts pasted text at the selection.
    pub fn paste(&mut self, text: &str) -> bool {
        self.insert_text(text)
    }

    /// Moves the caret to `offset`, optionally extending the selection.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.abort_composition();
        self.move_to_target(clamp_boundary(&self.text, offset), extend);
    }

    /// Moves the caret one grapheme left, or collapses a selection to its
    /// start.
    pub fn move_left(&mut self, extend: bool) {
        self.abort_composition();
        if !extend && !self.selection.is_empty() {
            let target = self.selection.start();
            self.selection = TextSelection::caret(target);
            return;
        }
        let target = previous_grapheme(&self.text, self.selection.focus());
        self.move_to_target(target, extend);
    }

    /// Moves the caret one grapheme right, or collapses a selection to its
    /// end.
    pub fn move_right(&mut self, extend: bool) {
        self.abort_composition();
        if !extend && !self.selection.is_empty() {
            let target = self.selection.end();
            self.selection = TextSelection::caret(target);
            return;
        }
        let target = next_grapheme_end(&self.text, self.selection.focus());
        self.move_to_target(target, extend);
    }

    /// Moves the caret to the previous word boundary.
    pub fn move_word_left(&mut self, extend: bool) {
        self.abort_composition();
        if !extend && !self.selection.is_empty() {
            let target = self.selection.start();
            self.selection = TextSelection::caret(target);
            return;
        }
        let target = word_left_target(&self.text, self.selection.focus());
        self.move_to_target(target, extend);
    }

    /// Moves the caret to the next word boundary.
    pub fn move_word_right(&mut self, extend: bool) {
        self.abort_composition();
        if !extend && !self.selection.is_empty() {
            let target = self.selection.end();
            self.selection = TextSelection::caret(target);
            return;
        }
        let target = word_right_target(&self.text, self.selection.focus());
        self.move_to_target(target, extend);
    }

    /// Returns the number of logical lines.
    ///
    /// An empty document has one line. A trailing newline creates a final
    /// empty line.
    pub fn line_count(&self) -> usize {
        self.text.bytes().filter(|byte| *byte == b'\n').count() + 1
    }

    /// Returns the byte range of `line`, excluding its terminating newline.
    ///
    /// Returns `None` when `line` is past the final empty line.
    pub fn line_range(&self, line: usize) -> Option<Range<usize>> {
        let mut start = 0;
        for _ in 0..line {
            let newline = self.text.get(start..)?.find('\n')?;
            start += newline + 1;
        }
        let end = self
            .text
            .get(start..)?
            .find('\n')
            .map_or(self.text.len(), |offset| start + offset);
        Some(start..end)
    }

    /// Returns the logical line containing `byte`.
    ///
    /// A byte on a newline belongs to the line it terminates. The document end
    /// belongs to the final line. Out-of-range and non-boundary offsets are
    /// clamped to a grapheme boundary first.
    pub fn line_index(&self, byte: usize) -> usize {
        let byte = clamp_boundary(&self.text, byte);
        self.text.get(..byte).map_or(0, |prefix| {
            prefix.bytes().filter(|byte| *byte == b'\n').count()
        })
    }

    /// Returns the first byte of `line`, excluding its newline.
    pub fn line_start(&self, line: usize) -> Option<usize> {
        self.line_range(line).map(|range| range.start)
    }

    /// Returns the byte offset just past the text of `line`.
    ///
    /// The returned offset points at the terminating newline, or at the
    /// document end for the final line.
    pub fn line_end(&self, line: usize) -> Option<usize> {
        self.line_range(line).map(|range| range.end)
    }

    /// Returns the text of `line` without its terminating newline.
    pub fn line_text(&self, line: usize) -> Option<&str> {
        self.text.get(self.line_range(line)?)
    }

    /// Returns the byte range of the logical line containing `byte`.
    pub fn line_range_at(&self, byte: usize) -> Option<Range<usize>> {
        self.line_range(self.line_index(byte))
    }

    /// Returns the grapheme index of `byte` within its logical line.
    ///
    /// Tabs count as one grapheme; this is an editing column, not a pixel x.
    pub fn grapheme_column(&self, byte: usize) -> usize {
        let byte = clamp_boundary(&self.text, byte);
        let line = self.line_index(byte);
        let Some(start) = self.line_start(line) else {
            return 0;
        };
        self.text
            .get(start..byte)
            .map_or(0, |text| text.graphemes(true).count())
    }

    /// Maps a grapheme column in `line` to a byte offset.
    ///
    /// Columns past the line end clamp to the line end. Returns `None` when
    /// `line` is out of range.
    pub fn byte_at_column(&self, line: usize, column: usize) -> Option<usize> {
        let range = self.line_range(line)?;
        let text = self.text.get(range.clone())?;
        for (index, (offset, _)) in text.grapheme_indices(true).enumerate() {
            if index == column {
                return Some(range.start + offset);
            }
        }
        Some(range.end)
    }

    /// Moves the caret to the start of its logical line.
    pub fn move_line_start(&mut self, extend: bool) {
        self.abort_composition();
        let line = self.line_index(self.selection.focus());
        if let Some(target) = self.line_start(line) {
            self.move_to_target(target, extend);
        }
    }

    /// Moves the caret to the end of its logical line.
    pub fn move_line_end(&mut self, extend: bool) {
        self.abort_composition();
        let line = self.line_index(self.selection.focus());
        if let Some(target) = self.line_end(line) {
            self.move_to_target(target, extend);
        }
    }

    /// Moves the caret to the same grapheme column on the previous line.
    ///
    /// Does nothing on the first line. The column is measured from the current
    /// focus, so repeated movement through shorter lines clamps and does not
    /// remember a preferred column.
    pub fn move_up(&mut self, extend: bool) {
        self.abort_composition();
        let focus = self.selection.focus();
        let line = self.line_index(focus);
        let Some(target_line) = line.checked_sub(1) else {
            return;
        };
        let column = self.grapheme_column(focus);
        if let Some(target) = self.byte_at_column(target_line, column) {
            self.move_to_target(target, extend);
        }
    }

    /// Moves the caret to the same grapheme column on the next line.
    ///
    /// Does nothing on the last line. See [`TextEdit::move_up`] for the column
    /// behavior.
    pub fn move_down(&mut self, extend: bool) {
        self.abort_composition();
        let focus = self.selection.focus();
        let line = self.line_index(focus);
        let target_line = line + 1;
        if target_line >= self.line_count() {
            return;
        }
        let column = self.grapheme_column(focus);
        if let Some(target) = self.byte_at_column(target_line, column) {
            self.move_to_target(target, extend);
        }
    }

    /// Moves the caret to the start of the document.
    pub fn move_home(&mut self, extend: bool) {
        self.abort_composition();
        self.move_to_target(0, extend);
    }

    /// Moves the caret to the end of the document.
    pub fn move_end(&mut self, extend: bool) {
        self.abort_composition();
        let target = self.text.len();
        self.move_to_target(target, extend);
    }

    /// Converts a UTF-8 byte offset into a UTF-16 code-unit offset (clamped to
    /// the document length and snapped to a UTF-8 character boundary).
    ///
    /// Useful when bridging with Windows/macOS IMEs and LSP servers that
    /// measure positions in UTF-16 code units.
    pub fn byte_to_utf16(&self, byte: usize) -> usize {
        let mut byte = byte.min(self.text.len());
        while byte > 0 && !self.text.is_char_boundary(byte) {
            byte -= 1;
        }
        self.text[..byte].encode_utf16().count()
    }

    /// Convert a UTF-16 index without clamping or splitting a surrogate pair.
    /// The byte offset refers to the exact input, including any CRLF bytes.
    pub fn checked_utf16_to_byte(text: &str, mut units: usize) -> Option<usize> {
        for (offset, ch) in text.char_indices() {
            if units == 0 {
                return Some(offset);
            }
            units = units.checked_sub(ch.len_utf16())?;
        }
        (units == 0).then_some(text.len())
    }

    /// Converts a UTF-16 code-unit offset into a grapheme-aligned UTF-8 byte
    /// offset in this document.
    pub fn utf16_to_byte(&self, utf16: usize) -> usize {
        let mut units = 0usize;
        let mut byte = self.text.len();
        for (offset, ch) in self.text.char_indices() {
            if units >= utf16 {
                byte = offset;
                break;
            }
            units += ch.len_utf16();
            if units > utf16 {
                // `utf16` landed inside a surrogate pair; snap to the char start.
                byte = offset;
                break;
            }
        }
        clamp_boundary(&self.text, byte)
    }

    /// Sets or replaces the IME preedit text.
    ///
    /// `cursor` is a range of UTF-8 byte offsets into `text`, which is exactly
    /// what winit delivers in its preedit event (winit documents the cursor
    /// position as byte-wise indexed); it is clamped to the preedit and snapped
    /// to grapheme boundaries before it is stored.
    ///
    /// With no active composition, selected text is replaced by the preedit.
    /// With an active composition, only the previous preedit range is
    /// replaced. An empty string cancels the composition.
    ///
    /// Returns `true` when the document or composition changed.
    pub fn set_composition(&mut self, text: &str, cursor: Option<(usize, usize)>) -> bool {
        let (text, mapped_cursor) = sanitize_with_cursor(text, self.multiline, cursor);
        if text.is_empty() {
            return self.cancel_composition();
        }

        let previous = self.composition.take();
        let (start, end) = match &previous {
            Some(composition) => (composition.range.start, composition.range.end),
            None => (self.selection.start(), self.selection.end()),
        };
        if previous.is_none() {
            self.composition_origin = Some(CompositionOrigin {
                range: start..end,
                removed: self.text.get(start..end).unwrap_or_default().to_owned(),
                before: self.selection,
            });
        }
        let text_changed = self.text.get(start..end) != Some(text.as_str())
            || previous.is_none() && !self.selection.is_empty();
        self.text.replace_range(start..end, &text);
        let end = start + text.len();
        self.selection = snap_selection_after(&self.text, TextSelection::caret(end));
        let cursor = composition_cursor(&text, mapped_cursor);
        let composition = Composition {
            range: start..end,
            cursor,
        };
        self.composition = Some(composition.clone());
        text_changed || previous.as_ref() != Some(&composition)
    }

    /// Replaces the active preedit with committed text.
    ///
    /// With no active composition, behaves like [`TextEdit::insert_text`].
    /// Empty committed text removes an active preedit but does not delete a
    /// normal selection.
    pub fn commit(&mut self, text: &str) -> bool {
        let text = sanitize(text, self.multiline);
        if let Some(composition) = self.composition.take() {
            let start = composition.range.start;
            let raw_after = TextSelection::caret(start + text.len());
            if let Some(origin) = self.composition_origin.take() {
                self.text.replace_range(composition.range, &text);
                let after = snap_selection_after(&self.text, raw_after);
                self.selection = after;
                if !origin.removed.is_empty() || !text.is_empty() {
                    let has_newline = text.contains('\n');
                    self.history.record_structural(HistoryEntry {
                        range: origin.range,
                        removed: origin.removed,
                        inserted: text,
                        has_newline,
                        before: origin.before,
                        after,
                    });
                }
            } else {
                self.text.replace_range(composition.range, &text);
                self.selection = snap_selection_after(&self.text, raw_after);
            }
            return true;
        }
        if text.is_empty() {
            return false;
        }
        self.replace_selection(&text);
        true
    }

    /// Cancels IME composition, removing preedit text.
    ///
    /// Returns `true` when a composition was active.
    pub fn cancel_composition(&mut self) -> bool {
        self.cancel_composition_inner(true)
    }

    /// Restores the original selection and text without creating undo history.
    pub fn abort_composition(&mut self) -> bool {
        let Some(composition) = self.composition.take() else {
            self.composition_origin = None;
            return false;
        };
        let start = composition.range.start;
        self.text.replace_range(composition.range, "");
        if let Some(origin) = self.composition_origin.take() {
            self.text.insert_str(start, &origin.removed);
            self.selection = snap_selection_after(&self.text, origin.before);
        } else {
            self.selection = snap_selection_after(&self.text, TextSelection::caret(start));
        }
        true
    }

    fn cancel_composition_inner(&mut self, record: bool) -> bool {
        let Some(composition) = self.composition.take() else {
            self.composition_origin = None;
            return false;
        };
        let start = composition.range.start;
        self.text.replace_range(composition.range, "");
        self.selection = snap_selection_after(&self.text, TextSelection::caret(start));
        let origin = self.composition_origin.take();
        if record
            && let Some(origin) = origin
            && !origin.removed.is_empty()
        {
            self.history.record(HistoryEntry {
                range: origin.range,
                removed: origin.removed,
                inserted: String::new(),
                has_newline: false,
                before: origin.before,
                after: self.selection,
            });
        }
        true
    }

    fn apply_edit(&mut self, range: Range<usize>, inserted: &str, after: TextSelection) {
        let before = self.selection;
        let removed = self.text.get(range.clone()).unwrap_or_default().to_owned();
        self.text.replace_range(range.clone(), inserted);
        let after = snap_selection_after(&self.text, after);
        self.selection = after;
        if removed.is_empty() && inserted.is_empty() {
            return;
        }
        self.history.record(HistoryEntry {
            range,
            removed,
            inserted: inserted.to_owned(),
            has_newline: inserted.contains('\n'),
            before,
            after,
        });
    }

    fn move_to_target(&mut self, target: usize, extend: bool) {
        self.history.break_typing();
        if extend {
            let anchor = self.selection.anchor();
            self.selection = TextSelection::new(anchor, target);
        } else {
            self.selection = TextSelection::caret(target);
        }
    }

    fn replace_selection(&mut self, text: &str) {
        let start = self.selection.start();
        let after = TextSelection::caret(start + text.len());
        self.apply_edit(self.selection.range(), text, after);
    }
}

impl EditHistory {
    fn break_typing(&mut self) {
        if let Some(last) = self.undo.back_mut() {
            last.auto_typing = false;
        }
    }

    fn record(&mut self, entry: HistoryEntry) {
        self.record_inner(entry, true);
    }

    fn record_structural(&mut self, entry: HistoryEntry) {
        self.record_inner(entry, false);
    }

    fn record_inner(&mut self, entry: HistoryEntry, allow_auto: bool) {
        if self.limit == 0 {
            return;
        }
        self.redo.clear();
        if let Some(pending) = &mut self.pending {
            pending.entries.push(entry);
            return;
        }
        if allow_auto
            && let Some(last) = self.undo.back_mut()
            && last.auto_typing
            && let Some(previous) = last.entries.last_mut()
            && merge_typing(previous, &entry)
        {
            return;
        }
        let auto_typing = allow_auto && is_typing_insert(&entry);
        self.push_group(HistoryGroup {
            entries: vec![entry],
            auto_typing,
        });
    }

    fn finish_pending(&mut self) {
        self.depth = 0;
        if let Some(group) = self.pending.take() {
            self.push_group(group);
        }
    }

    fn push_group(&mut self, group: HistoryGroup) {
        if self.limit == 0 || group.entries.is_empty() {
            return;
        }
        self.undo.push_back(group);
        self.trim();
    }

    fn trim(&mut self) {
        if self.limit == 0 {
            self.undo.clear();
            self.redo.clear();
            self.pending = None;
            return;
        }
        while self.undo.len() > self.limit {
            self.undo.pop_front();
        }
        while self.redo.len() > self.limit {
            self.redo.pop_front();
        }
    }
}

fn is_typing_insert(entry: &HistoryEntry) -> bool {
    entry.removed.is_empty() && !entry.has_newline && entry.inserted.chars().count() == 1
}

fn merge_typing(previous: &mut HistoryEntry, next: &HistoryEntry) -> bool {
    if !previous.removed.is_empty()
        || previous.has_newline
        || !next.removed.is_empty()
        || next.has_newline
        || next.inserted.chars().count() != 1
        || previous.after != next.before
        || next.range.start != previous.range.start + previous.inserted.len()
    {
        return false;
    }
    previous.inserted.push_str(&next.inserted);
    previous.has_newline |= next.has_newline;
    previous.after = next.after;
    true
}

fn clamp_boundary(text: &str, byte: usize) -> usize {
    snap_to_grapheme(text, byte, Affinity::Before)
}

fn snap_selection_after(text: &str, selection: TextSelection) -> TextSelection {
    TextSelection::new(
        snap_to_grapheme(text, selection.anchor(), Affinity::After),
        snap_to_grapheme(text, selection.focus(), Affinity::After),
    )
}

fn prev_grapheme_from_boundary(text: &str, boundary: usize) -> Option<(usize, &str)> {
    if boundary == 0 || boundary > text.len() {
        return None;
    }
    let mut cursor = GraphemeCursor::new(boundary, text.len(), true);
    let start = cursor.prev_boundary(text, 0).ok()??;
    Some((start, text.get(start..boundary)?))
}

fn next_grapheme_from_boundary(text: &str, boundary: usize) -> Option<(usize, &str)> {
    if boundary >= text.len() {
        return None;
    }
    let mut cursor = GraphemeCursor::new(boundary, text.len(), true);
    let end = cursor.next_boundary(text, 0).ok()??;
    Some((boundary, text.get(boundary..end)?))
}

fn previous_grapheme(text: &str, byte: usize) -> usize {
    let boundary = clamp_boundary(text, byte);
    prev_grapheme_from_boundary(text, boundary)
        .map(|(start, _)| start)
        .unwrap_or(0)
}

fn next_grapheme_end(text: &str, byte: usize) -> usize {
    let boundary = clamp_boundary(text, byte);
    next_grapheme_from_boundary(text, boundary)
        .map(|(start, grapheme)| start + grapheme.len())
        .unwrap_or(text.len())
}

fn is_word_grapheme(grapheme: &str) -> bool {
    grapheme
        .chars()
        .any(|character| character.is_alphanumeric() || character == '_')
}

fn word_left_target(text: &str, caret: usize) -> usize {
    let mut cursor = clamp_boundary(text, caret);
    let Some((start, grapheme)) = prev_grapheme_from_boundary(text, cursor) else {
        return 0;
    };
    if is_word_grapheme(grapheme) {
        cursor = start;
        while let Some((start, grapheme)) = prev_grapheme_from_boundary(text, cursor) {
            if !is_word_grapheme(grapheme) {
                break;
            }
            cursor = start;
        }
        return cursor;
    }

    while let Some((start, grapheme)) = prev_grapheme_from_boundary(text, cursor) {
        if is_word_grapheme(grapheme) {
            break;
        }
        cursor = start;
    }
    while let Some((start, grapheme)) = prev_grapheme_from_boundary(text, cursor) {
        if !is_word_grapheme(grapheme) {
            break;
        }
        cursor = start;
    }
    cursor
}

fn word_right_target(text: &str, caret: usize) -> usize {
    let mut cursor = clamp_boundary(text, caret);
    let Some((_, grapheme)) = next_grapheme_from_boundary(text, cursor) else {
        return text.len();
    };
    if is_word_grapheme(grapheme) {
        while let Some((start, grapheme)) = next_grapheme_from_boundary(text, cursor) {
            if !is_word_grapheme(grapheme) {
                break;
            }
            cursor = start + grapheme.len();
        }
        return cursor;
    }

    while let Some((start, grapheme)) = next_grapheme_from_boundary(text, cursor) {
        if is_word_grapheme(grapheme) {
            break;
        }
        cursor = start + grapheme.len();
    }
    while let Some((start, grapheme)) = next_grapheme_from_boundary(text, cursor) {
        if !is_word_grapheme(grapheme) {
            break;
        }
        cursor = start + grapheme.len();
    }
    cursor
}

fn composition_cursor(text: &str, cursor: Option<(usize, usize)>) -> Option<Range<usize>> {
    let (first, second) = cursor?;
    let (first, second) = (first.min(second), first.max(second));
    let start = snap_to_grapheme(text, first, Affinity::Before);
    let end = snap_to_grapheme(text, second, Affinity::After).max(start);
    Some(start..end)
}

fn sanitize(text: &str, multiline: bool) -> String {
    sanitize_with_cursor(text, multiline, None).0
}

fn sanitize_with_cursor(
    text: &str,
    multiline: bool,
    cursor: Option<(usize, usize)>,
) -> (String, Option<(usize, usize)>) {
    let mut sanitized = String::with_capacity(text.len());
    let mut characters = text.char_indices().peekable();
    let line_separator = if multiline { '\n' } else { ' ' };
    let target = cursor.map(|(a, b)| (a.min(text.len()), b.min(text.len())));
    let mut mapped_a = None;
    let mut mapped_b = None;
    while let Some((byte_index, character)) = characters.next() {
        if let Some((a, b)) = target {
            if mapped_a.is_none() && byte_index >= a {
                mapped_a = Some(sanitized.len());
            }
            if mapped_b.is_none() && byte_index >= b {
                mapped_b = Some(sanitized.len());
            }
        }
        match character {
            '\r' => {
                if let Some(&(_, '\n')) = characters.peek() {
                    let _ = characters.next();
                }
                sanitized.push(line_separator);
            }
            '\n' => sanitized.push(line_separator),
            '\t' => sanitized.push('\t'),
            control if control.is_control() => {}
            other => sanitized.push(other),
        }
    }
    let mapped = target.map(|_| {
        (
            mapped_a.unwrap_or(sanitized.len()),
            mapped_b.unwrap_or(sanitized.len()),
        )
    });
    (sanitized, mapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_sanitizes_line_endings_and_controls() {
        let edit = TextEdit::new("a\r\nb\rc\nd\0e\tf");
        assert_eq!(edit.text(), "a b c de\tf");
        assert_eq!(edit.selection(), TextSelection::caret(edit.len()));
    }

    #[test]
    fn selection_ranges_can_be_reversed_and_clamped() {
        let mut edit = TextEdit::new("a\u{0301}b");
        edit.set_selection(100, 1);
        assert_eq!(edit.selection().anchor(), 4);
        assert_eq!(edit.selection().focus(), 0);
        assert_eq!(edit.selection().start(), 0);
        assert_eq!(edit.selection().end(), 4);
        assert_eq!(edit.selection().range(), 0..4);
        assert!(edit.selection().is_reversed());
        assert_eq!(edit.selected_text(), Some("a\u{0301}b"));
    }

    #[test]
    fn grapheme_movement_never_splits_combining_or_emoji_sequences() {
        let mut edit = TextEdit::new("a\u{0301}👨‍👩‍👧‍👦b");
        edit.move_home(false);
        assert_eq!(edit.selection().focus(), 0);
        edit.move_right(false);
        assert_eq!(edit.selection().focus(), 3);
        edit.move_right(false);
        assert_eq!(edit.selection().focus(), "a\u{0301}👨‍👩‍👧‍👦".len());
        edit.move_right(false);
        assert_eq!(edit.selection().focus(), edit.len());
        edit.move_left(false);
        assert_eq!(edit.selection().focus(), "a\u{0301}👨‍👩‍👧‍👦".len());
    }

    #[test]
    fn shift_movement_extends_from_the_anchor() {
        let mut edit = TextEdit::new("abcd");
        edit.move_home(false);
        edit.move_right(true);
        edit.move_right(true);
        assert_eq!(edit.selection(), TextSelection::new(0, 2));
        edit.move_left(false);
        assert_eq!(edit.selection(), TextSelection::caret(0));
    }

    #[test]
    fn selection_collapses_without_moving_on_plain_arrows() {
        let mut edit = TextEdit::new("abcd");
        edit.set_selection(1, 3);
        edit.move_left(false);
        assert_eq!(edit.selection(), TextSelection::caret(1));
        edit.set_selection(1, 3);
        edit.move_right(false);
        assert_eq!(edit.selection(), TextSelection::caret(3));
    }

    #[test]
    fn word_movement_handles_words_spaces_and_punctuation() {
        let mut edit = TextEdit::new("hello, world again");
        edit.move_end(false);
        edit.move_word_left(false);
        assert_eq!(edit.selection().focus(), 13);
        edit.move_word_left(false);
        assert_eq!(edit.selection().focus(), 7);
        edit.move_word_left(false);
        assert_eq!(edit.selection().focus(), 0);
        edit.move_word_right(false);
        assert_eq!(edit.selection().focus(), 5);
        edit.move_word_right(false);
        assert_eq!(edit.selection().focus(), 12);
        edit.move_word_right(false);
        assert_eq!(edit.selection().focus(), edit.len());
    }

    #[test]
    fn insert_replaces_the_selection_and_moves_the_caret() {
        let mut edit = TextEdit::new("abcd");
        edit.set_selection(1, 3);
        assert!(edit.insert_text("XY"));
        assert_eq!(edit.text(), "aXYd");
        assert_eq!(edit.selection(), TextSelection::caret(3));
    }

    #[test]
    fn editing_sanitizes_newlines() {
        let mut edit = TextEdit::new("ab");
        assert!(edit.insert_text("\r\n"));
        assert_eq!(edit.text(), "ab ");
        assert_eq!(edit.selection().focus(), 3);
    }

    #[test]
    fn multiline_preserves_normalized_newlines_and_tabs() {
        let mut edit = TextEdit::multiline("a\r\nb\rc\nd\0e\tf");
        assert!(edit.is_multiline());
        assert_eq!(edit.text(), "a\nb\nc\nde\tf");
        assert_eq!(edit.selection(), TextSelection::caret(edit.len()));
        assert!(edit.insert_text("\r\nX"));
        assert_eq!(edit.text(), "a\nb\nc\nde\tf\nX");
        assert_eq!(edit.line_count(), 5);
    }

    #[test]
    fn line_ranges_indices_and_columns_are_consistent() {
        let edit = TextEdit::multiline("ab\ncde\n");
        assert_eq!(edit.line_count(), 3);
        assert_eq!(edit.line_range(0), Some(0..2));
        assert_eq!(edit.line_range(1), Some(3..6));
        assert_eq!(edit.line_range(2), Some(7..7));
        assert_eq!(edit.line_range(3), None);
        assert_eq!(edit.line_text(0), Some("ab"));
        assert_eq!(edit.line_text(1), Some("cde"));
        assert_eq!(edit.line_text(2), Some(""));
        assert_eq!(edit.line_index(0), 0);
        assert_eq!(edit.line_index(2), 0);
        assert_eq!(edit.line_index(3), 1);
        assert_eq!(edit.line_index(6), 1);
        assert_eq!(edit.line_index(7), 2);
        assert_eq!(edit.line_index(usize::MAX), 2);
        assert_eq!(edit.line_range_at(4), Some(3..6));
        assert_eq!(edit.grapheme_column(4), 1);
        assert_eq!(edit.byte_at_column(1, 0), Some(3));
        assert_eq!(edit.byte_at_column(1, 2), Some(5));
        assert_eq!(edit.byte_at_column(1, 99), Some(6));
        assert_eq!(edit.byte_at_column(9, 0), None);
    }

    #[test]
    fn multiline_home_end_and_vertical_movement_stay_on_lines() {
        let mut edit = TextEdit::multiline("a\u{0301}bcd\nx\nlong");
        edit.set_selection(4, 4);
        edit.move_line_start(false);
        assert_eq!(edit.selection().focus(), 0);
        edit.set_selection(4, 4);
        edit.move_line_end(false);
        assert_eq!(edit.selection().focus(), 6);
        edit.move_down(false);
        assert_eq!(edit.selection().focus(), 8);
        edit.move_down(false);
        assert_eq!(edit.selection().focus(), 10);
        edit.move_up(false);
        assert_eq!(edit.selection().focus(), 8);
        edit.move_home(false);
        assert_eq!(edit.selection().focus(), 0);
    }

    #[test]
    fn multiline_vertical_movement_extends_and_clamps_columns() {
        let mut edit = TextEdit::multiline("abcdefgh\nxy\nz");
        edit.set_selection(2, 2);
        edit.move_down(true);
        assert_eq!(edit.selection(), TextSelection::new(2, 11));
        edit.move_down(true);
        assert_eq!(edit.selection(), TextSelection::new(2, 13));
        edit.move_up(true);
        assert_eq!(edit.selection(), TextSelection::new(2, 10));
        edit.move_up(false);
        assert_eq!(edit.selection(), TextSelection::caret(1));
    }

    #[test]
    fn multiline_backspace_and_delete_join_lines() {
        let mut edit = TextEdit::multiline("ab\ncd");
        edit.set_selection(3, 3);
        assert!(edit.backspace());
        assert_eq!(edit.text(), "abcd");
        assert_eq!(edit.selection().focus(), 2);
        edit.set_selection(2, 2);
        assert!(edit.delete());
        assert_eq!(edit.text(), "abd");
    }

    #[test]
    fn backspace_and_delete_respect_graphemes() {
        let mut edit = TextEdit::new("a\u{0301}b");
        edit.move_end(false);
        assert!(edit.backspace());
        assert_eq!(edit.text(), "a\u{0301}");
        assert!(!edit.delete());
        edit.move_home(false);
        assert!(edit.delete());
        assert_eq!(edit.text(), "");
        assert!(!edit.backspace());
        assert!(!edit.delete());
    }

    #[test]
    fn delete_word_moves_in_both_directions() {
        let mut edit = TextEdit::new("one two three");
        edit.move_end(false);
        assert!(edit.delete_word_backward());
        assert_eq!(edit.text(), "one two ");
        assert_eq!(edit.selection().focus(), 8);
        edit.move_home(false);
        assert!(edit.delete_word_forward());
        assert_eq!(edit.text(), " two ");
        assert_eq!(edit.selection().focus(), 0);
    }

    #[test]
    fn cut_copy_and_paste_use_the_selection() {
        let mut edit = TextEdit::new("hello world");
        edit.set_selection(0, 5);
        assert_eq!(edit.copy_selection(), Some("hello"));
        assert_eq!(edit.cut_selection().as_deref(), Some("hello"));
        assert_eq!(edit.text(), " world");
        assert_eq!(edit.selection().focus(), 0);
        assert_eq!(edit.cut_selection(), None);
        assert!(edit.paste("hi"));
        assert_eq!(edit.text(), "hi world");
        assert_eq!(edit.selection().focus(), 2);
    }

    #[test]
    fn select_word_at_uses_word_boundaries() {
        let mut edit = TextEdit::new("hello, world");
        assert_eq!(edit.select_word_at(1), 0..5);
        assert_eq!(edit.selected_text(), Some("hello"));
        assert_eq!(edit.select_word_at(8), 7..12);
        assert_eq!(edit.select_word_at(5), 5..6);
    }

    #[test]
    fn composition_replaces_selection_and_commit_inserts_once() {
        let mut edit = TextEdit::new("ab");
        edit.set_selection(1, 2);
        assert!(edit.set_composition("ni", Some((0, 2))));
        assert_eq!(edit.text(), "ani");
        assert_eq!(edit.selection().focus(), 3);
        assert_eq!(edit.preedit(), Some("ni"));
        assert_eq!(edit.composition().unwrap().range(), 1..3);
        assert_eq!(edit.composition().unwrap().cursor(), Some(0..2));

        assert!(edit.set_composition("nihao", Some((2, 5))));
        assert_eq!(edit.text(), "anihao");
        assert_eq!(edit.composition().unwrap().range(), 1..6);
        assert_eq!(edit.composition().unwrap().cursor(), Some(2..5));

        assert!(edit.commit("你好"));
        assert_eq!(edit.text(), "a你好");
        assert!(!edit.is_composing());
        assert_eq!(edit.selection(), TextSelection::caret("a你好".len()));
    }

    #[test]
    fn commit_without_composition_inserts_at_selection() {
        let mut edit = TextEdit::new("ab");
        edit.set_selection(1, 1);
        assert!(edit.commit("X"));
        assert_eq!(edit.text(), "aXb");
        assert_eq!(edit.selection().focus(), 2);
        assert!(!edit.commit(""));
        assert_eq!(edit.text(), "aXb");
    }

    #[test]
    fn cancelling_composition_removes_only_the_preedit() {
        let mut edit = TextEdit::new("ab");
        edit.set_selection(1, 1);
        assert!(edit.set_composition("ni", None));
        assert_eq!(edit.text(), "anib");
        assert!(edit.cancel_composition());
        assert_eq!(edit.text(), "ab");
        assert_eq!(edit.selection().focus(), 1);
        assert!(!edit.cancel_composition());
        assert!(!edit.is_composing());
    }

    #[test]
    fn empty_preedit_cancels_without_deleting_a_normal_selection() {
        let mut edit = TextEdit::new("abc");
        edit.set_selection(1, 2);
        assert!(!edit.set_composition("", None));
        assert_eq!(edit.text(), "abc");
        assert_eq!(edit.selection().range(), 1..2);

        assert!(edit.set_composition("x", None));
        assert!(edit.set_composition("", None));
        assert_eq!(edit.text(), "ac");
        assert_eq!(edit.selection().focus(), 1);
    }

    #[test]
    fn setting_a_selection_removes_preedit_text() {
        let mut edit = TextEdit::new("ab");
        assert!(edit.set_composition("ni", None));
        assert_eq!(edit.text(), "abni");
        edit.set_selection(0, 1);
        assert_eq!(edit.text(), "ab");
        assert_eq!(edit.selection().range(), 0..1);
        assert!(!edit.is_composing());
    }

    #[test]
    fn composition_cursor_is_clamped_and_ordered() {
        let mut edit = TextEdit::new("");
        assert!(edit.set_composition("a\u{0301}b", Some((99, 1))));
        let cursor = edit.composition().unwrap().cursor().unwrap();
        assert_eq!(cursor, 0..4);
        assert_eq!(edit.text(), "a\u{0301}b");
    }

    #[test]
    fn composition_cursor_is_a_utf8_byte_range() {
        // winit 0.30 documents the `Ime::Preedit` cursor range as byte-wise
        // indexed ("The cursor position is byte-wise indexed", winit
        // src/event.rs), and the macOS backend converts its UTF-16 NSRange to
        // UTF-8 byte offsets before sending the event (winit
        // src/platform_impl/macos/view.rs). The preedit cursor is therefore
        // already bytes and must not be converted again: with an astral
        // character in front of it, treating 7 as UTF-16 units would clamp it
        // to the end of the preedit instead of the boundary after `あ`.
        let mut edit = TextEdit::new("");
        assert!(edit.set_composition("\u{1f600}\u{3042}b", Some((7, 7))));
        let cursor = edit.composition().expect("composing").cursor();
        assert_eq!(cursor, Some(7..7));
        assert_eq!(edit.text(), "\u{1f600}\u{3042}b");

        // The same rule applies to a selection range inside the preedit.
        assert!(edit.set_composition("\u{1f600}\u{3042}b", Some((7, 8))));
        let cursor = edit.composition().expect("composing").cursor();
        assert_eq!(cursor, Some(7..8));
    }

    #[test]
    fn undo_and_redo_restore_text_and_selection() {
        let mut edit = TextEdit::new("abcd");
        edit.set_selection(1, 3);
        assert!(edit.insert_text("XY"));
        assert_eq!(edit.text(), "aXYd");
        assert!(edit.can_undo());
        assert!(edit.undo());
        assert_eq!(edit.text(), "abcd");
        assert_eq!(edit.selection(), TextSelection::new(1, 3));
        assert!(!edit.can_undo());
        assert!(edit.can_redo());
        assert!(edit.redo());
        assert_eq!(edit.text(), "aXYd");
        assert_eq!(edit.selection(), TextSelection::caret(3));
        assert!(!edit.can_redo());
    }

    #[test]
    fn undo_backspace_and_cut_restore_the_deleted_text() {
        let mut edit = TextEdit::new("abcd");
        assert!(edit.backspace());
        assert_eq!(edit.text(), "abc");
        assert!(edit.undo());
        assert_eq!(edit.text(), "abcd");
        assert_eq!(edit.selection(), TextSelection::caret(4));

        edit.set_selection(0, 2);
        assert_eq!(edit.cut_selection().as_deref(), Some("ab"));
        assert_eq!(edit.text(), "cd");
        assert!(edit.undo());
        assert_eq!(edit.text(), "abcd");
        assert_eq!(edit.selection(), TextSelection::new(0, 2));
        assert!(edit.redo());
        assert_eq!(edit.text(), "cd");
        assert_eq!(edit.selection(), TextSelection::caret(0));
    }

    #[test]
    fn redo_can_be_undone_again() {
        let mut edit = TextEdit::new("");
        assert!(edit.insert_text("a"));
        assert!(edit.undo());
        assert!(edit.redo());
        assert!(edit.can_undo());
        assert!(edit.undo());
        assert_eq!(edit.text(), "");
        assert!(edit.redo());
        assert_eq!(edit.text(), "a");
    }

    #[test]
    fn a_new_edit_clears_redo() {
        let mut edit = TextEdit::new("");
        assert!(edit.insert_text("a"));
        assert!(edit.undo());
        assert!(edit.can_redo());
        assert!(edit.insert_text("b"));
        assert!(!edit.can_redo());
        assert_eq!(edit.text(), "b");
    }

    #[test]
    fn explicit_undo_groups_batch_several_edits() {
        let mut edit = TextEdit::new("");
        edit.begin_undo_group();
        assert!(edit.insert_text("a"));
        assert!(edit.insert_text("b"));
        edit.end_undo_group();
        assert_eq!(edit.text(), "ab");
        assert!(edit.undo());
        assert_eq!(edit.text(), "");
        assert!(!edit.can_undo());
        assert!(edit.redo());
        assert_eq!(edit.text(), "ab");
    }

    #[test]
    fn nested_undo_groups_commit_once() {
        let mut edit = TextEdit::new("");
        edit.begin_undo_group();
        assert!(edit.insert_text("a"));
        edit.begin_undo_group();
        assert!(edit.insert_text("b"));
        edit.end_undo_group();
        edit.end_undo_group();
        assert!(edit.undo());
        assert_eq!(edit.text(), "");
        assert!(edit.redo());
        assert_eq!(edit.text(), "ab");
    }

    #[test]
    fn undo_limit_bounds_retained_groups() {
        let mut edit = TextEdit::new("");
        edit.set_undo_limit(2);
        for text in ["a", "b", "c"] {
            edit.begin_undo_group();
            assert!(edit.insert_text(text));
            edit.end_undo_group();
        }
        assert!(edit.undo());
        assert!(edit.undo());
        assert!(!edit.undo());
        assert_eq!(edit.text(), "a");
        assert!(edit.redo());
        assert!(edit.redo());
        assert_eq!(edit.text(), "abc");
    }

    #[test]
    fn a_history_over_the_limit_keeps_the_newest_groups() {
        // Trimming used to remove from the front of a vector, which memmoved
        // the whole stack on every keystroke past the limit. The deque keeps
        // the same retention behaviour in constant time.
        let mut edit = TextEdit::new("");
        edit.set_undo_limit(3);
        for text in ["a", "b", "c", "d", "e"] {
            edit.begin_undo_group();
            assert!(edit.insert_text(text));
            edit.end_undo_group();
        }
        assert_eq!(edit.text(), "abcde");
        // Only the three newest groups ("c", "d", "e") are retained.
        assert!(edit.undo());
        assert!(edit.undo());
        assert!(edit.undo());
        assert!(!edit.can_undo());
        assert_eq!(edit.text(), "ab");

        // The redo stack is bounded the same way and replays in order.
        assert!(edit.redo());
        assert!(edit.redo());
        assert!(edit.redo());
        assert!(!edit.can_redo());
        assert_eq!(edit.text(), "abcde");
    }

    #[test]
    fn contiguous_single_character_typing_coalesces() {
        let mut edit = TextEdit::new("");
        assert!(edit.insert_text("a"));
        assert!(edit.insert_text("b"));
        assert!(edit.insert_text("c"));
        assert_eq!(edit.text(), "abc");
        assert!(edit.undo());
        assert_eq!(edit.text(), "");
        assert!(!edit.can_undo());
        assert!(edit.redo());
        assert_eq!(edit.text(), "abc");

        assert!(edit.insert_text("c"));
        assert_eq!(edit.text(), "abcc");
        assert!(edit.undo());
        assert_eq!(edit.text(), "abc");
    }

    #[test]
    fn caret_movement_breaks_typing_coalescing() {
        let mut edit = TextEdit::new("");
        assert!(edit.insert_text("a"));
        edit.move_home(false);
        assert!(edit.insert_text("b"));
        assert_eq!(edit.text(), "ba");
        assert!(edit.undo());
        assert_eq!(edit.text(), "a");
        assert!(edit.undo());
        assert_eq!(edit.text(), "");
    }

    #[test]
    fn newline_and_edits_break_typing_coalescing() {
        let mut edit = TextEdit::multiline("");
        assert!(edit.insert_text("a"));
        assert!(edit.insert_text("\n"));
        assert!(edit.insert_text("b"));
        assert!(edit.undo());
        assert_eq!(edit.text(), "a\n");
        assert!(edit.undo());
        assert_eq!(edit.text(), "a");
        assert!(edit.undo());
        assert_eq!(edit.text(), "");

        assert!(edit.insert_text("ab"));
        assert!(edit.backspace());
        assert!(edit.insert_text("c"));
        assert!(edit.undo());
        assert_eq!(edit.text(), "a");
        assert!(edit.undo());
        assert_eq!(edit.text(), "ab");
        assert!(edit.undo());
        assert_eq!(edit.text(), "");
    }

    #[test]
    fn disabling_and_clearing_history_removes_undo_state() {
        let mut edit = TextEdit::new("");
        assert!(edit.insert_text("a"));
        edit.set_undo_limit(0);
        assert!(!edit.can_undo());
        assert!(!edit.can_redo());
        assert!(!edit.undo());
        assert!(edit.insert_text("b"));
        assert!(!edit.can_undo());
        edit.set_undo_limit(2);
        assert!(edit.insert_text("c"));
        assert!(edit.can_undo());
        edit.clear_history();
        assert!(!edit.can_undo());
        assert!(!edit.can_redo());
    }

    #[test]
    fn equality_ignores_undo_history() {
        let mut edit = TextEdit::new("a");
        let before = edit.clone();
        assert!(edit.insert_text("b"));
        assert_ne!(edit, before);
        assert!(edit.undo());
        assert_eq!(edit, before);
        assert!(edit.can_redo());
    }

    #[test]
    fn setting_text_resets_history() {
        let mut edit = TextEdit::new("a");
        assert!(edit.insert_text("b"));
        assert!(edit.can_undo());
        edit.set_text("reset");
        assert!(!edit.can_undo());
        assert!(!edit.can_redo());
        assert_eq!(edit.selection(), TextSelection::caret(5));
    }

    #[test]
    fn a_committed_composition_is_one_undo_step() {
        let mut edit = TextEdit::new("ab");
        edit.set_selection(1, 2);
        assert!(edit.set_composition("ni", None));
        assert!(edit.set_composition("nihao", None));
        assert!(edit.commit("你好"));
        assert_eq!(edit.text(), "a你好");
        assert!(edit.undo());
        assert_eq!(edit.text(), "ab");
        assert_eq!(edit.selection(), TextSelection::new(1, 2));
        assert!(edit.redo());
        assert_eq!(edit.text(), "a你好");
        assert_eq!(edit.selection(), TextSelection::caret("a你好".len()));
    }

    #[test]
    fn cancelled_preedit_does_not_create_an_undo_step() {
        let mut edit = TextEdit::new("ab");
        assert!(edit.set_composition("ni", None));
        assert!(edit.cancel_composition());
        assert_eq!(edit.text(), "ab");
        assert!(!edit.can_undo());
    }

    #[test]
    fn cancelling_a_composition_over_a_selection_can_be_undone() {
        let mut edit = TextEdit::new("abc");
        edit.set_selection(1, 2);
        assert!(edit.set_composition("x", None));
        assert!(edit.cancel_composition());
        assert_eq!(edit.text(), "ac");
        assert!(edit.undo());
        assert_eq!(edit.text(), "abc");
        assert_eq!(edit.selection(), TextSelection::new(1, 2));
    }

    #[test]
    fn a_single_character_ime_commit_does_not_join_later_typing() {
        let mut edit = TextEdit::new("");
        assert!(edit.insert_text("a"));
        assert!(edit.set_composition("ni", None));
        assert!(edit.commit("你"));
        assert!(edit.insert_text("b"));
        assert_eq!(edit.text(), "a你b");
        assert!(edit.undo());
        assert_eq!(edit.text(), "a你");
        assert!(edit.undo());
        assert_eq!(edit.text(), "a");
        assert!(edit.undo());
        assert_eq!(edit.text(), "");
    }

    #[test]
    fn redo_while_composing_aborts_the_preedit_and_keeps_the_stack() {
        let mut edit = TextEdit::new("abc");
        edit.set_selection(1, 2);
        assert!(edit.insert_text("d"));
        assert!(edit.undo());
        assert!(edit.can_redo());
        assert!(edit.set_composition("x", None));
        assert_eq!(edit.text(), "axc");
        assert!(edit.redo());
        assert!(!edit.is_composing());
        assert_eq!(edit.text(), "abc");
        assert_eq!(edit.selection(), TextSelection::new(1, 2));
        assert!(edit.can_redo());
        assert!(edit.redo());
        assert_eq!(edit.text(), "adc");
    }

    #[test]
    fn undo_discards_active_composition_without_recording_it() {
        let mut edit = TextEdit::new("ab");
        assert!(edit.set_composition("ni", None));
        assert!(!edit.undo());
        assert_eq!(edit.text(), "ab");
        assert!(!edit.can_undo());
    }

    #[test]
    fn undo_restores_a_selection_replaced_by_active_composition() {
        let mut edit = TextEdit::new("abc");
        edit.set_selection(1, 2);
        assert!(edit.set_composition("x", None));
        assert!(edit.undo());
        assert_eq!(edit.text(), "abc");
        assert_eq!(edit.selection(), TextSelection::new(1, 2));
        assert!(!edit.can_undo());
    }

    #[test]
    fn every_operation_keeps_the_selection_on_a_grapheme_boundary() {
        let mut edit = TextEdit::new("a\u{0301}👨‍👩‍👧‍👦 hello");
        for offset in 0..=edit.len() + 3 {
            edit.move_to(offset, true);
            let selection = edit.selection();
            assert!(edit.text().grapheme_indices(true).any(|(start, grapheme)| {
                start == selection.anchor() || start + grapheme.len() == selection.anchor()
            }));
            assert!(edit.text().grapheme_indices(true).any(|(start, grapheme)| {
                start == selection.focus() || start + grapheme.len() == selection.focus()
            }));
        }
    }

    #[test]
    fn utf16_offset_conversions_handle_ascii_cjk_and_surrogates() {
        // "a" (1 byte, 1 UTF-16), "中" (3 bytes, 1 UTF-16), "😀" (4 bytes, 2 UTF-16), "b" (1 byte, 1 UTF-16)
        let edit = TextEdit::new("a中😀b");
        assert_eq!(edit.byte_to_utf16(0), 0);
        assert_eq!(edit.byte_to_utf16(1), 1);
        assert_eq!(edit.byte_to_utf16(4), 2);
        assert_eq!(edit.byte_to_utf16(8), 4);
        assert_eq!(edit.byte_to_utf16(9), 5);

        assert_eq!(edit.utf16_to_byte(0), 0);
        assert_eq!(edit.utf16_to_byte(1), 1);
        assert_eq!(edit.utf16_to_byte(2), 4);
        // Mid-surrogate snaps to the start of the scalar value.
        assert_eq!(edit.utf16_to_byte(3), 4);
        assert_eq!(edit.utf16_to_byte(4), 8);
        assert_eq!(edit.utf16_to_byte(5), 9);
        assert_eq!(edit.utf16_to_byte(99), 9);
    }

    #[test]
    fn composition_cursor_is_remapped_through_sanitization() {
        let mut single = TextEdit::new("");
        // Single-line mode collapses "\r\n" to " " (1 byte) and strips '\x07',
        // so raw cursor (1, 5) in "a\r\n\x07b" maps to 1..3 in "a b".
        assert!(single.set_composition("a\r\n\x07b", Some((1, 5))));
        assert_eq!(single.text(), "a b");
        let comp = single.composition().expect("composition active");
        assert_eq!(comp.cursor, Some(1..3));

        let mut multi = TextEdit::multiline("");
        assert!(multi.set_composition("a\r\n\x07b", Some((1, 5))));
        assert_eq!(multi.text(), "a\nb");
        let comp = multi.composition().expect("composition active");
        assert_eq!(comp.cursor, Some(1..3));
    }

    #[test]
    fn post_edit_grapheme_fusion_snaps_caret_and_preserves_undo_redo_invariants() {
        // "A🇦X🇧": 'A' (0..1), '🇦' (1..5), 'X' (5..6), '🇧' (6..10).
        // Deleting 'X' fuses '🇦' and '🇧' into a single flag grapheme cluster (1..9).
        let mut edit = TextEdit::new("A\u{1F1E6}X\u{1F1E7}");
        edit.set_selection(5, 6);
        assert!(edit.delete_selection());
        assert_eq!(edit.text(), "A\u{1F1E6}\u{1F1E7}");
        let sel = edit.selection();
        assert!(
            edit.is_grapheme_boundary(sel.anchor()) && edit.is_grapheme_boundary(sel.focus()),
            "post-edit selection {sel:?} must lie on valid grapheme boundaries"
        );
        assert_eq!(sel, TextSelection::caret(9));

        // Subsequent backspace must delete only the fused flag cluster, NOT 'A'.
        assert!(edit.backspace());
        assert_eq!(edit.text(), "A");
        assert_eq!(edit.selection(), TextSelection::caret(1));
        assert!(edit.is_grapheme_boundary(edit.selection().focus()));

        // Undo back to fused text, then to original text, then redo — every step keeps valid boundaries.
        assert!(edit.undo());
        assert_eq!(edit.text(), "A\u{1F1E6}\u{1F1E7}");
        assert_eq!(edit.selection(), TextSelection::caret(9));
        assert!(edit.is_grapheme_boundary(edit.selection().anchor()));
        assert!(edit.is_grapheme_boundary(edit.selection().focus()));

        assert!(edit.undo());
        assert_eq!(edit.text(), "A\u{1F1E6}X\u{1F1E7}");
        assert_eq!(edit.selection(), TextSelection::new(5, 6));
        assert!(edit.is_grapheme_boundary(edit.selection().anchor()));
        assert!(edit.is_grapheme_boundary(edit.selection().focus()));

        assert!(edit.redo());
        assert_eq!(edit.text(), "A\u{1F1E6}\u{1F1E7}");
        assert_eq!(edit.selection(), TextSelection::caret(9));
        assert!(edit.is_grapheme_boundary(edit.selection().anchor()));
        assert!(edit.is_grapheme_boundary(edit.selection().focus()));

        assert!(edit.redo());
        assert_eq!(edit.text(), "A");
        assert_eq!(edit.selection(), TextSelection::caret(1));
        assert!(edit.is_grapheme_boundary(edit.selection().focus()));
    }

    #[test]
    fn backspace_and_navigation_during_ime_clause_selection_abort_non_destructively() {
        let mut edit = TextEdit::new("ABC");
        edit.set_selection(1, 2);
        assert!(edit.set_composition("ni", Some((0, 1))));
        assert_eq!(edit.text(), "AniC");
        assert!(edit.backspace());
        assert!(!edit.is_composing());
        assert_eq!(edit.text(), "ABC");
        assert_eq!(edit.selection(), TextSelection::new(1, 2));
        assert!(!edit.can_undo());

        // Delete, delete_word_backward, delete_word_forward, move_to, and set_selection
        // all abort composition non-destructively without erasing "B".
        for op in [0u8, 1, 2, 3, 4] {
            let mut e = TextEdit::new("ABC");
            e.set_selection(1, 2);
            assert!(e.set_composition("ni", Some((0, 1))));
            match op {
                0 => assert!(e.delete()),
                1 => assert!(e.delete_word_backward()),
                2 => assert!(e.delete_word_forward()),
                3 => e.move_to(0, false),
                _ => e.set_selection(0, 1),
            }
            assert!(!e.is_composing());
            assert_eq!(e.text(), "ABC");
            assert!(!e.can_undo());
        }
    }

    #[test]
    fn replace_range_with_selection_restores_original_selection_on_undo() {
        let mut edit = TextEdit::multiline("alpha\nbeta\ngamma");
        let original = TextSelection::new(2, 9);
        edit.set_selection(original.anchor(), original.focus());
        assert!(edit.replace_range_with_selection(
            0..10,
            "// alpha\n// beta",
            original,
            TextSelection::caret(16),
        ));
        assert_eq!(edit.text(), "// alpha\n// beta\ngamma");
        assert_eq!(edit.selection(), TextSelection::caret(16));
        assert!(edit.undo());
        assert_eq!(edit.text(), "alpha\nbeta\ngamma");
        assert_eq!(edit.selection(), original);
        assert!(edit.redo());
        assert_eq!(edit.text(), "// alpha\n// beta\ngamma");
        assert_eq!(edit.selection(), TextSelection::caret(16));
    }
}
