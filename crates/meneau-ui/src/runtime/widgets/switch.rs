//! Interactive two-state toggle [`Switch`] built on [`UiElement`], [`Div`](crate::runtime::Div),
//! and [`Theme`](meneau_theme::Theme).
//!
//! Features:
//! - Pill track and circular thumb styled from theme tokens
//! - [`AccessibilityRole::Switch`] semantics with explicit `checked` and `disabled` state
//! - Pointer click and keyboard (`Space`/`Enter`) activation via [`UiAction`] or closure

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    Accessibility, AccessibilityRole, CursorIcon, Element, InputKey, LayoutNode, PointerButton,
    Rect, Scene,
};

use crate::runtime::element::{
    AnyElement, FocusId, InteractKey, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div,
    text,
};
use crate::runtime::store::{AppContext, SharedString};
use crate::runtime::transaction::UiAction;

type SwitchChangeCallback = Rc<RefCell<dyn FnMut(bool, &mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum SwitchChangeHandler {
    Legacy(SwitchChangeCallback),
    Action(UiAction<bool>),
}

impl SwitchChangeHandler {
    fn invoke(
        &self,
        checked: bool,
        control: Option<&mut crate::runtime::element::EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(checked, window, cx);
                }
            }
            Self::Action(action) => {
                action.dispatch_widget(&checked, false, control, window, cx);
            }
        }
    }
}

/// Creates a theme-aware two-state [`Switch`] with `label` and `checked` state.
pub fn switch(label: impl Into<SharedString>, checked: bool) -> Switch {
    Switch::new(label, checked)
}

/// Interactive two-state toggle switch element (`UiElement`).
#[must_use]
pub struct Switch {
    key: Option<InteractKey>,
    label: SharedString,
    description: Option<SharedString>,
    checked: bool,
    disabled: bool,
    focus_id: Option<FocusId>,
    on_toggle: Option<UiAction<()>>,
    on_change: Option<SwitchChangeHandler>,
}

impl Switch {
    /// Creates a switch with `label` and `checked` state.
    pub fn new(label: impl Into<SharedString>, checked: bool) -> Self {
        Self {
            key: None,
            label: label.into(),
            description: None,
            checked,
            disabled: false,
            focus_id: None,
            on_toggle: None,
            on_change: None,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets an optional accessible description.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Disables user interaction and keyboard focus.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Binds an explicit [`FocusId`] to this switch.
    pub fn track_focus(mut self, focus_id: FocusId) -> Self {
        self.focus_id = Some(focus_id);
        self
    }

    /// Registers a [`UiAction`] invoked when the user toggles the switch.
    pub fn on_toggle(mut self, action: UiAction<()>) -> Self {
        self.on_toggle = Some(action);
        self
    }

    /// Registers an inline callback invoked with the toggled value (`!checked`).
    pub fn on_change(
        mut self,
        handler: impl FnMut(bool, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_change = Some(SwitchChangeHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked with the toggled value (`!checked`).
    pub fn on_change_action(mut self, action: UiAction<bool>) -> Self {
        self.on_change = Some(SwitchChangeHandler::Action(action));
        self
    }

    fn build_element(&self, window: &WindowContext, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let focused = !self.disabled && self.focus_id.is_some_and(|fid| window.is_focused(fid));

        let track_bg = if self.disabled {
            theme.border.with_alpha(120)
        } else if self.checked {
            theme.accent
        } else {
            theme.border
        };

        let thumb_bg = if self.disabled {
            theme.muted
        } else if self.checked {
            theme.on_accent
        } else {
            theme.text
        };

        let thumb = div()
            .w(18.0)
            .h(18.0)
            .rounded(9.0)
            .flex_shrink(0.0)
            .bg(thumb_bg);

        let mut track = div()
            .flex_row()
            .items_center()
            .w(40.0)
            .h(22.0)
            .p(2.0)
            .rounded(11.0)
            .flex_shrink(0.0)
            .bg(track_bg)
            .when(self.checked, |d| d.justify_end())
            .when(focused, |d| d.border(1.5, theme.focus))
            .child(thumb);

        if !focused && !self.checked && !self.disabled {
            track = track.border(1.0, theme.border);
        }

        let mut semantic = Accessibility::new(AccessibilityRole::Switch)
            .checked(self.checked)
            .disabled(self.disabled);
        if !self.label.is_empty() {
            semantic = semantic.label(self.label.as_str());
        }
        if let Some(desc) = self.description.as_ref() {
            semantic = semantic.description(desc.as_str());
        }

        let mut root = div()
            .flex_row()
            .items_center()
            .gap(8.0)
            .accessibility(semantic)
            .key_context("Switch");

        if let Some(key) = self.key.clone() {
            root = root.key(key);
        }

        if self.disabled {
            root = root.cursor(CursorIcon::NotAllowed);
        } else {
            root = root.cursor(CursorIcon::Pointer);
            if let Some(fid) = self.focus_id {
                root = root.track_focus(fid);
            } else {
                root = root.tab_stop();
            }

            let next_checked = !self.checked;
            let click_action = self.on_toggle.clone();
            let click_cb = self.on_change.clone();
            let key_action = self.on_toggle.clone();
            let key_cb = self.on_change.clone();

            root = root
                .on_raw_click(move |ev, control, window, cx| {
                    if ev.button != PointerButton::Left {
                        return;
                    }
                    if let Some(action) = click_action.as_ref() {
                        action.dispatch_widget(&(), false, Some(control), window, cx);
                    }
                    if let Some(cb) = click_cb.as_ref() {
                        cb.invoke(next_checked, Some(control), window, cx);
                    }
                    control.stop_propagation();
                })
                .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    if matches!(ev.key, InputKey::Space | InputKey::Enter) {
                        if let Some(action) = key_action.as_ref() {
                            action.dispatch_widget(&(), false, Some(control), window, cx);
                        }
                        if let Some(cb) = key_cb.as_ref() {
                            cb.invoke(next_checked, Some(control), window, cx);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                });
        }

        root = root.child(track);
        if !self.label.is_empty() {
            root = root.child(text(self.label.clone()).size(13.5).color(if self.disabled {
                theme.muted
            } else {
                theme.text
            }));
        }

        root.into_any_element()
    }
}

/// Layout state carried by [`Switch`].
pub struct SwitchLayoutState {
    inner: AnyElement,
}

impl UiElement for Switch {
    type RequestLayoutState = SwitchLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_element(window, cx);
        let el = inner.request_layout(window, cx);
        (el, SwitchLayoutState { inner })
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
    use meneau_core::{InputEvent, KeyState, Modifiers, Size};

    #[test]
    fn switch_renders_role_and_toggles_via_action() {
        struct SwitchHost {
            enabled: bool,
            focus: FocusId,
        }

        impl View for SwitchHost {
            fn view(&self, ui: &Ui<'_, Self>) -> Node {
                let toggle = ui.action(|this, tx| {
                    this.enabled = !this.enabled;
                    tx.notify();
                });
                switch("Auto-save", self.enabled)
                    .key("auto-save")
                    .track_focus(self.focus)
                    .on_toggle(toggle)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let focus = FocusId::new();
        let host = cx.new_entity(|_| SwitchHost {
            enabled: false,
            focus,
        });
        let root = AnyView::from_view(host.clone());
        let mut window = WindowContext::new(Size::new(240.0, 80.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Switch)
            .expect("switch node");
        assert_eq!(node.label.as_deref(), Some("Auto-save"));
        assert_eq!(node.checked, Some(false));
        assert!(!node.disabled);

        window.focus(focus);
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Space,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert!(host.read(&cx).expect("host").enabled);

        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let a11y = window.accessibility().expect("a11y tree");
        let node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Switch)
            .expect("switch node");
        assert_eq!(node.checked, Some(true));
    }

    #[test]
    fn disabled_switch_exposes_disabled_semantics() {
        struct DisabledHost;
        impl View for DisabledHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                switch("Locked", true).disabled(true).into_node()
            }
        }

        let mut cx = AppContext::new();
        let host = cx.new_entity(|_| DisabledHost);
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(240.0, 80.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Switch)
            .expect("switch node");
        assert!(node.disabled);
        assert!(!node.focusable);
        assert_eq!(node.checked, Some(true));
    }

    #[test]
    fn right_click_does_not_toggle_switch() {
        use meneau_core::{ClickCount, Point, PointerEvent};

        struct SwitchHost {
            enabled: bool,
        }
        impl View for SwitchHost {
            fn view(&self, ui: &Ui<'_, Self>) -> Node {
                let toggle = ui.action(|this, tx| {
                    this.enabled = !this.enabled;
                    tx.notify();
                });
                switch("Auto-save", self.enabled)
                    .on_toggle(toggle)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let host = cx.new_entity(|_| SwitchHost { enabled: false });
        let root = AnyView::from_view(host.clone());
        let mut window = WindowContext::new(Size::new(240.0, 80.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let node = window
            .accessibility()
            .expect("a11y")
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Switch)
            .expect("switch node")
            .clone();
        let pt = Point::new(
            node.rect.x + node.rect.width * 0.5,
            node.rect.y + node.rect.height * 0.5,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: Default::default(),
                position: pt,
                button: PointerButton::Right,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: Default::default(),
                position: pt,
                button: PointerButton::Right,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        assert!(!host.read(&cx).expect("host").enabled);
    }
}
