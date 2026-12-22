//! Declarative flex/box [`Div`] container element and theme-aware primitive builders.

use std::any::{Any, TypeId};
use std::collections::HashMap;

use meneau_core::{
    A11yActionKind, Accessibility, AccessibilityRole, AlignItems, BoxShadow, Color, Corners,
    CursorIcon, Edges, Element, FallbackReason, FlexWrap, Insets, JustifyContent, LayoutNode,
    Length, Pixels, Point, Position, Rect, Scene, SceneCommand, Size,
};
use meneau_theme::Theme;

use crate::runtime::store::{AppContext, Reactive, SharedString};

use super::any::{AnyElement, IntoUiElement, UiElement};
use super::events::{
    ClickEvent, EventControl, FocusId, ImeUpdate, KeyAction, KeyDownEvent, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ScrollEvent, TextInputEvent,
};
use super::interaction::InteractKey;
use super::retained::PaintBinding;
use super::text_element::text;
use super::{
    ActionHandler, ClickHandler, HitNode, ImeHandler, KeyDownHandler, MouseDownHandler,
    MouseMoveHandler, MouseUpHandler, NodeMeta, ScrollHandler, TextInputHandler, WindowContext,
};

/// Creates a declarative flex/box [`Div`] container element.
#[track_caller]
pub fn div() -> Div {
    let mut d = Div::new();
    d.meta.site = Some(std::panic::Location::caller());
    d
}

/// How explicitly sized controls respond to the user's text scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SizingPolicy {
    /// Preserve authored dimensions.
    #[default]
    Fixed,
    /// Grow the minimum height with text.
    Control,
    /// Scale both dimensions together.
    Icon,
}

/// Declarative, interactive, theme-friendly container element inspired by GPUI's `div()`.
#[must_use]
pub struct Div {
    sizing: SizingPolicy,
    is_row: bool,
    width: Option<Reactive<Pixels>>,
    height: Option<Reactive<Pixels>>,
    width_length: Option<Length>,
    height_length: Option<Length>,
    min_width: Option<Pixels>,
    min_height: Option<Pixels>,
    max_width: Option<Pixels>,
    max_width_length: Option<Length>,
    max_height: Option<Pixels>,
    flex_grow: f32,
    flex_shrink: f32,
    flex_wrap: FlexWrap,
    gap: f32,
    padding: Edges,
    align_items: AlignItems,
    justify_content: JustifyContent,
    position: Position,
    inset: Insets,
    z_index: i32,
    clip: bool,
    bg: Option<Reactive<Color>>,
    hover_bg: Option<Color>,
    border_widths: Option<Edges>,
    border_color: Reactive<Color>,
    radii: Corners,
    opacity: Option<Reactive<f32>>,
    shadow: Option<BoxShadow>,
    cursor: Option<CursorIcon>,
    pub(super) meta: NodeMeta,
    focus_id: Option<FocusId>,
    key_context: Option<String>,
    on_mouse_down_capture: Option<MouseDownHandler>,
    on_mouse_down: Option<MouseDownHandler>,
    on_mouse_move: Option<MouseMoveHandler>,
    on_mouse_up: Option<MouseUpHandler>,
    on_click: Option<ClickHandler>,
    on_scroll: Option<ScrollHandler>,
    on_key_down_capture: Option<KeyDownHandler>,
    on_key_down: Option<KeyDownHandler>,
    on_text_input: Option<TextInputHandler>,
    on_ime: Option<ImeHandler>,
    action_handlers: HashMap<TypeId, ActionHandler>,
    children: Vec<AnyElement>,
}

impl Default for Div {
    fn default() -> Self {
        Self::new()
    }
}

impl Div {
    /// Creates an empty column container.
    pub fn new() -> Self {
        Self {
            sizing: SizingPolicy::Fixed,
            is_row: false,
            width: None,
            height: None,
            width_length: None,
            height_length: None,
            min_width: None,
            min_height: None,
            max_width: None,
            max_width_length: None,
            max_height: None,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_wrap: FlexWrap::NoWrap,
            gap: 0.0,
            padding: Edges::ZERO,
            align_items: AlignItems::Stretch,
            justify_content: JustifyContent::Start,
            position: Position::Relative,
            inset: Insets::AUTO,
            z_index: 0,
            clip: false,
            bg: None,
            hover_bg: None,
            border_widths: None,
            border_color: Color::TRANSPARENT.into(),
            radii: Corners::ZERO,
            opacity: None,
            shadow: None,
            cursor: None,
            meta: Default::default(),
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
            children: Vec::new(),
        }
    }

    /// Lays out children horizontally.
    pub fn flex_row(mut self) -> Self {
        self.is_row = true;
        self
    }

    /// Lays out children vertically.
    pub fn flex_col(mut self) -> Self {
        self.is_row = false;
        self
    }

    /// Sets `flex_grow = 1.0`.
    pub fn flex_1(mut self) -> Self {
        self.flex_grow = 1.0;
        self
    }

    /// Sets `flex_shrink`.
    pub fn flex_shrink(mut self, factor: f32) -> Self {
        self.flex_shrink = factor;
        self
    }

    /// Enables multi-line wrapping of flex children within the container's width.
    pub fn flex_wrap(mut self) -> Self {
        self.flex_wrap = FlexWrap::Wrap;
        self
    }

    /// Sets spacing between children in logical pixels.
    pub fn gap(mut self, gap: impl Into<Pixels>) -> Self {
        self.gap = gap.into().get();
        self
    }

    /// Sets uniform padding in logical pixels.
    pub fn p(mut self, padding: impl Into<Pixels>) -> Self {
        self.padding = Edges::all(padding.into().get());
        self
    }

    /// Sets horizontal padding in logical pixels.
    pub fn px(mut self, padding: impl Into<Pixels>) -> Self {
        let v = padding.into().get();
        self.padding.left = v;
        self.padding.right = v;
        self
    }

    /// Sets vertical padding in logical pixels.
    pub fn py(mut self, padding: impl Into<Pixels>) -> Self {
        let v = padding.into().get();
        self.padding.top = v;
        self.padding.bottom = v;
        self
    }

    /// Sets explicit per-side padding.
    pub fn padding(mut self, edges: Edges) -> Self {
        self.padding = edges;
        self
    }

    /// Sets fixed or signal-bound logical width.
    pub fn w(mut self, width: impl Into<Reactive<Pixels>>) -> Self {
        self.width = Some(width.into());
        self.width_length = None;
        self
    }

    /// Sets fixed or signal-bound logical height.
    pub fn h(mut self, height: impl Into<Reactive<Pixels>>) -> Self {
        self.height = Some(height.into());
        self.height_length = None;
        self
    }

    /// Sets width and height to 100% of parent.
    pub fn size_full(mut self) -> Self {
        self.width = None;
        self.height = None;
        self.width_length = Some(Length::Percent(1.0));
        self.height_length = Some(Length::Percent(1.0));
        self
    }

    /// Sets width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_length = Some(Length::Percent(1.0));
        self
    }

    /// Sets width to a fraction (`0.0..=1.0`) of parent width.
    pub fn w_fraction(mut self, fraction: f32) -> Self {
        self.width = None;
        self.width_length = Some(Length::Percent(fraction.clamp(0.0, 1.0)));
        self
    }

    /// Sets height to 100% of parent.
    pub fn h_full(mut self) -> Self {
        self.height = None;
        self.height_length = Some(Length::Percent(1.0));
        self
    }

    /// Sets height to a fraction (`0.0..=1.0`) of parent height.
    pub fn h_fraction(mut self, fraction: f32) -> Self {
        self.height = None;
        self.height_length = Some(Length::Percent(fraction.clamp(0.0, 1.0)));
        self
    }

    /// Sets minimum logical width.
    pub fn min_w(mut self, width: impl Into<Pixels>) -> Self {
        self.min_width = Some(width.into());
        self
    }

    /// Sets minimum logical height.
    pub fn min_h(mut self, height: impl Into<Pixels>) -> Self {
        self.min_height = Some(height.into());
        self
    }

    /// Sets maximum logical width.
    pub fn max_w(mut self, width: impl Into<Pixels>) -> Self {
        self.max_width = Some(width.into());
        self.max_width_length = None;
        self
    }

    /// Clamps maximum width to 100% of the parent container.
    pub fn max_w_full(mut self) -> Self {
        self.max_width = None;
        self.max_width_length = Some(Length::Percent(1.0));
        self
    }

    /// Sets maximum logical height.
    pub fn max_h(mut self, height: impl Into<Pixels>) -> Self {
        self.max_height = Some(height.into());
        self
    }

    /// Aligns children to the start of the cross axis.
    pub fn items_start(mut self) -> Self {
        self.align_items = AlignItems::Start;
        self
    }

    /// Centers children along the cross axis.
    pub fn items_center(mut self) -> Self {
        self.align_items = AlignItems::Center;
        self
    }

    /// Aligns children to the end of the cross axis.
    pub fn items_end(mut self) -> Self {
        self.align_items = AlignItems::End;
        self
    }

    /// Stretches children to fill the cross axis.
    pub fn items_stretch(mut self) -> Self {
        self.align_items = AlignItems::Stretch;
        self
    }

    /// Centers children along the main axis.
    pub fn justify_center(mut self) -> Self {
        self.justify_content = JustifyContent::Center;
        self
    }

    /// Aligns children to the end of the main axis.
    pub fn justify_end(mut self) -> Self {
        self.justify_content = JustifyContent::End;
        self
    }

    /// Spaces children evenly between start and end along the main axis.
    pub fn justify_between(mut self) -> Self {
        self.justify_content = JustifyContent::SpaceBetween;
        self
    }

    /// Positions this element absolutely within its parent.
    pub fn absolute(mut self) -> Self {
        self.position = Position::Absolute;
        self
    }

    /// Sets positioning insets for absolute/relative layout.
    pub fn inset(mut self, inset: Insets) -> Self {
        self.inset = inset;
        self
    }

    /// Sets stacking order.
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Enables clipping of children to this element's border box (including rounded corners).
    pub fn clip(mut self) -> Self {
        self.clip = true;
        self
    }

    /// Sets static or signal-bound background color.
    pub fn bg(mut self, color: impl Into<Reactive<Color>>) -> Self {
        self.bg = Some(color.into());
        self
    }

    /// Assigns the paint color independently of border geometry.
    pub fn border_color(mut self, color: impl Into<Reactive<Color>>) -> Self {
        self.border_color = color.into();
        self
    }
    /// Explicit text scaling policy for this box.
    pub fn sizing_policy(mut self, policy: SizingPolicy) -> Self {
        self.sizing = policy;
        self
    }
    /// Sets hover background override applied automatically when hovered.
    pub fn hover_bg(mut self, color: Color) -> Self {
        self.hover_bg = Some(color);
        self
    }

    /// Sets uniform inset border width and color.
    pub fn border(mut self, width: impl Into<Pixels>, color: Color) -> Self {
        self.border_widths = Some(Edges::all(width.into().get()));
        self.border_color = color.into();
        self
    }

    /// Sets per-side inset border widths and color.
    pub fn border_widths(mut self, widths: Edges, color: Color) -> Self {
        self.border_widths = Some(widths);
        self.border_color = color.into();
        self
    }

    /// Sets uniform corner radius.
    pub fn rounded(mut self, radius: impl Into<Pixels>) -> Self {
        self.radii = Corners::all(radius.into().get());
        self
    }

    /// Sets independent per-corner radii.
    pub fn rounded_corners(mut self, radii: impl Into<Corners>) -> Self {
        self.radii = radii.into();
        self
    }

    /// Sets static or signal-bound group opacity (`0.0..=1.0`).
    pub fn opacity(mut self, alpha: impl Into<Reactive<f32>>) -> Self {
        self.opacity = Some(alpha.into());
        self
    }

    /// Sets a drop shadow.
    pub fn shadow(mut self, shadow: BoxShadow) -> Self {
        self.shadow = Some(shadow);
        self
    }

    /// Sets the pointer cursor icon while hovering this element.
    pub fn cursor(mut self, icon: CursorIcon) -> Self {
        self.cursor = Some(icon);
        self
    }

    /// Include the control in keyboard traversal using a retained focus id.
    pub fn tab_stop(mut self) -> Self {
        self.meta.tab_stop = true;
        self
    }

    /// Stable identity within the parent across redraws and reordering.
    pub fn key(self, key: impl Into<InteractKey>) -> Self {
        self.interact_key(key)
    }

    /// Sets the stable interaction identity.
    pub fn interact_key(mut self, key: impl Into<InteractKey>) -> Self {
        self.meta.key = Some(key.into());
        self
    }

    /// Sets role, name, value and state for assistive technology.
    pub fn accessibility(mut self, semantic: Accessibility) -> Self {
        self.meta.semantic = semantic;
        self
    }

    /// Stops click events from bubbling past this element.
    pub fn stop_click(mut self) -> Self {
        self.meta.stop_click = true;
        self
    }

    /// Stops pointer press events from bubbling past this element.
    pub fn stop_mouse_down(mut self) -> Self {
        self.meta.stop_mouse_down = true;
        self
    }

    /// Stops scroll events from bubbling past this element.
    pub fn stop_scroll(mut self) -> Self {
        self.meta.stop_scroll = true;
        self
    }
    /// Registers custom accessibility actions, including text replacement.
    pub(crate) fn on_raw_accessibility_action(
        mut self,
        editable: bool,
        handler: impl FnMut(&A11yActionKind, &mut WindowContext, &mut AppContext) -> bool + 'static,
    ) -> Self {
        self.meta = self.meta.action(editable, handler);
        self
    }

    /// Binds a stable [`FocusId`] so this element participates in keyboard focus.
    pub fn track_focus(mut self, focus_id: FocusId) -> Self {
        self.focus_id = Some(focus_id);
        self
    }

    /// Overrides the focus handle restored when a modal focus scope anchored on
    /// this element unmounts.
    pub fn restore_focus(mut self, focus_id: FocusId) -> Self {
        self.meta.restore_focus = Some(focus_id);
        self
    }

    /// Declares a keymap context name active whenever this element or a
    /// descendant holds focus.
    pub fn key_context(mut self, context: impl Into<String>) -> Self {
        self.key_context = Some(context.into());
        self
    }

    /// Internal bubble-phase pointer press listener for built-in widgets.
    pub(crate) fn on_raw_mouse_down(
        mut self,
        handler: impl FnMut(&MouseDownEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_mouse_down = Some(Box::new(handler));
        self
    }

    /// Internal capture-phase pointer press listener for built-in widgets.
    pub(crate) fn on_raw_mouse_down_capture(
        mut self,
        handler: impl FnMut(&MouseDownEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_mouse_down_capture = Some(Box::new(handler));
        self
    }

    /// Internal bubble-phase pointer move listener for built-in widgets.
    pub(crate) fn on_raw_mouse_move(
        mut self,
        handler: impl FnMut(&MouseMoveEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_mouse_move = Some(Box::new(handler));
        self
    }

    /// Internal bubble-phase pointer release listener for built-in widgets.
    pub(crate) fn on_raw_mouse_up(
        mut self,
        handler: impl FnMut(&MouseUpEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_mouse_up = Some(Box::new(handler));
        self
    }

    /// Internal click listener for built-in widgets.
    pub(crate) fn on_raw_click(
        mut self,
        handler: impl FnMut(&ClickEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    /// Internal scroll wheel listener for built-in widgets.
    pub(crate) fn on_raw_scroll(
        mut self,
        handler: impl FnMut(&ScrollEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_scroll = Some(Box::new(handler));
        self
    }

    /// Internal bubble-phase key-down listener for built-in widgets.
    pub(crate) fn on_raw_key_down(
        mut self,
        handler: impl FnMut(&KeyDownEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_key_down = Some(Box::new(handler));
        self
    }

    /// Internal capture-phase key-down listener for built-in widgets.
    pub(crate) fn on_raw_key_down_capture(
        mut self,
        handler: impl FnMut(&KeyDownEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_key_down_capture = Some(Box::new(handler));
        self
    }

    /// Internal committed keyboard text listener for built-in widgets.
    pub(crate) fn on_raw_text_input(
        mut self,
        handler: impl FnMut(&TextInputEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_text_input = Some(Box::new(handler));
        self
    }

    /// Internal IME composition update listener for built-in widgets.
    pub(crate) fn on_raw_ime(
        mut self,
        handler: impl FnMut(&ImeUpdate, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.on_ime = Some(Box::new(handler));
        self
    }

    /// Internal typed [`KeyAction`] handler for built-in widgets.
    pub(crate) fn on_raw_action<A: KeyAction>(
        mut self,
        mut handler: impl FnMut(&A, &mut EventControl, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.action_handlers.insert(
            TypeId::of::<A>(),
            Box::new(move |action, control, window, cx| {
                if let Some(typed) = (action as &dyn Any).downcast_ref::<A>() {
                    handler(typed, control, window, cx);
                }
            }),
        );
        self
    }

    /// Appends one child element.
    pub fn child(mut self, child: impl IntoUiElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    /// Appends an iterator of child elements.
    pub fn children<I, E>(mut self, children: I) -> Self
    where
        I: IntoIterator<Item = E>,
        E: IntoUiElement,
    {
        self.children
            .extend(children.into_iter().map(IntoUiElement::into_any_element));
        self
    }

    /// Conditionally transforms `self` when `condition` is `true`.
    pub fn when(self, condition: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if condition { f(self) } else { self }
    }
}

/// Layout state carried by [`Div`] across `request_layout` → `prepaint` → `paint`.
pub struct DivLayoutState {
    child_order: Vec<usize>,
}

/// Prepaint state carried by [`Div`] into `paint`.
pub struct DivPrepaintState {
    hit_index: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct ResolvedClip {
    rect: Rect,
    corners: Corners,
}

impl ResolvedClip {
    // Bound the intersection by projecting each quarter-circle onto both
    // axes at the far edge of the child. A fully clipped corner becomes empty.
    pub(super) fn visible_bounds(self, rect: Rect) -> Rect {
        if rect.is_empty() {
            return rect;
        }
        let r = self.rect;
        let [tl, tr, br, bl] = self.corners.to_array();
        let inset = |radius: f32, d: f32| {
            let dy = (radius - d).clamp(0., radius);
            radius - (radius * radius - dy * dy).max(0.).sqrt()
        };
        let left = rect.right() - r.x;
        let right = r.right() - rect.x;
        let top = rect.bottom() - r.y;
        let bottom = r.bottom() - rect.y;
        let x = r.x + inset(tl, top).max(inset(bl, bottom));
        let y = r.y + inset(tl, left).max(inset(tr, right));
        let max_x = r.right() - inset(tr, top).max(inset(br, bottom));
        let max_y = r.bottom() - inset(bl, left).max(inset(br, right));
        rect.intersect(Rect::new(x, y, (max_x - x).max(0.), (max_y - y).max(0.)))
    }
    // The intersected clip rectangle has already rejected points outside the box.
    pub(super) fn contains(self, p: Point) -> bool {
        let r = self.rect;
        let [tl, tr, br, bl] = self.corners.to_array();
        [
            (p.x - r.x, p.y - r.y, tl),
            (r.right() - p.x, p.y - r.y, tr),
            (r.right() - p.x, r.bottom() - p.y, br),
            (p.x - r.x, r.bottom() - p.y, bl),
        ]
        .into_iter()
        .all(|(x, y, radius)| {
            x >= radius
                || y >= radius
                || (radius - x).powi(2) + (radius - y).powi(2) <= radius * radius
        })
    }
}
impl Div {
    fn effective_fill(&self, hovered: bool, cx: &AppContext) -> Option<Color> {
        if hovered {
            self.hover_bg
                .or_else(|| self.bg.as_ref().map(|c| c.resolve(cx, Color::TRANSPARENT)))
        } else {
            self.bg.as_ref().map(|c| c.resolve(cx, Color::TRANSPARENT))
        }
    }

    fn resolve_clip(&self, bounds: Rect, hovered: bool, cx: &AppContext) -> ResolvedClip {
        let border_color = self.border_color.resolve(cx, Color::TRANSPARENT);
        let border_stroke = self
            .border_widths
            .filter(|w| !w.is_zero() && border_color.a > 0);
        let radii = self.radii.clamped(Size::new(bounds.width, bounds.height));
        let fill_opaque = self.effective_fill(hovered, cx).is_some_and(|c| c.a == 255);
        let (clip_rect, clip_radii) = if let Some(w) = border_stroke
            && (fill_opaque || border_color.a == 255)
            && radii.to_array().iter().any(|r| *r > 0.0)
        {
            let it = (w.top * 0.5).min(0.5);
            let ir = (w.right * 0.5).min(0.5);
            let ib = (w.bottom * 0.5).min(0.5);
            let il = (w.left * 0.5).min(0.5);
            if bounds.width > il + ir && bounds.height > it + ib {
                let r = radii.to_array();
                (
                    Rect::new(
                        bounds.x + il,
                        bounds.y + it,
                        bounds.width - il - ir,
                        bounds.height - it - ib,
                    ),
                    Corners::new(
                        (r[0] - il.max(it)).max(0.0),
                        (r[1] - ir.max(it)).max(0.0),
                        (r[2] - ir.max(ib)).max(0.0),
                        (r[3] - il.max(ib)).max(0.0),
                    ),
                )
            } else {
                (bounds, radii)
            }
        } else {
            (bounds, radii)
        };

        ResolvedClip {
            rect: clip_rect,
            corners: clip_radii,
        }
    }

    fn needs_hit_node(&self) -> bool {
        self.meta.needed()
            || self.hover_bg.is_some()
            || self.cursor.is_some()
            || self.focus_id.is_some()
            || self.key_context.is_some()
            || self.on_mouse_down_capture.is_some()
            || self.on_mouse_down.is_some()
            || self.on_mouse_move.is_some()
            || self.on_mouse_up.is_some()
            || self.on_click.is_some()
            || self.on_scroll.is_some()
            || self.on_key_down_capture.is_some()
            || self.on_key_down.is_some()
            || self.on_text_input.is_some()
            || self.on_ime.is_some()
            || !self.action_handlers.is_empty()
    }
}

impl UiElement for Div {
    type RequestLayoutState = DivLayoutState;
    type PrepaintState = DivPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut el = if self.is_row {
            Element::row()
        } else {
            Element::column()
        };
        let text_scale = cx.text_scale();
        for id in [self.width.as_ref(), self.height.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(Reactive::signal_id)
        {
            window.bind_layout(id, FallbackReason::LayoutChanged);
        }
        let scale_ctrl = text_scale > 1.001 && self.sizing != SizingPolicy::Fixed;
        let ctrl_factor = 1.0 + (text_scale - 1.0) * 0.85;
        let resolved_w = self
            .width
            .as_ref()
            .map(|w| w.resolve(cx, Pixels::ZERO).get());
        let resolved_h = self
            .height
            .as_ref()
            .map(|h| h.resolve(cx, Pixels::ZERO).get());
        let scale_both_axes = scale_ctrl && self.sizing == SizingPolicy::Icon;
        if let Some(w) = resolved_w {
            let eff_w = if scale_both_axes {
                (w * ctrl_factor).round()
            } else {
                w
            };
            el = el.width(eff_w);
        } else if let Some(len) = self.width_length {
            el.style.width = len;
        }
        if let Some(h) = resolved_h {
            if scale_ctrl {
                let eff_h = (h * ctrl_factor).round();
                if scale_both_axes {
                    el = el.height(eff_h);
                } else {
                    el.style.min_height = Length::Px(eff_h);
                }
            } else {
                el = el.height(h);
            }
        } else if let Some(len) = self.height_length {
            el.style.height = len;
        }
        if let Some(min_w) = self.min_width {
            el = el.min_width(min_w.get());
        }
        if let Some(min_h) = self.min_height {
            el = el.min_height(min_h.get());
        }
        if let Some(max_w) = self.max_width {
            el = el.max_width(max_w.get());
        } else if let Some(len) = self.max_width_length {
            el.style.max_width = len;
        }
        if let Some(max_h) = self.max_height {
            el = el.max_height(max_h.get());
        }
        el.style.flex_grow = self.flex_grow;
        el.style.flex_shrink = self.flex_shrink;
        el.style.flex_wrap = self.flex_wrap;
        el.style.gap = self.gap;
        el.style.padding = self.padding;
        el.style.align_items = self.align_items;
        el.style.justify_content = self.justify_content;
        el.style.position = self.position;
        el.style.inset = self.inset;
        el.style.z_index = self.z_index;

        let mut z_indices = Vec::with_capacity(self.children.len());
        for child in &mut self.children {
            let mut child_el = child.request_layout(window, cx);
            // Leave anchors out of flex spacing and justification.
            if child.anchor {
                child_el.style.position = Position::Absolute;
            }
            z_indices.push(child_el.style.z_index);
            el.children.push(child_el);
        }
        let mut child_order: Vec<usize> = (0..self.children.len()).collect();
        child_order.sort_by_key(|&i| z_indices[i]);
        (el, DivLayoutState { child_order })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        let hit_index = if self.needs_hit_node() {
            let parent = window.hit_parent();
            let active_clip = window.current_clip();
            let NodeMeta {
                stop_click,
                stop_mouse_down,
                stop_scroll,
                ..
            } = self.meta;
            let mut meta = std::mem::take(&mut self.meta);
            meta.click_barrier_only = self.on_click.is_none() && stop_click;
            let hit_node = HitNode {
                meta,
                parent,
                bounds,
                clip: active_clip,
                cursor: self.cursor,
                focus_id: self.focus_id,
                key_context: self.key_context.clone(),
                on_mouse_down_capture: self.on_mouse_down_capture.take(),
                on_mouse_down: stopping(self.on_mouse_down.take(), stop_mouse_down),
                on_mouse_move: self.on_mouse_move.take(),
                on_mouse_up: self.on_mouse_up.take(),
                on_click: stopping(self.on_click.take(), stop_click),
                on_scroll: stopping(self.on_scroll.take(), stop_scroll),
                on_key_down_capture: self.on_key_down_capture.take(),
                on_key_down: self.on_key_down.take(),
                on_text_input: self.on_text_input.take(),
                on_ime: self.on_ime.take(),
                action_handlers: std::mem::take(&mut self.action_handlers),
            };
            Some(window.push_hit_node(hit_node))
        } else {
            None
        };
        let hovered = hit_index.is_some_and(|idx| window.is_node_hovered(idx));
        let clip = self.clip.then(|| self.resolve_clip(bounds, hovered, cx));
        if let Some(clip) = clip {
            window.rounded.push(clip);
            window.push_clip(clip.rect);
        }

        // Resolve against layout order before walking in paint order. Adjacent
        // anchors all point at the same next child, including across flex gaps.
        let mut anchors = Vec::new();
        if self.children.iter().any(|c| c.anchor) {
            anchors.resize(self.children.len(), Rect::default());
            let mut origin = None;
            for (i, (child, layout)) in self.children.iter().zip(&node.children).enumerate().rev() {
                if !child.anchor {
                    let r = layout.rect;
                    if origin.is_none() {
                        let (x, y) = if self.is_row {
                            (r.right(), r.y)
                        } else {
                            (r.x, r.bottom())
                        };
                        anchors[i + 1..].fill(Rect::new(x, y, 0., 0.));
                    }
                    origin = Some(Rect::new(r.x, r.y, 0., 0.));
                } else if let Some(rect) = origin {
                    anchors[i] = rect;
                }
            }
            if origin.is_none() {
                anchors.fill(Rect::new(
                    bounds.x + self.padding.left,
                    bounds.y + self.padding.top,
                    0.,
                    0.,
                ));
            }
        }

        for &i in &request_layout.child_order {
            if let (Some(child), Some(child_node)) =
                (self.children.get_mut(i), node.children.get(i))
            {
                let rect = if child.anchor {
                    anchors[i]
                } else {
                    child_node.rect
                };
                child.prepaint(rect, child_node, window, cx);
            }
        }

        if self.clip {
            window.rounded.pop();
            window.pop_clip();
        }
        if hit_index.is_some() {
            window.pop_hit_node();
        }
        DivPrepaintState { hit_index }
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if bounds.is_empty() {
            return;
        }
        let active_clip = window.current_clip();
        let cull_margin = 48.0;
        let self_visible = bounds.right() >= active_clip.x - cull_margin
            && bounds.x <= active_clip.right() + cull_margin
            && bounds.bottom() >= active_clip.y - cull_margin
            && bounds.y <= active_clip.bottom() + cull_margin;
        if !self_visible && (self.clip || self.children.is_empty()) {
            return;
        }
        let opacity = self
            .opacity
            .as_ref()
            .map(|o| o.resolve(cx, 1.0).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        let live_opacity = if let Some(s) = self.opacity.as_ref().and_then(Reactive::binding) {
            window.paint_slots.push((
                scene.len(),
                window.extensions.owner,
                PaintBinding::Opacity(s),
            ));
            true
        } else {
            false
        };
        if live_opacity || opacity < 1.0 {
            scene.push(SceneCommand::PushOpacity { alpha: opacity });
        }

        let border_color = self.border_color.resolve(cx, Color::TRANSPARENT);
        let live_border = self.border_color.signal_id().is_some();
        let border_stroke = self
            .border_widths
            .filter(|w| !w.is_zero() && (live_border || border_color.a > 0));

        let radii = self.radii.clamped(Size::new(bounds.width, bounds.height));
        let has_radii = radii.to_array().iter().any(|r| *r > 0.0);
        let border_affects_geometry = has_radii
            && self.border_widths.is_some_and(|w| {
                !w.is_zero()
                    && (self.clip
                        || ((self.bg.is_some() || self.hover_bg.is_some())
                            && w.top >= 1.0
                            && (w.top - w.right).abs() < 0.001
                            && (w.top - w.bottom).abs() < 0.001
                            && (w.top - w.left).abs() < 0.001))
            });
        let bg_affects_clip_opacity =
            self.clip && has_radii && self.border_widths.is_some_and(|w| !w.is_zero());
        let hovered = prepaint
            .hit_index
            .is_some_and(|idx| window.is_node_hovered(idx));
        if self_visible {
            if let Some(shadow) = self.shadow
                && shadow.is_visible()
            {
                let r = radii.uniform_radius().unwrap_or(0.0);
                scene.push(SceneCommand::ShadowRect {
                    rect: bounds,
                    color: shadow.color,
                    radius: [r, r],
                    offset: shadow.offset,
                    blur: shadow.effective_blur(),
                    spread: shadow.effective_spread(),
                });
            }

            let fill = self.effective_fill(hovered, cx);
            let live_fill = if let Some(s) = self.bg.as_ref().and_then(Reactive::binding)
                && !(hovered && self.hover_bg.is_some())
            {
                window.paint_slots.push((
                    scene.len(),
                    window.extensions.owner,
                    PaintBinding::Background {
                        signal: s,
                        affects_clip_opacity: bg_affects_clip_opacity,
                        last_opaque: fill.is_some_and(|c| c.a == 255),
                    },
                ));
                true
            } else {
                false
            };
            if let Some(color) = fill
                && (live_fill || color.a > 0)
            {
                // When an opaque uniform rounded border wraps the fill, inset
                // the fill by 0.5px so background color never bleeds out behind
                // the border's antialiased outer corner edge.
                let opaque_border_inset = self
                    .border_widths
                    .filter(|w| {
                        border_color.a == 255
                            && w.top >= 1.0
                            && (w.top - w.right).abs() < 0.001
                            && (w.top - w.bottom).abs() < 0.001
                            && (w.top - w.left).abs() < 0.001
                            && radii.to_array().iter().any(|r| *r > 0.0)
                    })
                    .map(|w| (w.top * 0.5).min(0.5))
                    .unwrap_or(0.0);
                let fill_rect = if opaque_border_inset > 0.0
                    && bounds.width > opaque_border_inset * 2.0
                    && bounds.height > opaque_border_inset * 2.0
                {
                    Rect::new(
                        bounds.x + opaque_border_inset,
                        bounds.y + opaque_border_inset,
                        bounds.width - opaque_border_inset * 2.0,
                        bounds.height - opaque_border_inset * 2.0,
                    )
                } else {
                    bounds
                };
                let fill_radii = if opaque_border_inset > 0.0 {
                    let r = radii.to_array().map(|v| (v - opaque_border_inset).max(0.0));
                    Corners::new(r[0], r[1], r[2], r[3])
                } else {
                    radii
                };
                if let Some(uniform) = fill_radii.uniform_radius() {
                    scene.push(SceneCommand::FillRect {
                        rect: fill_rect,
                        color,
                        radius: [uniform, uniform],
                    });
                } else {
                    scene.push(SceneCommand::FillCornersRect {
                        rect: fill_rect,
                        color,
                        radii: fill_radii,
                    });
                }
            }

            // When `clip` is disabled, paint the border before children so
            // intentionally overhanging children (e.g. badges/popups) stay above it.
            // When `clip` is enabled, the border is painted AFTER children pop
            // the clip so opaque children never erase straight border edges or
            // leave broken corner-arc rings along rounded corners.
            if !self.clip
                && let Some(widths) = border_stroke
            {
                if let Some(s) = self.border_color.binding() {
                    window.paint_slots.push((
                        scene.len(),
                        window.extensions.owner,
                        PaintBinding::Border {
                            signal: s,
                            affects_geometry: border_affects_geometry,
                            last_alpha_class: PaintBinding::border_alpha_class(border_color.a),
                        },
                    ));
                }
                scene.push(SceneCommand::StrokeEdgesRect {
                    rect: bounds,
                    color: border_color,
                    widths,
                    radii,
                });
            }
        }

        let clip = self.clip.then(|| self.resolve_clip(bounds, hovered, cx));
        if let Some(clip) = clip {
            scene.push_rounded_clip(clip.rect, clip.corners);
            window.push_clip(clip.rect);
        }
        for &i in &request_layout.child_order {
            if let (Some(child), Some(child_node)) =
                (self.children.get_mut(i), node.children.get(i))
            {
                child.paint(child_node.rect, child_node, window, cx, scene);
            }
        }
        if clip.is_some() {
            window.pop_clip();
            scene.pop_clip();
            if self_visible && let Some(widths) = border_stroke {
                if let Some(s) = self.border_color.binding() {
                    window.paint_slots.push((
                        scene.len(),
                        window.extensions.owner,
                        PaintBinding::Border {
                            signal: s,
                            affects_geometry: border_affects_geometry,
                            last_alpha_class: PaintBinding::border_alpha_class(border_color.a),
                        },
                    ));
                }
                scene.push(SceneCommand::StrokeEdgesRect {
                    rect: bounds,
                    color: border_color,
                    widths,
                    radii,
                });
            }
        }
        if live_opacity || opacity < 1.0 {
            scene.push(SceneCommand::PopOpacity);
        }
    }
}

// ============================================================================
// Ready-to-Use Theme-Aware Interactive Primitives
// ============================================================================

/// Builds a theme-styled interactive button that renders its own label text.
#[track_caller]
pub fn button(label: impl Into<Reactive<SharedString>>, theme: Theme) -> Div {
    div()
        .sizing_policy(SizingPolicy::Control)
        .tab_stop()
        .accessibility(Accessibility::new(AccessibilityRole::Button))
        .min_w(Pixels::ZERO)
        .flex_row()
        .items_center()
        .justify_center()
        .px(12.0)
        .py(6.0)
        .rounded(6.0)
        .clip()
        .bg(theme.header_active)
        .hover_bg(theme.hover)
        .border(1.0, theme.border)
        .cursor(CursorIcon::Pointer)
        .child(text(label).color(theme.text).size(13.0).truncate())
}

/// Builds a checkbox whose owner supplies its checked state and click handler.
#[track_caller]
pub fn checkbox(label: impl Into<Reactive<SharedString>>, checked: bool, theme: Theme) -> Div {
    div()
        .flex_row()
        .items_center()
        .gap(6.0)
        .cursor(CursorIcon::Pointer)
        .tab_stop()
        .accessibility(Accessibility::new(AccessibilityRole::CheckBox).checked(checked))
        .child(
            div()
                .w(14.0)
                .h(14.0)
                .rounded(3.0)
                .border(1.0, theme.border)
                .bg(if checked { theme.focus } else { theme.panel }),
        )
        .child(text(label).color(theme.text))
}

/// Builds a theme-styled interactive list row with built-in label rendering.
#[track_caller]
pub fn list_row(label: impl Into<Reactive<SharedString>>, selected: bool, theme: Theme) -> Div {
    div()
        .sizing_policy(SizingPolicy::Control)
        .accessibility(Accessibility::new(AccessibilityRole::ListItem).selected(selected))
        .min_w(Pixels::ZERO)
        .flex_row()
        .items_center()
        .px(10.0)
        .py(5.0)
        .rounded(4.0)
        .clip()
        .bg(if selected {
            theme.selected
        } else {
            Color::TRANSPARENT
        })
        .hover_bg(if selected {
            theme.selected
        } else {
            theme.panel_hover
        })
        .cursor(CursorIcon::Pointer)
        .child(
            text(label)
                .color(if selected { theme.text } else { theme.muted })
                .size(13.0)
                .truncate(),
        )
}

/// Builds a theme-styled interactive tab item with built-in label rendering.
#[track_caller]
pub fn tab(label: impl Into<Reactive<SharedString>>, active: bool, theme: Theme) -> Div {
    div()
        .sizing_policy(SizingPolicy::Control)
        .accessibility(Accessibility::new(AccessibilityRole::Tab).selected(active))
        .min_w(Pixels::ZERO)
        .flex_row()
        .items_center()
        .px(12.0)
        .py(5.0)
        .rounded_corners(Corners::top(6.0))
        .clip()
        .bg(if active {
            theme.panel_active
        } else {
            theme.header
        })
        .hover_bg(if active {
            theme.panel_active
        } else {
            theme.hover
        })
        .cursor(CursorIcon::Pointer)
        .child(
            text(label)
                .color(if active { theme.text } else { theme.muted })
                .size(13.0)
                .truncate(),
        )
}

fn stopping<T: 'static>(
    mut listener: Option<super::Listener<T>>,
    stop: bool,
) -> Option<super::Listener<T>> {
    if !stop {
        return listener;
    }
    Some(Box::new(move |ev, control, w, cx| {
        if let Some(f) = &mut listener {
            f(ev, control, w, cx);
        }
        control.stop_propagation();
    }))
}
