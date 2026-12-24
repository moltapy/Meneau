//! Three-phase [`UiElement`] layout, prepaint, and virtualized painting for [`TextArea`].

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use meneau_core::{
    Corners, CursorIcon, Edges, Element, LayoutNode, Length, PointerButton, Rect, Scene,
    SceneCommand, SceneTextRun, ScrollDelta, Size, px,
};
use meneau_text::{LineLayout, TextSelection};

use crate::runtime::element::{
    EventControl, FocusId, HitNode, ImeUpdate, KeyDownEvent, LineShapeKey, MouseDownEvent,
    MouseMoveEvent, ScrollEvent, TextInputEvent, UiElement, WindowContext,
};
use crate::runtime::store::{AppContext, SharedString};

use super::model::AreaScrollbarGeometry;
use super::{
    AreaKeyInterceptHandler, CachedVisibleLine, PAD_X, PAD_Y, PendingScrollY,
    SCROLLBAR_ACTIVE_WIDTH, SCROLLBAR_INSET, SCROLLBAR_VISUAL_WIDTH, SMOOTH_DECAY_RATE,
    SMOOTH_SNAP_EPSILON, SoftWrapRow, TextArea, TextAreaEditOpts, TextAreaModel,
};

impl SoftWrapRow {
    pub(super) fn projected_layout(
        &self,
        model: &TextAreaModel,
        slice: &str,
    ) -> Option<meneau_core::LayoutHandle> {
        let i = model
            .visible_lines
            .binary_search_by_key(&self.logical_line, |v| v.line_index)
            .ok()?;
        let handle = model.visible_lines.get(i)?.layout.as_ref()?;
        let layout = handle.geometry::<LineLayout>()?;
        let line = layout.line()?;
        let range = model.line_range(self.logical_line);
        if self.byte_start == range.start && self.byte_end == range.end {
            return Some(handle.clone());
        }
        let start = self.byte_start.checked_sub(range.start)?;
        let mut glyphs = Vec::new();
        for span in &self.glyph_spans {
            for source in line.glyphs.get(span.clone())? {
                let mut g = *source;
                g.start = g.start.checked_sub(start)?;
                g.end = g.end.checked_sub(start)?;
                slice.get(g.start..g.end)?;
                g.x -= self.x_origin;
                glyphs.push(g);
            }
        }
        // A wrap through a directional run can leave gaps occupied by
        // glyphs from another row. Close those gaps in visual order.
        if glyphs.iter().any(|g| g.x + g.width > self.width + 0.01) {
            glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
            let mut right = 0_f32;
            let mut removed = 0_f32;
            for glyph in &mut glyphs {
                removed += (glyph.x - right).max(0.);
                right = right.max(glyph.x + glyph.width);
                glyph.x -= removed;
            }
        }
        let shape = meneau_text::ShapedLine {
            style: line.style.clone(),
            width: self.width,
            ascent: line.ascent,
            descent: line.descent,
            line_height: line.line_height,
            rtl: line.rtl,
            glyphs,
        };
        Some(LineLayout::single(
            Arc::from(slice),
            layout.text_rev,
            layout.font_gen,
            layout.scale,
            Arc::new(shape),
        ))
    }
}

struct RequestedLine {
    line_index: usize,
    byte_range: Range<usize>,
    text: String,
    shape_key: LineShapeKey,
}

/// Layout state carried by [`TextArea`].
pub struct TextAreaLayoutState {
    font_size: f32,
    line_height: f32,
    requested_lines: Vec<RequestedLine>,
    /// Logical lines the frame requested shaped copies of.
    requested_range: Range<usize>,
    total_lines: usize,
    is_empty: bool,
}

/// Prepaint state carried by [`TextArea`].
pub struct TextAreaPrepaintState {
    focus_id: Option<FocusId>,
    gutter_width: f32,
    text_rect: Rect,
    scroll_x: f32,
    scroll_y: f32,
    selection: TextSelection,
    caret_line: usize,
    caret_x: f32,
    composition_range: Option<Range<usize>>,
    scrollbar: Option<AreaScrollbarGeometry>,
    scrollbar_hit_index: Option<usize>,
    dragging_thumb: bool,
    ctrl_hover_link: Option<(usize, usize, usize)>,
    soft_wrap_first_row: usize,
    soft_wrap_rows: Vec<SoftWrapRow>,
}

impl UiElement for TextArea {
    type RequestLayoutState = TextAreaLayoutState;
    type PrepaintState = TextAreaPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let font_size = self.font_size * cx.text_scale();
        let line_height = (font_size * 1.45).ceil();

        if self.model.read(cx).is_some_and(|m| {
            m.is_composing() && (self.disabled || self.read_only || !window.is_focused(m.focus_id))
        }) {
            self.model.update(cx, |m, cx| m.cancel_preedit(cx));
        }
        let (total_lines, is_empty, requested_lines) = if let Some(m) = self.model.read(cx) {
            let est_h = if m.last_viewport_rect.height > 1.0 {
                m.last_viewport_rect.height
            } else if let Some(h) = self.height {
                h.get()
            } else {
                window.viewport().height
            };
            let vis = if self.soft_wrap {
                m.compute_soft_wrap_visible_range(est_h, line_height)
            } else {
                m.compute_visible_range(est_h, line_height)
            };
            let mut reqs = Vec::with_capacity(vis.len());
            for line_idx in vis {
                let byte_range = m.line_range(line_idx);
                let line_str = m
                    .edit
                    .text()
                    .get(byte_range.clone())
                    .unwrap_or("")
                    .to_owned();
                let key = window.request_shaped_line(
                    line_str.clone(),
                    self.font_family.clone(),
                    font_size,
                    line_height,
                    self.weight,
                    false,
                );
                reqs.push(RequestedLine {
                    line_index: line_idx,
                    byte_range,
                    text: line_str,
                    shape_key: key,
                });
            }
            (m.line_count(), m.edit.is_empty(), reqs)
        } else {
            (1, true, Vec::new())
        };

        let mut el = Element::column();
        if let Some(w) = self.width {
            el = el.width(w.get());
        } else if self.width_full {
            el.style.width = Length::Percent(1.0);
        }
        if let Some(h) = self.height {
            el = el.height(h.get());
        } else if self.height_full {
            el.style.height = Length::Percent(1.0);
        } else if self.flex_grow == 0.0 {
            el = el.height(160.0);
        }
        el.style.flex_grow = self.flex_grow;
        el.style.flex_shrink = 1.0;
        el.style.min_width = Length::Px(0.0);
        el.style.min_height = Length::Px(0.0);

        let requested_range = match (requested_lines.first(), requested_lines.last()) {
            (Some(first), Some(last)) => first.line_index..last.line_index + 1,
            _ => 0..0,
        };
        (
            el,
            TextAreaLayoutState {
                font_size,
                line_height,
                requested_lines,
                requested_range,
                total_lines,
                is_empty,
            },
        )
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        _node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        if let Some(ref action) = self.on_event {
            window.bind_model_event(&self.model, self.key.clone(), action.clone(), cx);
        }
        let font_size = layout.font_size;
        let digits = layout.total_lines.max(1).to_string().len().max(2);
        let gutter_width = if self.line_numbers {
            (digits as f32 * font_size * 0.65 + 18.0).ceil()
        } else {
            0.0
        };
        let text_rect = Rect::new(
            bounds.x + gutter_width + PAD_X,
            bounds.y,
            (bounds.width - gutter_width - PAD_X * 2.0 - SCROLLBAR_VISUAL_WIDTH).max(0.0),
            bounds.height,
        );

        let rev = self.model.read(cx).map_or(0, TextAreaModel::revision);
        let visible_lines: Vec<CachedVisibleLine> = layout
            .requested_lines
            .iter()
            .map(|r| CachedVisibleLine {
                line_index: r.line_index,
                layout: window.shaped_line(r.shape_key).map(|line| {
                    LineLayout::single(
                        Arc::from(r.text.as_str()),
                        rev,
                        window.font_gen,
                        window.scale_factor(),
                        line,
                    )
                }),
            })
            .collect();

        let line_height = layout.line_height;
        let mut focus_id = None;
        let mut scroll_x = 0.0;
        let mut scroll_y = 0.0;
        let mut selection = TextSelection::caret(0);
        let mut caret_line = 0;
        let mut caret_x = 0.0;
        let mut composition_range = None;
        let mut scrollbar = None;
        let mut dragging_thumb = false;

        let requested_range = layout.requested_range.clone();
        let mut needs_reshaping = false;
        let mut refreshed_lines: Option<(std::ops::Range<usize>, Vec<RequestedLine>)> = None;
        let mut soft_wrap_first_row = 0usize;
        let mut soft_wrap_rows = Vec::new();
        self.model.update(cx, |m, cx| {
            m.last_viewport_rect = bounds;
            m.last_text_rect = text_rect;
            m.last_line_height = line_height;
            m.last_font_size = font_size;
            m.last_font_family = self.font_family.clone();
            m.last_weight = self.weight;
            m.soft_wrap = self.soft_wrap;
            m.visible_lines = visible_lines;
            if self.soft_wrap {
                m.rebuild_soft_wrap_rows();
                m.scroll_x = 0.0;
            } else {
                m.soft_wrap_rows.clear();
                m.soft_wrap_cache_key = None;
                m.soft_wrap_end_affinity = false;
            }
            let max_y = m.max_scroll_y();
            // Resolve a programmatic scroll against the metrics of this frame
            // BEFORE computing `visible_range`, so `visible_line_range()` and
            // this frame's painted lines match the clamped scroll offset.
            match m.pending_scroll.take() {
                Some(PendingScrollY::To(y)) => {
                    let clamped = y.clamp(0.0, max_y);
                    m.target_scroll_y = clamped;
                    m.smooth_active = false;
                    m.last_tick_at = None;
                    if (clamped - m.scroll_y).abs() > 0.01 {
                        m.scroll_y = clamped;
                        m.scroll_y_signal.set(px(clamped), cx.app());
                        cx.notify();
                    }
                }
                Some(PendingScrollY::Bottom) => {
                    m.target_scroll_y = max_y;
                    m.smooth_active = false;
                    m.last_tick_at = None;
                    if (max_y - m.scroll_y).abs() > 0.01 {
                        m.scroll_y = max_y;
                        m.scroll_y_signal.set(px(max_y), cx.app());
                        cx.notify();
                    }
                }
                None => {
                    m.target_scroll_y = m.target_scroll_y.clamp(0.0, max_y);
                    let clamped = m.scroll_y.clamp(0.0, max_y);
                    if (clamped - m.scroll_y).abs() > 0.01 {
                        m.scroll_y = clamped;
                        m.scroll_y_signal.set(px(clamped), cx.app());
                        cx.notify();
                    }
                }
            }
            if m.smooth_active {
                let now = cx.app().now();
                let dt = m
                    .last_tick_at
                    .map(|prev| now.duration_since(prev).as_secs_f32())
                    .unwrap_or(1.0 / 60.0)
                    .min(0.05);
                m.last_tick_at = Some(now);
                let diff = m.target_scroll_y - m.scroll_y;
                if diff.abs() <= SMOOTH_SNAP_EPSILON {
                    m.smooth_active = false;
                    m.last_tick_at = None;
                    let final_y = m.target_scroll_y;
                    if (final_y - m.scroll_y).abs() > 0.01 {
                        m.scroll_y = final_y;
                        m.scroll_y_signal.set(px(final_y), cx.app());
                    }
                } else {
                    let alpha = 1.0 - (-SMOOTH_DECAY_RATE * dt).exp();
                    let next_y = (m.scroll_y + diff * alpha).clamp(0.0, max_y);
                    if (m.target_scroll_y - next_y).abs() <= SMOOTH_SNAP_EPSILON {
                        m.smooth_active = false;
                        m.last_tick_at = None;
                        m.scroll_y = m.target_scroll_y;
                        m.scroll_y_signal.set(px(m.target_scroll_y), cx.app());
                    } else {
                        m.scroll_y = next_y;
                        m.scroll_y_signal.set(px(next_y), cx.app());
                        cx.app().request_redraw();
                    }
                }
            }

            m.visible_range = if self.soft_wrap {
                m.compute_soft_wrap_visible_range(bounds.height, line_height)
            } else {
                m.compute_visible_range(bounds.height, line_height)
            };
            // The requested lines were computed from the previous frame's
            // viewport/scroll. If this frame sees different rows, refresh the
            // paint list immediately (avoiding a blank transition frame) and
            // request a redraw to shape the newly visible rows.
            needs_reshaping = m.visible_range != requested_range;
            if needs_reshaping {
                let mut reqs = Vec::with_capacity(m.visible_range.len());
                for line_idx in m.visible_range.clone() {
                    let byte_range = m.line_range(line_idx);
                    let line_str = m
                        .edit
                        .text()
                        .get(byte_range.clone())
                        .unwrap_or("")
                        .to_owned();
                    let key = window.request_shaped_line(
                        line_str.clone(),
                        self.font_family.clone(),
                        font_size,
                        line_height,
                        self.weight,
                        false,
                    );
                    reqs.push(RequestedLine {
                        line_index: line_idx,
                        byte_range,
                        text: line_str,
                        shape_key: key,
                    });
                }
                refreshed_lines = Some((m.visible_range.clone(), reqs));
            }

            focus_id = Some(m.focus_id);
            let scale = window.scale_factor().max(1.0);
            scroll_x = (m.scroll_x * scale).round() / scale;
            scroll_y = (m.scroll_y * scale).round() / scale;
            selection = m.edit.selection();
            let focus = m
                .edit
                .composition()
                .and_then(|comp| comp.cursor().map(|cursor| comp.range().start + cursor.end))
                .unwrap_or_else(|| selection.focus());
            let (c_line, c_x) = m.visual_pos_of_byte(focus);
            caret_line = c_line;
            caret_x = c_x;
            if self.soft_wrap && !m.soft_wrap_rows.is_empty() {
                let vrange = m.compute_soft_wrap_visual_row_range(bounds.height, line_height);
                soft_wrap_first_row = vrange.start;
                soft_wrap_rows = vrange
                    .filter_map(|i| m.soft_wrap_rows.get(i).cloned())
                    .collect();
            }
            composition_range = m.edit.composition().map(|c| c.range());
            scrollbar = m.scrollbar_geometry();
            dragging_thumb = m.dragging_thumb;
        });
        if let Some((range, lines)) = refreshed_lines {
            layout.requested_range = range;
            layout.requested_lines = lines;
        }
        if needs_reshaping {
            cx.request_redraw();
        }

        if let Some(id) = focus_id
            && !self.disabled
        {
            let caret_screen_x =
                (text_rect.x + caret_x - scroll_x).clamp(text_rect.x, text_rect.right());
            let caret_screen_y = (bounds.y + PAD_Y + (caret_line as f32) * line_height - scroll_y)
                .clamp(bounds.y, (bounds.bottom() - line_height).max(bounds.y));
            window.set_ime_client(
                id,
                crate::runtime::TextInputClient {
                    allowed: !self.read_only,
                    composing: self.model.read(cx).is_some_and(|m| m.is_composing()),
                    caret: Some(Rect::new(caret_screen_x, caret_screen_y, 2.0, line_height)),
                },
            );
        }

        let parent = window.hit_parent();
        let active_clip = window.current_clip();
        let disabled = self.disabled;
        let read_only = self.read_only;
        let tab_spaces = self.tab_spaces;
        let code_mode = self.code_mode;
        let comment_prefix = self.comment_prefix;

        let model_down = self.model.clone();
        let model_move = self.model.clone();
        let model_scroll = self.model.clone();
        let model_key = self.model.clone();
        let model_text = self.model.clone();
        let model_ime = self.model.clone();
        let on_change_key = self.on_change.clone();
        let on_change_text = self.on_change.clone();
        let on_change_ime = self.on_change.clone();
        let on_ctrl_click = self.on_ctrl_click.clone();
        let on_hover = self.on_hover.clone();
        let on_key_intercept = self.on_key_intercept.clone();
        let ctrl_hover_link = self.model.read(cx).and_then(|m| m.ctrl_hover_link);
        let enable_ctrl_link = on_ctrl_click.is_some();

        let outer_idx = window.push_hit_node(HitNode {
            meta: {
                let model = self.model.clone();
                let change = self.on_change.clone();
                let value = model
                    .read(cx)
                    .map(TextAreaModel::a11y_value_excerpt)
                    .unwrap_or_default();
                let truncated = model.read(cx).is_some_and(TextAreaModel::a11y_truncated);
                let mut info = meneau_core::Accessibility::new(
                    meneau_core::AccessibilityRole::MultilineTextInput,
                )
                .label(self.placeholder.as_str())
                .disabled(disabled)
                .value(value);
                if truncated {
                    info = info
                        .description("Truncated document excerpt. Full replacement unavailable.");
                }
                crate::runtime::element::NodeMeta::model(model.id())
                    .scroll_default()
                    .key(self.key.clone())
                    .semantic(info)
                    .value_is_excerpt(truncated)
                    .action(!read_only && !disabled, move |action, w, cx| {
                        let meneau_core::A11yActionKind::SetValue(text) = action else {
                            return false;
                        };
                        if disabled
                            || read_only
                            || truncated
                            || model.read(cx).is_none_or(TextAreaModel::a11y_truncated)
                        {
                            return false;
                        }
                        let normalized = meneau_text::TextEdit::multiline(text.as_str());
                        if model
                            .read(cx)
                            .is_some_and(|m| !m.is_composing() && m.text() == normalized.text())
                        {
                            return false;
                        }
                        let before = model
                            .read(cx)
                            .map(|m| m.text().to_owned())
                            .unwrap_or_default();
                        model.update(cx, |m, cx| m.set_text(text, cx));
                        let committed = model
                            .read(cx)
                            .filter(|m| m.controlled.is_none())
                            .map(|m| SharedString::from(m.text().to_owned()));
                        if let Some(committed) = committed
                            && committed.as_str() != before.as_str()
                            && let Some(cb) = &change
                        {
                            cb.invoke(&committed, None, w, cx);
                        }
                        true
                    })
            },
            parent,
            bounds,
            clip: active_clip,
            cursor: Some(if disabled {
                CursorIcon::Default
            } else if ctrl_hover_link.is_some() {
                CursorIcon::Pointer
            } else {
                CursorIcon::Text
            }),
            focus_id: if disabled { None } else { focus_id },
            key_context: Some("TextArea".to_owned()),
            on_mouse_down_capture: None,
            on_mouse_down: if disabled {
                None
            } else {
                Some(Box::new(move |ev: &MouseDownEvent, control, window, cx| {
                    if control.is_default_prevented() || ev.button != PointerButton::Left {
                        return;
                    }
                    if let Some(fid) = model_down.read(cx).map(|m| m.focus_id) {
                        window.focus(fid);
                    }
                    model_down.update(cx, |m, cx| {
                        m.handle_pointer_press(ev.position, ev.click_count, ev.modifiers, cx);
                    });
                    if ev.click_count.get() == 1
                        && (ev.modifiers.control || ev.modifiers.meta)
                        && let Some(cb) = on_ctrl_click.as_ref()
                    {
                        if let Some((line, col)) =
                            model_down.read(cx).map(TextAreaModel::cursor_line_col)
                        {
                            cb.invoke(line, col, Some(control), window, cx);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                        return;
                    }
                    if ev.click_count.get() == 1 {
                        let drag_model = model_down.clone();
                        window.capture_drag(
                            move |move_ev, _window, cx| {
                                drag_model.update(cx, |m, cx| {
                                    m.handle_pointer_drag(move_ev.position, cx);
                                });
                            },
                            |_reason, _cx| {},
                        );
                    }
                    control.stop_propagation();
                    control.prevent_default();
                }))
            },
            on_mouse_move: if disabled || (!enable_ctrl_link && on_hover.is_none()) {
                None
            } else {
                Some(Box::new(move |ev: &MouseMoveEvent, control, window, cx| {
                    let ctrl = ev.modifiers.control || ev.modifiers.meta;
                    let mut hover_pos = None;
                    model_move.update(cx, |m, mcx| {
                        hover_pos = m.update_ctrl_hover(ev.position, enable_ctrl_link && ctrl, mcx);
                    });
                    if let Some(cb) = on_hover.as_ref() {
                        cb.invoke(hover_pos, ctrl, Some(control), window, cx);
                    }
                }))
            },
            on_mouse_up: None,
            on_click: None,
            on_scroll: Some(Box::new(move |ev: &ScrollEvent, control, _window, cx| {
                if control.is_default_prevented() {
                    return;
                }
                let (dy, smooth) = match ev.delta {
                    ScrollDelta::Lines { y, .. } => (-y * line_height * 4.5, true),
                    ScrollDelta::Pixels { y, .. } => (-y, false),
                    _ => (0.0, false),
                };
                if dy.abs() > 0.001 {
                    let mut moved = false;
                    model_scroll.update(cx, |m, cx| {
                        moved = if smooth {
                            m.smooth_scroll_by(dy, cx)
                        } else {
                            m.scroll_by(dy, cx)
                        };
                    });
                    if moved {
                        control.stop_propagation();
                    }
                }
            })),
            on_key_down_capture: None,
            on_key_down: if disabled {
                None
            } else {
                Some(Box::new(move |ev: &KeyDownEvent, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    if let Some(intercept) = on_key_intercept.as_ref() {
                        match intercept {
                            AreaKeyInterceptHandler::Legacy(cb) => {
                                if let Ok(mut f) = cb.try_borrow_mut()
                                    && f(ev, window, cx)
                                {
                                    control.stop_propagation();
                                    control.prevent_default();
                                    return;
                                }
                            }
                            AreaKeyInterceptHandler::Action(action) => {
                                let mut intercept_control = EventControl::default();
                                action.dispatch_widget(
                                    ev,
                                    true,
                                    Some(&mut intercept_control),
                                    window,
                                    cx,
                                );
                                if intercept_control.is_stopped() {
                                    control.stop_propagation();
                                }
                                if intercept_control.is_default_prevented() {
                                    control.prevent_default();
                                    return;
                                }
                            }
                        }
                    }
                    let mut result = (false, None);
                    let opts = TextAreaEditOpts {
                        read_only,
                        tab_spaces,
                        code_mode,
                        comment_prefix,
                    };
                    model_key.update(cx, |m, cx| {
                        result = m.handle_key_down(ev, opts, window, cx);
                    });
                    if result.0 {
                        control.stop_propagation();
                        control.prevent_default();
                        if let (Some(val), Some(cb)) = (result.1.as_ref(), on_change_key.as_ref()) {
                            cb.invoke(val, Some(control), window, cx);
                        }
                    }
                }))
            },
            on_text_input: if disabled {
                None
            } else {
                Some(Box::new(move |ev: &TextInputEvent, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    let mut emitted = None;
                    let controlled = model_text.read(cx).is_some_and(|m| m.controlled.is_some());
                    model_text.update(cx, |m, cx| {
                        emitted = m.handle_text_input(&ev.text, read_only, code_mode, cx);
                    });
                    if controlled && !read_only {
                        control.stop_propagation();
                    }
                    if let Some(val) = emitted {
                        control.stop_propagation();
                        if let Some(cb) = on_change_text.as_ref() {
                            cb.invoke(&val, Some(control), window, cx);
                        }
                    }
                }))
            },
            on_ime: if disabled {
                None
            } else {
                Some(Box::new(move |update: &ImeUpdate, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    let mut result = (false, None);
                    model_ime.update(cx, |m, cx| {
                        result = m.handle_ime(update, read_only, cx);
                    });
                    if result.0 {
                        control.stop_propagation();
                        if let (Some(val), Some(cb)) = (result.1.as_ref(), on_change_ime.as_ref()) {
                            cb.invoke(val, Some(control), window, cx);
                        }
                    }
                }))
            },
            action_handlers: HashMap::new(),
        });

        let scrollbar_hit_index = if let Some(geom) = scrollbar {
            let drag_model = self.model.clone();
            let idx = window.push_hit_node(HitNode {
                meta: crate::runtime::element::NodeMeta::model(self.model.id()),
                parent: Some(outer_idx),
                bounds: geom.track_hit,
                clip: active_clip.intersect(bounds),
                cursor: Some(CursorIcon::Pointer),
                focus_id: None,
                key_context: None,
                on_mouse_down_capture: None,
                on_mouse_down: Some(Box::new(move |ev: &MouseDownEvent, control, window, cx| {
                    if control.is_default_prevented() || ev.button != PointerButton::Left {
                        return;
                    }
                    let on_thumb = ev.position.y >= geom.thumb_visual.y
                        && ev.position.y <= geom.thumb_visual.bottom();
                    let grab_offset = if on_thumb {
                        ev.position.y - geom.thumb_visual.y
                    } else {
                        let half = geom.thumb_visual.height * 0.5;
                        if geom.travel > 0.0 {
                            let frac = ((ev.position.y - half - geom.track_visual.y) / geom.travel)
                                .clamp(0.0, 1.0);
                            drag_model.update(cx, |m, cx| {
                                let target = frac * m.max_scroll_y();
                                m.scroll_to(target, cx);
                            });
                        }
                        half
                    };
                    drag_model.update(cx, |m, cx| {
                        m.dragging_thumb = true;
                        cx.notify();
                    });

                    let move_model = drag_model.clone();
                    let up_model = drag_model.clone();
                    let track_top = geom.track_visual.y;
                    let travel = geom.travel;
                    window.capture_drag(
                        move |move_ev, _window, cx| {
                            if travel <= 0.0 {
                                return;
                            }
                            let frac = ((move_ev.position.y - grab_offset - track_top) / travel)
                                .clamp(0.0, 1.0);
                            move_model.update(cx, |m, cx| {
                                let target = frac * m.max_scroll_y();
                                m.scroll_to(target, cx);
                            });
                        },
                        move |_reason, cx| {
                            up_model.update(cx, |m, cx| {
                                m.dragging_thumb = false;
                                cx.notify();
                            });
                        },
                    );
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
            });
            window.pop_hit_node();
            Some(idx)
        } else {
            None
        };

        window.pop_hit_node();

        TextAreaPrepaintState {
            focus_id,
            gutter_width,
            text_rect,
            scroll_x,
            scroll_y,
            selection,
            caret_line,
            caret_x,
            composition_range,
            scrollbar,
            scrollbar_hit_index,
            dragging_thumb,
            ctrl_hover_link,
            soft_wrap_first_row,
            soft_wrap_rows,
        }
    }

    fn paint(
        &mut self,
        bounds: Rect,
        _node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if bounds.is_empty() {
            return;
        }
        let focused = !self.disabled && prepaint.focus_id.is_some_and(|id| window.is_focused(id));
        let theme = cx.theme();
        let radii = Corners::all(self.radius).clamped(Size::new(bounds.width, bounds.height));
        let r = radii.uniform_radius().unwrap_or(self.radius);

        let bg = self.bg.unwrap_or(if self.disabled {
            theme.panel
        } else {
            theme.background
        });
        scene.push(SceneCommand::FillRect {
            rect: bounds,
            color: bg,
            radius: [r, r],
        });

        let (border_w, border_color) = if focused {
            (1.5, self.focus_ring_color.unwrap_or(theme.focus))
        } else {
            (1.0, self.border_color.unwrap_or(theme.border))
        };
        scene.push(SceneCommand::StrokeEdgesRect {
            rect: bounds,
            color: border_color,
            widths: Edges::all(border_w),
            radii,
        });

        scene.push_rounded_clip(bounds, radii);

        // Optional line-number gutter background & divider
        if prepaint.gutter_width > 0.0 {
            scene.push(SceneCommand::FillRect {
                rect: Rect::new(bounds.x, bounds.y, prepaint.gutter_width, bounds.height),
                color: self.gutter_bg.unwrap_or(theme.panel),
                radius: [0.0, 0.0],
            });
            scene.push(SceneCommand::FillRect {
                rect: Rect::new(
                    bounds.x + prepaint.gutter_width - 1.0,
                    bounds.y,
                    1.0,
                    bounds.height,
                ),
                color: theme.border,
                radius: [0.0, 0.0],
            });
        }

        let lh = layout.line_height;
        let font_size = layout.font_size;
        let sel_start = prepaint.selection.start();
        let sel_end = prepaint.selection.end();
        let has_selection = !prepaint.selection.is_empty();

        // Subtle active-line highlight when focused with collapsed selection
        if self.highlight_active_line
            && focused
            && !has_selection
            && !self.disabled
            && !layout.is_empty
        {
            let active_y = bounds.y + PAD_Y + (prepaint.caret_line as f32) * lh - prepaint.scroll_y;
            if active_y + lh >= bounds.y && active_y <= bounds.bottom() {
                scene.push(SceneCommand::FillRect {
                    rect: Rect::new(
                        bounds.x + prepaint.gutter_width,
                        active_y,
                        (bounds.width - prepaint.gutter_width).max(0.0),
                        lh,
                    ),
                    color: theme.panel_hover.with_alpha(90),
                    radius: [0.0, 0.0],
                });
            }
        }

        // Placeholder when empty
        if layout.is_empty && !self.placeholder.is_empty() {
            let mut run = SceneTextRun::new(
                Rect::new(
                    prepaint.text_rect.x,
                    bounds.y + PAD_Y,
                    prepaint.text_rect.width,
                    lh,
                ),
                Arc::from(self.placeholder.as_str()),
                theme.muted,
            );
            run.font_family = self.font_family.clone();
            run.font_size = font_size;
            run.line_height = lh;
            run.weight = self.weight;
            scene.push_text(run);
        } else if self.soft_wrap && !prepaint.soft_wrap_rows.is_empty() {
            let model_ref = self.model.read(cx);
            let full_doc = model_ref.map(|m| m.edit.text()).unwrap_or("");
            scene.push_clip(prepaint.text_rect);
            for (offset, row) in prepaint.soft_wrap_rows.iter().enumerate() {
                let v_idx = prepaint.soft_wrap_first_row + offset;
                let row_y = bounds.y + PAD_Y + (v_idx as f32) * lh - prepaint.scroll_y;
                if row_y + lh < bounds.y || row_y > bounds.bottom() {
                    continue;
                }
                let Some(slice) = full_doc.get(row.byte_start..row.byte_end) else {
                    continue;
                };
                let projected = model_ref.and_then(|m| row.projected_layout(m, slice));
                let x_at = |byte: usize| {
                    let local = byte.saturating_sub(row.byte_start).min(slice.len());
                    if let Some(shape) = projected
                        .as_ref()
                        .and_then(|h| h.geometry::<LineLayout>())
                        .and_then(LineLayout::line)
                    {
                        shape.x_at_byte(slice, local, meneau_text::Affinity::Before)
                    } else {
                        slice.get(..local).unwrap_or_default().chars().count() as f32
                            * font_size
                            * 0.6
                    }
                };
                if has_selection && sel_end > row.byte_start && sel_start <= row.byte_end {
                    let (a, b) = (x_at(sel_start), x_at(sel_end));
                    let (x0, mut x1) = (a.min(b), a.max(b));
                    if sel_end > row.byte_end {
                        x1 += font_size * 0.4;
                    }
                    if x1 > x0 {
                        scene.push(SceneCommand::FillRect {
                            rect: Rect::new(prepaint.text_rect.x + x0, row_y, x1 - x0, lh),
                            color: theme.accent.with_alpha(96),
                            radius: [2.0, 2.0],
                        });
                    }
                }
                if !slice.is_empty() {
                    let spans = if self.disabled {
                        Vec::new()
                    } else if let Some(raw_spans) = self
                        .syntax_lines
                        .as_ref()
                        .and_then(|all| all.get(row.logical_line))
                    {
                        let line_start = model_ref
                            .map_or(row.byte_start, |m| m.line_range(row.logical_line).start);
                        let row_local_start = row.byte_start.saturating_sub(line_start);
                        let row_local_end = row.byte_end.saturating_sub(line_start);
                        raw_spans
                            .iter()
                            .filter_map(|s| {
                                let clamped_start = s.range.start.max(row_local_start);
                                let clamped_end = s.range.end.min(row_local_end);
                                if clamped_start < clamped_end {
                                    let rel_start = clamped_start - row_local_start;
                                    let rel_end = clamped_end - row_local_start;
                                    if rel_end <= slice.len()
                                        && slice.is_char_boundary(rel_start)
                                        && slice.is_char_boundary(rel_end)
                                    {
                                        let mut projected_span = s.clone();
                                        projected_span.range = rel_start..rel_end;
                                        return Some(projected_span);
                                    }
                                }
                                None
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let mut run = SceneTextRun::new(
                        Rect::new(
                            prepaint.text_rect.x,
                            row_y,
                            prepaint.text_rect.width + 64.0,
                            lh,
                        ),
                        Arc::from(slice),
                        if self.disabled {
                            theme.muted
                        } else {
                            theme.code_text
                        },
                    );
                    run.layout = projected.clone();
                    run.font_family = self.font_family.clone();
                    run.font_size = font_size;
                    run.line_height = lh;
                    run.weight = self.weight;
                    run.spans = spans;
                    scene.push_text(run);
                }
                if let Some(ref comp) = prepaint.composition_range
                    && comp.end > row.byte_start
                    && comp.start < row.byte_end
                {
                    let (a, b) = (x_at(comp.start), x_at(comp.end));
                    let (x0, x1) = (a.min(b), a.max(b));
                    if x1 > x0 {
                        scene.push(SceneCommand::FillRect {
                            rect: Rect::new(
                                prepaint.text_rect.x + x0,
                                row_y + lh - 2.0,
                                x1 - x0,
                                1.5,
                            ),
                            color: theme.accent,
                            radius: [0.0, 0.0],
                        });
                    }
                }
            }
            scene.pop_clip();
        } else {
            let model_ref = self.model.read(cx);
            for req in &layout.requested_lines {
                let line_idx = req.line_index;
                let line_y = bounds.y + PAD_Y + (line_idx as f32) * lh - prepaint.scroll_y;
                if line_y + lh < bounds.y || line_y > bounds.bottom() {
                    continue;
                }

                // Optional jump-target highlight band
                if self.highlight_line == Some(line_idx) {
                    scene.push(SceneCommand::FillRect {
                        rect: Rect::new(
                            bounds.x + prepaint.gutter_width,
                            line_y,
                            (bounds.width - prepaint.gutter_width).max(0.0),
                            lh,
                        ),
                        color: theme.accent.with_alpha(38),
                        radius: [0.0, 0.0],
                    });
                }

                // Line number in gutter (+ optional diagnostic severity dot)
                if prepaint.gutter_width > 0.0 {
                    let line_diag_color = self.diagnostics.as_ref().and_then(|diags| {
                        diags.iter().find(|d| d.line == line_idx).map(|d| d.color)
                    });
                    if let Some(dot_color) = line_diag_color {
                        let dot_size = 5.0;
                        scene.push(SceneCommand::FillRect {
                            rect: Rect::new(
                                bounds.x + 3.0,
                                line_y + (lh - dot_size) * 0.5,
                                dot_size,
                                dot_size,
                            ),
                            color: dot_color,
                            radius: [2.5, 2.5],
                        });
                    }
                    let num_str = format!("{}", line_idx + 1);
                    let num_inset = if line_diag_color.is_some() { 10.0 } else { 6.0 };
                    let mut run = SceneTextRun::new(
                        Rect::new(
                            bounds.x + num_inset,
                            line_y,
                            (prepaint.gutter_width - num_inset - 6.0).max(0.0),
                            lh,
                        ),
                        Arc::from(num_str),
                        if let Some(dot_color) = line_diag_color {
                            dot_color
                        } else if focused && line_idx == prepaint.caret_line {
                            theme.text
                        } else {
                            theme.muted
                        },
                    );
                    run.font_family = self.font_family.clone();
                    run.font_size = (font_size - 1.0).max(9.0);
                    run.line_height = lh;
                    run.weight = self.weight;
                    scene.push_text(run);
                }

                // Clip text/selection to text_rect so long lines don't spill into gutter
                scene.push_clip(prepaint.text_rect);

                // Per-line diagnostic highlight & underline
                if let Some(diags) = self.diagnostics.as_ref() {
                    let line_len = req.text.len();
                    for diag in diags.iter().filter(|d| d.line == line_idx) {
                        let b0 = diag.byte_start.min(line_len);
                        let b1 = diag.byte_end.min(line_len).max(b0);
                        let raw_x0 = model_ref
                            .map(|m| m.line_byte_to_x(line_idx, b0))
                            .unwrap_or(0.0);
                        let raw_x1 = model_ref
                            .map(|m| m.line_byte_to_x(line_idx, b1))
                            .unwrap_or(raw_x0);
                        let (left, mut right) = (raw_x0.min(raw_x1), raw_x0.max(raw_x1));
                        if right <= left + 2.0 {
                            right = left + (font_size * 0.65).max(8.0);
                        }
                        let ux = prepaint.text_rect.x + left - prepaint.scroll_x;
                        let uw = (right - left).max(6.0);
                        scene.push(SceneCommand::FillRect {
                            rect: Rect::new(ux, line_y + 1.0, uw, (lh - 2.0).max(1.0)),
                            color: diag.color.with_alpha(26),
                            radius: [2.0, 2.0],
                        });
                        scene.push(SceneCommand::FillRect {
                            rect: Rect::new(ux, line_y + lh - 2.5, uw, 2.0),
                            color: diag.color,
                            radius: [1.0, 1.0],
                        });
                    }
                }

                // Per-line selection highlight
                if has_selection {
                    let line_start = req.byte_range.start;
                    let line_end = req.byte_range.end;
                    if sel_end > line_start && sel_start <= line_end {
                        let s0 = sel_start.max(line_start) - line_start;
                        let s1 = sel_end.min(line_end) - line_start;
                        let raw_x0 = model_ref
                            .map(|m| m.line_byte_to_x(line_idx, s0))
                            .unwrap_or(0.0);
                        let raw_x1 = model_ref
                            .map(|m| m.line_byte_to_x(line_idx, s1))
                            .unwrap_or(raw_x0);
                        let (left, mut right) = (raw_x0.min(raw_x1), raw_x0.max(raw_x1));
                        // Include a small newline pill width when selection continues past this line.
                        if sel_end > line_end {
                            right += font_size * 0.5;
                        }
                        if right > left {
                            scene.push(SceneCommand::FillRect {
                                rect: Rect::new(
                                    prepaint.text_rect.x + left - prepaint.scroll_x,
                                    line_y,
                                    right - left,
                                    lh,
                                ),
                                color: theme.accent.with_alpha(96),
                                radius: [2.0, 2.0],
                            });
                        }
                    }
                }

                // Paint line text (with optional per-line syntax spans)
                if !req.text.is_empty() {
                    let spans = if self.disabled {
                        Vec::new()
                    } else if let Some(raw_spans) =
                        self.syntax_lines.as_ref().and_then(|all| all.get(line_idx))
                    {
                        let len = req.text.len();
                        raw_spans
                            .iter()
                            .filter_map(|s| {
                                if s.range.start < s.range.end
                                    && s.range.end <= len
                                    && req.text.is_char_boundary(s.range.start)
                                    && req.text.is_char_boundary(s.range.end)
                                {
                                    Some(s.clone())
                                } else {
                                    None
                                }
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let mut run = SceneTextRun::new(
                        Rect::new(
                            prepaint.text_rect.x - prepaint.scroll_x,
                            line_y,
                            (prepaint.text_rect.width + prepaint.scroll_x + 4096.0)
                                .max(prepaint.text_rect.width),
                            lh,
                        ),
                        Arc::from(req.text.as_str()),
                        if self.disabled {
                            theme.muted
                        } else {
                            theme.code_text
                        },
                    );
                    run.layout = model_ref
                        .and_then(|m| {
                            m.visible_lines
                                .binary_search_by_key(&line_idx, |v| v.line_index)
                                .ok()
                                .and_then(|i| m.visible_lines.get(i))
                        })
                        .and_then(|v| v.layout.clone());
                    run.font_family = self.font_family.clone();
                    run.font_size = font_size;
                    run.line_height = lh;
                    run.weight = self.weight;
                    run.spans = spans;
                    scene.push_text(run);
                }

                // Ctrl+Hover jumpable symbol underline
                if let Some((link_line, b0, b1)) = prepaint.ctrl_hover_link
                    && link_line == line_idx
                {
                    let raw_x0 = model_ref
                        .map(|m| m.line_byte_to_x(line_idx, b0))
                        .unwrap_or(0.0);
                    let raw_x1 = model_ref
                        .map(|m| m.line_byte_to_x(line_idx, b1))
                        .unwrap_or(raw_x0);
                    let (left, right) = (raw_x0.min(raw_x1), raw_x0.max(raw_x1));
                    if right > left {
                        scene.push(SceneCommand::FillRect {
                            rect: Rect::new(
                                prepaint.text_rect.x + left - prepaint.scroll_x,
                                line_y + lh - 2.0,
                                right - left,
                                1.5,
                            ),
                            color: theme.accent,
                            radius: [0.0, 0.0],
                        });
                    }
                }

                // IME preedit underline on this line
                if let Some(ref comp) = prepaint.composition_range {
                    let line_start = req.byte_range.start;
                    let line_end = req.byte_range.end;
                    if comp.end > line_start && comp.start < line_end {
                        let c0 = comp.start.max(line_start) - line_start;
                        let c1 = comp.end.min(line_end) - line_start;
                        let raw_x0 = model_ref
                            .map(|m| m.line_byte_to_x(line_idx, c0))
                            .unwrap_or(0.0);
                        let raw_x1 = model_ref
                            .map(|m| m.line_byte_to_x(line_idx, c1))
                            .unwrap_or(raw_x0);
                        let (left, right) = (raw_x0.min(raw_x1), raw_x0.max(raw_x1));
                        if right > left {
                            scene.push(SceneCommand::FillRect {
                                rect: Rect::new(
                                    prepaint.text_rect.x + left - prepaint.scroll_x,
                                    line_y + lh - 2.0,
                                    right - left,
                                    1.5,
                                ),
                                color: theme.accent,
                                radius: [0.0, 0.0],
                            });
                        }
                    }
                }

                scene.pop_clip();
            }
        }

        // Caret bar + optional matching bracket highlight & inline AI ghost text
        if focused && !self.disabled {
            if self.code_mode
                && !has_selection
                && let Some(model_ref) = self.model.read(cx)
                && let Some(((l1, b1), (l2, b2))) = model_ref.matching_bracket_positions()
            {
                let char_w = (font_size * 0.62).max(7.0);
                scene.push_clip(prepaint.text_rect);
                for (bl, bb) in [(l1, b1), (l2, b2)] {
                    let by = bounds.y + PAD_Y + (bl as f32) * lh - prepaint.scroll_y;
                    if by + lh >= bounds.y && by <= bounds.bottom() {
                        let bx = prepaint.text_rect.x + model_ref.line_byte_to_x(bl, bb)
                            - prepaint.scroll_x;
                        scene.push(SceneCommand::FillRect {
                            rect: Rect::new(bx, by + 1.0, char_w, (lh - 2.0).max(1.0)),
                            color: theme.accent.with_alpha(52),
                            radius: [2.0, 2.0],
                        });
                    }
                }
                scene.pop_clip();
            }

            let caret_y = bounds.y + PAD_Y + (prepaint.caret_line as f32) * lh - prepaint.scroll_y;
            if caret_y + lh >= bounds.y && caret_y <= bounds.bottom() {
                let caret_x = prepaint.text_rect.x + prepaint.caret_x - prepaint.scroll_x;
                if caret_x >= prepaint.text_rect.x - 1.0
                    && caret_x <= prepaint.text_rect.right() + 1.0
                {
                    scene.push(SceneCommand::FillRect {
                        rect: Rect::new(caret_x, caret_y + 1.0, 1.5, (lh - 2.0).max(1.0)),
                        color: theme.accent,
                        radius: [0.5, 0.5],
                    });
                }

                // Inline AI Ghost-Text Completion right after the caret
                if !has_selection && let Some(ref ghost) = self.ghost_text {
                    let mut lines_iter = ghost.lines();
                    let first_line = lines_iter.next().unwrap_or("");
                    let rest_lines: Vec<&str> = lines_iter.take(6).collect();
                    scene.push_clip(prepaint.text_rect);
                    if !first_line.is_empty() {
                        let mut run = SceneTextRun::new(
                            Rect::new(
                                caret_x + 2.0,
                                caret_y,
                                (prepaint.text_rect.right() - caret_x + 2048.0).max(64.0),
                                lh,
                            ),
                            Arc::from(first_line),
                            theme.muted.with_alpha(165),
                        );
                        run.font_family = self.font_family.clone();
                        run.font_size = font_size;
                        run.line_height = lh;
                        run.weight = self.weight;
                        run.italic = true;
                        scene.push_text(run);
                    }
                    if !rest_lines.is_empty() {
                        let box_x = (prepaint.text_rect.x + 4.0)
                            .max(caret_x.min(prepaint.text_rect.x + 120.0));
                        let box_y = caret_y + lh + 2.0;
                        let box_h = (rest_lines.len() as f32) * lh + 10.0;
                        let box_w = (prepaint.text_rect.right() - box_x - 12.0).clamp(160.0, 540.0);
                        if box_y + 20.0 < bounds.bottom() {
                            scene.push(SceneCommand::FillRect {
                                rect: Rect::new(box_x, box_y, box_w, box_h),
                                color: theme.panel.with_alpha(242),
                                radius: [6.0, 6.0],
                            });
                            scene.push(SceneCommand::StrokeEdgesRect {
                                rect: Rect::new(box_x, box_y, box_w, box_h),
                                color: theme.accent.with_alpha(120),
                                widths: Edges::all(1.0),
                                radii: Corners::all(6.0),
                            });
                            for (idx, gline) in rest_lines.iter().enumerate() {
                                let mut run = SceneTextRun::new(
                                    Rect::new(
                                        box_x + 8.0,
                                        box_y + 5.0 + (idx as f32) * lh,
                                        (box_w - 16.0).max(0.0),
                                        lh,
                                    ),
                                    Arc::from(*gline),
                                    theme.muted.with_alpha(195),
                                );
                                run.font_family = self.font_family.clone();
                                run.font_size = font_size;
                                run.line_height = lh;
                                run.weight = self.weight;
                                run.italic = true;
                                scene.push_text(run);
                            }
                        }
                    }
                    scene.pop_clip();
                }
            }
        }

        // Overlay vertical scrollbar
        if let Some(geom) = prepaint.scrollbar {
            let hovered = prepaint
                .scrollbar_hit_index
                .is_some_and(|idx| window.is_node_hovered(idx));
            let active = prepaint.dragging_thumb || hovered;
            let bar_w = if active {
                SCROLLBAR_ACTIVE_WIDTH
            } else {
                SCROLLBAR_VISUAL_WIDTH
            };
            let bar_x = (bounds.right() - bar_w - SCROLLBAR_INSET).max(bounds.x);
            let bar_r = bar_w * 0.5;
            let thumb = Rect::new(bar_x, geom.thumb_visual.y, bar_w, geom.thumb_visual.height);
            let thumb_color = if prepaint.dragging_thumb {
                theme.accent
            } else if hovered {
                theme.muted.with_alpha(220)
            } else {
                theme.muted.with_alpha(135)
            };
            scene.push(SceneCommand::FillRect {
                rect: thumb,
                color: thumb_color,
                radius: [bar_r, bar_r],
            });
        }

        scene.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use meneau_core::{A11yAction, A11yActionKind, AccessibilityRole, Size};
    use meneau_text::TextSelection;

    use super::*;
    use crate::runtime::widgets::{TextAreaEvent, text_area};
    use crate::runtime::{AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View};

    struct AreaA11yView {
        model: crate::runtime::Entity<TextAreaModel>,
        changes: Rc<RefCell<Vec<String>>>,
    }

    impl View for AreaA11yView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let changes = Rc::clone(&self.changes);
            text_area(&self.model)
                .w(240.0)
                .h(120.0)
                .on_change(move |val, _, _| {
                    changes.borrow_mut().push(val.as_str().to_owned());
                })
                .into_node()
        }
    }

    #[test]
    fn noop_equivalent_a11y_set_value_preserves_undo_caret_and_emits_no_change() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextAreaModel::new("a", ecx));
        let changes = Rc::new(RefCell::new(Vec::new()));
        let emitted = Rc::new(RefCell::new(Vec::new()));
        let emitted_sub = Rc::clone(&emitted);
        let _sub = cx.subscribe(&model, move |ev: &TextAreaEvent, _| {
            if let TextAreaEvent::Changed(v) = ev {
                emitted_sub.borrow_mut().push(v.as_str().to_owned());
            }
        });
        model.update(&mut cx, |m, ecx| {
            let _ = m.insert_text_at_caret("\nb", ecx);
            m.edit.set_selection(1, 1);
            m.sync_signals(ecx, false);
            assert!(m.edit.can_undo());
        });
        emitted.borrow_mut().clear();

        let view = cx.new_entity(|_| AreaA11yView {
            model: model.clone(),
            changes: Rc::clone(&changes),
        });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(260.0, 140.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let target = window
            .accessibility()
            .expect("a11y tree")
            .iter()
            .find(|n| n.role == AccessibilityRole::MultilineTextInput)
            .expect("multiline input node")
            .id;

        assert!(!window.accessibility_action(
            A11yAction {
                target,
                kind: A11yActionKind::SetValue("a\r\nb".to_owned()),
            },
            &mut cx,
        ));
        assert!(changes.borrow().is_empty());
        assert!(emitted.borrow().is_empty());
        assert_eq!(model.read(&cx).map(|m| m.text()), Some("a\nb"));
        assert_eq!(
            model.read(&cx).map(|m| m.selection()),
            Some(TextSelection::caret(1))
        );
        model.update(&mut cx, |m, _| {
            assert!(m.edit.can_undo(), "undo history must remain intact");
            assert!(m.edit.undo());
            assert_eq!(m.edit.text(), "a");
        });
    }

    #[cfg(not(miri))]
    #[test]
    fn truncated_a11y_round_trip_preserves_history_and_controlled_document() {
        use crate::runtime::{
            ControlledTextArea, DocumentKey, ProjectionSpec, TextSnapshot, ViewKey,
        };
        struct Large;
        impl TextSnapshot for Large {
            fn document_key(&self) -> DocumentKey {
                DocumentKey(1)
            }
            fn revision(&self) -> u64 {
                1
            }
            fn line_count(&self) -> usize {
                1
            }
            fn read_lines(&self, _: std::ops::Range<usize>) -> Option<(usize, String)> {
                Some((0, "x".repeat(70_000)))
            }
        }
        let mut cx = AppContext::new();
        let controlled = ControlledTextArea::new(
            &Large,
            ProjectionSpec {
                view: ViewKey(1),
                lines: 0..1,
                selection: TextSelection::caret(0),
            },
            &mut cx,
        )
        .unwrap();
        let plain = cx.new_entity(|ecx| TextAreaModel::new("x".repeat(69_999), ecx));
        plain.update(&mut cx, |m, cx| {
            m.edit.set_selection(69_999, 69_999);
            m.insert_text_at_caret("x", cx);
            m.edit.set_selection(0, 0);
            m.edit.insert_text("y");
            assert!(m.edit.undo());
            assert!(m.edit.can_undo() && m.edit.can_redo());
        });
        for model in [&plain, controlled.model()] {
            let changes = Rc::new(RefCell::new(Vec::new()));
            let log = changes.clone();
            let _sub = cx.subscribe(model, move |e: &TextAreaEvent, _| {
                if matches!(
                    e,
                    TextAreaEvent::Changed(_) | TextAreaEvent::EditRequested(_)
                ) {
                    log.borrow_mut().push("mutation".to_owned());
                }
            });
            let view = cx.new_entity(|_| AreaA11yView {
                model: model.clone(),
                changes: changes.clone(),
            });
            let mut win = WindowContext::new(Size::new(260., 140.), 1.);
            let _ = win.render_root(
                &AnyView::from_view(view),
                &mut cx,
                &mut MonospaceEstimateMeasurer,
            );
            let n = win
                .accessibility()
                .unwrap()
                .iter()
                .find(|n| n.role == AccessibilityRole::MultilineTextInput)
                .unwrap();
            assert!(!n.editable && n.description.as_deref().unwrap().contains("Truncated"));
            let target = n.id;
            let excerpt = n.value.clone().unwrap();
            assert_eq!(excerpt.len(), 65536);
            for value in [excerpt, "replacement".into()] {
                assert!(!win.accessibility_action(
                    A11yAction {
                        target,
                        kind: A11yActionKind::SetValue(value)
                    },
                    &mut cx
                ));
            }
            cx.flush_effects();
            assert_eq!(model.read(&cx).unwrap().text(), "x".repeat(70_000));
            assert!(changes.borrow().is_empty());
        }
        plain.update(&mut cx, |m, _| {
            assert!(m.edit.can_undo() && m.edit.can_redo());
            assert!(m.edit.redo());
            assert!(m.edit.text().starts_with('y'));
            assert!(m.edit.undo() && m.edit.undo());
            assert_eq!(m.edit.len(), 69_999);
        });
    }

    #[cfg(not(miri))]
    #[test]
    fn stale_a11y_node_rechecks_current_document_before_replacement() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| TextAreaModel::new("a".repeat(65536), cx));
        let changes = Rc::new(RefCell::new(Vec::new()));
        let root = AnyView::from_view(cx.new_entity(|_| AreaA11yView {
            model: model.clone(),
            changes: changes.clone(),
        }));
        let mut win = WindowContext::new(Size::new(260., 140.), 1.);
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let node = win
            .accessibility()
            .unwrap()
            .iter()
            .find(|n| n.role == AccessibilityRole::MultilineTextInput)
            .unwrap();
        assert!(node.editable);
        let action = A11yAction {
            target: node.id,
            kind: A11yActionKind::SetValue(node.value.clone().unwrap()),
        };
        model.update(&mut cx, |m, cx| m.set_text("b".repeat(70_000), cx));
        assert!(!win.accessibility_action(action, &mut cx));
        assert_eq!(model.read(&cx).unwrap().text(), "b".repeat(70_000));
        assert!(changes.borrow().is_empty());
    }

    #[test]
    fn small_controlled_text_area_rejects_a11y_set_value_and_preserves_scroll() {
        use crate::runtime::{
            ControlledTextArea, DocumentKey, ProjectionSpec, TextSnapshot, ViewKey,
        };
        struct SmallDoc;
        impl TextSnapshot for SmallDoc {
            fn document_key(&self) -> DocumentKey {
                DocumentKey(9)
            }
            fn revision(&self) -> u64 {
                1
            }
            fn line_count(&self) -> usize {
                30
            }
            fn read_lines(&self, r: Range<usize>) -> Option<(usize, String)> {
                let text = (r.start..r.end)
                    .map(|i| format!("line-{i}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                Some((0, text))
            }
        }

        let mut cx = AppContext::new();
        let controlled = ControlledTextArea::new(
            &SmallDoc,
            ProjectionSpec {
                view: ViewKey(2),
                lines: 0..30,
                selection: TextSelection::caret(0),
            },
            &mut cx,
        )
        .unwrap();
        let changes = Rc::new(RefCell::new(Vec::new()));
        let root = AnyView::from_view(cx.new_entity(|_| AreaA11yView {
            model: controlled.model().clone(),
            changes: changes.clone(),
        }));
        let mut win = WindowContext::new(Size::new(260.0, 140.0), 1.0);
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        // Scroll down before attempting A11y SetValue or controlled set_text.
        controlled.model().update(&mut cx, |m, ecx| {
            assert!(m.scroll_to(120.0, ecx));
            assert!((m.scroll_y() - 120.0).abs() < 0.1);
        });
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let node = win
            .accessibility()
            .unwrap()
            .iter()
            .find(|n| n.role == AccessibilityRole::MultilineTextInput)
            .unwrap();
        assert!(
            !node.editable,
            "controlled projection must not expose SetValue"
        );
        assert!(!win.accessibility_action(
            A11yAction {
                target: node.id,
                kind: A11yActionKind::SetValue("overwrite".to_owned()),
            },
            &mut cx,
        ));

        // Direct set_text on a controlled model must preserve viewport scroll.
        controlled.model().update(&mut cx, |m, ecx| {
            m.set_text("proposed", ecx);
            assert!(
                (m.scroll_y() - 120.0).abs() < 0.1,
                "controlled set_text must preserve scroll_y, got {}",
                m.scroll_y()
            );
            assert!((m.target_scroll_y - 120.0).abs() < 0.1);
        });
    }

    #[test]
    fn non_soft_wrap_rtl_selection_and_ime_underline_render_visibly() {
        use meneau_text::{FontId, ShapedGlyph, ShapedLine, TextStyle};

        let mut cx = AppContext::new();
        let rtl_text = "\u{05d0}\u{05d1}\u{05d2}";
        let model = cx.new_entity(|ecx| TextAreaModel::new(rtl_text, ecx));

        // Build a synthetic RTL ShapedLine where byte 0 sits on the right (x=30) and byte 6 sits at x=0.
        let rtl_shape = Arc::new(ShapedLine {
            style: TextStyle::default(),
            width: 30.0,
            ascent: 14.0,
            descent: 4.0,
            line_height: 19.0,
            rtl: true,
            glyphs: vec![
                ShapedGlyph {
                    font: FontId::synthetic(),
                    glyph_id: 1,
                    font_size: 13.0,
                    start: 0,
                    end: 2,
                    x: 20.0,
                    y: -10.0,
                    width: 10.0,
                    rtl: true,
                    level: 1,
                    fake_italic: false,
                },
                ShapedGlyph {
                    font: FontId::synthetic(),
                    glyph_id: 2,
                    font_size: 13.0,
                    start: 2,
                    end: 4,
                    x: 10.0,
                    y: -10.0,
                    width: 10.0,
                    rtl: true,
                    level: 1,
                    fake_italic: false,
                },
                ShapedGlyph {
                    font: FontId::synthetic(),
                    glyph_id: 3,
                    font_size: 13.0,
                    start: 4,
                    end: 6,
                    x: 0.0,
                    y: -10.0,
                    width: 10.0,
                    rtl: true,
                    level: 1,
                    fake_italic: false,
                },
            ],
        });
        let rtl_layout = LineLayout::single(Arc::from(rtl_text), 0, 1, 1.0, rtl_shape);

        let theme = cx.theme();
        let mut window = WindowContext::new(Size::new(260.0, 140.0), 1.0);
        let bounds = Rect::new(0.0, 0.0, 240.0, 120.0);
        let text_rect = Rect::new(PAD_X, 0.0, 214.0, 120.0);

        model.update(&mut cx, |m, _| {
            m.visible_lines = vec![CachedVisibleLine {
                line_index: 0,
                layout: Some(rtl_layout),
            }];
            assert!(
                m.line_byte_to_x(0, 0) > m.line_byte_to_x(0, 4),
                "RTL byte 0 must have larger x than byte 4"
            );
        });

        let mut area = text_area(&model).w(240.0).h(120.0);
        let mut layout = TextAreaLayoutState {
            font_size: 13.0,
            line_height: 19.0,
            requested_lines: vec![RequestedLine {
                line_index: 0,
                byte_range: 0..rtl_text.len(),
                text: rtl_text.to_owned(),
                shape_key: window.request_shaped_line(
                    rtl_text.to_owned(),
                    Some("monospace".to_owned()),
                    13.0,
                    19.0,
                    400,
                    false,
                ),
            }],
            requested_range: 0..1,
            total_lines: 1,
            is_empty: false,
        };
        let mut prepaint = TextAreaPrepaintState {
            focus_id: model.read(&cx).map(|m| m.focus_id),
            gutter_width: 0.0,
            text_rect,
            scroll_x: 0.0,
            scroll_y: 0.0,
            selection: TextSelection::new(0, 4),
            caret_line: 0,
            caret_x: 10.0,
            composition_range: Some(0..4),
            scrollbar: None,
            scrollbar_hit_index: None,
            dragging_thumb: false,
            ctrl_hover_link: None,
            soft_wrap_first_row: 0,
            soft_wrap_rows: Vec::new(),
        };
        let mut scene = Scene::default();
        let tree = meneau_core::layout(
            &Element::column().width(bounds.width).height(bounds.height),
            Size::new(bounds.width, bounds.height),
        );
        area.paint(
            bounds,
            &tree.root,
            &mut layout,
            &mut prepaint,
            &mut window,
            &mut cx,
            &mut scene,
        );

        let sel_color = theme.accent.with_alpha(96);
        assert!(
            scene.commands().iter().any(|cmd| matches!(
                cmd,
                SceneCommand::FillRect { rect, color, .. }
                    if *color == sel_color && rect.width > 19.0 && (rect.height - 19.0).abs() < 0.1
            )),
            "RTL selection must paint a visible positive-width FillRect"
        );
        assert!(
            scene.commands().iter().any(|cmd| matches!(
                cmd,
                SceneCommand::FillRect { rect, color, .. }
                    if *color == theme.accent && rect.width > 19.0 && (rect.height - 1.5).abs() < 0.1
            )),
            "RTL IME underline must paint a visible positive-width FillRect"
        );
    }

    #[test]
    fn soft_wrap_projects_syntax_spans_onto_wrapped_rows() {
        use meneau_core::{Color, TextStyleSpan};

        struct SoftWrapSyntaxView {
            model: crate::runtime::Entity<TextAreaModel>,
            syntax: Arc<Vec<Vec<TextStyleSpan>>>,
        }
        impl View for SoftWrapSyntaxView {
            fn view(&self, _cx: &Ui<Self>) -> Node {
                text_area(&self.model)
                    .w(110.0)
                    .h(160.0)
                    .soft_wrap(true)
                    .syntax_lines(Arc::clone(&self.syntax))
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let code = "let alpha = 1234567890;";
        let kw_color = Color::rgb(200, 80, 180);
        let num_color = Color::rgb(80, 180, 220);
        let syntax = Arc::new(vec![vec![
            TextStyleSpan {
                range: 0..3,
                color: Some(kw_color),
                background: None,
                weight: None,
                italic: None,
                underline: None,
                strikethrough: None,
            },
            TextStyleSpan {
                range: 12..22,
                color: Some(num_color),
                background: None,
                weight: None,
                italic: None,
                underline: None,
                strikethrough: None,
            },
        ]]);
        let model = cx.new_entity(|ecx| TextAreaModel::new(code, ecx));
        let view = cx.new_entity(|_| SoftWrapSyntaxView {
            model: model.clone(),
            syntax,
        });
        let root = AnyView::from_view(view);
        let mut win = WindowContext::new(Size::new(130.0, 180.0), 1.0);
        let scene = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let wrapped_runs: Vec<_> = scene.texts().iter().collect();
        assert!(
            wrapped_runs.len() >= 2,
            "expected line to wrap into >= 2 rows, got {}",
            wrapped_runs.len()
        );
        assert!(
            wrapped_runs.iter().any(|run| {
                run.spans.iter().any(|s| {
                    s.color == Some(kw_color) && run.text.get(s.range.clone()) == Some("let")
                })
            }),
            "first wrapped row must retain projected keyword span"
        );
        let num_covered: String = wrapped_runs
            .iter()
            .flat_map(|run| {
                run.spans
                    .iter()
                    .filter(|s| s.color == Some(num_color))
                    .filter_map(|s| run.text.get(s.range.clone()))
            })
            .collect();
        assert_eq!(
            num_covered, "1234567890",
            "number syntax span must be projected across wrapped rows"
        );
    }
}
