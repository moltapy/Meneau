//! Interactive resizable [`Splitter`] built on [`UiElement`],
//! [`Entity<SplitterModel>`], [`Signal<f32>`], and [`WindowContext::capture_pointer`].
//!
//! Features:
//! - Horizontal (side-by-side) and vertical (top-bottom) resizable split panes
//! - Enforces configurable minimum logical pixel extents for both panes
//! - Live pointer-captured dragging across frame rebuilds
//! - Double-click divider handle resets smoothly to `default_ratio`
//! - Fine-grained [`SplitterModel::ratio_signal`] leaf binding

use std::collections::HashMap;

use meneau_core::{
    CursorIcon, Element, LayoutNode, Length, Pixels, PointerButton, Rect, Scene, SceneCommand,
};

use crate::runtime::element::{
    AnyElement, HitNode, IntoUiElement, MouseDownEvent, UiElement, WindowContext,
};
use crate::runtime::store::{AppContext, Entity, EntityContext, EventEmitter, ReadSignal, Signal};
use crate::runtime::transaction::UiAction;

const DEFAULT_HANDLE_THICKNESS: f32 = 5.0;
const MIN_HANDLE_HIT_EXTENT: f32 = 14.0;

/// Payload delivered to [`Splitter::on_resize`] during and after divider resizing.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SplitResize {
    /// Current clamped split ratio (`0.05..=0.95`).
    pub ratio: f32,
    /// Whether the divider handle is currently being dragged.
    pub dragging: bool,
}

impl SplitResize {
    /// Creates a [`SplitResize`] payload for `ratio` and `dragging`.
    #[must_use]
    pub const fn new(ratio: f32, dragging: bool) -> Self {
        Self { ratio, dragging }
    }
}

/// Orientation of a [`Splitter`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SplitDirection {
    /// Two panes arranged left-to-right with a vertical draggable divider.
    #[default]
    Horizontal,
    /// Two panes arranged top-to-bottom with a horizontal draggable divider.
    Vertical,
}

/// Stateful resize model for a [`Splitter`], stored in an [`Entity<SplitterModel>`].
pub struct SplitterModel {
    ratio: f32,
    default_ratio: f32,
    ratio_signal: Signal<f32>,
    min_first: f32,
    min_second: f32,
    last_bounds: Rect,
    dragging: bool,
    drag_moved: bool,
}

impl EventEmitter<SplitResize> for SplitterModel {}

impl SplitterModel {
    /// Creates a new splitter model with `initial_ratio` (clamped to `0.05..=0.95`).
    pub fn new(initial_ratio: f32, cx: &mut EntityContext<'_, Self>) -> Self {
        let ratio = sanitize_ratio(initial_ratio);
        Self {
            ratio,
            default_ratio: ratio,
            ratio_signal: cx.signal(ratio),
            min_first: 80.0,
            min_second: 80.0,
            last_bounds: Rect::ZERO,
            dragging: false,
            drag_moved: false,
        }
    }

    /// Configures minimum logical pixel extents for the first and second panes.
    pub fn set_min_sizes(&mut self, min_first: f32, min_second: f32) {
        self.min_first = if min_first.is_finite() {
            min_first.max(0.0)
        } else {
            0.0
        };
        self.min_second = if min_second.is_finite() {
            min_second.max(0.0)
        } else {
            0.0
        };
    }

    /// Returns the current split ratio (`0.0..=1.0`).
    pub const fn ratio(&self) -> f32 {
        self.ratio
    }

    /// Returns a fine-grained reactive signal tracking the split ratio.
    pub fn ratio_signal(&self) -> ReadSignal<f32> {
        self.ratio_signal.read_only()
    }

    /// Returns whether the user is currently dragging the divider handle.
    pub const fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Sets the split ratio, clamping to valid bounds and notifying observers.
    pub fn set_ratio(&mut self, ratio: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        let next = sanitize_ratio(ratio);
        if (next - self.ratio).abs() < 0.0005 {
            return false;
        }
        self.ratio = next;
        self.ratio_signal.set(next, cx.app());
        cx.emit(SplitResize::new(next, self.dragging));
        cx.notify();
        true
    }

    /// Resets the split ratio back to its initial default value.
    pub fn reset(&mut self, cx: &mut EntityContext<'_, Self>) -> bool {
        self.set_ratio(self.default_ratio, cx)
    }

    fn update_from_pointer(
        &mut self,
        direction: SplitDirection,
        handle_thickness: f32,
        min_overrides: (Option<f32>, Option<f32>),
        pointer: meneau_core::Point,
        cx: &mut EntityContext<'_, Self>,
    ) {
        let (origin, total, pos) = match direction {
            SplitDirection::Horizontal => (self.last_bounds.x, self.last_bounds.width, pointer.x),
            SplitDirection::Vertical => (self.last_bounds.y, self.last_bounds.height, pointer.y),
        };
        let eff_min_first = min_overrides.0.unwrap_or(self.min_first);
        let eff_min_second = min_overrides.1.unwrap_or(self.min_second);
        let available = (total - handle_thickness).max(1.0);
        let max_first = (available - eff_min_second).max(0.0);
        let min_first = eff_min_first.min(max_first);
        let raw_first = (pos - origin - handle_thickness * 0.5).clamp(min_first, max_first);
        let next_ratio = (raw_first / available).clamp(0.05, 0.95);
        if self.set_ratio(next_ratio, cx) {
            self.drag_moved = true;
        }
    }
}

fn sanitize_ratio(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.05, 0.95)
    } else {
        0.5
    }
}

/// Creates a resizable horizontal [`Splitter`] separating `first` and `second`.
pub fn splitter(
    model: &Entity<SplitterModel>,
    first: impl IntoUiElement,
    second: impl IntoUiElement,
) -> Splitter {
    Splitter::new(model.clone(), first, second)
}

/// Interactive two-pane resizable splitter container (`UiElement`).
#[must_use]
pub struct Splitter {
    key: Option<crate::runtime::InteractKey>,
    model: Entity<SplitterModel>,
    direction: SplitDirection,
    handle_thickness: f32,
    min_first: Option<f32>,
    min_second: Option<f32>,
    flex_grow: f32,
    width: Option<Pixels>,
    height: Option<Pixels>,
    size_full: bool,
    first: AnyElement,
    second: AnyElement,
    on_resize: Option<UiAction<SplitResize>>,
}

impl Splitter {
    /// Set a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates a horizontal splitter bound to `model`.
    pub fn new(
        model: Entity<SplitterModel>,
        first: impl IntoUiElement,
        second: impl IntoUiElement,
    ) -> Self {
        Self {
            key: None,
            model,
            direction: SplitDirection::Horizontal,
            handle_thickness: DEFAULT_HANDLE_THICKNESS,
            min_first: None,
            min_second: None,
            flex_grow: 0.0,
            width: None,
            height: None,
            size_full: false,
            first: first.into_any_element(),
            second: second.into_any_element(),
            on_resize: None,
        }
    }

    /// Sets horizontal or vertical split orientation.
    pub fn direction(mut self, direction: SplitDirection) -> Self {
        self.direction = direction;
        self
    }

    /// Switches to vertical (top-bottom) split orientation.
    pub fn vertical(mut self) -> Self {
        self.direction = SplitDirection::Vertical;
        self
    }

    /// Sets the logical thickness of the draggable divider handle (defaults to `5.0` px).
    pub fn handle_thickness(mut self, thickness: impl Into<Pixels>) -> Self {
        self.handle_thickness = thickness.into().get().clamp(2.0, 20.0);
        self
    }

    /// Sets minimum logical pixel sizes for both panes.
    pub fn min_sizes(
        mut self,
        min_first: impl Into<Pixels>,
        min_second: impl Into<Pixels>,
    ) -> Self {
        self.min_first = Some(min_first.into().get().max(0.0));
        self.min_second = Some(min_second.into().get().max(0.0));
        self
    }

    /// Sets `flex_grow = 1.0`.
    pub fn flex_1(mut self) -> Self {
        self.flex_grow = 1.0;
        self
    }

    /// Sets width and height to 100% of parent.
    pub fn size_full(mut self) -> Self {
        self.size_full = true;
        self.width = None;
        self.height = None;
        self
    }

    /// Sets fixed logical width.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.size_full = false;
        self
    }

    /// Sets fixed logical height.
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.height = Some(height.into());
        self.size_full = false;
        self
    }

    /// Binds a view-scoped [`UiAction`] invoked whenever the splitter ratio changes or a drag ends.
    pub fn on_resize(mut self, action: UiAction<SplitResize>) -> Self {
        self.on_resize = Some(action);
        self
    }
}

/// Prepaint state carried by [`Splitter`].
pub struct SplitterPrepaintState {
    handle_rect: Rect,
    handle_hit_index: Option<usize>,
    dragging: bool,
}

impl UiElement for Splitter {
    type RequestLayoutState = ();
    type PrepaintState = SplitterPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let (ratio, model_min_first, model_min_second, dragging) = self
            .model
            .read(cx)
            .map(|m| (m.ratio, m.min_first, m.min_second, m.dragging))
            .unwrap_or((0.5, 0.0, 0.0, false));
        let min_first = self.min_first.unwrap_or(model_min_first);
        let min_second = self.min_second.unwrap_or(model_min_second);
        if dragging {
            window.mark_interactive_resizing();
        }

        let mut root = match self.direction {
            SplitDirection::Horizontal => Element::row(),
            SplitDirection::Vertical => Element::column(),
        };
        if self.size_full {
            root.style.width = Length::Percent(1.0);
            root.style.height = Length::Percent(1.0);
        } else {
            if let Some(w) = self.width {
                root = root.width(w.get());
            }
            if let Some(h) = self.height {
                root = root.height(h.get());
            }
        }
        root.style.flex_grow = self.flex_grow;
        root.style.min_width = Length::Px(0.0);
        root.style.min_height = Length::Px(0.0);

        // Scale both flex_grow weights by 100.0 (ratio is clamped to 0.05..=0.95,
        // so both weights are always >= 5.0 >= 1.0). This guarantees CSS Flexbox
        // distributes 100% of remaining space to the unfrozen pane whenever the
        // other pane hits its min size, resolving exact bounds on the very first
        // frame without depending on previous-frame `last_bounds`.
        let first_weight = ratio * 100.0;
        let second_weight = (1.0 - ratio) * 100.0;

        // First pane wrapper
        let first_child = self.first.request_layout(window, cx);
        let mut first_pane = Element::column();
        first_pane.style.flex_grow = first_weight;
        first_pane.style.flex_shrink = 1.0;
        match self.direction {
            SplitDirection::Horizontal => {
                first_pane.style.width = Length::Px(0.0);
                first_pane.style.height = Length::Percent(1.0);
                first_pane.style.min_width = Length::Px(min_first);
                first_pane.style.min_height = Length::Px(0.0);
            }
            SplitDirection::Vertical => {
                first_pane.style.height = Length::Px(0.0);
                first_pane.style.width = Length::Percent(1.0);
                first_pane.style.min_height = Length::Px(min_first);
                first_pane.style.min_width = Length::Px(0.0);
            }
        }
        first_pane.children.push(first_child);

        // Divider handle element
        let mut handle = Element::container();
        handle.style.flex_grow = 0.0;
        handle.style.flex_shrink = 0.0;
        match self.direction {
            SplitDirection::Horizontal => {
                handle.style.width = Length::Px(self.handle_thickness);
                handle.style.height = Length::Percent(1.0);
            }
            SplitDirection::Vertical => {
                handle.style.height = Length::Px(self.handle_thickness);
                handle.style.width = Length::Percent(1.0);
            }
        }

        // Second pane wrapper (takes remaining space proportionally)
        let second_child = self.second.request_layout(window, cx);
        let mut second_pane = Element::column();
        second_pane.style.flex_grow = second_weight;
        second_pane.style.flex_shrink = 1.0;
        match self.direction {
            SplitDirection::Horizontal => {
                second_pane.style.width = Length::Px(0.0);
                second_pane.style.height = Length::Percent(1.0);
                second_pane.style.min_width = Length::Px(min_second);
                second_pane.style.min_height = Length::Px(0.0);
            }
            SplitDirection::Vertical => {
                second_pane.style.height = Length::Px(0.0);
                second_pane.style.width = Length::Percent(1.0);
                second_pane.style.min_height = Length::Px(min_second);
                second_pane.style.min_width = Length::Px(0.0);
            }
        }
        second_pane.children.push(second_child);

        root.children.push(first_pane);
        root.children.push(handle);
        root.children.push(second_pane);

        (root, ())
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        _layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        if let Some(ref action) = self.on_resize {
            window.bind_model_event(&self.model, self.key.clone(), action.clone(), cx);
        }
        let mut dragging = false;
        self.model.update(cx, |m, _cx| {
            m.last_bounds = bounds;
            dragging = m.dragging;
        });

        let parent = window.hit_parent();
        let active_clip = window.current_clip();
        let root_hit_idx = window.push_hit_node(HitNode {
            meta: crate::runtime::element::NodeMeta::model(self.model.id()),
            parent,
            bounds,
            clip: active_clip,
            cursor: None,
            focus_id: None,
            key_context: None,
            on_mouse_down_capture: None,
            on_mouse_down: None,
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

        if let Some(first_pane) = node.children.first()
            && let Some(first_child) = first_pane.children.first()
        {
            window.push_clip(first_pane.rect);
            self.first
                .prepaint(first_child.rect, first_child, window, cx);
            window.pop_clip();
        }

        if let Some(second_pane) = node.children.get(2)
            && let Some(second_child) = second_pane.children.first()
        {
            window.push_clip(second_pane.rect);
            self.second
                .prepaint(second_child.rect, second_child, window, cx);
            window.pop_clip();
        }

        let handle_rect = node.children.get(1).map_or(Rect::ZERO, |h| h.rect);
        let handle_hit_rect = if handle_rect.is_empty() {
            Rect::ZERO
        } else {
            let expanded = match self.direction {
                SplitDirection::Horizontal => {
                    let hit_w = handle_rect.width.max(MIN_HANDLE_HIT_EXTENT);
                    let cx = handle_rect.x + handle_rect.width * 0.5;
                    Rect::new(cx - hit_w * 0.5, handle_rect.y, hit_w, handle_rect.height)
                }
                SplitDirection::Vertical => {
                    let hit_h = handle_rect.height.max(MIN_HANDLE_HIT_EXTENT);
                    let cy = handle_rect.y + handle_rect.height * 0.5;
                    Rect::new(handle_rect.x, cy - hit_h * 0.5, handle_rect.width, hit_h)
                }
            };
            expanded.intersect(bounds)
        };
        let handle_hit_index = if !handle_hit_rect.is_empty() {
            let drag_model = self.model.clone();
            let direction = self.direction;
            let thickness = self.handle_thickness;
            let min_first_override = self.min_first;
            let min_second_override = self.min_second;
            let cursor = match direction {
                SplitDirection::Horizontal => CursorIcon::ResizeHorizontal,
                SplitDirection::Vertical => CursorIcon::ResizeVertical,
            };
            let idx = window.push_hit_node(HitNode {
                meta: {
                    let model = self.model.clone();
                    let ratio = model.read(cx).map_or(0.5, |m| m.ratio());
                    crate::runtime::element::NodeMeta::model(model.id())
                        .key(self.key.clone())
                        .semantic(
                            meneau_core::Accessibility::new(
                                meneau_core::AccessibilityRole::Splitter,
                            )
                            .label("Divider")
                            .value(ratio.to_string())
                            .value_range(meneau_core::A11yValueRange::new(0., 1.)),
                        )
                        .action(false, move |a, _, cx| {
                            if let meneau_core::A11yActionKind::SetNumericValue { value } = a
                                && value.is_finite()
                            {
                                model.update(cx, |m, cx| {
                                    m.set_ratio(value.clamp(0., 1.) as f32, cx);
                                });
                                true
                            } else {
                                false
                            }
                        })
                },
                parent: Some(root_hit_idx),
                bounds: handle_hit_rect,
                clip: active_clip.intersect(bounds),
                cursor: Some(cursor),
                focus_id: None,
                key_context: None,
                on_mouse_down_capture: None,
                on_mouse_down: Some(Box::new(move |ev: &MouseDownEvent, control, window, cx| {
                    if control.is_default_prevented() || ev.button != PointerButton::Left {
                        return;
                    }
                    if ev.click_count.get() >= 2 {
                        drag_model.update(cx, |m, cx| {
                            m.reset(cx);
                        });
                        control.stop_propagation();
                        control.prevent_default();
                        return;
                    }
                    drag_model.update(cx, |m, cx| {
                        m.dragging = true;
                        m.drag_moved = false;
                        cx.notify();
                    });
                    let move_model = drag_model.clone();
                    let up_model = drag_model.clone();
                    window.capture_drag(
                        move |move_ev, _window, cx| {
                            move_model.update(cx, |m, cx| {
                                m.update_from_pointer(
                                    direction,
                                    thickness,
                                    (min_first_override, min_second_override),
                                    move_ev.position,
                                    cx,
                                );
                            });
                        },
                        move |_reason, cx| {
                            up_model.update(cx, |m, cx| {
                                let moved = m.drag_moved;
                                m.dragging = false;
                                m.drag_moved = false;
                                if moved {
                                    cx.emit(SplitResize::new(m.ratio, false));
                                }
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

        SplitterPrepaintState {
            handle_rect,
            handle_hit_index,
            dragging,
        }
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        _layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if bounds.is_empty() {
            return;
        }
        if let Some(first_pane) = node.children.first()
            && let Some(first_child) = first_pane.children.first()
        {
            scene.push_clip(first_pane.rect);
            self.first
                .paint(first_child.rect, first_child, window, cx, scene);
            scene.pop_clip();
        }

        if let Some(second_pane) = node.children.get(2)
            && let Some(second_child) = second_pane.children.first()
        {
            scene.push_clip(second_pane.rect);
            self.second
                .paint(second_child.rect, second_child, window, cx, scene);
            scene.pop_clip();
        }

        if !prepaint.handle_rect.is_empty() {
            let theme = cx.theme();
            let hovered = prepaint
                .handle_hit_index
                .is_some_and(|idx| window.is_node_hovered(idx));
            let active = prepaint.dragging || hovered;

            // Subtle 1px divider line at rest, highlighted accent grip on hover/drag.
            let line_rect = match self.direction {
                SplitDirection::Horizontal => {
                    let w = if active { 3.0 } else { 1.0 };
                    Rect::new(
                        prepaint.handle_rect.x + (prepaint.handle_rect.width - w) * 0.5,
                        prepaint.handle_rect.y,
                        w,
                        prepaint.handle_rect.height,
                    )
                }
                SplitDirection::Vertical => {
                    let h = if active { 3.0 } else { 1.0 };
                    Rect::new(
                        prepaint.handle_rect.x,
                        prepaint.handle_rect.y + (prepaint.handle_rect.height - h) * 0.5,
                        prepaint.handle_rect.width,
                        h,
                    )
                }
            };
            scene.push(SceneCommand::FillRect {
                rect: line_rect,
                color: if prepaint.dragging {
                    theme.accent
                } else if hovered {
                    theme.focus
                } else {
                    theme.border
                },
                radius: [1.0, 1.0],
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::element::div;
    use meneau_core::Size;

    #[test]
    fn declarative_min_sizes_do_not_leak_into_model_across_frames() {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(600.0, 400.0), 1.0);
        let model = cx.new_entity(|cx| SplitterModel::new(0.5, cx));

        // Frame 1: declarative override (220, 180)
        let mut s1 = splitter(&model, div(), div())
            .size_full()
            .min_sizes(220.0, 180.0);
        let (el1, _) = s1.request_layout(&mut window, &mut cx);
        assert_eq!(el1.children[0].style.min_width, Length::Px(220.0));
        assert_eq!(el1.children[2].style.min_width, Length::Px(180.0));

        // Frame 2: declarative override removed -> reverts to model defaults (80, 80)
        let mut s2 = splitter(&model, div(), div()).size_full();
        let (el2, _) = s2.request_layout(&mut window, &mut cx);
        assert_eq!(el2.children[0].style.min_width, Length::Px(80.0));
        assert_eq!(el2.children[2].style.min_width, Length::Px(80.0));
    }
}
