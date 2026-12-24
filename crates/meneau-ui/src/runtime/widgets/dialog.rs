//! High-level centered modal [`Dialog`] built on top of [`Modal`](super::modal::Modal).
//!
//! Features:
//! - Declarative title, body slot, custom footer, and trailing action buttons
//! - Backed by the [`Modal`](super::modal::Modal) overlay with full-viewport scrim,
//!   [`AccessibilityRole::Dialog`](meneau_core::AccessibilityRole::Dialog) (`modal = true`),
//!   backdrop click-to-dismiss, and `Escape` dismissal
//! - Integrates cleanly with [`UiAction`] via [`Dialog::on_dismiss`] and composes
//!   directly inside [`View::view`](crate::runtime::View::view) via [`IntoNode`]

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{BoxShadow, Element, Gradient, LayoutNode, Pixels, Rect, Scene, px};

use super::modal::modal;
use crate::runtime::element::{
    AnyElement, FocusId, InteractKey, IntoUiElement, UiElement, WindowContext, div,
};
use crate::runtime::store::{AppContext, SharedString};
use crate::runtime::transaction::UiAction;
use crate::runtime::view::IntoNode;

type DialogCloseCallback = Rc<RefCell<dyn FnMut(&mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum DialogCloseHandler {
    Legacy(DialogCloseCallback),
    Action(UiAction<()>),
}

impl DialogCloseHandler {
    fn invoke(&self, window: &mut WindowContext, cx: &mut AppContext) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(window, cx);
                }
            }
            Self::Action(action) => {
                action.dispatch_widget(&(), false, None, window, cx);
            }
        }
    }
}

/// Creates an open [`Dialog`] overlay with `title`.
///
/// Use [`Dialog::open`] to toggle visibility declaratively without removing
/// the widget from the view tree.
pub fn dialog(title: impl Into<SharedString>) -> Dialog {
    Dialog::new(title)
}

/// Interactive modal dialog surface backed by [`Modal`](super::modal::Modal) (`UiElement`).
#[must_use]
pub struct Dialog {
    key: Option<InteractKey>,
    title: SharedString,
    body: Option<AnyElement>,
    footer: Option<AnyElement>,
    actions: Vec<AnyElement>,
    width: Option<Pixels>,
    max_width: Option<Pixels>,
    open: bool,
    dismiss_on_backdrop: bool,
    dismiss_on_escape: bool,
    show_close_button: bool,
    z_index: i32,
    focus_id: Option<FocusId>,
    panel_bg_gradient: Option<Gradient>,
    panel_shadows: Option<Vec<BoxShadow>>,
    on_dismiss: Option<UiAction<()>>,
    on_close: Option<DialogCloseHandler>,
}

impl Dialog {
    /// Creates a new dialog with `title`, open by default.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            key: None,
            title: title.into(),
            body: None,
            footer: None,
            actions: Vec::new(),
            width: None,
            max_width: None,
            open: true,
            dismiss_on_backdrop: true,
            dismiss_on_escape: true,
            show_close_button: true,
            z_index: 100,
            focus_id: None,
            panel_bg_gradient: None,
            panel_shadows: None,
            on_dismiss: None,
            on_close: None,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the dialog body content.
    pub fn body(mut self, body: impl IntoNode) -> Self {
        self.body = Some(body.into_node().into_any_element());
        self
    }

    /// Sets a custom footer node below the dialog body.
    pub fn footer(mut self, footer: impl IntoNode) -> Self {
        self.footer = Some(footer.into_node().into_any_element());
        self
    }

    /// Appends an action node (such as a button) to the trailing footer row.
    pub fn action(mut self, action: impl IntoNode) -> Self {
        self.actions.push(action.into_node().into_any_element());
        self
    }

    /// Sets an explicit logical width for the dialog card.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        let w = width.into().get();
        if w.is_finite() && w > 0.0 {
            self.width = Some(px(w));
        }
        self
    }

    /// Sets the maximum logical width of the dialog card.
    pub fn max_width(mut self, max_width: f32) -> Self {
        if max_width.is_finite() && max_width > 0.0 {
            self.max_width = Some(px(max_width));
        }
        self
    }

    /// Controls whether the dialog is currently visible (defaults to `true`).
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Controls whether clicking the backdrop scrim dismisses the dialog (defaults to `true`).
    pub fn dismiss_on_backdrop(mut self, dismiss: bool) -> Self {
        self.dismiss_on_backdrop = dismiss;
        self
    }

    /// Controls whether pressing `Escape` dismisses the dialog (defaults to `true`).
    pub fn dismiss_on_escape(mut self, dismiss: bool) -> Self {
        self.dismiss_on_escape = dismiss;
        self
    }

    /// Controls whether the header displays a close (`×`) button (defaults to `true`).
    pub fn show_close_button(mut self, show: bool) -> Self {
        self.show_close_button = show;
        self
    }

    /// Sets the overlay stacking `z_index` (defaults to `100`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Binds a [`FocusId`] to the dialog overlay root.
    pub fn track_focus(mut self, focus_id: FocusId) -> Self {
        self.focus_id = Some(focus_id);
        self
    }

    /// Overrides the dialog card panel background with a [`Gradient`].
    pub fn panel_bg_gradient(mut self, gradient: impl Into<Gradient>) -> Self {
        self.panel_bg_gradient = Some(gradient.into());
        self
    }

    /// Overrides the dialog card panel drop-shadow stack.
    pub fn panel_shadows(mut self, shadows: impl IntoIterator<Item = BoxShadow>) -> Self {
        self.panel_shadows = Some(shadows.into_iter().collect());
        self
    }

    /// Registers a [`UiAction`] invoked when the dialog is dismissed via backdrop,
    /// `Escape`, or the header close button.
    pub fn on_dismiss(mut self, action: UiAction<()>) -> Self {
        self.on_dismiss = Some(action);
        self
    }

    /// Registers a closure invoked when the dialog is dismissed.
    pub fn on_close(
        mut self,
        handler: impl FnMut(&mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_close = Some(DialogCloseHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked when the dialog is dismissed.
    ///
    /// Coexists with [`Self::on_dismiss`] in the same slot as [`Self::on_close`].
    pub fn on_close_action(mut self, action: UiAction<()>) -> Self {
        self.on_close = Some(DialogCloseHandler::Action(action));
        self
    }

    fn build_modal(&mut self) -> AnyElement {
        let body = self.body.take().unwrap_or_else(|| div().into_any_element());

        let mut overlay = modal(self.open, self.title.clone(), body)
            .dismiss_on_backdrop(self.dismiss_on_backdrop)
            .dismiss_on_escape(self.dismiss_on_escape)
            .show_close_button(self.show_close_button)
            .z_index(self.z_index);

        if let Some(key) = self.key.clone() {
            overlay = overlay.key(key);
        }
        if let Some(fid) = self.focus_id {
            overlay = overlay.track_focus(fid);
        }
        if let Some(ref gradient) = self.panel_bg_gradient {
            overlay = overlay.panel_bg_gradient(gradient.clone());
        }
        if let Some(ref shadows) = self.panel_shadows {
            overlay = overlay.panel_shadows(shadows.iter().copied());
        }

        match (self.width, self.max_width) {
            (Some(w), Some(max_w)) => {
                overlay = overlay.w(w).max_w(max_w);
            }
            (Some(w), None) => {
                overlay = overlay.w(w);
            }
            (None, Some(max_w)) => {
                overlay = overlay.w(max_w).max_w(max_w);
            }
            (None, None) => {}
        }

        let footer_node = match (self.footer.take(), self.actions.is_empty()) {
            (Some(custom_footer), true) => Some(custom_footer),
            (None, false) => {
                let actions = std::mem::take(&mut self.actions);
                Some(
                    div()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap(8.0)
                        .children(actions)
                        .into_any_element(),
                )
            }
            (Some(custom_footer), false) => {
                let actions = std::mem::take(&mut self.actions);
                Some(
                    div()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(12.0)
                        .child(div().flex_1().child(custom_footer))
                        .child(
                            div()
                                .flex_row()
                                .items_center()
                                .justify_end()
                                .gap(8.0)
                                .children(actions),
                        )
                        .into_any_element(),
                )
            }
            (None, true) => None,
        };

        if let Some(footer) = footer_node {
            overlay = overlay.footer(footer);
        }

        if self.on_dismiss.is_some() || self.on_close.is_some() {
            let dismiss_action = self.on_dismiss.clone();
            let close_cb = self.on_close.clone();
            overlay = overlay.on_close(move |window, cx| {
                if let Some(action) = dismiss_action.as_ref() {
                    action.dispatch_widget(&(), false, None, window, cx);
                }
                if let Some(cb) = close_cb.as_ref() {
                    cb.invoke(window, cx);
                }
            });
        }

        overlay.into_any_element()
    }
}

/// Layout state carried by [`Dialog`].
pub struct DialogLayoutState {
    inner: AnyElement,
}

impl UiElement for Dialog {
    type RequestLayoutState = DialogLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_modal();
        let el = inner.request_layout(window, cx);
        (el, DialogLayoutState { inner })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        layout.inner.prepaint(bounds, node, window, cx);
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
        layout.inner.paint(bounds, node, window, cx, scene);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer, button, text};
    use crate::runtime::view::{IntoNode, Node, Ui, View};
    use meneau_core::{
        AccessibilityRole, ClickCount, InputEvent, InputKey, KeyState, Modifiers, Point,
        PointerButton, PointerEvent, Size,
    };

    #[test]
    fn dialog_renders_modal_semantics_and_dismisses_on_escape_and_backdrop() {
        struct DialogHost {
            open: bool,
            focus: FocusId,
        }

        impl View for DialogHost {
            fn view(&self, ui: &Ui<'_, Self>) -> Node {
                let theme = ui.theme();
                let dismiss = ui.action(|this, tx| {
                    this.open = false;
                    tx.notify();
                });
                div()
                    .size_full()
                    .child(text("Background"))
                    .child(
                        dialog("Confirm Delete")
                            .key("confirm-dialog")
                            .open(self.open)
                            .max_width(360.0)
                            .track_focus(self.focus)
                            .body(text("Delete this file permanently?"))
                            .action(button("Cancel", theme).on_activate(dismiss.clone()))
                            .on_dismiss(dismiss),
                    )
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let focus = FocusId::new();
        let host = cx.new_entity(|_| DialogHost { open: true, focus });
        let root = AnyView::from_view(host.clone());
        let mut window = WindowContext::new(Size::new(640.0, 480.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let dlg = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Dialog)
            .expect("dialog node");
        assert_eq!(dlg.label.as_deref(), Some("Confirm Delete"));
        assert!(dlg.modal);

        // Escape dismisses when dialog has focus.
        window.focus(focus);
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Escape,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert!(!host.read(&cx).expect("host").open);

        // Re-open and test backdrop click-to-dismiss.
        host.update(&mut cx, |h, cx| {
            h.open = true;
            cx.notify();
        });
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let corner = Point::new(8.0, 8.0);
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: Default::default(),
                position: corner,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: Default::default(),
                position: corner,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        assert!(!host.read(&cx).expect("host").open);

        // Closed dialog emits no Dialog semantic node.
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let a11y = window.accessibility().expect("a11y tree");
        assert!(
            a11y.root
                .iter()
                .all(|n| n.role != AccessibilityRole::Dialog)
        );
    }

    #[test]
    fn dialog_close_button_is_keyboard_focusable_and_activates_on_enter_and_space() {
        struct CloseHost {
            open: bool,
        }

        impl View for CloseHost {
            fn view(&self, ui: &Ui<'_, Self>) -> Node {
                let dismiss = ui.action(|this, tx| {
                    this.open = false;
                    tx.notify();
                });
                div()
                    .size_full()
                    .child(
                        dialog("Keyboard Close")
                            .open(self.open)
                            .body(text("Body"))
                            .on_dismiss(dismiss),
                    )
                    .into_node()
            }
        }

        for activate_key in [InputKey::Enter, InputKey::Space] {
            let mut cx = AppContext::new();
            let host = cx.new_entity(|_| CloseHost { open: true });
            let root = AnyView::from_view(host.clone());
            let mut window = WindowContext::new(Size::new(640.0, 480.0), 1.0);
            let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

            let a11y = window.accessibility().expect("a11y tree");
            let close_btn = a11y
                .root
                .iter()
                .find(|n| {
                    n.role == AccessibilityRole::Button && n.label.as_deref() == Some("Close")
                })
                .expect("close button");
            assert!(close_btn.focusable);
            assert!(close_btn.focused);

            window.dispatch_input(
                InputEvent::Key {
                    key: activate_key,
                    state: KeyState::Pressed,
                    modifiers: Modifiers::NONE,
                    repeat: false,
                },
                &mut cx,
            );
            assert!(!host.read(&cx).expect("host").open);
        }
    }
}
