//! [`TextAreaModel`] editing, line-index, soft-wrap, scrolling, and signal sync methods.

use std::ops::Range;

use meneau_core::{Pixels, Point, Rect, px};
use meneau_text::{Affinity, LineLayout, TextEdit, TextSelection};

use crate::runtime::element::FocusId;
use crate::runtime::store::{EntityContext, ReadSignal, SharedString};

#[cfg(doc)]
use super::TextArea;
use super::{
    EditIntent, MAX_A11Y_VALUE_BYTES, OVERSCAN_LINES, PAD_Y, PendingScrollY, PreeditState,
    SMOOTH_SNAP_EPSILON, SoftWrapCacheKey, SoftWrapRow, TextAreaEvent, TextAreaModel,
};

impl TextAreaModel {
    /// Creates a new multiline text area model initialized with `initial` text.
    pub fn new(initial: impl Into<String>, cx: &mut EntityContext<'_, Self>) -> Self {
        let edit = TextEdit::multiline(initial);
        let line_starts = compute_line_starts(edit.text());
        let line_count = line_starts.len();
        let cursor_pos = compute_cursor_1based(edit.text(), &line_starts, edit.selection().focus());
        Self {
            committed: edit.text().into(),
            last_selection: edit.selection(),
            revision: 0,
            controlled: None,
            preedit: None,
            edit,
            line_starts,
            focus_id: FocusId::new(),
            line_count_signal: cx.signal(line_count),
            cursor_pos_signal: cx.signal(cursor_pos),
            scroll_y_signal: cx.signal(Pixels::ZERO),
            scroll_x: 0.0,
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            smooth_active: false,
            last_tick_at: None,
            last_wheel_at: None,
            wheel_streak: 0.0,
            last_wheel_dir: 0.0,
            pending_scroll: None,
            goal_x: None,
            last_viewport_rect: Rect::ZERO,
            last_text_rect: Rect::ZERO,
            last_line_height: 19.0,
            last_font_size: 13.0,
            last_font_family: None,
            last_weight: 400,
            text_mutation_rev: 0,
            visible_range: 0..line_count.min(32),
            visible_lines: Vec::new(),
            dragging_thumb: false,
            ctrl_hover_link: None,
            soft_wrap: false,
            soft_wrap_rows: WrapIndex::default(),
            soft_wrap_cache_key: None,
            soft_wrap_end_affinity: false,
            soft_wrap_rebuilds: 0,
        }
    }

    /// Returns the stable [`FocusId`] for this text area.
    pub const fn focus_id(&self) -> FocusId {
        self.focus_id
    }

    /// Returns the committed text held by this model.
    ///
    /// In uncontrolled mode this is the full document. When mounted through
    /// [`ControlledTextArea`](super::ControlledTextArea), this is the LF-normalized
    /// text of the currently mounted projection window.
    pub fn text(&self) -> &str {
        self.committed.as_str()
    }

    /// Revision of the committed document. Composition does not advance it.
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Current visual composition.
    pub fn preedit(&self) -> Option<&PreeditState> {
        self.preedit.as_ref()
    }

    /// Returns the logical line count (`>= 1`) of the text held by this model
    /// (the mounted projection window when controlled).
    pub fn line_count(&self) -> usize {
        self.line_starts.len().max(1)
    }

    /// Returns the current selection in model-local LF-normalized byte offsets.
    ///
    /// When mounted through [`ControlledTextArea`](super::ControlledTextArea),
    /// use [`Self::document_selection`] for raw document absolute byte offsets.
    pub const fn selection(&self) -> TextSelection {
        self.last_selection
    }

    /// Returns the current selection in absolute raw document UTF-8 byte offsets.
    ///
    /// Identical to [`Self::selection`] in uncontrolled mode; maps projection-local
    /// LF offsets back to raw document offsets (including base offset and CRLF)
    /// when controlled.
    pub fn document_selection(&self) -> TextSelection {
        TextSelection::new(
            self.absolute(self.last_selection.anchor()),
            self.absolute(self.last_selection.focus()),
        )
    }

    /// Translates an absolute raw document UTF-8 byte offset inside the mounted
    /// projection into a model-local LF-normalized byte offset.
    pub fn document_to_local_byte(&self, byte: usize) -> Result<usize, super::EditRejection> {
        self.local_from_absolute(byte)
    }

    /// Translates a model-local LF-normalized byte offset into an absolute raw
    /// document UTF-8 byte offset.
    ///
    /// Rejects offsets outside `0..=self.text().len()`, mid-UTF-8 scalar
    /// offsets, and arithmetic overflow.
    pub fn local_to_document_byte(&self, byte: usize) -> Result<usize, super::EditRejection> {
        self.checked_absolute(byte)
    }

    /// Returns whether an IME composition is active.
    pub fn is_composing(&self) -> bool {
        self.edit.is_composing()
    }

    /// Returns a fine-grained read-only reactive signal tracking total logical line count.
    pub fn line_count_signal(&self) -> ReadSignal<usize> {
        self.line_count_signal.read_only()
    }

    /// Returns a fine-grained read-only reactive signal tracking 1-based `(line, column)`.
    pub fn cursor_position_signal(&self) -> ReadSignal<(usize, usize)> {
        self.cursor_pos_signal.read_only()
    }

    /// Returns a fine-grained read-only reactive signal tracking vertical scroll offset.
    pub fn scroll_y_signal(&self) -> ReadSignal<Pixels> {
        self.scroll_y_signal.read_only()
    }

    /// Returns the currently virtualized logical line range from the latest frame.
    pub fn visible_line_range(&self) -> Range<usize> {
        self.visible_range.clone()
    }

    /// Returns the current vertical scroll offset in logical pixels.
    pub const fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    /// Returns the number of times the soft-wrap visual row index has been rebuilt.
    pub const fn soft_wrap_rebuilds(&self) -> u64 {
        self.soft_wrap_rebuilds
    }

    /// Returns the current 1-based `(line, column)` caret position.
    pub fn cursor_line_col(&self) -> (usize, usize) {
        compute_cursor_1based(
            self.edit.text(),
            &self.line_starts,
            self.edit.selection().focus(),
        )
    }

    /// Returns the 1-based inclusive `(start_line, end_line)` covered by the current
    /// non-empty selection, or `None` when the caret is collapsed.
    pub fn selected_line_range(&self) -> Option<(usize, usize)> {
        let sel = self.edit.selection();
        if sel.is_empty() {
            return None;
        }
        let start_line = self.line_of_byte(sel.start()) + 1;
        // If selection ends exactly at column 0 of the next line (just past '\n'),
        // clamp back to the previous line so full-line selections report intuitively.
        let end_byte = sel.end();
        let end_line_idx = self.line_of_byte(end_byte);
        let end_line = if end_line_idx > start_line.saturating_sub(1)
            && self.line_starts.get(end_line_idx).copied() == Some(end_byte)
        {
            end_line_idx
        } else {
            end_line_idx + 1
        };
        Some((start_line, end_line.max(start_line)))
    }

    /// Returns the currently selected text when the selection is non-empty.
    pub fn selected_text(&self) -> Option<String> {
        if self.last_selection.is_empty() {
            return None;
        }
        self.text()
            .get(self.last_selection.range())
            .map(str::to_owned)
    }

    /// Returns the identifier-like word at 1-based `(line, col)` if any.
    pub fn word_at_1based(&self, line_1based: usize, col_1based: usize) -> Option<String> {
        let line_idx = line_1based.saturating_sub(1);
        let (start_byte, end_byte) =
            self.word_byte_range_at(line_idx, col_1based.saturating_sub(1))?;
        let line_text = self.line_text(line_idx);
        let word = line_text.get(start_byte..end_byte)?;
        if word.is_empty() {
            None
        } else {
            Some(word.to_owned())
        }
    }

    /// Returns the byte range `(start, end)` within `line_idx` of the identifier at 0-based `col`.
    pub fn word_byte_range_at(&self, line_idx: usize, col_0based: usize) -> Option<(usize, usize)> {
        let line_text = self.line_text(line_idx);
        if line_text.is_empty() {
            return None;
        }
        let chars: Vec<(usize, char)> = line_text.char_indices().collect();
        if chars.is_empty() || col_0based >= chars.len() {
            return None;
        }
        let mut idx = col_0based;
        let is_ident = |c: char| c.is_alphanumeric() || c == '_';
        if !is_ident(chars[idx].1) {
            if idx > 0 && is_ident(chars[idx - 1].1) {
                idx -= 1;
            } else {
                return None;
            }
        }
        let mut start = idx;
        while start > 0 && is_ident(chars[start - 1].1) {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && is_ident(chars[end].1) {
            end += 1;
        }
        let start_byte = chars[start].0;
        let end_byte = if end < chars.len() {
            chars[end].0
        } else {
            line_text.len()
        };
        if start_byte < end_byte {
            Some((start_byte, end_byte))
        } else {
            None
        }
    }

    /// Maps a logical window pointer `position` inside the text content area to 1-based `(line, col)`.
    /// Returns `None` when pointing at the gutter, scrollbar, or beyond the last character of a line.
    pub fn point_to_line_col(&self, position: Point) -> Option<(usize, usize)> {
        if !self.last_text_rect.contains(position.x, position.y) {
            return None;
        }
        let lh = self.last_line_height.max(1.0);
        let rel_y = position.y - self.last_text_rect.y + self.scroll_y - PAD_Y;
        if rel_y < 0.0 {
            return None;
        }
        if self.soft_wrap && !self.soft_wrap_rows.is_empty() {
            let v_idx = (rel_y / lh).floor() as usize;
            let row = self.soft_wrap_rows.get(v_idx)?;
            if row.byte_start >= row.byte_end {
                return None;
            }
            let content_x = position.x - self.last_text_rect.x;
            if content_x < 0.0 {
                return None;
            }
            if content_x > row.width + self.last_font_size * 0.6 {
                return None;
            }
            let byte = self.point_to_doc_byte(position);
            return Some(compute_cursor_1based(
                self.edit.text(),
                &self.line_starts,
                byte,
            ));
        }
        let line_idx = (rel_y / lh).floor() as usize;
        if line_idx >= self.line_count() {
            return None;
        }
        let content_x = position.x - self.last_text_rect.x + self.scroll_x;
        if content_x < 0.0 {
            return None;
        }
        let line_text = self.line_text(line_idx);
        if line_text.is_empty() {
            return None;
        }
        let line_end_x = self.line_byte_to_x(line_idx, line_text.len());
        if content_x > line_end_x + self.last_font_size * 0.6 {
            return None;
        }
        let byte = self.point_to_doc_byte(position);
        Some(compute_cursor_1based(
            self.edit.text(),
            &self.line_starts,
            byte,
        ))
    }

    /// Updates the hovered `Ctrl+Click` link span and returns whether it changed.
    pub(super) fn update_ctrl_hover(
        &mut self,
        position: Point,
        ctrl_held: bool,
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<(usize, usize)> {
        let pos = self.point_to_line_col(position);
        let next_link = if ctrl_held {
            pos.and_then(|(line_1, col_1)| {
                let line_idx = line_1.saturating_sub(1);
                let (b0, b1) = self.word_byte_range_at(line_idx, col_1.saturating_sub(1))?;
                Some((line_idx, b0, b1))
            })
        } else {
            None
        };
        if self.ctrl_hover_link != next_link {
            self.ctrl_hover_link = next_link;
            cx.notify();
        }
        pos
    }

    /// Moves the caret to 1-based `(line, col)` and scrolls the target line into view.
    pub fn jump_to_line_col(
        &mut self,
        line_1based: usize,
        col_1based: usize,
        cx: &mut EntityContext<'_, Self>,
    ) {
        self.cancel_preedit(cx);
        if self.edit.abort_composition() {
            self.rebuild_line_index();
        }
        let line_idx = line_1based
            .saturating_sub(1)
            .min(self.line_count().saturating_sub(1));
        let range = self.line_range(line_idx);
        let line_text = self.edit.text().get(range.clone()).unwrap_or("");
        let target_col = col_1based.saturating_sub(1);
        let local_byte = line_text
            .char_indices()
            .nth(target_col)
            .map_or(line_text.len(), |(b, _)| b);
        let doc_byte = range.start + local_byte;
        self.goal_x = None;
        self.soft_wrap_end_affinity = false;
        self.edit.move_to(doc_byte, false);
        let lh = self.last_line_height.max(1.0);
        let vp_h = if self.last_viewport_rect.height > lh {
            self.last_viewport_rect.height
        } else {
            420.0
        };
        let (target_row, _) = self.visual_pos_of_byte(doc_byte);
        let target_y = (PAD_Y + (target_row as f32) * lh - vp_h * 0.35).max(0.0);
        self.scroll_to(target_y, cx);
        self.ensure_caret_visible();
        self.sync_signals(cx, false);
    }

    /// Returns the caret's bottom-left logical coordinates relative to the [`TextArea`] bounds,
    /// suitable for anchoring floating completion popups near the cursor.
    pub fn caret_viewport_point(&self) -> Option<Point> {
        if self.last_viewport_rect.is_empty() {
            return None;
        }
        let focus = self.edit.selection().focus();
        let (visual_row, visual_x) = self.visual_pos_of_byte(focus);
        let lh = self.last_line_height.max(1.0);
        let x = (self.last_text_rect.x - self.last_viewport_rect.x) + visual_x - self.scroll_x;
        let y = PAD_Y + ((visual_row + 1) as f32) * lh - self.scroll_y;
        Some(Point::new(
            x.clamp(8.0, (self.last_viewport_rect.width - 24.0).max(8.0)),
            y.clamp(lh, (self.last_viewport_rect.height - 8.0).max(lh)),
        ))
    }

    /// Returns the identifier prefix immediately preceding the caret on the current line.
    pub fn word_prefix_before_caret(&self) -> String {
        let focus = self.edit.selection().focus().min(self.edit.len());
        let line = self.line_of_byte(focus);
        let range = self.line_range(line);
        let before = self
            .edit
            .text()
            .get(range.start..focus.min(range.end))
            .unwrap_or("");
        let start = before
            .char_indices()
            .rev()
            .take_while(|&(_, c)| c.is_alphanumeric() || c == '_')
            .last()
            .map_or(before.len(), |(idx, _)| idx);
        before[start..].to_owned()
    }

    /// Inserts `text` at the current caret/selection with full undo & scroll syncing.
    pub fn insert_text_at_caret(
        &mut self,
        text: &str,
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<SharedString> {
        if text.is_empty() {
            return None;
        }
        self.goal_x = None;
        self.cancel_preedit(cx);
        if self.edit.insert_text(text) {
            self.rebuild_line_index();
            self.ensure_caret_visible();
            self.sync_signals(cx, true)
        } else {
            None
        }
    }

    /// Replaces the byte range `start..end` with `replacement` with full undo & scroll syncing.
    ///
    /// Returns `None` without mutating the document when `start > end`, when either
    /// offset is out of bounds, or when either offset is not on a Unicode extended
    /// grapheme cluster boundary.
    pub fn replace_byte_range(
        &mut self,
        start: usize,
        end: usize,
        replacement: &str,
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<SharedString> {
        self.text().get(start..end)?;
        if !self.edit.is_composing()
            && (!self.edit.is_grapheme_boundary(start) || !self.edit.is_grapheme_boundary(end))
        {
            return None;
        }
        self.cancel_preedit(cx);
        if !self.edit.is_grapheme_boundary(start) || !self.edit.is_grapheme_boundary(end) {
            return None;
        }
        let (lo, hi) = (start, end);
        self.goal_x = None;
        self.edit.set_selection(lo, hi);
        let sel = self.edit.selection();
        if sel.start() != lo || sel.end() != hi {
            return None;
        }
        let changed = if replacement.is_empty() {
            self.edit.delete_selection()
        } else {
            self.edit.insert_text(replacement)
        };
        if changed {
            self.rebuild_line_index();
            self.ensure_caret_visible();
            self.sync_signals(cx, true)
        } else {
            None
        }
    }

    /// Replaces the identifier prefix directly before the caret with `insert_text`.
    pub fn replace_prefix_before_caret(
        &mut self,
        insert_text: &str,
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<SharedString> {
        self.cancel_preedit(cx);
        if self.edit.abort_composition() {
            self.rebuild_line_index();
        }
        let focus = self.edit.selection().focus().min(self.edit.len());
        let line = self.line_of_byte(focus);
        let range = self.line_range(line);
        let before = self
            .edit
            .text()
            .get(range.start..focus.min(range.end))
            .unwrap_or("");
        let prefix_len = before
            .char_indices()
            .rev()
            .take_while(|&(_, c)| c.is_alphanumeric() || c == '_')
            .last()
            .map_or(0, |(idx, _)| before.len() - idx);
        let start_byte = focus.saturating_sub(prefix_len);
        self.edit.set_selection(start_byte, focus);
        self.insert_text_at_caret(insert_text, cx)
    }

    pub(super) fn toggle_line_comment(&mut self, prefix: &str) -> bool {
        if self.edit.abort_composition() {
            self.rebuild_line_index();
        }
        let sel = self.edit.selection();
        let (start_line, end_line) = if let Some((s1, e1)) = self.selected_line_range() {
            (s1.saturating_sub(1), e1.saturating_sub(1))
        } else {
            let line = self.line_of_byte(sel.focus());
            (line, line)
        };
        let count = self.line_count();
        if start_line >= count {
            return false;
        }
        let last = end_line.min(count.saturating_sub(1));
        let range_start = self.line_range(start_line).start;
        let range_end = self.line_range(last).end;
        let Some(slice) = self.edit.text().get(range_start..range_end) else {
            return false;
        };
        let trimmed_prefix = prefix.trim_end();
        let mut lines: Vec<String> = slice.split('\n').map(str::to_owned).collect();
        let all_commented = lines.iter().all(|line| {
            let t = line.trim_start();
            t.is_empty() || t.starts_with(trimmed_prefix)
        });
        for line in &mut lines {
            if all_commented {
                let indent_len = line.len() - line.trim_start().len();
                if let Some(rest) = line.get(indent_len..) {
                    let indent = line.get(..indent_len).unwrap_or_default();
                    if let Some(after) = rest.strip_prefix(prefix) {
                        *line = format!("{indent}{after}");
                    } else if let Some(after) = rest.strip_prefix(trimmed_prefix) {
                        *line = format!("{indent}{after}");
                    }
                }
            } else if !line.trim().is_empty() {
                let indent_len = line.len() - line.trim_start().len();
                line.insert_str(indent_len, prefix);
            }
        }
        let next = lines.join("\n");
        if next == slice {
            return false;
        }
        let focus_line = self.line_of_byte(sel.focus()).clamp(start_line, last);
        let focus_rel = focus_line - start_line;
        let mut target_end = range_start;
        for (idx, line) in lines.iter().enumerate() {
            target_end = target_end.saturating_add(line.len());
            if idx == focus_rel {
                break;
            }
            target_end = target_end.saturating_add(1);
        }
        let changed = self.edit.replace_range_with_selection(
            range_start..range_end,
            &next,
            sel,
            TextSelection::caret(target_end),
        );
        if changed {
            self.rebuild_line_index();
        }
        changed
    }

    pub(super) fn move_current_line(&mut self, delta: isize) -> bool {
        if self.edit.abort_composition() {
            self.rebuild_line_index();
        }
        let sel = self.edit.selection();
        let focus = sel.focus();
        let cur = self.line_of_byte(focus);
        let count = self.line_count();
        let target = if delta < 0 {
            if cur == 0 {
                return false;
            }
            cur - 1
        } else {
            if cur + 1 >= count {
                return false;
            }
            cur + 1
        };
        let lo = cur.min(target);
        let hi = cur.max(target);
        let range_start = self.line_range(lo).start;
        let range_end = self.line_range(hi).end;
        let col_offset = focus.saturating_sub(self.line_range(cur).start);
        let line_lo = self.line_text(lo).to_owned();
        let line_hi = self.line_text(hi).to_owned();
        let new_pos = if target == lo {
            range_start.saturating_add(col_offset.min(line_hi.len()))
        } else {
            range_start
                .saturating_add(line_hi.len())
                .saturating_add(1)
                .saturating_add(col_offset.min(line_lo.len()))
        };
        if line_lo == line_hi {
            self.edit.move_to(new_pos, false);
            return false;
        }
        let next = format!("{line_hi}\n{line_lo}");
        let changed = self.edit.replace_range_with_selection(
            range_start..range_end,
            &next,
            sel,
            TextSelection::caret(new_pos),
        );
        if changed {
            self.rebuild_line_index();
        }
        changed
    }

    pub(super) fn outdent_lines(&mut self, tab_spaces: usize) -> bool {
        if self.edit.abort_composition() {
            self.rebuild_line_index();
        }
        let sel = self.edit.selection();
        let (start_line, end_line) = if let Some((s1, e1)) = self.selected_line_range() {
            (s1.saturating_sub(1), e1.saturating_sub(1))
        } else {
            let line = self.line_of_byte(sel.focus());
            (line, line)
        };
        let count = self.line_count();
        if start_line >= count {
            return false;
        }
        let last = end_line.min(count.saturating_sub(1));
        let range_start = self.line_range(start_line).start;
        let range_end = self.line_range(last).end;
        let Some(slice) = self.edit.text().get(range_start..range_end) else {
            return false;
        };
        let mut lines: Vec<String> = slice.split('\n').map(str::to_owned).collect();
        let mut any = false;
        for line in &mut lines {
            let spaces = line
                .bytes()
                .take(tab_spaces)
                .take_while(|&b| b == b' ')
                .count();
            if spaces > 0 {
                line.drain(..spaces);
                any = true;
            } else if line.starts_with('\t') {
                line.remove(0);
                any = true;
            }
        }
        if !any {
            return false;
        }
        let next = lines.join("\n");
        let focus_line = self.line_of_byte(sel.focus()).clamp(start_line, last);
        let focus_rel = focus_line - start_line;
        let mut target_end = range_start;
        for (idx, line) in lines.iter().enumerate() {
            target_end = target_end.saturating_add(line.len());
            if idx == focus_rel {
                break;
            }
            target_end = target_end.saturating_add(1);
        }
        let changed = self.edit.replace_range_with_selection(
            range_start..range_end,
            &next,
            sel,
            TextSelection::caret(target_end),
        );
        if changed {
            self.rebuild_line_index();
        }
        changed
    }

    pub(super) fn auto_indent_enter(&mut self, tab_spaces: usize) -> bool {
        let focus = self.edit.selection().focus().min(self.edit.len());
        let line = self.line_of_byte(focus);
        let range = self.line_range(line);
        let before = self
            .edit
            .text()
            .get(range.start..focus.min(range.end))
            .unwrap_or("");
        let after = self
            .edit
            .text()
            .get(focus.min(range.end)..range.end)
            .unwrap_or("");
        let base_indent: String = before
            .chars()
            .take_while(|&c| c == ' ' || c == '\t')
            .collect();
        let trimmed_before = before.trim_end();
        let opens_block = trimmed_before.ends_with('{')
            || trimmed_before.ends_with(':')
            || trimmed_before.ends_with('(')
            || trimmed_before.ends_with('[');
        let between_pair = (trimmed_before.ends_with('{') && after.trim_start().starts_with('}'))
            || (trimmed_before.ends_with('(') && after.trim_start().starts_with(')'))
            || (trimmed_before.ends_with('[') && after.trim_start().starts_with(']'));
        let extra = " ".repeat(tab_spaces.min(super::MAX_TAB_SPACES));
        if between_pair {
            let payload = format!("\n{base_indent}{extra}\n{base_indent}");
            let changed = self.edit.insert_text(&payload);
            if changed {
                let target = self
                    .edit
                    .selection()
                    .focus()
                    .saturating_sub(1 + base_indent.len());
                self.edit.move_to(target, false);
            }
            changed
        } else if opens_block {
            self.edit.insert_text(&format!("\n{base_indent}{extra}"))
        } else {
            self.edit.insert_text(&format!("\n{base_indent}"))
        }
    }

    pub(super) fn matching_bracket_positions(&self) -> Option<((usize, usize), (usize, usize))> {
        let text = self.edit.text().as_bytes();
        if text.is_empty() {
            return None;
        }
        let focus = self.edit.selection().focus().min(text.len());
        let check_pos = if focus < text.len() && is_bracket_byte(text[focus]) {
            focus
        } else if focus > 0 && is_bracket_byte(text[focus - 1]) {
            focus - 1
        } else {
            return None;
        };
        let b = text[check_pos];
        let (target, forward) = match b {
            b'(' => (b')', true),
            b'[' => (b']', true),
            b'{' => (b'}', true),
            b')' => (b'(', false),
            b']' => (b'[', false),
            b'}' => (b'{', false),
            _ => return None,
        };
        let mut depth = 0i32;
        let max_scan = 4096usize;
        let matched = if forward {
            let end = (check_pos + max_scan).min(text.len());
            let mut found = None;
            for (idx, &ch) in text.iter().enumerate().take(end).skip(check_pos) {
                if ch == b {
                    depth += 1;
                } else if ch == target {
                    depth -= 1;
                    if depth == 0 {
                        found = Some(idx);
                        break;
                    }
                }
            }
            found
        } else {
            let start = check_pos.saturating_sub(max_scan);
            let mut found = None;
            for idx in (start..=check_pos).rev() {
                let ch = text[idx];
                if ch == b {
                    depth += 1;
                } else if ch == target {
                    depth -= 1;
                    if depth == 0 {
                        found = Some(idx);
                        break;
                    }
                }
            }
            found
        }?;
        let l1 = self.line_of_byte(check_pos);
        let b1 = check_pos.saturating_sub(self.line_range(l1).start);
        let l2 = self.line_of_byte(matched);
        let b2 = matched.saturating_sub(self.line_range(l2).start);
        Some(((l1, b1), (l2, b2)))
    }

    /// Replaces the document text and resets scroll offsets to the top (unless
    /// controlled, where the viewport scroll stays anchored until the owner
    /// publishes a new projection).
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut EntityContext<'_, Self>) {
        self.cancel_preedit(cx);
        self.edit.set_text(text);
        if self.controlled.is_none() {
            self.scroll_x = 0.0;
            self.scroll_y = 0.0;
            self.target_scroll_y = 0.0;
            self.smooth_active = false;
            self.last_tick_at = None;
        }
        self.goal_x = None;
        self.rebuild_line_index();
        self.sync_signals(cx, true);
    }

    /// Scrolls vertically to `y` logical pixels (clamped to content bounds).
    ///
    /// The offset is clamped against the metrics of the last frame and the
    /// request is also recorded, so the next `prepaint` resolves it against the
    /// viewport it just laid out. Before the first frame the viewport height is
    /// unknown and this call is therefore not a no-op.
    pub fn scroll_to(&mut self, y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        let target = if y.is_finite() { y } else { 0.0 };
        self.pending_scroll = Some(PendingScrollY::To(target));
        let clamped = target.clamp(0.0, self.max_scroll_y());
        self.target_scroll_y = clamped;
        self.smooth_active = false;
        self.last_tick_at = None;
        self.apply_scroll_y(clamped, cx)
    }

    /// Scrolls vertically by `delta_y` logical pixels immediately (1:1 for touchpads / direct drags).
    pub fn scroll_by(&mut self, delta_y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        self.scroll_to(self.scroll_y + delta_y, cx)
    }

    /// Smoothly adds `delta_y` (discrete mouse wheel notch) to the scroll target with
    /// gentle rapid-flick velocity scaling and immediate first-frame response.
    pub fn smooth_scroll_by(&mut self, delta_y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if !delta_y.is_finite() || delta_y.abs() < 0.001 {
            return false;
        }
        let now = cx.app().now();
        let dir = delta_y.signum();
        let rapid = self
            .last_wheel_at
            .is_some_and(|prev| now.duration_since(prev).as_millis() <= 160);
        if rapid && (self.last_wheel_dir - dir).abs() < 0.1 {
            self.wheel_streak = (self.wheel_streak + 0.22).min(0.85);
        } else {
            self.wheel_streak = 0.0;
        }
        self.last_wheel_at = Some(now);
        self.last_wheel_dir = dir;

        let base = if self.smooth_active {
            let remaining = self.target_scroll_y - self.scroll_y;
            if remaining.signum() != dir && remaining.abs() > 1.0 {
                self.scroll_y
            } else {
                self.target_scroll_y
            }
        } else {
            self.scroll_y
        };
        let boosted = delta_y * (1.0 + self.wheel_streak);
        let next_target = (base + boosted).clamp(0.0, self.max_scroll_y());
        self.pending_scroll = None;
        self.target_scroll_y = next_target;

        let diff = next_target - self.scroll_y;
        if diff.abs() <= SMOOTH_SNAP_EPSILON {
            self.smooth_active = false;
            self.last_tick_at = None;
            return self.apply_scroll_y(next_target, cx);
        }
        let first_step = self.scroll_y + diff * 0.30;
        self.smooth_active = true;
        self.last_tick_at = Some(now);
        self.apply_scroll_y(first_step, cx);
        cx.app().request_redraw();
        true
    }

    /// Scrolls to the top of the document.
    pub fn scroll_to_top(&mut self, cx: &mut EntityContext<'_, Self>) {
        self.scroll_to(0.0, cx);
    }

    /// Scrolls to the bottom of the document.
    ///
    /// Resolved in the next `prepaint` when the maximum is not known yet: a
    /// document that grew in the same update would otherwise scroll to the
    /// previous maximum.
    pub fn scroll_to_bottom(&mut self, cx: &mut EntityContext<'_, Self>) {
        self.pending_scroll = Some(PendingScrollY::Bottom);
        let max_y = self.max_scroll_y();
        self.target_scroll_y = max_y;
        self.smooth_active = false;
        self.last_tick_at = None;
        self.apply_scroll_y(max_y, cx);
    }

    /// Writes `y` through the scroll signal when it actually moves.
    pub(super) fn apply_scroll_y(&mut self, y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if (y - self.scroll_y).abs() < 0.01 {
            return false;
        }
        self.scroll_y = y;
        self.scroll_y_signal.set(px(y), cx.app());
        cx.notify();
        true
    }

    pub(super) fn rebuild_line_index(&mut self) {
        self.visible_lines.clear();
        self.line_starts = compute_line_starts(self.edit.text());
        self.text_mutation_rev = self.text_mutation_rev.wrapping_add(1);
        self.soft_wrap_cache_key = None;
        self.soft_wrap_end_affinity = false;
    }

    pub(super) fn a11y_truncated(&self) -> bool {
        self.text().len() > MAX_A11Y_VALUE_BYTES || self.controlled.is_some()
    }

    pub(super) fn a11y_value_excerpt(&self) -> String {
        let text = self.text();
        if text.len() <= MAX_A11Y_VALUE_BYTES {
            return text.to_owned();
        }
        let vis_start = self
            .line_range(self.visible_range.start)
            .start
            .min(text.len());
        let vis_end = self
            .visible_range
            .end
            .checked_sub(1)
            .map_or(vis_start, |last| self.line_range(last).end)
            .min(text.len());
        let (mut start, mut end) = if vis_end.saturating_sub(vis_start) >= MAX_A11Y_VALUE_BYTES {
            (
                vis_start,
                vis_start
                    .saturating_add(MAX_A11Y_VALUE_BYTES)
                    .min(text.len()),
            )
        } else {
            let extra = MAX_A11Y_VALUE_BYTES - (vis_end.saturating_sub(vis_start));
            let s = vis_start.saturating_sub(extra / 2);
            let e = s.saturating_add(MAX_A11Y_VALUE_BYTES).min(text.len());
            let s = if e.saturating_sub(s) < MAX_A11Y_VALUE_BYTES {
                e.saturating_sub(MAX_A11Y_VALUE_BYTES)
            } else {
                s
            };
            (s, e)
        };
        while start < end && !text.is_char_boundary(start) {
            start += 1;
        }
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.get(start..end).unwrap_or_default().to_owned()
    }

    pub(super) fn line_range(&self, line: usize) -> Range<usize> {
        let count = self.line_starts.len();
        if count == 0 || line >= count {
            let end = self.edit.len();
            return end..end;
        }
        let start = self.line_starts[line];
        let end = if line + 1 < count {
            self.line_starts[line + 1].saturating_sub(1)
        } else {
            self.edit.len()
        };
        start..end.max(start)
    }

    pub(super) fn line_text(&self, line: usize) -> &str {
        let range = self.line_range(line);
        self.edit.text().get(range).unwrap_or("")
    }

    pub(super) fn line_of_byte(&self, byte: usize) -> usize {
        if self.line_starts.is_empty() {
            return 0;
        }
        let clamped = byte.min(self.edit.len());
        self.line_starts
            .partition_point(|&start| start <= clamped)
            .saturating_sub(1)
    }

    pub(super) fn content_height(&self) -> f32 {
        let rows = if self.soft_wrap && !self.soft_wrap_rows.is_empty() {
            self.soft_wrap_rows.len()
        } else {
            self.line_count()
        };
        (rows as f32) * self.last_line_height + PAD_Y * 2.0
    }

    pub(super) fn rebuild_soft_wrap_rows(&mut self) {
        if !self.soft_wrap
            || !self.last_text_rect.width.is_finite()
            || self.last_text_rect.width <= 24.0
        {
            self.soft_wrap_rows.clear();
            self.soft_wrap_cache_key = None;
            return;
        }
        let wrap_w = (self.last_text_rect.width - 4.0).max(24.0);
        let cache_key = SoftWrapCacheKey {
            edit_revision: self.text_mutation_rev,
            wrap_width_bits: wrap_w.to_bits(),
            font_size_bits: self.last_font_size.to_bits(),
            line_height_bits: self.last_line_height.to_bits(),
            font_family: self.last_font_family.clone(),
            weight: self.last_weight,
        };
        if self.soft_wrap_cache_key.as_ref() != Some(&cache_key) {
            self.soft_wrap_rebuilds = self.soft_wrap_rebuilds.saturating_add(1);
            let lines = (0..self.line_count())
                .map(|line| WrappedLine {
                    rows: self.wrap_line(line, wrap_w, None),
                    signature: None,
                })
                .collect();
            self.soft_wrap_rows = WrapIndex::new(lines);
            self.soft_wrap_cache_key = Some(cache_key);
        }
        // Keep measured rows when they leave the viewport. Only changed
        // logical lines replace their estimate and update the prefix tree.
        for visible in &self.visible_lines {
            let i = visible.line_index;
            let Some(layout) = visible
                .layout
                .as_ref()
                .and_then(|h| h.geometry::<LineLayout>())
            else {
                continue;
            };
            let Some(shape) = layout.line() else { continue };
            let signature = geometry_signature(shape);
            if self
                .soft_wrap_rows
                .lines
                .get(i)
                .is_some_and(|l| l.signature != Some(signature))
            {
                let rows = self.wrap_line(i, wrap_w, Some(shape));
                self.soft_wrap_rows.replace(
                    i,
                    WrappedLine {
                        rows,
                        signature: Some(signature),
                    },
                );
            }
        }
    }

    fn wrap_line(
        &self,
        logical_line: usize,
        wrap_w: f32,
        shaped: Option<&meneau_text::ShapedLine>,
    ) -> Vec<SoftWrapRow> {
        let range = self.line_range(logical_line);
        let text = self.edit.text().get(range.clone()).unwrap_or_default();
        let char_w = self.last_font_size.max(1.) * 0.6;
        let row = |start: usize, end: usize, x_origin, width| SoftWrapRow {
            logical_line,
            byte_start: range.start.saturating_add(start),
            byte_end: range.start.saturating_add(end),
            x_origin,
            width,
            glyph_spans: Vec::new(),
        };
        if text.is_empty() || (shaped.is_none() && text.len() as f32 * char_w <= wrap_w) {
            return vec![row(0, text.len(), 0., text.chars().count() as f32 * char_w)];
        }
        let clusters = shaped.map(shaped_clusters).unwrap_or_default();
        let mut clusters = clusters.into_iter().peekable();
        let mut units = Vec::new();
        let mut logical_x = 0.;
        // Group graphemes covered by one ligature. BiDi run transitions can
        // jump in x, so measure each cluster by its own positive extent.
        let mut covered_until = 0;
        let mut unit_start = 0;
        let mut left = f32::INFINITY;
        let mut advance = 0.;
        for (byte, g) in TextEdit::grapheme_indices(text) {
            let end = byte.saturating_add(g.len());
            while let Some(c) = clusters.next_if(|c| c.start < end) {
                covered_until = covered_until.max(c.end.min(text.len()));
                left = left.min(c.left);
                advance += c.right - c.left;
            }
            if end < covered_until {
                continue;
            }
            if !left.is_finite() {
                left = logical_x;
                advance = g.chars().count() as f32 * char_w;
            }
            units.push((
                unit_start,
                end,
                left,
                advance,
                g.chars().all(char::is_whitespace) || !g.is_ascii(),
            ));
            logical_x += advance;
            advance = 0.;
            left = f32::INFINITY;
            unit_start = end;
        }
        let mut rows = Vec::new();
        let mut rest = units.as_slice();
        while let Some(&(start, _, _, _, _)) = rest.first() {
            let mut width = 0.;
            let mut origin = f32::INFINITY;
            let mut last_break = None;
            let mut taken = 0usize;
            let mut end = start;
            for &(_, next, x, adv, can_break) in rest {
                if taken > 0 && width + adv > wrap_w {
                    if let Some(previous) = last_break {
                        (taken, end, origin, width) = previous;
                    }
                    break;
                }
                taken = taken.saturating_add(1);
                end = next;
                origin = origin.min(x);
                width += adv;
                if can_break {
                    last_break = Some((taken, end, origin, width));
                }
            }
            rows.push(row(start, end, origin, width));
            rest = rest.get(taken..).unwrap_or_default();
        }
        // Index source glyphs once in paint order. A mixed-direction row can
        // own several disjoint spans. No glyph copies are kept off screen.
        if let Some(shape) = shaped {
            let mut cursor = 0;
            for (idx, glyph) in shape.glyphs.iter().enumerate() {
                let start = range.start.saturating_add(glyph.start);
                if !rows
                    .get(cursor)
                    .is_some_and(|r| r.byte_start <= start && start < r.byte_end)
                {
                    cursor = rows.partition_point(|r| r.byte_end <= start);
                }
                let Some(r) = rows.get_mut(cursor) else {
                    continue;
                };
                if let Some(last) = r.glyph_spans.last_mut()
                    && last.end == idx
                {
                    last.end = idx.saturating_add(1);
                } else {
                    r.glyph_spans.push(idx..idx.saturating_add(1));
                }
            }
        }
        rows
    }

    pub(super) fn visual_pos_of_byte(&self, byte: usize) -> (usize, f32) {
        let end_affinity = self.soft_wrap_end_affinity && byte == self.edit.selection().focus();
        self.visual_pos_of_byte_with_affinity(byte, end_affinity)
    }

    pub(super) fn visual_pos_of_byte_with_affinity(
        &self,
        byte: usize,
        end_affinity: bool,
    ) -> (usize, f32) {
        if self.soft_wrap && !self.soft_wrap_rows.is_empty() {
            let mut chosen = self
                .soft_wrap_rows
                .visual_index(self.line_of_byte(byte), byte);
            if end_affinity
                && chosen > 0
                && let (Some(curr), Some(prev)) = (
                    self.soft_wrap_rows.get(chosen),
                    self.soft_wrap_rows.get(chosen - 1),
                )
                && curr.byte_start == byte
                && prev.logical_line == curr.logical_line
                && prev.byte_end == byte
            {
                chosen -= 1;
            }
            if let Some(row) = self.soft_wrap_rows.get(chosen)
                && let Some(text) = self.edit.text().get(row.byte_start..row.byte_end)
            {
                let local = byte.saturating_sub(row.byte_start).min(text.len());
                let x = row
                    .projected_layout(self, text)
                    .as_ref()
                    .and_then(|h| h.geometry::<LineLayout>())
                    .and_then(LineLayout::line)
                    .map_or_else(
                        || {
                            text.get(..local).unwrap_or_default().chars().count() as f32
                                * self.last_font_size.max(1.)
                                * 0.6
                        },
                        |shape| shape.x_at_byte(text, local, Affinity::Before),
                    );
                return (chosen, x.max(0.));
            }
        }
        (self.line_of_byte(byte), self.doc_byte_to_x(byte))
    }

    pub(super) fn compute_soft_wrap_visual_row_range(
        &self,
        viewport_h: f32,
        line_height: f32,
    ) -> Range<usize> {
        visible_row_window(
            self.scroll_y,
            viewport_h,
            line_height,
            self.soft_wrap_rows.len(),
        )
    }

    pub(super) fn compute_soft_wrap_visible_range(
        &self,
        viewport_h: f32,
        line_height: f32,
    ) -> Range<usize> {
        if self.soft_wrap_rows.is_empty() {
            return self.compute_visible_range(viewport_h, line_height);
        }
        let row_range = self.compute_soft_wrap_visual_row_range(viewport_h, line_height);
        let (Some(first_row), Some(last_row)) = (
            self.soft_wrap_rows.get(row_range.start),
            row_range
                .end
                .checked_sub(1)
                .and_then(|idx| self.soft_wrap_rows.get(idx)),
        ) else {
            return 0..0;
        };
        let first_line = first_row.logical_line;
        let last_line = last_row.logical_line;
        first_line..last_line.saturating_add(1).min(self.line_count())
    }

    /// Returns the maximum vertical scroll offset for the last laid-out frame.
    ///
    /// `0.0` before the first frame, when the viewport height is not known yet.
    pub fn max_scroll_y(&self) -> f32 {
        (self.content_height() - self.last_viewport_rect.height).max(0.0)
    }

    pub(super) fn compute_visible_range(&self, viewport_h: f32, line_height: f32) -> Range<usize> {
        visible_row_window(self.scroll_y, viewport_h, line_height, self.line_count())
    }

    pub(super) fn line_byte_to_x(&self, line: usize, byte_in_line: usize) -> f32 {
        let text = self.line_text(line);
        let clamped = byte_in_line.min(text.len());
        if let Ok(idx) = self
            .visible_lines
            .binary_search_by_key(&line, |v| v.line_index)
            && let Some(cached) = self.visible_lines.get(idx)
            && let Some(shaped) = cached
                .layout
                .as_ref()
                .and_then(|h| h.geometry::<LineLayout>())
                .and_then(LineLayout::line)
        {
            return shaped.x_at_byte(text, clamped, Affinity::Before);
        }
        let prefix = text.get(..clamped).unwrap_or(text);
        prefix.chars().count() as f32 * self.last_font_size.max(1.0) * 0.6
    }

    pub(super) fn doc_byte_to_x(&self, doc_byte: usize) -> f32 {
        let line = self.line_of_byte(doc_byte);
        let range = self.line_range(line);
        self.line_byte_to_x(line, doc_byte.saturating_sub(range.start))
    }

    pub(super) fn x_to_doc_byte(&self, line: usize, content_x: f32) -> usize {
        let range = self.line_range(line);
        let text = self.edit.text().get(range.clone()).unwrap_or("");
        let x = content_x.max(0.0);
        let local_byte = if let Ok(idx) = self
            .visible_lines
            .binary_search_by_key(&line, |v| v.line_index)
            && let Some(cached) = self.visible_lines.get(idx)
            && let Some(shaped) = cached
                .layout
                .as_ref()
                .and_then(|h| h.geometry::<LineLayout>())
                .and_then(LineLayout::line)
        {
            shaped.hit_test(text, x).byte
        } else {
            let char_w = self.last_font_size.max(1.0) * 0.6;
            let idx = (x / char_w).round().max(0.0) as usize;
            text.char_indices()
                .nth(idx)
                .map_or(text.len(), |(byte, _)| byte)
        };
        range.start + local_byte
    }

    pub(super) fn wrapped_hit(&self, row: &SoftWrapRow, x: f32) -> usize {
        let Some(text) = self.edit.text().get(row.byte_start..row.byte_end) else {
            return row.byte_start;
        };
        let byte = row
            .projected_layout(self, text)
            .as_ref()
            .and_then(|h| h.geometry::<LineLayout>())
            .and_then(LineLayout::line)
            .map_or_else(
                || {
                    let col = (x / (self.last_font_size.max(1.) * 0.6)).round().max(0.) as usize;
                    text.char_indices()
                        .nth(col)
                        .map_or(text.len(), |(byte, _)| byte)
                },
                |shape| shape.hit_test(text, x).byte,
            );
        row.byte_start.saturating_add(byte.min(text.len()))
    }

    pub(super) fn point_to_doc_byte(&self, position: Point) -> usize {
        self.point_to_doc_byte_with_affinity(position).0
    }

    pub(super) fn point_to_doc_byte_with_affinity(&self, position: Point) -> (usize, bool) {
        let lh = self.last_line_height.max(1.0);
        let rel_y = (position.y - self.last_text_rect.y + self.scroll_y - PAD_Y).max(0.0);
        let v_idx =
            ((rel_y / lh).floor() as usize).min(self.soft_wrap_rows.len().saturating_sub(1));
        if self.soft_wrap
            && let Some(row) = self.soft_wrap_rows.get(v_idx)
        {
            let byte = self.wrapped_hit(row, (position.x - self.last_text_rect.x).max(0.));
            let end_affinity = byte == row.byte_end
                && row.byte_end > row.byte_start
                && self.soft_wrap_rows.get(v_idx + 1).is_some_and(|next| {
                    next.logical_line == row.logical_line && next.byte_start == byte
                });
            return (byte, end_affinity);
        }
        let line = ((rel_y / lh).floor() as usize).min(self.line_count().saturating_sub(1));
        let content_x = (position.x - self.last_text_rect.x + self.scroll_x).max(0.0);
        (self.x_to_doc_byte(line, content_x), false)
    }

    pub(super) fn ensure_caret_visible(&mut self) {
        if self.soft_wrap {
            self.rebuild_soft_wrap_rows();
            self.scroll_x = 0.0;
        }
        let vp_h = self.last_viewport_rect.height;
        let text_w = self.last_text_rect.width;
        let lh = self.last_line_height.max(1.0);
        let focus = self.edit.selection().focus();
        let (line, _) = self.visual_pos_of_byte(focus);

        if vp_h > lh {
            let line_top = PAD_Y + (line as f32) * lh;
            let line_bottom = line_top + lh;
            if line_top < self.scroll_y + PAD_Y {
                self.scroll_y = (line_top - PAD_Y).max(0.0);
            } else if line_bottom > self.scroll_y + vp_h - PAD_Y {
                self.scroll_y = (line_bottom - vp_h + PAD_Y).max(0.0);
            }
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y());
        }

        if !self.soft_wrap && text_w > 16.0 {
            let caret_x = self.doc_byte_to_x(focus);
            let margin = 12.0f32.min(text_w * 0.25);
            if caret_x < self.scroll_x + margin {
                self.scroll_x = (caret_x - margin).max(0.0);
            } else if caret_x > self.scroll_x + text_w - margin {
                self.scroll_x = (caret_x - text_w + margin).max(0.0);
            }
        }
    }

    pub(super) fn sync_signals(
        &mut self,
        cx: &mut EntityContext<'_, Self>,
        text_changed: bool,
    ) -> Option<SharedString> {
        if !self.edit.is_composing() && self.preedit.take().is_some() {
            cx.emit(TextAreaEvent::PreeditChanged(None));
        }
        let text_changed = text_changed && self.edit.text() != self.committed.as_str();
        if text_changed && self.controlled.is_some() {
            // Derive a single contiguous replacement for compound editor commands
            // (indentation, paste, paired delimiters), preserving the post-edit
            // selection relative to the replacement text, then discard the proposal.
            let old = self.committed.as_str();
            let raw_sel = self.edit.selection();
            self.edit.set_selection(raw_sel.anchor(), raw_sel.focus());
            let new = self.edit.text();
            let new_sel = self.edit.selection();
            let max_prefix = self.last_selection.start().min(new_sel.start());
            let mut start = old
                .bytes()
                .zip(new.bytes())
                .take(max_prefix)
                .take_while(|(a, b)| a == b)
                .count();
            while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
                start -= 1;
            }
            let max_suffix = (old.len() - self.last_selection.end()).min(new.len() - new_sel.end());
            let mut suffix = old[start..]
                .bytes()
                .rev()
                .zip(new[start..].bytes().rev())
                .take(max_suffix)
                .take_while(|(a, b)| a == b)
                .count();
            while !old.is_char_boundary(old.len() - suffix)
                || !new.is_char_boundary(new.len() - suffix)
            {
                suffix -= 1;
            }
            let replacement = &new[start..new.len() - suffix];
            let suggested = TextSelection::new(
                new_sel
                    .anchor()
                    .saturating_sub(start)
                    .min(replacement.len()),
                new_sel.focus().saturating_sub(start).min(replacement.len()),
            );
            let intent = EditIntent::ReplaceRange {
                range: self.absolute(start)..self.absolute(old.len() - suffix),
                text: replacement.into(),
            };
            self.edit.set_text(old);
            self.edit
                .set_selection(self.last_selection.anchor(), self.last_selection.focus());
            self.rebuild_line_index();
            self.propose_input_with_selection(intent, Some(suggested), cx);
            cx.notify();
            return None;
        }
        if self.edit.selection() != self.last_selection {
            self.last_selection = self.edit.selection();
            cx.emit(TextAreaEvent::SelectionChanged(TextSelection::new(
                self.absolute(self.last_selection.anchor()),
                self.absolute(self.last_selection.focus()),
            )));
        }
        let count = self.line_count();
        self.line_count_signal.set(count, cx.app());
        let pos = compute_cursor_1based(
            self.edit.text(),
            &self.line_starts,
            self.edit.selection().focus(),
        );
        self.cursor_pos_signal.set(pos, cx.app());
        self.scroll_y_signal.set(px(self.scroll_y), cx.app());
        cx.notify();
        if text_changed {
            let shared = SharedString::from(self.edit.text().to_owned());
            self.revision += 1;
            self.committed = shared.clone();
            cx.emit(TextAreaEvent::Changed(shared.clone()));
            Some(shared)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct AreaScrollbarGeometry {
    pub(super) track_visual: Rect,
    pub(super) track_hit: Rect,
    pub(super) thumb_visual: Rect,
    pub(super) travel: f32,
}

fn visible_row_window(
    scroll_y: f32,
    viewport_h: f32,
    line_height: f32,
    total_rows: usize,
) -> Range<usize> {
    if total_rows == 0 {
        return 0..0;
    }
    let lh = if line_height.is_finite() && line_height > 0.0 {
        line_height.max(1.0)
    } else {
        1.0
    };
    let scroll = if scroll_y.is_finite() && scroll_y > 0.0 {
        scroll_y
    } else {
        0.0
    };
    let eff_h = if viewport_h.is_finite() && viewport_h > 1.0 {
        viewport_h
    } else if viewport_h.is_infinite() && viewport_h.is_sign_positive() {
        f32::MAX
    } else {
        600.0
    };
    let first_f = ((scroll - PAD_Y).max(0.0) / lh).floor();
    let first = if first_f.is_finite() && first_f > 0.0 {
        (first_f as usize).min(total_rows)
    } else if first_f.is_infinite() && first_f.is_sign_positive() {
        total_rows
    } else {
        0
    };
    let end_y = scroll + eff_h;
    let last_base = if end_y.is_finite() && end_y > 0.0 {
        let rows_f = (end_y / lh).ceil();
        if rows_f.is_finite() && rows_f > 0.0 {
            (rows_f as usize).min(total_rows)
        } else {
            total_rows
        }
    } else if end_y.is_infinite() && end_y.is_sign_positive() {
        total_rows
    } else {
        0
    };
    let start = first.saturating_sub(OVERSCAN_LINES).min(total_rows);
    let last = last_base.saturating_add(OVERSCAN_LINES).min(total_rows);
    start..last.max(start)
}

#[derive(Debug)]
struct WrappedLine {
    rows: Vec<SoftWrapRow>,
    signature: Option<u64>,
}

/// One-based Fenwick tree of visual heights. Build in linear time and
/// update or locate a logical line in logarithmic time.
#[derive(Default, Debug)]
pub(super) struct WrapIndex {
    lines: Vec<WrappedLine>,
    tree: Vec<usize>,
    updates: usize,
}

impl WrapIndex {
    fn new(lines: Vec<WrappedLine>) -> Self {
        let mut tree = vec![0usize; lines.len().saturating_add(1)];
        for (i, line) in lines.iter().enumerate() {
            let n = i.saturating_add(1);
            if let Some(node) = tree.get_mut(n) {
                *node = node.saturating_add(line.rows.len());
                let count = *node;
                if let Some(parent) = tree.get_mut(n.saturating_add(n & n.wrapping_neg())) {
                    *parent = parent.saturating_add(count);
                }
            }
        }
        Self {
            lines,
            tree,
            updates: 0,
        }
    }

    fn replace(&mut self, index: usize, line: WrappedLine) {
        let Some(slot) = self.lines.get_mut(index) else {
            return;
        };
        let before = slot.rows.len();
        let after = line.rows.len();
        *slot = line;
        self.updates = self.updates.saturating_add(1);
        if before == after {
            return;
        }
        let mut n = index.saturating_add(1);
        while let Some(sum) = self.tree.get_mut(n) {
            *sum = sum.saturating_sub(before).saturating_add(after);
            n = n.saturating_add(n & n.wrapping_neg());
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
    pub(super) fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
    pub(super) fn len(&self) -> usize {
        self.prefix(self.lines.len())
    }

    fn prefix(&self, mut n: usize) -> usize {
        let mut total = 0usize;
        while n > 0
            && let Some(count) = self.tree.get(n)
        {
            total = total.saturating_add(*count);
            n &= n.saturating_sub(1);
        }
        total
    }

    fn visual_index(&self, line: usize, byte: usize) -> usize {
        self.prefix(line)
            .saturating_add(self.lines.get(line).map_or(0, |l| {
                l.rows
                    .partition_point(|r| r.byte_start <= byte)
                    .saturating_sub(1)
            }))
    }

    pub(super) fn get(&self, mut row: usize) -> Option<&SoftWrapRow> {
        let mut line = 0usize;
        let mut bit = self.lines.len().checked_next_power_of_two()?;
        while bit > 0 {
            let next = line.saturating_add(bit);
            if let Some(&sum) = self.tree.get(next)
                && sum <= row
            {
                line = next;
                row = row.saturating_sub(sum);
            }
            bit >>= 1;
        }
        self.lines.get(line)?.rows.get(row)
    }

    #[cfg(test)]
    fn iter(&self) -> impl Iterator<Item = &SoftWrapRow> {
        self.lines.iter().flat_map(|l| l.rows.iter())
    }
}

fn geometry_signature(shape: &meneau_text::ShapedLine) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    (shape.width.to_bits(), shape.rtl).hash(&mut hash);
    for g in &shape.glyphs {
        (
            g.start,
            g.end,
            g.x.to_bits(),
            g.width.to_bits(),
            g.rtl,
            g.level,
        )
            .hash(&mut hash);
    }
    hash.finish()
}

struct ShapedCluster {
    start: usize,
    end: usize,
    left: f32,
    right: f32,
}

fn shaped_clusters(shape: &meneau_text::ShapedLine) -> Vec<ShapedCluster> {
    let mut clusters = shape
        .glyphs
        .iter()
        .filter_map(|g| {
            let right = g.x + g.width;
            (g.x.is_finite() && right.is_finite() && g.width >= 0. && g.start < g.end).then_some(
                ShapedCluster {
                    start: g.start,
                    end: g.end,
                    left: g.x,
                    right,
                },
            )
        })
        .collect::<Vec<_>>();
    if !clusters.is_sorted_by_key(|c| (c.start, c.end)) {
        clusters.sort_unstable_by_key(|c| (c.start, c.end));
    }
    clusters.dedup_by(|next, prev| {
        if (next.start, next.end) != (prev.start, prev.end) {
            return false;
        }
        prev.left = prev.left.min(next.left);
        prev.right = prev.right.max(next.right);
        true
    });
    clusters
}

pub(super) fn is_bracket_byte(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'[' | b']' | b'{' | b'}')
}

pub(super) fn compute_line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

pub(super) fn compute_cursor_1based(
    text: &str,
    line_starts: &[usize],
    focus: usize,
) -> (usize, usize) {
    let clamped = focus.min(text.len());
    let line_idx = line_starts
        .partition_point(|&s| s <= clamped)
        .saturating_sub(1);
    let line_start = line_starts.get(line_idx).copied().unwrap_or(0);
    let col = text
        .get(line_start..clamped)
        .map_or(0, |s| s.chars().count());
    (line_idx + 1, col + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::store::AppContext;

    #[test]
    fn outdent_clears_whitespace_only_buffer_with_valid_selection() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextAreaModel::new("    ", ecx));
        model.update(&mut cx, |m, ecx| {
            assert!(m.outdent_lines(4));
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "");
            assert_eq!(m.edit.text(), "");
            assert_eq!(m.selection(), TextSelection::caret(0));
            assert!(m.edit.undo());
            assert_eq!(m.edit.text(), "    ");
        });
    }

    #[test]
    fn outdent_excludes_trailing_line_when_selection_ends_at_col_zero() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextAreaModel::new("    alpha\n    beta\n    gamma", ecx));
        model.update(&mut cx, |m, ecx| {
            let line2_start = m.line_range(2).start;
            m.edit.set_selection(0, line2_start);
            assert_eq!(m.selected_line_range(), Some((1, 2)));
            assert!(m.outdent_lines(4));
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "alpha\nbeta\n    gamma");
            let sel = m.selection();
            assert!(sel.start() <= m.text().len() && sel.end() <= m.text().len());
            assert!(m.text().is_char_boundary(sel.anchor()));
            assert!(m.text().is_char_boundary(sel.focus()));
        });
    }

    #[test]
    fn outdent_still_affects_line_for_collapsed_caret_at_col_zero() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextAreaModel::new("    alpha\n    beta", ecx));
        model.update(&mut cx, |m, ecx| {
            let line1_start = m.line_range(1).start;
            m.edit.set_selection(line1_start, line1_start);
            assert!(m.outdent_lines(4));
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "    alpha\nbeta");
        });
    }

    #[test]
    fn replace_byte_range_rejects_mid_grapheme_without_corrupting_text() {
        let mut cx = AppContext::new();

        // Combining mark cluster: "Xe\u{301}" (bytes: 'X' 0..1, 'e' 1..2, '\u{301}' 2..4)
        let combining = cx.new_entity(|ecx| TextAreaModel::new("Xe\u{301}", ecx));
        combining.update(&mut cx, |m, ecx| {
            // Mid-cluster deletion MUST return None and MUST NOT delete 'X'!
            assert!(m.replace_byte_range(1, 2, "", ecx).is_none());
            assert_eq!(m.text(), "Xe\u{301}");
            assert!(m.replace_byte_range(1, 2, "Z", ecx).is_none());
            assert_eq!(m.text(), "Xe\u{301}");
            // Reverse range (start > end) must return None without mutating.
            assert!(m.replace_byte_range(4, 1, "", ecx).is_none());
            assert_eq!(m.text(), "Xe\u{301}");
            // Valid full-cluster deletion with prior reversed selection succeeds cleanly.
            m.edit.set_selection(4, 1);
            assert_eq!(m.replace_byte_range(1, 4, "", ecx).as_deref(), Some("X"));
            assert_eq!(m.text(), "X");
        });

        // ZWJ emoji sequence: "A👨‍👩‍👧‍👦B"
        let zwj_text = "A\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}B";
        let zwj = cx.new_entity(|ecx| TextAreaModel::new(zwj_text, ecx));
        zwj.update(&mut cx, |m, ecx| {
            let mid = 1 + '\u{1F468}'.len_utf8();
            assert!(m.replace_byte_range(1, mid, "", ecx).is_none());
            assert_eq!(m.text(), zwj_text);
            let cluster_end = zwj_text.len() - 1;
            assert_eq!(
                m.replace_byte_range(1, cluster_end, "", ecx).as_deref(),
                Some("AB")
            );
        });

        // Regional indicator flag emoji: "A🇺🇸B"
        let flag_text = "A\u{1F1FA}\u{1F1F8}B";
        let flag = cx.new_entity(|ecx| TextAreaModel::new(flag_text, ecx));
        flag.update(&mut cx, |m, ecx| {
            let mid = 1 + '\u{1F1FA}'.len_utf8();
            assert!(m.replace_byte_range(1, mid, "", ecx).is_none());
            assert_eq!(m.text(), flag_text);
            let cluster_end = flag_text.len() - 1;
            assert_eq!(
                m.replace_byte_range(1, cluster_end, "!", ecx).as_deref(),
                Some("A!B")
            );
        });
    }

    #[test]
    fn soft_wrap_handles_beyond_512_lines_without_truncation() {
        use crate::runtime::widgets::text_area;
        use crate::runtime::{
            AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View, WindowContext,
        };
        use meneau_core::Size;

        struct WrapView {
            model: crate::runtime::Entity<TextAreaModel>,
        }
        impl View for WrapView {
            fn view(&self, _cx: &Ui<Self>) -> Node {
                text_area(&self.model)
                    .w(240.0)
                    .h(160.0)
                    .soft_wrap(true)
                    .into_node()
            }
        }

        let counts: &[usize] = if cfg!(miri) {
            &[64]
        } else {
            &[511, 512, 513, 600]
        };
        for &count in counts {
            let mut cx = AppContext::new();
            let doc = (0..count)
                .map(|i| format!("line-{i:04}"))
                .collect::<Vec<_>>()
                .join("\n");
            let model = cx.new_entity(|ecx| TextAreaModel::new(doc, ecx));
            let view = cx.new_entity(|_| WrapView {
                model: model.clone(),
            });
            let root = AnyView::from_view(view);
            let mut window = WindowContext::new(Size::new(260.0, 200.0), 1.0);
            let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

            model.update(&mut cx, |m, ecx| {
                assert_eq!(m.line_count(), count);
                assert!(
                    m.soft_wrap_rows.len() >= count,
                    "soft_wrap_rows must cover all {count} lines, got {}",
                    m.soft_wrap_rows.len()
                );
                let last_line = count - 1;
                let last_start = m.line_range(last_line).start;
                let (v_row, _) = m.visual_pos_of_byte(last_start);
                assert!(
                    v_row >= last_line,
                    "caret on line {last_line} must map to visual row >= {last_line}, got {v_row}"
                );
                let expected_min_h = (count as f32) * m.last_line_height + PAD_Y * 2.0;
                assert!(
                    m.content_height() >= expected_min_h - 0.1,
                    "content_height {} must include all {count} lines (min {expected_min_h})",
                    m.content_height()
                );
                m.scroll_to_bottom(ecx);
            });

            let scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
            let expected_last = format!("line-{:04}", count - 1);
            assert!(
                scene
                    .texts()
                    .iter()
                    .any(|run| run.text.as_ref() == expected_last),
                "scrolled scene must render last line {expected_last:?}"
            );
        }
    }

    #[test]
    fn soft_wrap_caret_viewport_point_and_point_to_line_col_match_wrapped_rows() {
        use crate::runtime::widgets::text_area;
        use crate::runtime::{
            AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View, WindowContext,
        };
        use meneau_core::Size;

        struct WrapView {
            model: crate::runtime::Entity<TextAreaModel>,
        }
        impl View for WrapView {
            fn view(&self, _cx: &Ui<Self>) -> Node {
                text_area(&self.model)
                    .w(120.0)
                    .h(160.0)
                    .soft_wrap(true)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        // Long first line wraps into multiple visual rows, followed by second logical line.
        let line0 = "aaaaabbbbbcccccdddddeeeeefffff";
        let doc = format!("{line0}\nsecond");
        let model = cx.new_entity(|ecx| TextAreaModel::new(doc, ecx));
        let view = cx.new_entity(|_| WrapView {
            model: model.clone(),
        });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(140.0, 200.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        model.update(&mut cx, |m, _ecx| {
            assert!(
                m.soft_wrap_rows.len() >= 3,
                "expected line 0 to wrap into multiple visual rows, got {:?}",
                m.soft_wrap_rows
            );
            let row1 = m.soft_wrap_rows.get(1).unwrap().clone();
            assert_eq!(row1.logical_line, 0);
            let target_byte = row1.byte_start + 2;
            m.edit.move_to(target_byte, false);
            let caret_pt = m.caret_viewport_point().expect("caret viewport point");
            let lh = m.last_line_height;
            let expected_y = PAD_Y + 2.0 * lh;
            assert!(
                (caret_pt.y - expected_y).abs() < 1.0,
                "caret_viewport_point y={} should sit on wrapped visual row 1 bottom ({expected_y})",
                caret_pt.y
            );
            assert!(
                caret_pt.x < m.last_viewport_rect.width - 24.0,
                "caret_viewport_point x={} should use wrapped row-local x",
                caret_pt.x
            );

            // Hit-testing visual row 1 maps back to logical line 1 (1-based) at wrapped column.
            let hit_pt = Point::new(
                m.last_text_rect.x + m.last_font_size * 0.6 * 2.0,
                m.last_text_rect.y + PAD_Y + lh * 1.5,
            );
            let (hit_line, hit_col) = m.point_to_line_col(hit_pt).expect("hit on wrapped row 1");
            assert_eq!(hit_line, 1);
            assert!(
                hit_col > row1.byte_start,
                "hit_col {hit_col} should reflect wrapped row offset {}",
                row1.byte_start
            );

            // Hit-testing the visual row of logical line 2 maps to logical line 2.
            let line2_vrow = m
                .soft_wrap_rows
                .iter()
                .position(|r| r.logical_line == 1)
                .expect("visual row for line 2");
            let line2_pt = Point::new(
                m.last_text_rect.x + 2.0,
                m.last_text_rect.y + PAD_Y + (line2_vrow as f32 + 0.5) * lh,
            );
            assert_eq!(m.point_to_line_col(line2_pt), Some((2, 1)));
        });
    }

    #[test]
    fn tab_spaces_clamps_huge_values_and_a11y_set_value_normalizes() {
        use std::cell::RefCell;
        use std::rc::Rc;

        use crate::runtime::widgets::text_area;
        use crate::runtime::{
            AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View, WindowContext,
        };
        use meneau_core::{
            A11yAction, A11yActionKind, AccessibilityRole, InputEvent, InputKey, KeyState,
            Modifiers, Size,
        };

        struct AreaView {
            model: crate::runtime::Entity<TextAreaModel>,
            changes: Rc<RefCell<Vec<String>>>,
        }
        impl View for AreaView {
            fn view(&self, _cx: &Ui<Self>) -> Node {
                let changes = Rc::clone(&self.changes);
                text_area(&self.model)
                    .w(240.0)
                    .h(120.0)
                    .tab_spaces(usize::MAX)
                    .on_change(move |val, _, _| {
                        changes.borrow_mut().push(val.as_str().to_owned());
                    })
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextAreaModel::new("", ecx));
        let focus_id = model.read(&cx).expect("model").focus_id();
        let changes = Rc::new(RefCell::new(Vec::new()));
        let view = cx.new_entity(|_| AreaView {
            model: model.clone(),
            changes: Rc::clone(&changes),
        });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(260.0, 140.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.focus(focus_id);

        // Tab with tab_spaces(usize::MAX) must clamp to MAX_TAB_SPACES and never panic.
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Tab,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(
            model.read(&cx).map(|m| m.text().len()),
            Some(super::super::MAX_TAB_SPACES)
        );
        changes.borrow_mut().clear();

        // A11y SetValue("a\r\nb") commits "a\nb" and passes "a\nb" to on_change only on change.
        let target = window
            .accessibility()
            .expect("a11y tree")
            .iter()
            .find(|n| n.role == AccessibilityRole::MultilineTextInput)
            .expect("multiline input node")
            .id;
        assert!(window.accessibility_action(
            A11yAction {
                target,
                kind: A11yActionKind::SetValue("a\r\nb".to_owned()),
            },
            &mut cx,
        ));
        assert_eq!(model.read(&cx).map(|m| m.text()), Some("a\nb"));
        assert_eq!(*changes.borrow(), vec!["a\nb".to_owned()]);

        // Repeating equivalent normalized text must be a no-op (returns false,
        // does not clear undo history or move caret, and does not re-fire on_change).
        assert!(!window.accessibility_action(
            A11yAction {
                target,
                kind: A11yActionKind::SetValue("a\r\nb".to_owned()),
            },
            &mut cx,
        ));
        assert_eq!(*changes.borrow(), vec!["a\nb".to_owned()]);
    }

    #[test]
    fn post_edit_grapheme_fusion_in_text_area_preserves_caret_and_undo_redo() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextAreaModel::new("A\u{1F1E6}X\u{1F1E7}", ecx));
        model.update(&mut cx, |m, ecx| {
            assert_eq!(
                m.replace_byte_range(5, 6, "", ecx).as_deref(),
                Some("A\u{1F1E6}\u{1F1E7}")
            );
            let sel = m.selection();
            assert!(m.edit.is_grapheme_boundary(sel.anchor()));
            assert!(m.edit.is_grapheme_boundary(sel.focus()));
            assert_eq!(sel, TextSelection::caret(9));

            // Backspace deletes only the fused flag, keeping 'A'.
            assert!(m.edit.backspace());
            m.rebuild_line_index();
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "A");
            assert_eq!(m.selection(), TextSelection::caret(1));

            // Undo & redo keep valid grapheme boundaries at every step.
            assert!(m.edit.undo());
            m.rebuild_line_index();
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "A\u{1F1E6}\u{1F1E7}");
            assert!(m.edit.is_grapheme_boundary(m.selection().focus()));

            assert!(m.edit.undo());
            m.rebuild_line_index();
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "A\u{1F1E6}X\u{1F1E7}");
            assert!(m.edit.is_grapheme_boundary(m.selection().anchor()));
            assert!(m.edit.is_grapheme_boundary(m.selection().focus()));

            assert!(m.edit.redo());
            m.rebuild_line_index();
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "A\u{1F1E6}\u{1F1E7}");
            assert!(m.edit.is_grapheme_boundary(m.selection().focus()));
        });
    }

    #[test]
    fn soft_wrap_f32_max_height_never_panics_and_100k_lines_reuse_cache() {
        use crate::runtime::widgets::text_area;
        use crate::runtime::{
            AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View, WindowContext,
        };
        use meneau_core::Size;

        struct MaxHeightView {
            model: crate::runtime::Entity<TextAreaModel>,
            height: f32,
        }
        impl View for MaxHeightView {
            fn view(&self, _cx: &Ui<Self>) -> Node {
                text_area(&self.model)
                    .w(240.0)
                    .h(px(self.height))
                    .soft_wrap(true)
                    .into_node()
            }
        }

        // 1. h(px(f32::MAX)) with soft_wrap(true) must never panic.
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextAreaModel::new("hello world\nsecond line", ecx));
        let view = cx.new_entity(|_| MaxHeightView {
            model: model.clone(),
            height: f32::MAX,
        });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(300.0, 200.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let m = model.read(&cx).expect("model");
        let vis = m.compute_visible_range(f32::MAX, 19.0);
        assert_eq!(vis, 0..2);
        let sw = m.compute_soft_wrap_visible_range(f32::MAX, 19.0);
        assert_eq!(sw, 0..2);

        // 2. Large-document soft-wrap cache reuse on unchanged frames & bounded A11y value.
        let line_count = if cfg!(miri) { 24usize } else { 100_000usize };
        let mut big_doc = String::with_capacity(line_count * 6);
        for i in 0..line_count {
            if i > 0 {
                big_doc.push('\n');
            }
            big_doc.push_str("abcde");
        }
        let big_model = cx.new_entity(|ecx| TextAreaModel::new(big_doc, ecx));
        let big_view = cx.new_entity(|_| MaxHeightView {
            model: big_model.clone(),
            height: 200.0,
        });
        let big_root = AnyView::from_view(big_view);
        let mut big_win = WindowContext::new(Size::new(300.0, 220.0), 1.0);
        let _ = big_win.render_root(&big_root, &mut cx, &mut MonospaceEstimateMeasurer);
        let rebuilds_after_first = big_model.read(&cx).expect("model").soft_wrap_rebuilds;
        assert_eq!(rebuilds_after_first, 1);

        // Second & third unchanged renders reuse soft_wrap_rows cache without rebuilding.
        let _ = big_win.render_root(&big_root, &mut cx, &mut MonospaceEstimateMeasurer);
        let _ = big_win.render_root(&big_root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert_eq!(
            big_model.read(&cx).expect("model").soft_wrap_rebuilds,
            1,
            "unchanged frames must reuse cached soft_wrap_rows"
        );

        // A11y value is bounded to <= 64 KiB on huge documents.
        let a11y_val = big_win
            .accessibility()
            .expect("a11y")
            .iter()
            .find(|n| n.role == meneau_core::AccessibilityRole::MultilineTextInput)
            .and_then(|n| n.value.as_ref())
            .expect("a11y value");
        assert!(
            a11y_val.len() <= MAX_A11Y_VALUE_BYTES,
            "A11y value len {} exceeded {} bytes",
            a11y_val.len(),
            MAX_A11Y_VALUE_BYTES
        );
    }

    fn synthetic_layout(text: &str, geometry: &[(f32, f32, bool)]) -> meneau_core::LayoutHandle {
        use meneau_text::{FontId, ShapedGlyph, ShapedLine, TextStyle};
        use std::sync::Arc;
        let glyphs = text
            .char_indices()
            .zip(geometry)
            .map(|((start, c), &(x, width, rtl))| ShapedGlyph {
                font: FontId::synthetic(),
                glyph_id: 1,
                font_size: 13.,
                start,
                end: start + c.len_utf8(),
                x,
                y: -10.,
                width,
                rtl,
                level: u8::from(rtl),
                fake_italic: false,
            })
            .collect();
        LineLayout::single(
            Arc::from(text),
            0,
            1,
            1.,
            Arc::new(ShapedLine {
                style: TextStyle::default(),
                width: geometry.iter().map(|g| g.1).sum(),
                ascent: 14.,
                descent: 4.,
                line_height: 19.,
                rtl: geometry[0].2,
                glyphs,
            }),
        )
    }

    #[test]
    fn wrap_updates_only_newly_shaped_lines_on_round_trip() {
        let mut cx = AppContext::new();
        let line_count = if cfg!(miri) { 160usize } else { 100_000usize };
        let scan_limit = if cfg!(miri) { 24usize } else { 120usize };
        let model =
            cx.new_entity(|cx| TextAreaModel::new("abcd\n".repeat(line_count - 1) + "abcd", cx));
        let layout = synthetic_layout(
            "abcd",
            &[
                (0., 14., false),
                (14., 14., false),
                (28., 14., false),
                (42., 14., false),
            ],
        );
        model.update(&mut cx, |m, _| {
            m.soft_wrap = true;
            m.last_text_rect = Rect::new(0., 0., 44., 200.);
            m.last_font_size = 13.;
            m.last_line_height = 19.;
            m.rebuild_soft_wrap_rows();
            assert_eq!(m.soft_wrap_rows.len(), line_count);
            let mut measured = std::collections::HashSet::new();
            for pos in (0..scan_limit).chain((0..scan_limit).rev()) {
                m.scroll_y = pos as f32 * 19.;
                let visible = m.compute_soft_wrap_visible_range(200., 19.);
                assert!(visible.len() < 32);
                measured.extend(visible.clone());
                m.visible_lines = visible
                    .map(|line_index| super::super::CachedVisibleLine {
                        line_index,
                        layout: Some(layout.clone()),
                    })
                    .collect();
                m.rebuild_soft_wrap_rows();
                assert_eq!(m.soft_wrap_rebuilds, 1);
                assert_eq!(m.soft_wrap_rows.updates, measured.len());
                assert_eq!(m.soft_wrap_rows.len(), line_count + measured.len());
                let last = m.soft_wrap_rows.len() - 1;
                assert_eq!(
                    m.soft_wrap_rows.get(last).unwrap().logical_line,
                    line_count - 1
                );
                assert_eq!(
                    m.soft_wrap_rows.visual_index(line_count - 1, m.edit.len()),
                    last
                );
            }
        });
    }

    #[test]
    fn wrap_uses_positive_cluster_advances_and_invalidates_equal_width_geometry() {
        let mut cx = AppContext::new();
        for (text, geometry) in [
            (
                "\u{5d0}\u{5d1}\u{5d2}\u{5d3}\u{5d4}\u{5d5}",
                [
                    (40., 8., true),
                    (32., 8., true),
                    (24., 8., true),
                    (16., 8., true),
                    (8., 8., true),
                    (0., 8., true),
                ],
            ),
            (
                "a\u{5d0}\u{5d1}\u{5d2}\u{5d3}b",
                [
                    (0., 8., false),
                    (32., 8., true),
                    (24., 8., true),
                    (16., 8., true),
                    (8., 8., true),
                    (40., 8., false),
                ],
            ),
            (
                "a\u{5d0}\u{5d1}bcd",
                [
                    (0., 8., false),
                    (16., 8., true),
                    (8., 8., true),
                    (24., 8., false),
                    (32., 8., false),
                    (40., 8., false),
                ],
            ),
        ] {
            let model = cx.new_entity(|cx| TextAreaModel::new(text, cx));
            model.update(&mut cx, |m, _| {
                m.soft_wrap = true;
                m.last_text_rect = Rect::new(0., 0., 28., 200.);
                m.visible_lines = vec![super::super::CachedVisibleLine {
                    line_index: 0,
                    layout: Some(synthetic_layout(text, &geometry)),
                }];
                m.rebuild_soft_wrap_rows();
                assert_eq!(m.soft_wrap_rows.len(), 2);
                for row in m.soft_wrap_rows.iter() {
                    assert_eq!(row.width, 24.);
                    assert_eq!(text[row.byte_start..row.byte_end].chars().count(), 3);
                    assert_eq!(row.glyph_spans.iter().map(Range::len).sum::<usize>(), 3);
                    let layout = row
                        .projected_layout(m, &text[row.byte_start..row.byte_end])
                        .unwrap();
                    let shape = layout.geometry::<LineLayout>().unwrap().line().unwrap();
                    assert!(
                        shape
                            .glyphs
                            .iter()
                            .all(|g| g.x >= 0. && g.x + g.width <= row.width)
                    );
                }
            });
        }
        let model = cx.new_entity(|cx| TextAreaModel::new("abcd", cx));
        model.update(&mut cx, |m, _| {
            m.soft_wrap = true;
            m.last_text_rect = Rect::new(0., 0., 28., 200.);
            for (geometry, end) in [
                (
                    [
                        (0., 8., false),
                        (8., 8., false),
                        (16., 8., false),
                        (24., 8., false),
                    ],
                    3,
                ),
                (
                    [
                        (0., 10., false),
                        (10., 10., false),
                        (20., 10., false),
                        (30., 2., false),
                    ],
                    2,
                ),
            ] {
                m.visible_lines = vec![super::super::CachedVisibleLine {
                    line_index: 0,
                    layout: Some(synthetic_layout("abcd", &geometry)),
                }];
                m.rebuild_soft_wrap_rows();
                assert_eq!(m.soft_wrap_rows.get(0).unwrap().byte_end, end);
                assert_eq!(m.soft_wrap_rebuilds, 1);
            }
        });
    }

    #[test]
    fn soft_wrap_4000_char_shaped_line_wraps_linearly_and_matches_x_at_byte() {
        use meneau_text::{FontId, ShapedGlyph, ShapedLine, TextStyle};
        use std::sync::Arc;

        let mut cx = AppContext::new();
        let char_count = if cfg!(miri) { 200usize } else { 4_000usize };
        let expected_rows = char_count / 20;
        let line_text = "a".repeat(char_count);
        let glyphs: Vec<ShapedGlyph> = (0..char_count)
            .map(|i| ShapedGlyph {
                font: FontId::synthetic(),
                glyph_id: 1,
                font_size: 13.0,
                start: i,
                end: i + 1,
                x: i as f32 * 8.0,
                y: -10.0,
                width: 8.0,
                rtl: false,
                level: 0,
                fake_italic: false,
            })
            .collect();
        let shaped = Arc::new(ShapedLine {
            style: TextStyle::default(),
            width: char_count as f32 * 8.0,
            ascent: 14.0,
            descent: 4.0,
            line_height: 19.0,
            rtl: false,
            glyphs,
        });
        let layout = LineLayout::single(Arc::from(line_text.as_str()), 0, 1, 1.0, shaped);

        let model = cx.new_entity(|ecx| TextAreaModel::new(line_text, ecx));
        model.update(&mut cx, |m, _| {
            m.soft_wrap = true;
            m.last_text_rect = Rect::new(0.0, 0.0, 164.0, 200.0); // wrap_w = 160.0 -> 20 chars/row
            m.last_font_size = 13.0;
            m.last_line_height = 19.0;
            m.visible_lines = vec![super::super::CachedVisibleLine {
                line_index: 0,
                layout: Some(layout),
            }];
            m.rebuild_soft_wrap_rows();
            assert_eq!(m.soft_wrap_rows.len(), expected_rows);
            assert_eq!(m.soft_wrap_rows.get(0).unwrap().byte_start, 0);
            assert_eq!(m.soft_wrap_rows.get(0).unwrap().byte_end, 20);
            assert_eq!(m.soft_wrap_rows.get(1).unwrap().byte_start, 20);
            assert_eq!(m.soft_wrap_rows.get(1).unwrap().x_origin, 160.0);
            assert_eq!(
                m.soft_wrap_rows.get(expected_rows - 1).unwrap().byte_end,
                char_count
            );
            for (i, row) in m.soft_wrap_rows.iter().enumerate() {
                assert_eq!(row.glyph_spans, vec![i * 20..i * 20 + 20]);
                let handle = row
                    .projected_layout(m, &m.text()[row.byte_start..row.byte_end])
                    .unwrap();
                let shape = handle.geometry::<LineLayout>().unwrap().line().unwrap();
                assert_eq!(shape.glyphs.len(), 20);
                assert_eq!(shape.glyphs[0].x, 0.);
                assert_eq!(shape.glyphs[19].end, 20);
            }
        });
    }

    #[test]
    fn soft_wrap_never_splits_graphemes_and_preserves_row_end_affinity() {
        use crate::runtime::widgets::text_area;
        use crate::runtime::{
            AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View, WindowContext,
        };
        use meneau_core::{ClickCount, Modifiers, Size};

        // 1. Combining marks, ZWJ emoji, and regional indicator flags must never be split across wrap rows.
        let mut cx = AppContext::new();
        let tricky = format!(
            "{}{}{}",
            "e\u{0301}".repeat(12),
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}".repeat(4),
            "\u{1F1FA}\u{1F1F8}".repeat(8),
        );
        let model = cx.new_entity(|ecx| TextAreaModel::new(tricky, ecx));
        model.update(&mut cx, |m, _| {
            m.soft_wrap = true;
            m.last_font_size = 13.0;
            m.last_line_height = 19.0;
            // Narrow widths force wraps at many different offsets.
            for width in [40.0f32, 52.0, 68.0, 96.0] {
                m.last_text_rect = Rect::new(0.0, 0.0, width, 200.0);
                m.rebuild_soft_wrap_rows();
                assert!(m.soft_wrap_rows.len() > 2);
                for row in m.soft_wrap_rows.iter() {
                    assert!(
                        m.edit.is_grapheme_boundary(row.byte_start),
                        "width {width}: row.byte_start {} split a grapheme",
                        row.byte_start
                    );
                    assert!(
                        m.edit.is_grapheme_boundary(row.byte_end),
                        "width {width}: row.byte_end {} split a grapheme",
                        row.byte_end
                    );
                }
            }
        });

        // 2. Clicking the right edge of wrapped visual row 0 keeps the caret on visual row 0.
        struct WrapView {
            model: crate::runtime::Entity<TextAreaModel>,
        }
        impl View for WrapView {
            fn view(&self, _cx: &Ui<Self>) -> Node {
                text_area(&self.model)
                    .w(120.0)
                    .h(160.0)
                    .soft_wrap(true)
                    .into_node()
            }
        }
        let wrap_model =
            cx.new_entity(|ecx| TextAreaModel::new("aaaaabbbbbcccccdddddeeeeefffff", ecx));
        let view = cx.new_entity(|_| WrapView {
            model: wrap_model.clone(),
        });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(140.0, 200.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        wrap_model.update(&mut cx, |m, ecx| {
            assert!(m.soft_wrap_rows.len() >= 2);
            let row0_end = m.soft_wrap_rows.get(0).unwrap().byte_end;
            assert_eq!(row0_end, m.soft_wrap_rows.get(1).unwrap().byte_start);
            let click_pt = Point::new(
                m.last_text_rect.right() - 1.0,
                m.last_text_rect.y + PAD_Y + m.last_line_height * 0.5,
            );
            m.handle_pointer_press(click_pt, ClickCount::SINGLE, Modifiers::NONE, ecx);
            assert_eq!(m.selection(), TextSelection::caret(row0_end));
            let (vrow, vx) = m.visual_pos_of_byte(m.selection().focus());
            assert_eq!(
                vrow, 0,
                "clicking right edge of wrapped row 0 must keep caret on visual row 0"
            );
            assert!(vx > 0.0, "caret x at end of row 0 must be > 0, got {vx}");
            let caret_pt = m.caret_viewport_point().expect("caret viewport point");
            let expected_y = PAD_Y + m.last_line_height;
            assert!(
                (caret_pt.y - expected_y).abs() < 1.0,
                "caret_viewport_point y={} should stay on row 0 bottom ({expected_y})",
                caret_pt.y
            );
        });
    }

    #[test]
    fn ime_abort_on_replace_prefix_jump_and_escape_preserves_committed_text() {
        use crate::runtime::{ImeUpdate, KeyDownEvent, WindowContext};
        use meneau_core::{InputKey, Modifiers, Size};

        let mut cx = AppContext::new();
        // 1. replace_prefix_before_caret during IME over "B" in "ABC" must NOT delete "C".
        let model = cx.new_entity(|ecx| TextAreaModel::new("ABC", ecx));
        model.update(&mut cx, |m, ecx| {
            m.edit.set_selection(1, 2);
            m.sync_signals(ecx, false);
            m.handle_ime(
                &ImeUpdate::Preedit {
                    text: "nihao".to_owned(),
                    cursor: Some((0, 5)),
                },
                false,
                ecx,
            );
            assert!(m.is_composing());
            assert_eq!(m.edit.text(), "AnihaoC");
            assert_eq!(
                m.replace_prefix_before_caret("X", ecx).as_deref(),
                Some("XC")
            );
            assert!(!m.is_composing());
            assert_eq!(m.text(), "XC");
            assert_eq!(m.edit.text(), "XC");
        });

        // 2. jump_to_line_col during IME over "B" in "ABC" must keep edit.text() == committed == "ABC".
        let model2 = cx.new_entity(|ecx| TextAreaModel::new("ABC", ecx));
        model2.update(&mut cx, |m, ecx| {
            m.edit.set_selection(1, 2);
            m.sync_signals(ecx, false);
            m.handle_ime(
                &ImeUpdate::Preedit {
                    text: "nihao".to_owned(),
                    cursor: Some((0, 5)),
                },
                false,
                ecx,
            );
            m.jump_to_line_col(1, 3, ecx);
            assert!(!m.is_composing());
            assert_eq!(m.text(), "ABC");
            assert_eq!(m.edit.text(), "ABC");
            assert_eq!(m.selection(), TextSelection::caret(2));
        });

        // 3. Escape during IME over "B" in "ABC" restores "ABC" without emitting Changed.
        let model3 = cx.new_entity(|ecx| TextAreaModel::new("ABC", ecx));
        let mut window = WindowContext::new(Size::new(300.0, 200.0), 1.0);
        let opts = super::super::TextAreaEditOpts {
            read_only: false,
            tab_spaces: 4,
            code_mode: false,
            comment_prefix: None,
        };
        model3.update(&mut cx, |m, ecx| {
            m.edit.set_selection(1, 2);
            m.sync_signals(ecx, false);
            // Direct edit composition (even without self.preedit) and normal IME preedit both restore "ABC".
            assert!(m.edit.set_composition("nihao", Some((0, 2))));
            m.rebuild_line_index();
            let ev = KeyDownEvent::new(InputKey::Escape, Modifiers::NONE, false);
            let (handled, emitted) = m.handle_key_down(&ev, opts, &mut window, ecx);
            assert!(handled);
            assert!(emitted.is_none());
            assert!(!m.is_composing());
            assert_eq!(m.text(), "ABC");
            assert_eq!(m.edit.text(), "ABC");
            assert_eq!(m.selection(), TextSelection::new(1, 2));

            m.handle_ime(
                &ImeUpdate::Preedit {
                    text: "nihao".to_owned(),
                    cursor: Some((0, 2)),
                },
                false,
                ecx,
            );
            let (handled2, emitted2) = m.handle_key_down(&ev, opts, &mut window, ecx);
            assert!(handled2);
            assert!(emitted2.is_none());
            assert!(!m.is_composing());
            assert_eq!(m.text(), "ABC");
            assert_eq!(m.edit.text(), "ABC");
            assert_eq!(m.selection(), TextSelection::new(1, 2));
        });
    }

    #[test]
    fn toggle_line_comment_excludes_trailing_col_zero_and_undo_restores_selection() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextAreaModel::new("alpha\nbeta\ngamma", ecx));
        model.update(&mut cx, |m, ecx| {
            let line2_start = m.line_range(2).start;
            let original = TextSelection::new(0, line2_start);
            m.edit.set_selection(original.anchor(), original.focus());
            assert_eq!(m.selected_line_range(), Some((1, 2)));
            assert!(m.toggle_line_comment("// "));
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "// alpha\n// beta\ngamma");

            // Undo must restore the exact original selection (NOT 0..doc.len()).
            assert!(m.edit.undo());
            m.rebuild_line_index();
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "alpha\nbeta\ngamma");
            assert_eq!(m.selection(), original);
            assert_ne!(m.selection(), TextSelection::new(0, m.text().len()));

            // Also verify move_current_line and outdent_lines restore original selection on undo.
            let line1_mid = m.line_range(1).start + 2;
            let caret_sel = TextSelection::caret(line1_mid);
            m.edit.set_selection(caret_sel.anchor(), caret_sel.focus());
            assert!(m.move_current_line(-1));
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "beta\nalpha\ngamma");
            assert!(m.edit.undo());
            m.rebuild_line_index();
            m.sync_signals(ecx, true);
            assert_eq!(m.text(), "alpha\nbeta\ngamma");
            assert_eq!(m.selection(), caret_sel);
        });
    }
}
