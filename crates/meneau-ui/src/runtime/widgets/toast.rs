//! Transient notification [`Toast`] surface built on [`UiElement`],
//! [`Div`](crate::runtime::Div), and [`Theme`](meneau_theme::Theme).
//!
//! Features:
//! - Semantic severity via [`ToastKind`] (`Info`, `Success`, `Warning`, `Error`)
//!   mapping to theme semantic accent colors and polite [`AccessibilityRole::Status`]
//!   vs. assertive [`AccessibilityRole::Alert`] live-region roles
//! - Optional title, message body, inline action button, and dismiss (`×`) button
//! - Non-modal and non-focus-stealing so notifications never interrupt active typing

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    Accessibility, AccessibilityLive, AccessibilityRole, BoxShadow, Color, CursorIcon, Element,
    Gradient, LayoutNode, Pixels, Point, PointerButton, Rect, Scene, px,
};
use meneau_theme::Theme;

use crate::runtime::element::{
    AnyElement, InteractKey, IntoUiElement, UiElement, WindowContext, div, text,
};
use crate::runtime::store::{AppContext, SharedString};
use crate::runtime::transaction::UiAction;

type ToastCallback = Rc<RefCell<dyn FnMut(&mut WindowContext, &mut AppContext)>>;

const DEFAULT_TOAST_MAX_WIDTH: f32 = 360.0;

/// Severity and accessibility live-region classification for a [`Toast`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ToastKind {
    /// Informational, non-urgent notification.
    #[default]
    Info,
    /// Positive confirmation of a completed operation.
    Success,
    /// Recoverable warning requiring attention.
    Warning,
    /// Error or failed operation.
    Error,
}

impl ToastKind {
    /// Returns the accessibility role for this toast severity.
    ///
    /// `Info` and `Success` use polite [`AccessibilityRole::Status`];
    /// `Warning` and `Error` use assertive [`AccessibilityRole::Alert`].
    pub const fn role(self) -> AccessibilityRole {
        match self {
            Self::Info | Self::Success => AccessibilityRole::Status,
            Self::Warning | Self::Error => AccessibilityRole::Alert,
        }
    }

    /// Returns the accessibility live-region urgency matching this severity.
    pub const fn live(self) -> AccessibilityLive {
        match self {
            Self::Info | Self::Success => AccessibilityLive::Polite,
            Self::Warning | Self::Error => AccessibilityLive::Assertive,
        }
    }

    /// Resolves the semantic accent bar color from `theme`.
    pub const fn accent_color(self, theme: Theme) -> Color {
        match self {
            Self::Info => theme.accent,
            Self::Success => theme.success,
            Self::Warning => theme.warning,
            Self::Error => theme.error,
        }
    }
}

/// Creates an informational [`Toast`] displaying `message`.
pub fn toast(message: impl Into<SharedString>) -> Toast {
    Toast::new(message)
}

/// Transient notification card element (`UiElement`).
#[must_use]
pub struct Toast {
    key: Option<InteractKey>,
    kind: ToastKind,
    title: Option<SharedString>,
    message: SharedString,
    action_label: Option<SharedString>,
    on_action: Option<UiAction<()>>,
    on_dismiss: Option<UiAction<()>>,
    on_dismiss_cb: Option<ToastCallback>,
    max_width: Pixels,
    z_index: i32,
    panel_bg_gradient: Option<Gradient>,
    panel_shadows: Option<Vec<BoxShadow>>,
}

impl Toast {
    /// Creates a new [`ToastKind::Info`] toast with `message`.
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self {
            key: None,
            kind: ToastKind::Info,
            title: None,
            message: message.into(),
            action_label: None,
            on_action: None,
            on_dismiss: None,
            on_dismiss_cb: None,
            max_width: px(DEFAULT_TOAST_MAX_WIDTH),
            z_index: 150,
            panel_bg_gradient: None,
            panel_shadows: None,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the semantic severity kind (`Info`, `Success`, `Warning`, `Error`).
    pub fn kind(mut self, kind: ToastKind) -> Self {
        self.kind = kind;
        self
    }

    /// Sets an optional bold heading displayed above the message body.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Displays an inline action button with `label`.
    pub fn action_label(mut self, label: impl Into<SharedString>) -> Self {
        self.action_label = Some(label.into());
        self
    }

    /// Registers a [`UiAction`] invoked when the inline action button is clicked.
    pub fn on_action(mut self, action: UiAction<()>) -> Self {
        self.on_action = Some(action);
        self
    }

    /// Registers a [`UiAction`] invoked when the dismiss (`×`) button is clicked.
    pub fn on_dismiss(mut self, action: UiAction<()>) -> Self {
        self.on_dismiss = Some(action);
        self
    }

    /// Registers a closure invoked when the dismiss (`×`) button is clicked.
    pub fn on_dismiss_callback(
        mut self,
        handler: impl FnMut(&mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_dismiss_cb = Some(Rc::new(RefCell::new(handler)));
        self
    }

    /// Sets the maximum logical width of the toast card (defaults to `360.0` px).
    pub fn max_width(mut self, max_width: f32) -> Self {
        if max_width.is_finite() && max_width > 0.0 {
            self.max_width = px(max_width);
        }
        self
    }

    /// Sets the stacking `z_index` of the toast card (defaults to `150`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Overrides the toast card background with a [`Gradient`].
    pub fn panel_bg_gradient(mut self, gradient: impl Into<Gradient>) -> Self {
        self.panel_bg_gradient = Some(gradient.into());
        self
    }

    /// Overrides the toast card drop-shadow stack.
    pub fn panel_shadows(mut self, shadows: impl IntoIterator<Item = BoxShadow>) -> Self {
        self.panel_shadows = Some(shadows.into_iter().collect());
        self
    }

    fn build_element(&self, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let accent = self.kind.accent_color(theme);

        let mut semantic = Accessibility::new(self.kind.role()).live(self.kind.live());
        if let Some(title) = self.title.as_ref() {
            semantic = semantic.label(title.as_str());
            if !self.message.is_empty() {
                semantic = semantic.description(self.message.as_str());
            }
        } else if !self.message.is_empty() {
            semantic = semantic.label(self.message.as_str());
        }

        let accent_bar = div()
            .w(3.0)
            .min_h(20.0)
            .h_full()
            .rounded(2.0)
            .flex_shrink(0.0)
            .bg(accent);

        let mut text_col = div().flex_col().flex_1().min_w(Pixels::ZERO).gap(2.0);
        if let Some(title) = self.title.as_ref() {
            text_col = text_col.child(
                text(title.clone())
                    .semibold()
                    .size(13.5)
                    .color(theme.text)
                    .wrap(),
            );
        }
        if !self.message.is_empty() {
            text_col = text_col.child(
                text(self.message.clone())
                    .size(13.0)
                    .color(if self.title.is_some() {
                        theme.muted
                    } else {
                        theme.text
                    })
                    .wrap(),
            );
        }

        let mut card = div()
            .flex_row()
            .items_center()
            .gap(10.0)
            .p(12.0)
            .max_w(self.max_width)
            .rounded(8.0)
            .bg(theme.panel)
            .border(1.0, theme.border)
            .z_index(self.z_index)
            .shadow(BoxShadow::new(
                Color::BLACK.with_alpha(120),
                Point::new(0.0, 6.0),
                20.0,
                0.0,
            ))
            .accessibility(semantic)
            .child(accent_bar)
            .child(text_col);

        if let Some(ref gradient) = self.panel_bg_gradient {
            card = card.bg_gradient(gradient.clone());
        }
        if let Some(ref shadows) = self.panel_shadows {
            card = card.shadows(shadows.iter().copied());
        }
        if let Some(key) = self.key.clone() {
            card = card.key(key);
        }

        if let Some(action_label) = self.action_label.as_ref() {
            let action = self.on_action.clone();
            card = card.child(
                div()
                    .tab_stop()
                    .flex_shrink(0.0)
                    .px(8.0)
                    .py(4.0)
                    .rounded(5.0)
                    .bg(theme.header_active)
                    .hover_bg(theme.hover)
                    .border(1.0, theme.border)
                    .cursor(CursorIcon::Pointer)
                    .accessibility(
                        Accessibility::new(AccessibilityRole::Button).label(action_label.as_str()),
                    )
                    .on_raw_click(move |ev, control, window, cx| {
                        if ev.button != PointerButton::Left {
                            return;
                        }
                        if let Some(act) = action.as_ref() {
                            act.dispatch_widget(&(), false, Some(control), window, cx);
                        }
                        control.stop_propagation();
                    })
                    .child(
                        text(action_label.clone())
                            .medium()
                            .size(12.5)
                            .color(theme.text),
                    ),
            );
        }

        if self.on_dismiss.is_some() || self.on_dismiss_cb.is_some() {
            let dismiss_action = self.on_dismiss.clone();
            let dismiss_cb = self.on_dismiss_cb.clone();
            card = card.child(
                div()
                    .tab_stop()
                    .w(24.0)
                    .h(24.0)
                    .flex_shrink(0.0)
                    .items_center()
                    .justify_center()
                    .rounded(6.0)
                    .bg(Color::TRANSPARENT)
                    .hover_bg(theme.hover)
                    .cursor(CursorIcon::Pointer)
                    .accessibility(Accessibility::new(AccessibilityRole::Button).label("Dismiss"))
                    .on_raw_click(move |ev, control, window, cx| {
                        if ev.button != PointerButton::Left {
                            return;
                        }
                        if let Some(act) = dismiss_action.as_ref() {
                            act.dispatch_widget(&(), false, Some(control), window, cx);
                        }
                        if let Some(cb) = dismiss_cb.as_ref()
                            && let Ok(mut f) = cb.try_borrow_mut()
                        {
                            f(window, cx);
                        }
                        control.stop_propagation();
                    })
                    .child(text("×").size(15.0).color(theme.muted)),
            );
        }

        card.into_any_element()
    }
}

/// Layout state carried by [`Toast`].
pub struct ToastLayoutState {
    inner: AnyElement,
}

impl UiElement for Toast {
    type RequestLayoutState = ToastLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_element(cx);
        let el = inner.request_layout(window, cx);
        (el, ToastLayoutState { inner })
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
    use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
    use crate::runtime::view::{IntoNode, Node, Ui, View};
    use meneau_core::{ClickCount, InputEvent, PointerButton, PointerEvent, Size};

    #[test]
    fn kinds_map_to_roles_live_regions_and_theme_colors() {
        let theme = Theme::dark();
        assert_eq!(ToastKind::Info.role(), AccessibilityRole::Status);
        assert_eq!(ToastKind::Success.role(), AccessibilityRole::Status);
        assert_eq!(ToastKind::Warning.role(), AccessibilityRole::Alert);
        assert_eq!(ToastKind::Error.role(), AccessibilityRole::Alert);

        assert_eq!(ToastKind::Info.live(), AccessibilityLive::Polite);
        assert_eq!(ToastKind::Success.live(), AccessibilityLive::Polite);
        assert_eq!(ToastKind::Warning.live(), AccessibilityLive::Assertive);
        assert_eq!(ToastKind::Error.live(), AccessibilityLive::Assertive);

        assert_eq!(ToastKind::Info.accent_color(theme), theme.accent);
        assert_eq!(ToastKind::Success.accent_color(theme), theme.success);
        assert_eq!(ToastKind::Warning.accent_color(theme), theme.warning);
        assert_eq!(ToastKind::Error.accent_color(theme), theme.error);
    }

    #[test]
    fn toast_renders_semantics_and_invokes_dismiss_action() {
        struct ToastHost {
            dismissed: bool,
        }

        impl View for ToastHost {
            fn view(&self, ui: &Ui<'_, Self>) -> Node {
                let on_dismiss = ui.action(|this, tx| {
                    this.dismissed = true;
                    tx.notify();
                });
                toast("Disk space is running low")
                    .key("disk-warning")
                    .kind(ToastKind::Warning)
                    .title("Storage Warning")
                    .action_label("Clean up")
                    .on_dismiss(on_dismiss)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let host = cx.new_entity(|_| ToastHost { dismissed: false });
        let root = AnyView::from_view(host.clone());
        let mut window = WindowContext::new(Size::new(420.0, 120.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let alert = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Alert)
            .expect("alert node");
        assert_eq!(alert.label.as_deref(), Some("Storage Warning"));
        assert_eq!(
            alert.description.as_deref(),
            Some("Disk space is running low")
        );
        assert_eq!(alert.live, Some(AccessibilityLive::Assertive));

        let dismiss_btn = alert
            .iter()
            .find(|n| n.role == AccessibilityRole::Button && n.label.as_deref() == Some("Dismiss"))
            .expect("dismiss button");
        let click_pos = Point::new(
            dismiss_btn.rect.x + dismiss_btn.rect.width * 0.5,
            dismiss_btn.rect.y + dismiss_btn.rect.height * 0.5,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: Default::default(),
                position: click_pos,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: Default::default(),
                position: click_pos,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        assert!(host.read(&cx).expect("host").dismissed);
    }

    #[test]
    fn toast_action_and_dismiss_buttons_support_keyboard_tab_and_enter_space() {
        use meneau_core::{InputKey, KeyState, Modifiers};

        struct ToastHost {
            acted: bool,
            dismissed: bool,
        }

        impl View for ToastHost {
            fn view(&self, ui: &Ui<'_, Self>) -> Node {
                let on_action = ui.action(|this, tx| {
                    this.acted = true;
                    tx.notify();
                });
                let on_dismiss = ui.action(|this, tx| {
                    this.dismissed = true;
                    tx.notify();
                });
                toast("File deleted")
                    .action_label("Undo")
                    .on_action(on_action)
                    .on_dismiss(on_dismiss)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let host = cx.new_entity(|_| ToastHost {
            acted: false,
            dismissed: false,
        });
        let root = AnyView::from_view(host.clone());
        let mut window = WindowContext::new(Size::new(420.0, 120.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let undo = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Button && n.label.as_deref() == Some("Undo"))
            .expect("undo button");
        let dismiss = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Button && n.label.as_deref() == Some("Dismiss"))
            .expect("dismiss button");
        assert!(undo.focusable);
        assert!(dismiss.focusable);

        // Tab to "Undo", press Enter.
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Tab,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Enter,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert!(host.read(&cx).expect("host").acted);
        assert!(!host.read(&cx).expect("host").dismissed);

        // Tab to "Dismiss", press Space.
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Tab,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Space,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert!(host.read(&cx).expect("host").dismissed);
    }
}
