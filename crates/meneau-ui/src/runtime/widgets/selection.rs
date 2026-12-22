//! Multi-block read-only text selection (`TextSelectionModel`) for
//! [`TextElement`](crate::runtime::TextElement),
//! [`RichText`](crate::runtime::RichText), and
//! [`Markdown`](crate::runtime::Markdown).
//!
//! Sharing one [`Entity<TextSelectionModel>`](crate::runtime::Entity) across
//! multiple text and markdown elements (for example every message in a chat
//! transcript) allows users to click-drag, double-click, or triple-click to
//! select across paragraphs, lists, headings, and code blocks, paint crisp
//! per-row highlights, and extract the selected plain text for copy or quote
//! actions.

use std::collections::HashMap;
use std::sync::Arc;

use meneau_core::{ClickCount, CursorIcon, Point, PointerButton, Rect};
use meneau_text::{Affinity, WrappedLine};

use crate::runtime::element::{HitNode, MouseDownEvent, WindowContext};
use crate::runtime::store::{AppContext, Entity, EntityContext, SharedString};

/// Document-order position inside a [`TextSelectionModel`] scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextSelectionPoint {
    /// Sequential block index within the selection scope.
    pub block: usize,
    /// UTF-8 byte offset within `block`.
    pub byte: usize,
}

#[derive(Clone)]
struct SelectableBlock {
    bounds: Rect,
    clip: Rect,
    text: SharedString,
    shaped: Option<Arc<WrappedLine>>,
    font_size: f32,
    line_height: f32,
    wrap: bool,
}

/// Shared selection state for a document or transcript of read-only text blocks.
#[derive(Default)]
pub struct TextSelectionModel {
    frame_id: u64,
    bounds_frame_id: u64,
    blocks: Vec<SelectableBlock>,
    anchor: Option<TextSelectionPoint>,
    focus: Option<TextSelectionPoint>,
    dragging: bool,
    selection_bounds: Option<Rect>,
}

impl TextSelectionModel {
    /// Creates an empty text selection model.
    pub fn new(_cx: &mut EntityContext<'_, Self>) -> Self {
        Self::default()
    }

    /// Returns `true` when a non-empty text range is currently selected.
    pub fn has_selection(&self) -> bool {
        matches!((self.anchor, self.focus), (Some(a), Some(f)) if a != f)
    }

    /// Returns `true` while the user is actively drag-selecting with the pointer.
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Returns the ordered `(start, end)` endpoints of the active selection, if non-empty.
    pub fn ordered_range(&self) -> Option<(TextSelectionPoint, TextSelectionPoint)> {
        let (a, f) = (self.anchor?, self.focus?);
        if a == f {
            return None;
        }
        if a <= f { Some((a, f)) } else { Some((f, a)) }
    }

    /// Returns the visible logical bounding box covering the current selection highlights.
    ///
    /// Useful for anchoring a floating Copy / Quote action bar above the selection.
    pub fn selection_bounds(&self) -> Option<Rect> {
        self.has_selection().then_some(self.selection_bounds?)
    }

    /// Clears the current selection.
    pub fn clear(&mut self, cx: &mut EntityContext<'_, Self>) {
        if self.anchor.is_some() || self.focus.is_some() || self.dragging {
            self.anchor = None;
            self.focus = None;
            self.dragging = false;
            self.selection_bounds = None;
            cx.notify();
        }
    }

    /// Extracts the selected plain text across one or more blocks.
    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.ordered_range()?;
        if self.blocks.is_empty() {
            return None;
        }
        let max_idx = self.blocks.len() - 1;
        let sb = start.block.min(max_idx);
        let eb = end.block.min(max_idx);
        if sb == eb {
            let text = self.blocks[sb].text.as_str();
            let lo = clamp_char_boundary(text, start.byte);
            let hi = clamp_char_boundary(text, end.byte);
            if hi <= lo {
                return None;
            }
            return Some(text[lo..hi].to_owned());
        }

        let mut parts: Vec<&str> = Vec::new();
        for (offset, block) in self.blocks[sb..=eb].iter().enumerate() {
            let idx = sb + offset;
            let text = block.text.as_str();
            let slice = if idx == sb {
                let lo = clamp_char_boundary(text, start.byte);
                &text[lo..]
            } else if idx == eb {
                let hi = clamp_char_boundary(text, end.byte);
                &text[..hi]
            } else {
                text
            };
            if !slice.is_empty() {
                parts.push(slice);
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\n\n"))
        }
    }

    /// Registers one text block during `prepaint`, resetting the block list
    /// automatically when `frame_id` advances to a new render frame.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn register_block(
        &mut self,
        frame_id: u64,
        bounds: Rect,
        clip: Rect,
        text: SharedString,
        shaped: Option<Arc<WrappedLine>>,
        font_size: f32,
        line_height: f32,
        wrap: bool,
    ) -> usize {
        if self.frame_id != frame_id {
            self.frame_id = frame_id;
            self.blocks.clear();
        }
        let id = self.blocks.len();
        self.blocks.push(SelectableBlock {
            bounds,
            clip,
            text,
            shaped,
            font_size,
            line_height,
            wrap,
        });
        id
    }

    /// Begins a pointer selection at logical window coordinates `pos`.
    pub fn begin_drag_at(
        &mut self,
        pos: Point,
        click_count: ClickCount,
        cx: &mut EntityContext<'_, Self>,
    ) {
        let Some(point) = self.hit_test_point(pos) else {
            self.clear(cx);
            return;
        };
        match click_count.get() {
            1 => {
                self.anchor = Some(point);
                self.focus = Some(point);
                self.dragging = true;
                self.selection_bounds = None;
                cx.notify();
            }
            2 => {
                if let Some(block) = self.blocks.get(point.block) {
                    let (lo, hi) = word_bounds_at(block.text.as_str(), point.byte);
                    self.anchor = Some(TextSelectionPoint {
                        block: point.block,
                        byte: lo,
                    });
                    self.focus = Some(TextSelectionPoint {
                        block: point.block,
                        byte: hi,
                    });
                    self.dragging = false;
                    cx.notify();
                }
            }
            _ => {
                if let Some(block) = self.blocks.get(point.block) {
                    self.anchor = Some(TextSelectionPoint {
                        block: point.block,
                        byte: 0,
                    });
                    self.focus = Some(TextSelectionPoint {
                        block: point.block,
                        byte: block.text.len(),
                    });
                    self.dragging = false;
                    cx.notify();
                }
            }
        }
    }

    /// Extends the active drag selection to logical window coordinates `pos`.
    pub fn update_drag_at(&mut self, pos: Point, cx: &mut EntityContext<'_, Self>) {
        if !self.dragging {
            return;
        }
        if let Some(point) = self.hit_test_point(pos)
            && self.focus != Some(point)
        {
            self.focus = Some(point);
            cx.notify();
        }
    }

    /// Finishes the active drag selection, clearing empty click-only selections.
    pub fn end_drag(&mut self, cx: &mut EntityContext<'_, Self>) {
        if !self.dragging {
            return;
        }
        self.dragging = false;
        if self.anchor == self.focus {
            self.anchor = None;
            self.focus = None;
            self.selection_bounds = None;
        }
        cx.notify();
    }

    /// Computes logical screen-space highlight rectangles for `block_id`.
    pub(crate) fn highlight_rects_for_block(&self, block_id: usize) -> Vec<Rect> {
        let Some((start, end)) = self.ordered_range() else {
            return Vec::new();
        };
        if block_id < start.block || block_id > end.block {
            return Vec::new();
        }
        let Some(block) = self.blocks.get(block_id) else {
            return Vec::new();
        };
        let text = block.text.as_str();
        if text.is_empty() || block.bounds.is_empty() {
            return Vec::new();
        }
        let lo = if block_id == start.block {
            clamp_char_boundary(text, start.byte)
        } else {
            0
        };
        let hi = if block_id == end.block {
            clamp_char_boundary(text, end.byte)
        } else {
            text.len()
        };
        if hi <= lo {
            return Vec::new();
        }

        if let Some(ref shaped) = block.shaped {
            highlight_rects_from_shaped(block, shaped, lo, hi)
        } else {
            highlight_rects_estimated(block, lo, hi)
        }
    }

    /// Accumulates visible highlight bounds for floating toolbar positioning.
    pub(crate) fn record_visible_highlights(&mut self, frame_id: u64, rects: &[Rect], clip: Rect) {
        if self.bounds_frame_id != frame_id {
            self.bounds_frame_id = frame_id;
            self.selection_bounds = None;
        }
        for r in rects {
            let vis = r.intersect(clip);
            if vis.is_empty() {
                continue;
            }
            self.selection_bounds = Some(match self.selection_bounds {
                Some(acc) => union_rect(acc, vis),
                None => vis,
            });
        }
    }

    fn hit_test_point(&self, pos: Point) -> Option<TextSelectionPoint> {
        if self.blocks.is_empty() {
            return None;
        }
        // 1. Direct hit inside a visible block's bounds.
        for (idx, block) in self.blocks.iter().enumerate() {
            let visible = block.bounds.intersect(block.clip);
            if !visible.is_empty() && visible.contains(pos.x, pos.y) {
                let byte = block_hit_byte(block, pos);
                return Some(TextSelectionPoint { block: idx, byte });
            }
        }
        // 2. Match a block whose vertical band contains `pos.y` (horizontal margin drag).
        let mut best_band: Option<(usize, f32)> = None;
        for (idx, block) in self.blocks.iter().enumerate() {
            if block.bounds.is_empty() {
                continue;
            }
            if pos.y >= block.bounds.y && pos.y <= block.bounds.bottom() {
                let dx = if pos.x < block.bounds.x {
                    block.bounds.x - pos.x
                } else if pos.x > block.bounds.right() {
                    pos.x - block.bounds.right()
                } else {
                    0.0
                };
                if best_band.is_none_or(|(_, d)| dx < d) {
                    best_band = Some((idx, dx));
                }
            }
        }
        if let Some((idx, _)) = best_band {
            let block = &self.blocks[idx];
            let byte = block_hit_byte(block, pos);
            return Some(TextSelectionPoint { block: idx, byte });
        }

        // 3. Pointer is in a vertical gap between blocks (or above first / below last):
        //    snap cleanly to the boundary of the nearest block in reading order.
        let mut last_above: Option<usize> = None;
        let mut first_below: Option<usize> = None;
        for (idx, block) in self.blocks.iter().enumerate() {
            if block.bounds.is_empty() {
                continue;
            }
            if block.bounds.bottom() <= pos.y {
                last_above = Some(idx);
            } else if block.bounds.y >= pos.y && first_below.is_none() {
                first_below = Some(idx);
            }
        }
        match (last_above, first_below) {
            (Some(above), Some(below)) => {
                let d_above = pos.y - self.blocks[above].bounds.bottom();
                let d_below = self.blocks[below].bounds.y - pos.y;
                if d_above <= d_below {
                    Some(TextSelectionPoint {
                        block: above,
                        byte: self.blocks[above].text.len(),
                    })
                } else {
                    Some(TextSelectionPoint {
                        block: below,
                        byte: 0,
                    })
                }
            }
            (Some(above), None) => Some(TextSelectionPoint {
                block: above,
                byte: self.blocks[above].text.len(),
            }),
            (None, Some(below)) => Some(TextSelectionPoint {
                block: below,
                byte: 0,
            }),
            (None, None) => None,
        }
    }
}

/// Pushes an interactive selectable-text `HitNode` for a visible block.
pub(crate) fn push_selectable_hit_node(
    model: Entity<TextSelectionModel>,
    bounds: Rect,
    window: &mut WindowContext,
) {
    let clip = window.current_clip();
    if bounds.intersect(clip).is_empty() {
        return;
    }
    let parent = window.hit_parent();
    let hit = HitNode {
        meta: crate::runtime::element::NodeMeta::model(model.id()),
        parent,
        bounds,
        clip,
        cursor: Some(CursorIcon::Text),
        focus_id: None,
        key_context: None,
        on_mouse_down_capture: None,
        on_mouse_down: Some(Box::new(move |ev: &MouseDownEvent, control, window, cx| {
            if control.is_default_prevented() || ev.button != PointerButton::Left {
                return;
            }
            let mut should_capture = false;
            model.update(cx, |m, mcx| {
                m.begin_drag_at(ev.position, ev.click_count, mcx);
                should_capture = m.is_dragging();
            });
            if should_capture {
                let move_model = model.clone();
                let up_model = model.clone();
                window.capture_drag(
                    move |move_ev, _w, cx| {
                        move_model.update(cx, |m, mcx| {
                            m.update_drag_at(move_ev.position, mcx);
                        });
                    },
                    move |_reason, cx| {
                        up_model.update(cx, |m, mcx| {
                            m.end_drag(mcx);
                        });
                    },
                );
            }
            control.stop_propagation();
            control.prevent_default();
        })),
        on_mouse_move: None,
        on_mouse_up: None,
        on_click: None,
        on_scroll: None,
        on_key_down_capture: None,
        on_key_down: None,
        on_text_input: None,
        on_ime: None,
        action_handlers: HashMap::new(),
    };
    window.push_hit_node(hit);
    window.pop_hit_node();
}

/// Paints selection highlight rectangles for `block_id` into `scene` and updates
/// the model's visible selection bounding box.
pub(crate) fn paint_selection_highlights(
    model: &Entity<TextSelectionModel>,
    block_id: usize,
    window: &WindowContext,
    cx: &mut AppContext,
    scene: &mut meneau_core::Scene,
) {
    let rects = model
        .read(cx)
        .map(|m| m.highlight_rects_for_block(block_id))
        .unwrap_or_default();
    if rects.is_empty() {
        return;
    }
    let clip = window.current_clip();
    let frame_id = window.frame_id();
    let highlight_color = cx.theme().accent.with_alpha(92);
    for rect in &rects {
        scene.push(meneau_core::SceneCommand::FillRect {
            rect: *rect,
            color: highlight_color,
            radius: [2.0, 2.0],
        });
    }
    model.update(cx, |m, mcx| {
        let had_bounds = m.selection_bounds;
        m.record_visible_highlights(frame_id, &rects, clip);
        if !m.is_dragging() && had_bounds != m.selection_bounds {
            mcx.app().request_redraw();
        }
    });
}

fn block_hit_byte(block: &SelectableBlock, pos: Point) -> usize {
    let text = block.text.as_str();
    if text.is_empty() {
        return 0;
    }
    let local_x = (pos.x - block.bounds.x).max(0.0);
    let local_y = (pos.y - block.bounds.y).max(0.0);
    if let Some(ref shaped) = block.shaped
        && shaped.height > 0.0
    {
        let clamped_y = local_y.clamp(0.0, (shaped.height - 0.01).max(0.0));
        if let Some(hit) = shaped.hit_test(text, local_x, clamped_y) {
            return clamp_char_boundary(text, hit.hit.byte);
        }
    }
    hit_byte_estimated(block, local_x, local_y)
}

fn hit_byte_estimated(block: &SelectableBlock, local_x: f32, local_y: f32) -> usize {
    let text = block.text.as_str();
    let char_w = (block.font_size.max(1.0) * 0.6).max(1.0);
    let lh = if block.line_height > 0.0 {
        block.line_height
    } else {
        block.font_size * 1.4
    }
    .max(1.0);
    let chars_per_row = if block.wrap && block.bounds.width > char_w {
        ((block.bounds.width / char_w).floor() as usize).max(1)
    } else {
        usize::MAX
    };
    let target_row = (local_y / lh).floor().max(0.0) as usize;
    let target_col = (local_x / char_w).round().max(0.0) as usize;

    let mut cur_row = 0usize;
    let mut para_offset = 0usize;
    for para in text.split('\n') {
        let clean = para.strip_suffix('\r').unwrap_or(para);
        let char_indices: Vec<usize> = clean.char_indices().map(|(i, _)| i).collect();
        let total_chars = char_indices.len();
        let rows_in_para = if total_chars == 0 {
            1
        } else {
            total_chars.div_ceil(chars_per_row)
        };
        if target_row < cur_row + rows_in_para {
            let local_row = target_row - cur_row;
            let row_start_char = local_row.saturating_mul(chars_per_row);
            let row_end_char = (row_start_char.saturating_add(chars_per_row)).min(total_chars);
            let chosen_char = (row_start_char + target_col).min(row_end_char);
            let rel_byte = if chosen_char >= total_chars {
                clean.len()
            } else {
                char_indices[chosen_char]
            };
            return para_offset + rel_byte;
        }
        cur_row += rows_in_para;
        para_offset += para.len() + 1;
    }
    text.len()
}

fn highlight_rects_from_shaped(
    block: &SelectableBlock,
    shaped: &WrappedLine,
    lo: usize,
    hi: usize,
) -> Vec<Rect> {
    let text = block.text.as_str();
    let mut rects = Vec::new();
    for row in &shaped.rows {
        let seg_start = lo.max(row.range.start);
        let seg_end = hi.min(row.range.end);
        let includes_newline =
            row.range.start == row.range.end && lo <= row.range.start && hi > row.range.start;
        if seg_start >= seg_end && !includes_newline {
            continue;
        }
        let local_text = text.get(row.range.clone()).unwrap_or("");
        let (x0, x1) = if includes_newline {
            (0.0, (block.font_size * 0.4).max(4.0))
        } else {
            let l_start = seg_start.saturating_sub(row.range.start);
            let l_end = seg_end.saturating_sub(row.range.start);
            let x0 = row.line.x_at_byte(local_text, l_start, Affinity::Before);
            let mut x1 = row.line.x_at_byte(local_text, l_end, Affinity::After);
            if x1 <= x0 {
                x1 = row.line.width.max(x0 + 4.0);
            }
            (x0.min(x1), x0.max(x1))
        };
        let rect = Rect::new(
            block.bounds.x + x0,
            block.bounds.y + row.top,
            (x1 - x0).max(2.0),
            row.line.line_height.max(block.font_size),
        )
        .intersect(block.bounds);
        if !rect.is_empty() {
            rects.push(rect);
        }
    }
    rects
}

fn highlight_rects_estimated(block: &SelectableBlock, lo: usize, hi: usize) -> Vec<Rect> {
    let text = block.text.as_str();
    let char_w = (block.font_size.max(1.0) * 0.6).max(1.0);
    let lh = if block.line_height > 0.0 {
        block.line_height
    } else {
        block.font_size * 1.4
    }
    .max(1.0);
    let chars_per_row = if block.wrap && block.bounds.width > char_w {
        ((block.bounds.width / char_w).floor() as usize).max(1)
    } else {
        usize::MAX
    };

    let mut rects = Vec::new();
    let mut cur_row = 0usize;
    let mut para_offset = 0usize;
    for para in text.split('\n') {
        let clean = para.strip_suffix('\r').unwrap_or(para);
        let para_start = para_offset;
        let para_end = para_offset + clean.len();
        let total_chars = clean.chars().count();
        let rows_in_para = if total_chars == 0 {
            1
        } else {
            total_chars.div_ceil(chars_per_row)
        };
        let seg_lo = lo.max(para_start);
        let seg_hi = hi.min(para_end);
        if seg_hi > seg_lo {
            let start_char = clean[..(seg_lo - para_start)].chars().count();
            let end_char = clean[..(seg_hi - para_start)].chars().count();
            for r in 0..rows_in_para {
                let rs = r.saturating_mul(chars_per_row);
                let re = rs.saturating_add(chars_per_row).min(total_chars);
                let c0 = start_char.max(rs);
                let c1 = end_char.min(re);
                if c1 > c0 {
                    let x = (c0 - rs) as f32 * char_w;
                    let w = (c1 - c0) as f32 * char_w;
                    let rect = Rect::new(
                        block.bounds.x + x,
                        block.bounds.y + (cur_row + r) as f32 * lh,
                        w.max(2.0),
                        lh,
                    )
                    .intersect(block.bounds);
                    if !rect.is_empty() {
                        rects.push(rect);
                    }
                }
            }
        }
        cur_row += rows_in_para;
        para_offset += para.len() + 1;
    }
    rects
}

fn clamp_char_boundary(text: &str, byte: usize) -> usize {
    let mut b = byte.min(text.len());
    while b > 0 && !text.is_char_boundary(b) {
        b -= 1;
    }
    b
}

fn word_bounds_at(text: &str, byte: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let idx = clamp_char_boundary(text, byte);
    let target_class = text[idx..]
        .chars()
        .next()
        .or_else(|| text[..idx].chars().next_back())
        .map(char_word_class)
        .unwrap_or(0);

    let mut lo = idx;
    for (i, ch) in text[..idx].char_indices().rev() {
        if char_word_class(ch) == target_class {
            lo = i;
        } else {
            break;
        }
    }
    let mut hi = idx;
    for (i, ch) in text[idx..].char_indices() {
        if char_word_class(ch) == target_class {
            hi = idx + i + ch.len_utf8();
        } else {
            break;
        }
    }
    (lo, hi)
}

fn char_word_class(ch: char) -> u8 {
    if ch.is_whitespace() {
        0
    } else if ch.is_ascii_alphanumeric() || ch == '_' {
        1
    } else if is_cjk(ch) {
        2
    } else {
        3
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
    )
}

fn union_rect(a: Rect, b: Rect) -> Rect {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = a.right().max(b.right());
    let y1 = a.bottom().max(b.bottom());
    Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}
