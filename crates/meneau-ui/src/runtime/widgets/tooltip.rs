//! Hover-triggered [`Tooltip`] wrapper built on [`UiElement`], deferred
//! overlay painting (`defer_paint`), and [`meneau_core::place_popup`].
//!
//! Wrapping any trigger element in `tooltip("Hint text", trigger)` adds zero
//! layout overhead: when hovered, a themed floating tooltip pill renders in the
//! deferred overlay layer (escaping ancestor `.clip()` / `ScrollView` bounds)
//! and automatically flips to stay inside the window viewport.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use meneau_core::{
    BoxShadow, Color, Element, Insets, LayoutNode, Point, PopupAlign, PopupPlacement, PopupSide,
    Position, Rect, Scene, Size, place_popup,
};

use crate::runtime::element::{
    AnyElement, HitNode, IntoUiElement, UiElement, WindowContext, div, offset_layout_node, text,
};
use crate::runtime::store::{AppContext, SharedString};

/// Wraps `trigger` with a hover-triggered floating [`Tooltip`] displaying `label`.
pub fn tooltip(label: impl Into<SharedString>, trigger: impl IntoUiElement) -> Tooltip {
    Tooltip::new(label, trigger)
}

/// Non-interactive hover tooltip wrapper (`UiElement`).
#[must_use]
pub struct Tooltip {
    key: Option<crate::runtime::InteractKey>,
    label: SharedString,
    trigger: AnyElement,
    placement: PopupPlacement,
    z_index: i32,
    force_open: bool,
}

impl Tooltip {
    /// Stable identity within this window.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates a tooltip wrapping `trigger` with text `label`.
    pub fn new(label: impl Into<SharedString>, trigger: impl IntoUiElement) -> Self {
        Self {
            key: None,
            label: label.into(),
            trigger: trigger.into_any_element(),
            placement: PopupPlacement::new(PopupSide::Top, PopupAlign::Center)
                .with_offset(6.0)
                .with_margin(8.0),
            z_index: 200,
            force_open: false,
        }
    }

    /// Sets preferred placement side, alignment, gap, and viewport margin.
    pub fn placement(mut self, placement: PopupPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Sets the deferred overlay stacking `z_index` (defaults to `200`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Forces the tooltip visible regardless of pointer hover (useful for focus hints & tests).
    pub fn open(mut self, open: bool) -> Self {
        self.force_open = open;
        self
    }

    fn build_pill(&self, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        div()
            .px(8.0)
            .py(4.0)
            .rounded(5.0)
            .bg(theme.header_active)
            .border(1.0, theme.border)
            .shadow(BoxShadow::new(
                Color::BLACK.with_alpha(96),
                Point::new(0.0, 3.0),
                10.0,
                0.0,
            ))
            .child(
                text(self.label.clone())
                    .size(12.0)
                    .medium()
                    .color(theme.text),
            )
            .into_any_element()
    }
}

/// Layout state carried by [`Tooltip`].
pub struct TooltipLayoutState {
    pill: Option<Rc<RefCell<AnyElement>>>,
}

/// Prepaint state carried by [`Tooltip`].
pub struct TooltipPrepaintState {
    trigger_hit_index: usize,
    shifted_pill: Option<LayoutNode>,
}

impl UiElement for Tooltip {
    type RequestLayoutState = TooltipLayoutState;
    type PrepaintState = TooltipPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut root = Element::column();
        let trigger_el = self.trigger.request_layout(window, cx);
        root.children.push(trigger_el);

        let pill = if !self.label.is_empty() {
            let mut pill_el = self.build_pill(cx);
            let mut layout_el = pill_el.request_layout(window, cx);
            layout_el.style.position = Position::Absolute;
            layout_el.style.inset = Insets::new(Some(0.0), None, None, Some(0.0));
            root.children.push(layout_el);
            Some(Rc::new(RefCell::new(pill_el)))
        } else {
            None
        };

        (root, TooltipLayoutState { pill })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        let trigger_rect = node.children.first().map_or(bounds, |n| n.rect);
        let parent = window.hit_parent();
        let active_clip = window.current_clip();
        let trigger_hit_index = window.push_hit_node(HitNode {
            meta: crate::runtime::element::NodeMeta::default().key(self.key.clone()),
            parent,
            bounds: trigger_rect,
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

        if let Some(trigger_node) = node.children.first() {
            self.trigger
                .prepaint(trigger_node.rect, trigger_node, window, cx);
        }
        window.pop_hit_node();

        let shifted_pill = if let (Some(pill_rc), Some(pill_node)) =
            (layout.pill.as_ref(), node.children.get(1))
        {
            let vp = window.viewport();
            let viewport_rect = Rect::new(0.0, 0.0, vp.width, vp.height);
            let natural = Size::new(pill_node.rect.width, pill_node.rect.height);
            let placed = place_popup(trigger_rect, natural, viewport_rect, self.placement)
                .map_or(pill_node.rect, |g| g.rect);
            let dx = placed.x - pill_node.rect.x;
            let dy = placed.y - pill_node.rect.y;
            let shifted = offset_layout_node(pill_node, dx, dy);
            // Prepaint the pill off-tree only to satisfy Div's PrepaintState contract
            // without registering hitboxes that could interfere with hover.
            // Since the pill is non-interactive, we prepaint it inside a clipped-off empty
            // region? Better: Div only reads hit_index for hover_bg (which pill doesn't use),
            // so we run pill prepaint inside defer_prepaint only when needed? No: we can
            // prepaint it with a zero-size clip so it NEVER intercepts pointer hits!
            window.push_clip(Rect::ZERO);
            if let Ok(mut el) = pill_rc.try_borrow_mut() {
                el.prepaint(shifted.rect, &shifted, window, cx);
            }
            window.pop_clip();
            Some(shifted)
        } else {
            None
        };

        TooltipPrepaintState {
            trigger_hit_index,
            shifted_pill,
        }
    }

    fn paint(
        &mut self,
        _bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if let Some(trigger_node) = node.children.first() {
            self.trigger
                .paint(trigger_node.rect, trigger_node, window, cx, scene);
        }

        let visible = self.force_open || window.is_node_hovered(prepaint.trigger_hit_index);
        if visible
            && let (Some(pill_rc), Some(shifted)) =
                (layout.pill.as_ref(), prepaint.shifted_pill.as_ref())
        {
            let pill_clone = Rc::clone(pill_rc);
            let shifted_clone = shifted.clone();
            window.defer_paint(self.z_index, move |window, cx, scene| {
                if let Ok(mut el) = pill_clone.try_borrow_mut() {
                    el.paint(shifted_clone.rect, &shifted_clone, window, cx, scene);
                }
            });
        }
    }
}
