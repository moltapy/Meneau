//! Keyboard, text input, IME preedit, pointer selection, and scrollbar drag handling for [`TextAreaModel`].

use meneau_core::{ClickCount, InputKey, Modifiers, Point, Rect};

use crate::runtime::element::{ImeUpdate, KeyDownEvent, WindowContext};
use crate::runtime::store::{EntityContext, SharedString};

use super::model::AreaScrollbarGeometry;
use super::{
    EditIntent, MIN_THUMB_HEIGHT, PreeditState, SCROLLBAR_HIT_WIDTH, SCROLLBAR_INSET,
    SCROLLBAR_VISUAL_WIDTH, TextAreaEditOpts, TextAreaEvent, TextAreaModel,
};

impl TextAreaModel {
    pub(super) fn move_vertical(&mut self, delta_lines: isize, extend: bool) {
        let focus = self.edit.selection().focus();
        if self.soft_wrap && !self.soft_wrap_rows.is_empty() {
            let (cur_v, cur_x) = self.visual_pos_of_byte(focus);
            let goal_x = self.goal_x.unwrap_or(cur_x);
            self.goal_x = Some(goal_x);
            let max_v = self.soft_wrap_rows.len() - 1;
            let target_v = if delta_lines < 0 {
                cur_v.saturating_sub(delta_lines.unsigned_abs())
            } else {
                cur_v.saturating_add(delta_lines as usize).min(max_v)
            };
            let Some(row) = self.soft_wrap_rows.get(target_v) else {
                return;
            };
            let target_byte = self.wrapped_hit(row, goal_x);
            let end_affinity = target_byte == row.byte_end
                && row.byte_end > row.byte_start
                && self.soft_wrap_rows.get(target_v + 1).is_some_and(|next| {
                    next.logical_line == row.logical_line && next.byte_start == target_byte
                });
            self.edit.move_to(target_byte, extend);
            self.soft_wrap_end_affinity = end_affinity;
            return;
        }
        let cur_line = self.line_of_byte(focus);
        let goal_x = self.goal_x.unwrap_or_else(|| self.doc_byte_to_x(focus));
        self.goal_x = Some(goal_x);

        let max_line = self.line_count().saturating_sub(1);
        let target_line = if delta_lines < 0 {
            cur_line.saturating_sub(delta_lines.unsigned_abs())
        } else {
            cur_line.saturating_add(delta_lines as usize).min(max_line)
        };
        let target_byte = self.x_to_doc_byte(target_line, goal_x);
        self.edit.move_to(target_byte, extend);
    }

    pub(super) fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        opts: TextAreaEditOpts,
        window: &mut WindowContext,
        cx: &mut EntityContext<'_, Self>,
    ) -> (bool, Option<SharedString>) {
        if self.preedit.is_some() {
            if ev.key == InputKey::Escape {
                self.cancel_preedit(cx);
                return (true, None);
            }
            return (false, None);
        }
        let read_only = opts.read_only;
        let tab_spaces = opts.tab_spaces.min(super::MAX_TAB_SPACES);
        let code_mode = opts.code_mode;
        let comment_prefix = opts.comment_prefix;
        let primary = if cfg!(target_os = "macos") {
            ev.modifiers.meta && !ev.modifiers.control
        } else {
            ev.modifiers.control || ev.modifiers.meta
        };
        let word_mod = if cfg!(target_os = "macos") {
            ev.modifiers.alt && !ev.modifiers.meta && !ev.modifiers.control
        } else {
            primary && !ev.modifiers.alt
        };
        let mac_ctrl = cfg!(target_os = "macos")
            && ev.modifiers.control
            && !ev.modifiers.meta
            && !ev.modifiers.alt;
        let shift = ev.modifiers.shift;
        let alt = ev.modifiers.alt;
        if self.controlled.is_some()
            && primary
            && !alt
            && !read_only
            && matches!(ev.key, InputKey::Character('z' | 'y' | 'Z' | 'Y'))
        {
            self.propose_input(
                if shift || matches!(ev.key, InputKey::Character('y' | 'Y')) {
                    EditIntent::Redo
                } else {
                    EditIntent::Undo
                },
                cx,
            );
            return (true, None);
        }
        let mut changed = false;
        let mut handled = true;
        let preserves_vertical_affinity = matches!(
            ev.key,
            InputKey::ArrowUp | InputKey::ArrowDown | InputKey::PageUp | InputKey::PageDown
        ) || (mac_ctrl
            && matches!(ev.key, InputKey::Character('p' | 'P' | 'n' | 'N')));
        if !preserves_vertical_affinity {
            self.soft_wrap_end_affinity = false;
        }

        let is_navigation = matches!(
            ev.key,
            InputKey::ArrowLeft
                | InputKey::ArrowRight
                | InputKey::ArrowUp
                | InputKey::ArrowDown
                | InputKey::Home
                | InputKey::End
                | InputKey::PageUp
                | InputKey::PageDown
        ) || matches!(ev.key, InputKey::Character(ch) if (primary && !alt && ch.eq_ignore_ascii_case(&'a'))
            || (mac_ctrl && matches!(ch.to_ascii_lowercase(), 'a' | 'e' | 'b' | 'f' | 'p' | 'n')));
        if is_navigation && self.edit.abort_composition() {
            self.rebuild_line_index();
        }

        match ev.key {
            InputKey::ArrowLeft if !alt || cfg!(target_os = "macos") => {
                self.goal_x = None;
                if cfg!(target_os = "macos") && primary {
                    self.edit.move_line_start(shift);
                } else if word_mod {
                    self.edit.move_word_left(shift);
                } else {
                    self.edit.move_left(shift);
                }
            }
            InputKey::ArrowRight if !alt || cfg!(target_os = "macos") => {
                self.goal_x = None;
                if cfg!(target_os = "macos") && primary {
                    self.edit.move_line_end(shift);
                } else if word_mod {
                    self.edit.move_word_right(shift);
                } else {
                    self.edit.move_right(shift);
                }
            }
            InputKey::ArrowUp if alt && !primary && !read_only && code_mode => {
                self.goal_x = None;
                changed = self.move_current_line(-1);
            }
            InputKey::ArrowDown if alt && !primary && !read_only && code_mode => {
                self.goal_x = None;
                changed = self.move_current_line(1);
            }
            InputKey::ArrowUp if cfg!(target_os = "macos") && primary && !alt => {
                self.goal_x = None;
                self.edit.move_home(shift);
            }
            InputKey::ArrowDown if cfg!(target_os = "macos") && primary && !alt => {
                self.goal_x = None;
                self.edit.move_end(shift);
            }
            InputKey::ArrowUp if !alt => {
                self.move_vertical(-1, shift);
            }
            InputKey::ArrowDown if !alt => {
                self.move_vertical(1, shift);
            }
            InputKey::PageUp => {
                let page_lines = ((self.last_viewport_rect.height / self.last_line_height.max(1.0))
                    .floor() as isize)
                    .max(1);
                self.move_vertical(-page_lines, shift);
            }
            InputKey::PageDown => {
                let page_lines = ((self.last_viewport_rect.height / self.last_line_height.max(1.0))
                    .floor() as isize)
                    .max(1);
                self.move_vertical(page_lines, shift);
            }
            InputKey::Home => {
                self.goal_x = None;
                if primary || ev.modifiers.control {
                    self.edit.move_home(shift);
                } else {
                    self.edit.move_line_start(shift);
                }
            }
            InputKey::End => {
                self.goal_x = None;
                if primary || ev.modifiers.control {
                    self.edit.move_end(shift);
                } else {
                    self.edit.move_line_end(shift);
                }
            }
            InputKey::Enter if !read_only => {
                self.goal_x = None;
                changed = if code_mode && tab_spaces > 0 {
                    self.auto_indent_enter(tab_spaces)
                } else {
                    self.edit.insert_text("\n")
                };
            }
            InputKey::Tab if !read_only && !primary && !alt && tab_spaces > 0 => {
                self.goal_x = None;
                if shift && code_mode {
                    changed = self.outdent_lines(tab_spaces);
                } else {
                    let indent = " ".repeat(tab_spaces);
                    changed = self.edit.insert_text(&indent);
                }
            }
            InputKey::Backspace if !read_only => {
                self.goal_x = None;
                if !primary && !word_mod && code_mode && self.edit.selection().is_empty() {
                    let focus = self.edit.selection().focus();
                    let bytes = self.edit.text().as_bytes();
                    let is_empty_pair = focus > 0
                        && focus < bytes.len()
                        && matches!(
                            (bytes[focus - 1], bytes[focus]),
                            (b'(', b')')
                                | (b'[', b']')
                                | (b'{', b'}')
                                | (b'"', b'"')
                                | (b'\'', b'\'')
                        );
                    if is_empty_pair {
                        self.edit.set_selection(focus - 1, focus + 1);
                        changed = self.edit.backspace();
                    } else {
                        changed = self.edit.backspace();
                    }
                } else {
                    changed = if cfg!(target_os = "macos") && primary {
                        self.edit.delete_to_line_start()
                    } else if word_mod {
                        self.edit.delete_word_backward()
                    } else {
                        self.edit.backspace()
                    };
                }
            }
            InputKey::Delete if !read_only => {
                self.goal_x = None;
                changed = if word_mod {
                    self.edit.delete_word_forward()
                } else {
                    self.edit.delete()
                };
            }
            InputKey::Escape => {
                if self.edit.abort_composition() {
                    self.rebuild_line_index();
                } else {
                    handled = false;
                }
            }
            InputKey::Character('/') if primary && !alt && !read_only => {
                if let Some(prefix) = comment_prefix {
                    self.goal_x = None;
                    changed = self.toggle_line_comment(prefix);
                } else {
                    handled = false;
                }
            }
            InputKey::Character(ch) if mac_ctrl => match ch.to_ascii_lowercase() {
                'a' => {
                    self.goal_x = None;
                    self.edit.move_line_start(shift);
                }
                'e' => {
                    self.goal_x = None;
                    self.edit.move_line_end(shift);
                }
                'b' => {
                    self.goal_x = None;
                    self.edit.move_left(shift);
                }
                'f' => {
                    self.goal_x = None;
                    self.edit.move_right(shift);
                }
                'p' => self.move_vertical(-1, shift),
                'n' => self.move_vertical(1, shift),
                'h' if !read_only => {
                    self.goal_x = None;
                    changed = self.edit.backspace();
                }
                'd' if !read_only => {
                    self.goal_x = None;
                    changed = self.edit.delete();
                }
                'k' if !read_only => {
                    self.goal_x = None;
                    changed = self.edit.delete_to_line_end();
                }
                _ => {
                    handled = false;
                }
            },
            InputKey::Character(ch) if primary && !alt => match ch.to_ascii_lowercase() {
                'a' => {
                    self.goal_x = None;
                    self.edit.select_all();
                }
                'c' => {
                    if let Some(sel) = self.edit.copy_selection()
                        && let Err(e) = window.write_clipboard_text_result(sel)
                    {
                        cx.emit(TextAreaEvent::ClipboardError(e));
                    }
                }
                'x' if !read_only => {
                    self.goal_x = None;
                    if let Some(cut) = self.edit.copy_selection() {
                        // Exclusive access keeps the revision fixed throughout this synchronous write.
                        let selection = self.edit.selection();
                        let revision = self.revision;
                        match window.write_clipboard_text_result(cut) {
                            Ok(())
                                if self.revision == revision
                                    && self.edit.selection() == selection =>
                            {
                                changed = self.edit.cut_selection().is_some()
                            }
                            Ok(()) => {}
                            Err(e) => cx.emit(TextAreaEvent::ClipboardError(e)),
                        }
                    }
                }
                'v' if !read_only => {
                    self.goal_x = None;
                    if let Some(clip) = window.read_clipboard_text() {
                        changed = self.edit.paste(&clip);
                    }
                }
                'z' if !read_only => {
                    self.goal_x = None;
                    changed = if shift {
                        self.edit.redo()
                    } else {
                        self.edit.undo()
                    };
                }
                'y' if !read_only => {
                    self.goal_x = None;
                    changed = self.edit.redo();
                }
                _ => {
                    handled = false;
                }
            },
            _ => {
                handled = false;
            }
        }

        if handled {
            if changed {
                self.rebuild_line_index();
            }
            self.ensure_caret_visible();
            let emitted = self.sync_signals(cx, changed);
            (true, emitted)
        } else {
            (false, None)
        }
    }

    pub(super) fn handle_text_input(
        &mut self,
        text: &str,
        read_only: bool,
        code_mode: bool,
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<SharedString> {
        if self.preedit.is_some()
            || read_only
            || text.is_empty()
            || text.chars().all(|c| c.is_control())
        {
            return None;
        }
        self.goal_x = None;
        if code_mode && text.len() == 1 && self.edit.selection().is_empty() {
            let ch = text.as_bytes()[0];
            let focus = self.edit.selection().focus();
            let next_byte = self.edit.text().as_bytes().get(focus).copied();
            // Skip over an already-inserted closing delimiter instead of doubling it.
            if matches!(ch, b')' | b']' | b'}' | b'"' | b'\'') && next_byte == Some(ch) {
                self.edit.move_to(focus + 1, false);
                self.ensure_caret_visible();
                self.sync_signals(cx, false);
                return None;
            }
            // Auto-close delimiter pair when followed by whitespace, punctuation, or EOL.
            let should_pair = next_byte.is_none_or(|nb| {
                nb.is_ascii_whitespace() || matches!(nb, b')' | b']' | b'}' | b',' | b';' | b':')
            });
            let pair = match ch {
                b'(' if should_pair => Some("()"),
                b'[' if should_pair => Some("[]"),
                b'{' if should_pair => Some("{}"),
                b'"' if should_pair => Some("\"\""),
                b'\'' if should_pair => Some("''"),
                _ => None,
            };
            if let Some(pair_str) = pair
                && self.edit.insert_text(pair_str)
            {
                let cur = self.edit.selection().focus();
                self.edit.move_to(cur.saturating_sub(1), false);
                self.rebuild_line_index();
                self.ensure_caret_visible();
                return self.sync_signals(cx, true);
            }
        }
        if self.edit.insert_text(text) {
            self.rebuild_line_index();
            self.ensure_caret_visible();
            self.sync_signals(cx, true)
        } else {
            None
        }
    }

    pub(super) fn handle_ime(
        &mut self,
        update: &ImeUpdate,
        read_only: bool,
        cx: &mut EntityContext<'_, Self>,
    ) -> (bool, Option<SharedString>) {
        if read_only {
            return (false, None);
        }
        match update {
            ImeUpdate::Preedit { text, cursor } if !text.is_empty() => {
                if self.edit.set_composition(text, *cursor) {
                    let range = self.absolute(self.last_selection.start())
                        ..self.absolute(self.last_selection.end());
                    if self.preedit.is_none() {
                        self.begin_composition(cx.entity_id(), range.clone());
                    }
                    self.preedit = Some(PreeditState {
                        range,
                        text: self.edit.preedit().unwrap_or_default().into(),
                        cursor: self.edit.composition().and_then(|c| c.cursor()),
                    });
                    self.rebuild_line_index();
                    self.ensure_caret_visible();
                    cx.emit(TextAreaEvent::PreeditChanged(self.preedit.clone()));
                    cx.notify();
                }
                (true, None)
            }
            ImeUpdate::Commit(text) if !text.is_empty() => {
                if !self.accept_commit(text, cx) {
                    return (true, None);
                }
                self.goal_x = None;
                self.edit.commit(text);
                self.rebuild_line_index();
                self.ensure_caret_visible();
                (true, self.sync_signals(cx, true))
            }
            ImeUpdate::Preedit { .. } => {
                self.end_preedit(true);
                self.clear_visual_preedit(cx);
                (true, None)
            }
            ImeUpdate::Enabled | ImeUpdate::Disabled | ImeUpdate::Commit(_) => {
                self.clear_composition();
                self.clear_visual_preedit(cx);
                (true, None)
            }
        }
    }
    pub(super) fn cancel_preedit(&mut self, cx: &mut EntityContext<'_, Self>) {
        self.end_preedit(false);
        self.clear_visual_preedit(cx);
    }
    pub(super) fn clear_visual_preedit(&mut self, cx: &mut EntityContext<'_, Self>) {
        let had_preedit = self.preedit.take().is_some();
        let aborted = self.edit.abort_composition();
        if had_preedit || aborted {
            self.rebuild_line_index();
            if had_preedit {
                cx.emit(TextAreaEvent::PreeditChanged(None));
            }
            cx.notify();
        }
    }

    pub(super) fn handle_pointer_press(
        &mut self,
        position: Point,
        click_count: ClickCount,
        modifiers: Modifiers,
        cx: &mut EntityContext<'_, Self>,
    ) {
        self.cancel_preedit(cx);
        if self.edit.abort_composition() {
            self.rebuild_line_index();
        }
        self.goal_x = None;
        let (byte, end_affinity) = self.point_to_doc_byte_with_affinity(position);
        match click_count.get() {
            1 => {
                self.edit.move_to(byte, modifiers.shift);
                self.soft_wrap_end_affinity = end_affinity;
            }
            2 => {
                self.edit.select_word_at(byte);
                self.soft_wrap_end_affinity = false;
            }
            _ => {
                let line = self.line_of_byte(byte);
                let range = self.line_range(line);
                self.edit.set_selection(range.start, range.end);
                self.soft_wrap_end_affinity = false;
            }
        }
        self.ensure_caret_visible();
        self.sync_signals(cx, false);
    }

    pub(super) fn handle_pointer_drag(
        &mut self,
        position: Point,
        cx: &mut EntityContext<'_, Self>,
    ) {
        self.cancel_preedit(cx);
        if self.edit.abort_composition() {
            self.rebuild_line_index();
        }
        self.goal_x = None;
        let (byte, end_affinity) = self.point_to_doc_byte_with_affinity(position);
        self.edit.move_to(byte, true);
        self.soft_wrap_end_affinity = end_affinity;
        self.ensure_caret_visible();
        self.sync_signals(cx, false);
    }

    pub(super) fn scrollbar_geometry(&self) -> Option<AreaScrollbarGeometry> {
        let max_scroll = self.max_scroll_y();
        let vp = self.last_viewport_rect;
        let content_h = self.content_height();
        if max_scroll <= 0.5 || vp.height <= 8.0 || content_h <= 0.0 {
            return None;
        }
        let track_h = (vp.height - SCROLLBAR_INSET * 2.0).max(1.0);
        let ratio = (vp.height / content_h).clamp(0.0, 1.0);
        let thumb_h = (track_h * ratio).clamp(MIN_THUMB_HEIGHT.min(track_h), track_h);
        let travel = (track_h - thumb_h).max(0.0);
        let progress = (self.scroll_y / max_scroll).clamp(0.0, 1.0);
        let thumb_y = vp.y + SCROLLBAR_INSET + travel * progress;

        let track_visual = Rect::new(
            (vp.right() - SCROLLBAR_VISUAL_WIDTH - SCROLLBAR_INSET).max(vp.x),
            vp.y + SCROLLBAR_INSET,
            SCROLLBAR_VISUAL_WIDTH,
            track_h,
        );
        let track_hit = Rect::new(
            (vp.right() - SCROLLBAR_HIT_WIDTH).max(vp.x),
            vp.y,
            SCROLLBAR_HIT_WIDTH.min(vp.width),
            vp.height,
        );
        let thumb_visual = Rect::new(track_visual.x, thumb_y, SCROLLBAR_VISUAL_WIDTH, thumb_h);
        Some(AreaScrollbarGeometry {
            track_visual,
            track_hit,
            thumb_visual,
            travel,
        })
    }
}
