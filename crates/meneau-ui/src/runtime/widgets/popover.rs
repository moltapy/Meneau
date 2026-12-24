//! Anchored floating [`Popover`] built on [`UiElement`], deferred overlay
//! layers (`defer_prepaint` / `defer_paint`), and [`meneau_core::place_popup`].
//!
//! Because the open surface is prepainted and painted in the window's deferred
//! overlay pass, it escapes any ancestor `.clip()` or `ScrollView` bounds and
//! renders above neighboring panes while automatically flipping/clamping inside
//! the window viewport.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use meneau_core::{
    BoxShadow, Color, Element, Gradient, InputKey, Insets, LayoutNode, Pixels, Point,
    PointerButton, PopupPlacement, Position, Rect, Scene, Size, place_popup, px,
};

use crate::runtime::element::{
    AnyElement, FocusId, HitNode, IntoUiElement, KeyDownEvent, MouseDownEvent, UiElement,
    WindowContext, div, offset_layout_node,
};
use crate::runtime::store::AppContext;
use crate::runtime::transaction::UiAction;

type CloseCallback = Rc<RefCell<dyn FnMut(&mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum PopoverCloseHandler {
    Legacy(CloseCallback),
    Action(UiAction<()>),
}

impl PopoverCloseHandler {
    fn invoke(
        &self,
        control: Option<&mut crate::runtime::element::EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(window, cx);
                }
            }
            Self::Action(action) => {
                action.dispatch_widget(&(), false, control, window, cx);
            }
        }
    }
}

/// Creates an inline-triggered floating [`Popover`].
///
/// `trigger` participates normally in Flexbox layout; when `open` is `true`,
/// `content` is placed relative to `trigger`'s resolved rectangle using
/// [`place_popup`] and rendered in the deferred overlay layer.
pub fn popover(open: bool, trigger: impl IntoUiElement, content: impl IntoUiElement) -> Popover {
    Popover::new(open, trigger, content)
}

/// Anchored floating popover element (`UiElement`).
#[must_use]
pub struct Popover {
    key: Option<crate::runtime::InteractKey>,
    open: bool,
    trigger: Option<AnyElement>,
    explicit_anchor: Option<Rect>,
    content: Option<AnyElement>,
    placement: PopupPlacement,
    z_index: i32,
    bare: bool,
    radius: f32,
    padding: Pixels,
    match_trigger_width: bool,
    dismiss_on_outside_click: bool,
    dismiss_on_escape: bool,
    backdrop_exclude: Option<Rc<Cell<Rect>>>,
    focus_id: Option<FocusId>,
    panel_bg_gradient: Option<Gradient>,
    panel_shadows: Option<Vec<BoxShadow>>,
    on_close: Option<PopoverCloseHandler>,
}

impl Popover {
    /// Stable identity within this window.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates an inline-triggered popover.
    pub fn new(open: bool, trigger: impl IntoUiElement, content: impl IntoUiElement) -> Self {
        Self {
            key: None,
            open,
            trigger: Some(trigger.into_any_element()),
            explicit_anchor: None,
            content: Some(content.into_any_element()),
            placement: PopupPlacement::DEFAULT,
            z_index: 80,
            bare: false,
            radius: 8.0,
            padding: px(12.0),
            match_trigger_width: false,
            dismiss_on_outside_click: true,
            dismiss_on_escape: true,
            backdrop_exclude: None,
            focus_id: None,
            panel_bg_gradient: None,
            panel_shadows: None,
            on_close: None,
        }
    }

    /// Creates a standalone popover anchored to an explicit window-space `anchor` rectangle.
    pub fn anchored(open: bool, anchor: Rect, content: impl IntoUiElement) -> Self {
        Self {
            key: None,
            open,
            trigger: None,
            explicit_anchor: Some(anchor),
            content: Some(content.into_any_element()),
            placement: PopupPlacement::DEFAULT,
            z_index: 80,
            bare: false,
            radius: 8.0,
            padding: px(12.0),
            match_trigger_width: false,
            dismiss_on_outside_click: true,
            dismiss_on_escape: true,
            backdrop_exclude: None,
            focus_id: None,
            panel_bg_gradient: None,
            panel_shadows: None,
            on_close: None,
        }
    }

    /// Sets preferred placement side, alignment, gap, and viewport margin.
    pub fn placement(mut self, placement: PopupPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Sets deferred overlay stacking `z_index` (defaults to `80`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// When `true`, skips the default card background/border/padding/shadow so
    /// the caller's `content` provides its own surface (e.g. a [`Menu`](crate::runtime::Menu)).
    pub fn bare(mut self, bare: bool) -> Self {
        self.bare = bare;
        self
    }

    /// Sets corner radius of the default popover card (defaults to `8.0` px).
    pub fn rounded(mut self, radius: impl Into<Pixels>) -> Self {
        self.radius = radius.into().get().max(0.0);
        self
    }

    /// Sets inner padding of the default popover card (defaults to `12.0` px).
    pub fn p(mut self, padding: impl Into<Pixels>) -> Self {
        self.padding = padding.into();
        self
    }

    /// When `true`, ensures the popover surface is at least as wide as its trigger.
    pub fn match_trigger_width(mut self, match_width: bool) -> Self {
        self.match_trigger_width = match_width;
        self
    }

    /// Controls whether a primary-button (left) click outside the popover invokes
    /// `on_close` (defaults to `true`).
    ///
    /// Secondary and middle mouse presses on the backdrop do not dismiss the popover.
    pub fn dismiss_on_outside_click(mut self, dismiss: bool) -> Self {
        self.dismiss_on_outside_click = dismiss;
        self
    }

    /// Excludes a window-space rectangle (resolved during prepaint) from the
    /// outside-click dismissal catcher so sibling triggers such as menu-bar
    /// titles stay hoverable and clickable while the popover is open.
    pub(crate) fn exclude_backdrop_rect(mut self, rect: Rc<Cell<Rect>>) -> Self {
        self.backdrop_exclude = Some(rect);
        self
    }

    /// Controls whether pressing `Escape` inside the popover invokes `on_close` (defaults to `true`).
    pub fn dismiss_on_escape(mut self, dismiss: bool) -> Self {
        self.dismiss_on_escape = dismiss;
        self
    }

    /// Attaches a [`FocusId`] to the popover surface.
    pub fn track_focus(mut self, focus_id: FocusId) -> Self {
        self.focus_id = Some(focus_id);
        self
    }

    /// Overrides the popover card panel background with a [`Gradient`].
    pub fn panel_bg_gradient(mut self, gradient: impl Into<Gradient>) -> Self {
        self.panel_bg_gradient = Some(gradient.into());
        self
    }

    /// Overrides the popover card panel drop-shadow stack.
    pub fn panel_shadows(mut self, shadows: impl IntoIterator<Item = BoxShadow>) -> Self {
        self.panel_shadows = Some(shadows.into_iter().collect());
        self
    }

    /// Registers a dismissal callback invoked on outside click or `Escape`.
    pub fn on_close(
        mut self,
        handler: impl FnMut(&mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_close = Some(PopoverCloseHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked on outside click or `Escape`.
    pub fn on_close_action(mut self, action: UiAction<()>) -> Self {
        self.on_close = Some(PopoverCloseHandler::Action(action));
        self
    }

    fn wrap_content(&mut self, cx: &AppContext) -> Option<AnyElement> {
        let inner = self.content.take()?;
        let esc_cb = self.on_close.clone();
        let dismiss_esc = self.dismiss_on_escape;

        let mut surface = if self.bare {
            div().flex_col()
        } else {
            let theme = cx.theme();
            div()
                .flex_col()
                .p(self.padding)
                .rounded(self.radius)
                .bg(theme.panel)
                .border(1.0, theme.border)
                .shadow(BoxShadow::new(
                    Color::BLACK.with_alpha(110),
                    Point::new(0.0, 6.0),
                    20.0,
                    0.0,
                ))
        };

        if let Some(ref gradient) = self.panel_bg_gradient {
            surface = surface.bg_gradient(gradient.clone());
        }
        if let Some(ref shadows) = self.panel_shadows {
            surface = surface.shadows(shadows.iter().copied());
        }
        if let Some(key) = self.key.clone() {
            surface = surface.key(key);
        }
        surface = surface
            .key_context("Popover")
            .on_raw_mouse_down(|_ev, control, _window, _cx| {
                control.stop_propagation();
            })
            .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| {
                if dismiss_esc && ev.key == InputKey::Escape {
                    if let Some(cb) = esc_cb.as_ref() {
                        cb.invoke(Some(control), window, cx);
                    }
                    control.stop_propagation();
                    control.prevent_default();
                }
            })
            .child(inner);

        if let Some(fid) = self.focus_id {
            surface = surface.track_focus(fid);
        }

        Some(surface.into_any_element())
    }
}

/// Layout state carried by [`Popover`].
pub struct PopoverLayoutState {
    has_trigger: bool,
    surface: Option<Rc<RefCell<AnyElement>>>,
}

/// Prepaint state carried by [`Popover`].
pub struct PopoverPrepaintState {
    shifted_surface: Option<LayoutNode>,
    /// Whether the surface can actually be painted this frame.
    ///
    /// `prepaint` must not install the outside-click catcher or the surface
    /// hitboxes for an open popover whose trigger is inside a zero-size or
    /// clipped-out ancestor: `Div::paint` returns early on empty bounds, so
    /// nothing would paint while an invisible full-window catcher would still
    /// swallow the pointer.
    paintable: bool,
}

impl UiElement for Popover {
    type RequestLayoutState = PopoverLayoutState;
    type PrepaintState = PopoverPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut root = Element::column();
        let has_trigger = self.trigger.is_some();
        if let Some(trigger) = self.trigger.as_mut() {
            root.children.push(trigger.request_layout(window, cx));
        } else {
            root.style.position = Position::Absolute;
            root = root.width(0.0).height(0.0);
        }

        let surface = if self.open {
            if let Some(mut wrapped) = self.wrap_content(cx) {
                let mut content_el = wrapped.request_layout(window, cx);
                content_el.style.position = Position::Absolute;
                content_el.style.inset = Insets::new(Some(0.0), None, None, Some(0.0));
                if self.match_trigger_width {
                    content_el.style.min_width = meneau_core::Length::Percent(1.0);
                }
                root.children.push(content_el);
                Some(Rc::new(RefCell::new(wrapped)))
            } else {
                None
            }
        } else {
            None
        };

        (
            root,
            PopoverLayoutState {
                has_trigger,
                surface,
            },
        )
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        // Paint and prepaint must agree: the deferred surface paint and the
        // outside-click catcher are both gated on this flag. Triggerless
        // `Popover::anchored` uses a 0×0 placeholder box, so only check
        // `bounds` when a trigger element is present.
        let paintable = if layout.has_trigger {
            !bounds.is_empty() && !bounds.intersect(window.current_clip()).is_empty()
        } else {
            !window.current_clip().is_empty()
        };
        let mut anchor = self.explicit_anchor.unwrap_or(Rect::ZERO);
        if layout.has_trigger
            && let (Some(trigger), Some(trigger_node)) =
                (self.trigger.as_mut(), node.children.first())
        {
            trigger.prepaint(trigger_node.rect, trigger_node, window, cx);
            if self.explicit_anchor.is_none() {
                anchor = trigger_node.rect;
            }
        }

        let content_idx = usize::from(layout.has_trigger);
        let shifted_surface = if self.open
            && paintable
            && let (Some(surface_rc), Some(content_node)) =
                (layout.surface.as_ref(), node.children.get(content_idx))
        {
            let vp = window.viewport();
            let viewport_rect = Rect::new(0.0, 0.0, vp.width, vp.height);
            let natural_size = Size::new(content_node.rect.width, content_node.rect.height);
            let placed = place_popup(anchor, natural_size, viewport_rect, self.placement)
                .map_or(content_node.rect, |g| g.rect);
            let dx = placed.x - content_node.rect.x;
            let dy = placed.y - content_node.rect.y;
            let shifted = offset_layout_node(content_node, dx, dy);

            let surface_clone = Rc::clone(surface_rc);
            let shifted_clone = shifted.clone();
            let dismiss_outside = self.dismiss_on_outside_click;
            let backdrop_exclude = self.backdrop_exclude.clone();
            let close_cb = self.on_close.clone();

            window.defer_prepaint(self.z_index, move |window, cx| {
                if dismiss_outside {
                    let vp_now = window.viewport();
                    let full = Rect::new(0.0, 0.0, vp_now.width, vp_now.height);
                    let excluded = backdrop_exclude
                        .as_ref()
                        .map(|cell| cell.get().intersect(full))
                        .filter(|r| !r.is_empty());

                    let mut catcher_rects = Vec::with_capacity(4);
                    if let Some(ex) = excluded {
                        if ex.y > full.y {
                            catcher_rects.push(Rect::new(
                                full.x,
                                full.y,
                                full.width,
                                ex.y - full.y,
                            ));
                        }
                        if ex.bottom() < full.bottom() {
                            catcher_rects.push(Rect::new(
                                full.x,
                                ex.bottom(),
                                full.width,
                                full.bottom() - ex.bottom(),
                            ));
                        }
                        if ex.x > full.x {
                            catcher_rects.push(Rect::new(full.x, ex.y, ex.x - full.x, ex.height));
                        }
                        if ex.right() < full.right() {
                            catcher_rects.push(Rect::new(
                                ex.right(),
                                ex.y,
                                full.right() - ex.right(),
                                ex.height,
                            ));
                        }
                    } else {
                        catcher_rects.push(full);
                    }

                    for strip in catcher_rects {
                        if strip.is_empty() {
                            continue;
                        }
                        let strip_close = close_cb.clone();
                        let catcher = HitNode {
                            meta: Default::default(),
                            parent: window.hit_parent(),
                            bounds: strip,
                            clip: strip,
                            cursor: None,
                            focus_id: None,
                            key_context: None,
                            on_mouse_down_capture: None,
                            on_mouse_down: Some(Box::new(
                                move |ev: &MouseDownEvent, control, window, cx| {
                                    if ev.button == PointerButton::Left
                                        && let Some(cb) = strip_close.as_ref()
                                    {
                                        cb.invoke(Some(control), window, cx);
                                    }
                                    control.stop_propagation();
                                },
                            )),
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
                        window.push_hit_node(catcher);
                        window.pop_hit_node();
                    }
                }

                if let Ok(mut el) = surface_clone.try_borrow_mut() {
                    el.prepaint(shifted_clone.rect, &shifted_clone, window, cx);
                }
            });

            Some(shifted)
        } else {
            None
        };

        PopoverPrepaintState {
            shifted_surface,
            paintable,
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
        if layout.has_trigger
            && let (Some(trigger), Some(trigger_node)) =
                (self.trigger.as_mut(), node.children.first())
        {
            trigger.paint(trigger_node.rect, trigger_node, window, cx, scene);
        }

        if self.open
            && prepaint.paintable
            && let (Some(surface_rc), Some(shifted)) =
                (layout.surface.as_ref(), prepaint.shifted_surface.as_ref())
        {
            let surface_clone = Rc::clone(surface_rc);
            let shifted_clone = shifted.clone();
            window.defer_paint(self.z_index, move |window, cx, scene| {
                if let Ok(mut el) = surface_clone.try_borrow_mut() {
                    el.paint(shifted_clone.rect, &shifted_clone, window, cx, scene);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
    use crate::runtime::view::{IntoNode, Node, Ui, View};
    use meneau_core::{ClickCount, InputEvent, PointerContact, PointerEvent, PointerId};

    #[test]
    fn backdrop_dismisses_only_on_primary_left_click() {
        struct PopoverHost {
            open: Rc<Cell<bool>>,
        }
        impl View for PopoverHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                let open_flag = Rc::clone(&self.open);
                div()
                    .size_full()
                    .child(
                        Popover::anchored(
                            self.open.get(),
                            Rect::new(20.0, 20.0, 80.0, 24.0),
                            div().w(px(100.0)).h(px(40.0)),
                        )
                        .on_close(move |_, _| {
                            open_flag.set(false);
                        }),
                    )
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let open = Rc::new(Cell::new(true));
        let host = cx.new_entity(|_| PopoverHost {
            open: Rc::clone(&open),
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(300.0, 200.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let outside = Point::new(260.0, 170.0);
        for btn in [PointerButton::Right, PointerButton::Middle] {
            window.dispatch_input(
                InputEvent::Pointer(PointerEvent::Pressed {
                    pointer_id: PointerId::MOUSE,
                    position: outside,
                    button: btn,
                    click_count: ClickCount::SINGLE,
                    contact: PointerContact::NONE,
                }),
                &mut cx,
            );
            window.dispatch_input(
                InputEvent::Pointer(PointerEvent::Released {
                    pointer_id: PointerId::MOUSE,
                    position: outside,
                    button: btn,
                    click_count: ClickCount::SINGLE,
                    contact: PointerContact::NONE,
                }),
                &mut cx,
            );
            assert!(
                open.get(),
                "{btn:?} click on backdrop must not dismiss popover"
            );
        }

        // Primary (left) click dismisses the popover.
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: outside,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: outside,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        assert!(!open.get(), "left click on backdrop must dismiss popover");
    }
}
