//! Out-of-the-box interactive [`Modal`] dialog overlay built on [`UiElement`],
//! `z_index` stacking, `PushOpacity`, rounded clipping, and backdrop/Escape dismissal.
//!
//! Features:
//! - Full-viewport scrim overlay that absorbs background pointer & scroll events
//! - Click-outside backdrop dismissal (configurable via [`Modal::dismiss_on_backdrop`])
//! - `Escape` key dismissal (configurable via [`Modal::dismiss_on_escape`])
//! - Reactive [`Modal::opacity`] (`f32` or [`Signal<f32>`](crate::runtime::Signal))
//!   that fades the scrim, card, and all in-scene text uniformly via `PushOpacity`
//! - Themed header bar with title + close (`×`) button, body slot, and optional footer

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    BoxShadow, Color, CursorIcon, Edges, Element, Gradient, InputKey, Insets, LayoutNode, Pixels,
    Point, PointerButton, Rect, Scene, px,
};

use crate::runtime::element::{
    AnyElement, Div, FocusId, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div, text,
};
use crate::runtime::store::{AppContext, Reactive, SharedString};
use crate::runtime::transaction::UiAction;

type CloseCallback = Rc<RefCell<dyn FnMut(&mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum ModalCloseHandler {
    Legacy(CloseCallback),
    Action(UiAction<()>),
}

impl ModalCloseHandler {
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

/// Creates an interactive [`Modal`] overlay element.
///
/// When `open` is `false`, the element lays out to zero size and emits no
/// hitboxes or scene commands.
pub fn modal(open: bool, title: impl Into<SharedString>, body: impl IntoUiElement) -> Modal {
    Modal::new(open, title, body)
}

/// Interactive modal dialog overlay element (`UiElement`).
#[must_use]
pub struct Modal {
    key: Option<crate::runtime::InteractKey>,
    open: bool,
    title: SharedString,
    body: Option<AnyElement>,
    footer: Option<AnyElement>,
    width: Pixels,
    max_width: Option<Pixels>,
    radius: f32,
    z_index: i32,
    dim_backdrop: bool,
    scrim_color: Option<Color>,
    dismiss_on_backdrop: bool,
    dismiss_on_escape: bool,
    show_close_button: bool,
    opacity: Option<Reactive<f32>>,
    restore: Option<FocusId>,
    focus_id: Option<FocusId>,
    panel_bg_gradient: Option<Gradient>,
    panel_shadows: Option<Vec<BoxShadow>>,
    on_close: Option<ModalCloseHandler>,
}

impl Modal {
    /// Set a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates a new modal overlay element.
    pub fn new(open: bool, title: impl Into<SharedString>, body: impl IntoUiElement) -> Self {
        Self {
            key: None,
            open,
            title: title.into(),
            body: Some(body.into_any_element()),
            footer: None,
            width: px(400.0),
            max_width: None,
            radius: 12.0,
            z_index: 100,
            dim_backdrop: true,
            scrim_color: None,
            dismiss_on_backdrop: true,
            dismiss_on_escape: true,
            show_close_button: true,
            opacity: None,
            restore: None,
            focus_id: None,
            panel_bg_gradient: None,
            panel_shadows: None,
            on_close: None,
        }
    }

    /// Sets the dialog card logical width (defaults to `400.0` px).
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = width.into();
        self
    }

    /// Sets the maximum logical width of the dialog card.
    pub fn max_w(mut self, width: impl Into<Pixels>) -> Self {
        self.max_width = Some(width.into());
        self
    }

    /// Sets the corner radius of the dialog card (defaults to `12.0` px).
    pub fn rounded(mut self, radius: impl Into<Pixels>) -> Self {
        self.radius = radius.into().get().max(0.0);
        self
    }

    /// Sets the stacking `z_index` of the modal layer (defaults to `100`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Enables or disables the darkened backdrop scrim (defaults to `true`).
    pub fn dim_backdrop(mut self, dim: bool) -> Self {
        self.dim_backdrop = dim;
        self
    }

    /// Overrides the backdrop scrim color explicitly.
    pub fn scrim(mut self, color: Color) -> Self {
        self.scrim_color = Some(color);
        self
    }

    /// Controls whether clicking outside the dialog card triggers `on_close` (defaults to `true`).
    pub fn dismiss_on_backdrop(mut self, dismiss: bool) -> Self {
        self.dismiss_on_backdrop = dismiss;
        self
    }

    /// Controls whether pressing `Escape` triggers `on_close` (defaults to `true`).
    pub fn dismiss_on_escape(mut self, dismiss: bool) -> Self {
        self.dismiss_on_escape = dismiss;
        self
    }

    /// Controls whether the header displays a close (`×`) button (defaults to `true`).
    pub fn show_close_button(mut self, show: bool) -> Self {
        self.show_close_button = show;
        self
    }

    /// Sets static or reactive (`Signal<f32>`) group opacity for smooth fade transitions.
    pub fn opacity(mut self, opacity: impl Into<Reactive<f32>>) -> Self {
        self.opacity = Some(opacity.into());
        self
    }

    /// Updates the focus destination on dismissal, including while mounted.
    pub fn restore_focus(mut self, id: FocusId) -> Self {
        self.restore = Some(id);
        self
    }

    /// Binds a [`FocusId`] to the modal container so callers can focus it on open.
    pub fn track_focus(mut self, focus_id: FocusId) -> Self {
        self.focus_id = Some(focus_id);
        self
    }

    /// Attaches a footer element below the modal body (for example action buttons).
    pub fn footer(mut self, footer: impl IntoUiElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    /// Overrides the modal dialog panel background with a [`Gradient`].
    pub fn panel_bg_gradient(mut self, gradient: impl Into<Gradient>) -> Self {
        self.panel_bg_gradient = Some(gradient.into());
        self
    }

    /// Overrides the modal dialog panel drop-shadow stack.
    pub fn panel_shadows(mut self, shadows: impl IntoIterator<Item = BoxShadow>) -> Self {
        self.panel_shadows = Some(shadows.into_iter().collect());
        self
    }

    /// Registers the dismissal callback invoked by backdrop click, `×` button, or `Escape`.
    pub fn on_close(
        mut self,
        handler: impl FnMut(&mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_close = Some(ModalCloseHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked by backdrop click, `×` button, or `Escape`.
    pub fn on_close_action(mut self, action: UiAction<()>) -> Self {
        self.on_close = Some(ModalCloseHandler::Action(action));
        self
    }

    /// Stable identity of this modal's scrim across frames.
    ///
    /// The `Modal` element is rebuilt on every render, so the backdrop press flag
    /// lives in [`WindowContext`] under this key instead of in the element. Two
    /// modals with the same title and `z_index` share a scrim identity, which is
    /// harmless: one press targets one scrim, and the key is only used to answer
    /// "did this press start on the backdrop".
    fn press_key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&self.z_index, &mut hasher);
        std::hash::Hash::hash(self.title.as_str(), &mut hasher);
        std::hash::Hasher::finish(&hasher)
    }

    fn build_overlay(&mut self, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let scrim = if let Some(c) = self.scrim_color {
            c
        } else if self.dim_backdrop {
            Color::BLACK.with_alpha(156)
        } else {
            Color::TRANSPARENT
        };

        let mut header = div()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(8.0)
            .pb_header_border(theme.border)
            .child(
                text(self.title.clone())
                    .weight(600)
                    .size(14.5)
                    .color(theme.text),
            );

        if self.show_close_button {
            let close_btn_cb = self.on_close.clone();
            header = header.child(
                div()
                    .tab_stop()
                    .accessibility(
                        meneau_core::Accessibility::new(meneau_core::AccessibilityRole::Button)
                            .label("Close"),
                    )
                    .w(28.0)
                    .h(28.0)
                    .items_center()
                    .justify_center()
                    .rounded(8.0)
                    .bg(Color::TRANSPARENT)
                    .hover_bg(theme.hover)
                    .cursor(CursorIcon::Pointer)
                    .on_raw_click(move |ev, control, window, cx| {
                        if ev.button != PointerButton::Left {
                            return;
                        }
                        if let Some(cb) = close_btn_cb.as_ref() {
                            cb.invoke(Some(control), window, cx);
                        }
                        control.stop_propagation();
                    })
                    .child(text("×").medium().size(16.0).color(theme.muted)),
            );
        }

        let mut card = div()
            .accessibility(meneau_core::Accessibility::new(
                meneau_core::AccessibilityRole::Group,
            ))
            .w(self.width)
            .flex_col()
            .gap(14.0)
            .p(20.0)
            .rounded(self.radius)
            .bg(theme.panel)
            .border(1.0, theme.border)
            .shadow(BoxShadow::new(
                Color::BLACK.with_alpha(160),
                Point::new(0.0, 20.0),
                48.0,
                0.0,
            ))
            .on_raw_mouse_down(|_ev, control, _window, _cx| {
                // Stop clicks inside the card from dismissing the backdrop.
                control.stop_propagation();
            })
            .on_raw_click(|_ev, control, _window, _cx| {
                control.stop_propagation();
            })
            .child(header);

        if let Some(ref gradient) = self.panel_bg_gradient {
            card = card.bg_gradient(gradient.clone());
        }
        if let Some(ref shadows) = self.panel_shadows {
            card = card.shadows(shadows.iter().copied());
        }
        if let Some(max_w) = self.max_width {
            card = card.max_w(max_w);
        }
        if let Some(body) = self.body.take() {
            card = card.child(body);
        }
        if let Some(footer) = self.footer.take() {
            card = card.child(footer);
        }

        let backdrop_cb = self.on_close.clone();
        let dismiss_backdrop = self.dismiss_on_backdrop;
        let esc_cb = self.on_close.clone();
        let dismiss_esc = self.dismiss_on_escape;
        let press_key = self.press_key();

        let mut root = div()
            .absolute()
            .inset(Insets::all(0.0))
            .z_index(self.z_index)
            .items_center()
            .justify_center()
            .bg(scrim)
            .interact_key(self.key.clone().unwrap_or_else(|| press_key.into()))
            .accessibility(
                meneau_core::Accessibility::new(meneau_core::AccessibilityRole::Dialog)
                    .label(self.title.as_str())
                    .modal(true),
            )
            .key_context("Modal")
            .on_raw_scroll(|_ev, control, _window, _cx| {
                // Prevent background scroll views from scrolling behind the modal.
                control.stop_propagation();
            })
            .on_raw_mouse_down(move |ev, control, window, _cx| {
                if ev.button == PointerButton::Left {
                    window.set_overlay_press(press_key);
                }
                control.stop_propagation();
            })
            .on_raw_click(move |ev, control, window, cx| {
                let started_on_scrim = window.take_overlay_press(press_key);
                if ev.button == PointerButton::Left
                    && dismiss_backdrop
                    && started_on_scrim
                    && let Some(cb) = backdrop_cb.as_ref()
                {
                    cb.invoke(Some(control), window, cx);
                }
                control.stop_propagation();
            })
            .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| {
                if control.is_default_prevented() {
                    return;
                }
                if dismiss_esc && ev.key == InputKey::Escape {
                    if let Some(cb) = esc_cb.as_ref() {
                        cb.invoke(Some(control), window, cx);
                    }
                    control.stop_propagation();
                    control.prevent_default();
                }
            })
            .child(card);

        if let Some(id) = self.restore {
            root = root.restore_focus(id);
        }
        if let Some(fid) = self.focus_id {
            root = root.track_focus(fid);
        }
        if let Some(ref opacity) = self.opacity {
            root = root.opacity(opacity.clone());
        }

        root.into_any_element()
    }
}

trait HeaderBorderExt {
    fn pb_header_border(self, border: Color) -> Self;
}

impl HeaderBorderExt for Div {
    fn pb_header_border(self, border: Color) -> Self {
        self.padding(Edges::new(0.0, 0.0, 10.0, 0.0))
            .border_widths(Edges::new(0.0, 0.0, 1.0, 0.0), border)
    }
}

/// Layout state carried by [`Modal`].
pub struct ModalLayoutState {
    inner: Option<AnyElement>,
}

impl UiElement for Modal {
    type RequestLayoutState = ModalLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        if !self.open {
            let mut empty = Element::container().width(0.0).height(0.0);
            empty.style.position = meneau_core::Position::Absolute;
            return (empty, ModalLayoutState { inner: None });
        }
        let mut inner = self.build_overlay(cx);
        let el = inner.request_layout(window, cx);
        (el, ModalLayoutState { inner: Some(inner) })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        if let Some(inner) = layout.inner.as_mut() {
            inner.prepaint(bounds, node, window, cx);
        }
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if let Some(inner) = layout.inner.as_mut() {
            inner.paint(bounds, node, window, cx, scene);
        }
    }
}
