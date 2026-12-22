//! Weak, mount-scoped updates and restricted input capabilities.

use super::{
    AppContext, ClickEvent, Div, Entity, EntityContext, EventControl, EventEmitter, FocusId,
    ImeUpdate, InteractKey, KeyAction, KeyDownEvent, KeyUpEvent, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PointerCaptureLease, ScrollEvent, Signal, SlotId, SurfaceEvent, TextInputEvent,
    Ui, View, WindowContext, element::ViewMountId,
};
use meneau_core::{DesktopError, FileDropEvent, Rect, Size};
use std::rc::Rc;

/// A rejected action or operation. No user callback runs for an invalid target.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionError {
    /// A handle belonged to a different application.
    #[error("foreign application")]
    ForeignApplication,
    /// The target has been dropped or replaced.
    #[error("stale action target")]
    StaleTarget,
    /// The target is already leased.
    #[error("reentrant entity update")]
    ReentrantUpdate,
    /// The binding no longer belongs to this window's active view tree.
    #[error("action owner is unmounted")]
    Unmounted,
    /// The operation is unavailable for the current event or transaction.
    #[error("invalid transaction phase")]
    InvalidPhase,
    /// The focus handle is unavailable in this window or scope.
    #[error("invalid focus owner")]
    InvalidFocusOwner,
    /// The requested owner differs from the region receiving this press.
    #[error("invalid capture owner")]
    InvalidCaptureOwner,
    /// This lease is no longer active.
    #[error("stale pointer capture")]
    StaleCapture,
}

fn validate(cx: &AppContext, id: SlotId) -> Result<(), ActionError> {
    if id.app_id() != cx.app_id() {
        Err(ActionError::ForeignApplication)
    } else if !cx.is_live(id) {
        Err(ActionError::StaleTarget)
    } else {
        Ok(())
    }
}

struct Input<'a> {
    window: &'a mut WindowContext,
    control: Option<&'a mut EventControl>,
    can_prevent: bool,
    press: Option<(&'a InteractKey, &'a UiAction<SurfaceEvent>)>,
}
impl Input<'_> {
    fn reborrow(&mut self) -> Input<'_> {
        Input {
            window: self.window,
            control: self.control.as_deref_mut(),
            can_prevent: self.can_prevent,
            press: self.press,
        }
    }
}

type Callback<E> =
    dyn Fn(&E, super::TaskScope, Option<Input<'_>>, &mut AppContext) -> Result<(), ActionError>;

/// A reusable typed callback tied to a particular view mount. Cloning the
/// binding neither owns the model nor requires cloning the event.
#[must_use]
pub struct UiAction<E: 'static = ()> {
    pub(super) mount: ViewMountId,
    callback: Rc<Callback<E>>,
}

impl<E> Clone for UiAction<E> {
    fn clone(&self) -> Self {
        Self {
            mount: self.mount,
            callback: self.callback.clone(),
        }
    }
}

impl<V: View> Ui<'_, V> {
    /// Bind an activation to an update of this view.
    pub fn action(&self, f: impl Fn(&mut V, &mut Transaction<'_, V>) + 'static) -> UiAction<()> {
        self.action_with(move |model, (), tx| f(model, tx))
    }
    /// Bind an event to an update of this view.
    pub fn action_with<E: 'static>(
        &self,
        f: impl Fn(&mut V, &E, &mut Transaction<'_, V>) + 'static,
    ) -> UiAction<E> {
        let owner = self.owner.clone();
        UiAction {
            mount: self.mount,
            callback: Rc::new(move |event, scope, input, cx| {
                let target = owner.upgrade(cx).ok_or(ActionError::StaleTarget)?;
                cx.action_batch(|cx| {
                    cx.update_entity(target.id(), |model, entity: &mut EntityContext<'_, V>| {
                        f(
                            model,
                            event,
                            &mut Transaction {
                                scope,
                                entity: entity.reborrow(),
                                input,
                            },
                        )
                    })
                    .ok_or(ActionError::ReentrantUpdate)
                })
            }),
        }
    }
}

impl<E> UiAction<E> {
    fn check(&self, window: &WindowContext, cx: &AppContext) -> Result<(), ActionError> {
        validate(cx, self.mount.owner)?;
        if !window.is_mounted(self.mount) {
            return Err(ActionError::Unmounted);
        }
        Ok(())
    }
    /// Run a callback for a still-mounted view outside input dispatch.
    /// Pointer and keyboard capabilities are unavailable during this update.
    pub fn dispatch(
        &self,
        event: &E,
        window: &WindowContext,
        cx: &mut AppContext,
    ) -> Result<(), ActionError> {
        self.observe(event, window, cx)
    }
    pub(super) fn observe(
        &self,
        event: &E,
        window: &WindowContext,
        cx: &mut AppContext,
    ) -> Result<(), ActionError> {
        self.check(window, cx)?;
        (self.callback)(
            event,
            cx.view_scope(self.mount, window.task_scope()),
            None,
            cx,
        )
    }
    fn dispatch_input(
        &self,
        event: &E,
        can_prevent: bool,
        control: &mut EventControl,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        if let Err(error) = self.input(event, can_prevent, control, window, cx) {
            window.last_action_error = Some((self.mount.owner, error));
        }
    }

    fn input(
        &self,
        event: &E,
        can_prevent: bool,
        control: &mut EventControl,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Result<(), ActionError> {
        self.check(window, cx)?;
        (self.callback)(
            event,
            cx.view_scope(self.mount, window.task_scope()),
            Some(Input {
                window,
                control: Some(control),
                can_prevent,
                press: None,
            }),
            cx,
        )
    }
}

impl UiAction<SurfaceEvent> {
    pub(crate) fn surface_input(
        &self,
        event: &SurfaceEvent,
        key: &InteractKey,
        control: &mut EventControl,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Result<(), ActionError> {
        self.check(window, cx)?;
        let press = matches!(event, SurfaceEvent::PointerDown(_)).then_some((key, self));
        let can_prevent = !control.is_default_prevented()
            && (press.is_some()
                || (control.scroll_pending && matches!(event, SurfaceEvent::Scroll(_)))
                || matches!(event,SurfaceEvent::KeyDown(ev) if window.key_default_pending(ev)));
        let control = (!matches!(
            event,
            SurfaceEvent::CaptureEnded(_) | SurfaceEvent::Accessibility(_)
        ))
        .then_some(control);
        (self.callback)(
            event,
            cx.view_scope(self.mount, window.task_scope()),
            Some(Input {
                window,
                control,
                can_prevent,
                press,
            }),
            cx,
        )
    }
}

/// Scoped update capabilities. Nested updates share the same notification
/// batch. A panic releases leases but does not roll back model mutations.
pub struct Transaction<'a, V: 'static> {
    scope: super::TaskScope,
    entity: EntityContext<'a, V>,
    input: Option<Input<'a>>,
}

impl<V: 'static> Transaction<'_, V> {
    /// The application clock used by the current update.
    pub fn now(&mut self) -> std::time::Instant {
        self.entity.app().now()
    }

    /// Scope of this action's originating view mount.
    pub fn task_scope(&self) -> super::TaskScope {
        self.scope
    }

    /// Start a future that is cancelled when this view leaves the window.
    pub fn spawn_local<T: 'static>(
        &mut self,
        future: impl Future<Output = T> + 'static,
    ) -> super::Task<T> {
        self.entity.app().spawn_local(self.scope, future)
    }

    /// Start cooperative worker computation scoped to this view.
    pub fn spawn_background<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(super::CancellationToken) -> T + Send + 'static,
    ) -> Result<super::Task<T>, super::TaskError> {
        self.entity.app().spawn_background(self.scope, work)
    }

    /// Run periodic updates for this mount's lifetime.
    pub fn interval(
        &mut self,
        period: std::time::Duration,
        run: impl FnMut(&mut AppContext) + 'static,
    ) -> super::Task<()> {
        self.entity.app().interval(self.scope, period, run)
    }

    /// Notify observers and structural readers once for this batch.
    pub fn notify(&mut self) {
        self.entity.notify()
    }
    /// Request another frame without notifying model observers.
    pub fn request_redraw(&mut self) {
        if let Some(i) = self.input.as_ref() {
            i.window.invalidate_interaction(self.entity.app());
        } else {
            self.entity.app().request_redraw();
        }
    }
    /// Set a signal, returning whether its value changed.
    pub fn set<T: PartialEq + Clone + 'static>(
        &mut self,
        signal: &Signal<T>,
        value: T,
    ) -> Result<bool, ActionError> {
        let app = self.entity.app();
        validate(app, signal.id())?;
        Ok(signal.set(value, app))
    }
    /// Update another live model. A recursive lease fails immediately.
    pub fn update<T: 'static, R>(
        &mut self,
        entity: &Entity<T>,
        f: impl FnOnce(&mut T, &mut Transaction<'_, T>) -> R,
    ) -> Result<R, ActionError> {
        let app = self.entity.app();
        validate(app, entity.id())?;
        app.update_entity(entity.id(), |model, cx| {
            f(
                model,
                &mut Transaction {
                    scope: self.scope,
                    entity: cx.reborrow(),
                    input: self.input.as_mut().map(Input::reborrow),
                },
            )
        })
        .ok_or(ActionError::ReentrantUpdate)
    }
    /// Queue a typed event for ordered delivery after the outermost update.
    pub fn emit<E: 'static>(&mut self, event: E)
    where
        V: EventEmitter<E>,
    {
        self.entity.emit(event)
    }
    /// Borrow an application global.
    pub fn global<G: 'static>(&self) -> Option<&G> {
        self.entity.global()
    }
    /// Borrow another live model without leasing it mutably.
    pub fn read<T: 'static>(&self, entity: &Entity<T>) -> Option<&T> {
        entity.read(self.entity.app_ref())
    }
    /// Scoped entity context sharing this transaction's notification batch.
    pub fn entity_context(&mut self) -> EntityContext<'_, V> {
        self.entity.reborrow()
    }
    /// Updates the application theme inside this transaction.
    pub fn set_theme(&mut self, theme: meneau_theme::Theme) {
        self.entity.app().set_global(theme);
    }
    /// Updates the application text scale inside this transaction.
    pub fn set_text_scale(&mut self, scale: f32) {
        self.entity.app().set_text_scale(scale);
    }
    /// Currently focused handle in the active window, if inside an input phase.
    pub fn focused(&self) -> Option<FocusId> {
        self.input.as_ref().and_then(|i| i.window.focused())
    }
    /// Returns whether `id` currently owns keyboard focus in the active window.
    pub fn is_focused(&self, id: FocusId) -> bool {
        self.input.as_ref().is_some_and(|i| i.window.is_focused(id))
    }
    /// Logical viewport size of the active window, if inside an input phase.
    pub fn viewport(&self) -> Option<Size> {
        self.input.as_ref().map(|i| i.window.viewport())
    }
    /// Returns whether the pointer currently rests inside `rect`.
    pub fn is_hovered(&self, rect: Rect) -> bool {
        self.input
            .as_ref()
            .is_some_and(|i| i.window.is_hovered(rect))
    }
    /// Reads UTF-8 text from the active window's clipboard during an input phase.
    pub fn read_clipboard_text(&mut self) -> Result<Option<String>, ActionError> {
        Ok(self.window()?.read_clipboard_text())
    }
    /// Like read_clipboard_text, preserving platform errors separately from phase errors.
    pub fn read_clipboard_text_result(
        &mut self,
    ) -> Result<Result<Option<String>, DesktopError>, ActionError> {
        Ok(self.window()?.read_clipboard_text_result())
    }
    /// Writes UTF-8 text to the active window's clipboard during an input phase.
    pub fn write_clipboard_text(
        &mut self,
        text: &str,
    ) -> Result<Result<(), DesktopError>, ActionError> {
        Ok(self.window()?.write_clipboard_text_result(text))
    }
    /// Requests keyboard focus for `id`, including controls mounting on the next frame.
    /// Known disabled or out-of-scope targets fail immediately. A missing
    /// target gets one frame to mount. Check WindowContext::take_last_action_error
    /// for InvalidFocusOwner if reconciliation rejects the latest request.
    pub fn request_focus(&mut self, id: FocusId) -> Result<(), ActionError> {
        let owner = self.entity.entity_id();
        self.window()?.request_action_focus(owner, id)?;
        self.request_redraw();
        Ok(())
    }
    fn control(&mut self) -> Result<&mut EventControl, ActionError> {
        self.input
            .as_mut()
            .and_then(|i| i.control.as_deref_mut())
            .ok_or(ActionError::InvalidPhase)
    }
    fn window(&mut self) -> Result<&mut WindowContext, ActionError> {
        self.input
            .as_mut()
            .map(|i| &mut *i.window)
            .ok_or(ActionError::InvalidPhase)
    }
    /// Stop propagation of the current input event.
    pub fn stop_propagation(&mut self) -> Result<(), ActionError> {
        self.control()?.stop_propagation();
        Ok(())
    }
    /// Suppress pointer-down focus, ancestor scrolling, or pending key defaults.
    /// Text, IME, file drops and resolved actions are notifications with no
    /// subsequent default. Use stop_propagation to stop their bubble phase.
    pub fn prevent_default(&mut self) -> Result<(), ActionError> {
        if !self.input.as_ref().is_some_and(|i| i.can_prevent) {
            return Err(ActionError::InvalidPhase);
        }
        self.control()?.prevent_default();
        Ok(())
    }
    /// Focus an active handle within the current window scope.
    pub fn focus(&mut self, id: FocusId) -> Result<(), ActionError> {
        let window = self.window()?;
        if !window.valid_focus(id) {
            return Err(ActionError::InvalidFocusOwner);
        }
        window.focus(id);
        if !window.is_focused(id) {
            return Err(ActionError::InvalidFocusOwner);
        }
        self.request_redraw();
        Ok(())
    }
    /// Clear keyboard focus within the active scope.
    pub fn blur(&mut self) -> Result<(), ActionError> {
        self.window()?.blur();
        self.request_redraw();
        Ok(())
    }
    /// Capture this press for the region that received it.
    pub fn capture_pointer(
        &mut self,
        owner: InteractKey,
    ) -> Result<PointerCaptureLease, ActionError> {
        let input = self.input.as_mut().ok_or(ActionError::InvalidPhase)?;
        let (key, action) = input.press.ok_or(ActionError::InvalidPhase)?;
        if key != &owner {
            return Err(ActionError::InvalidCaptureOwner);
        }
        Ok(input.window.capture_surface(action.clone(), owner))
    }
    /// Release this window's active capture only if its lease still matches.
    pub fn release_pointer_capture(
        &mut self,
        lease: PointerCaptureLease,
    ) -> Result<(), ActionError> {
        self.window()?
            .release_capture(lease)
            .then_some(())
            .ok_or(ActionError::StaleCapture)
    }
}

impl WindowContext {
    /// Take the target and error from the most recent failed Div action.
    /// Successful actions and subsequent frames leave this diagnostic intact.
    pub fn take_last_action_error(&mut self) -> Option<(SlotId, ActionError)> {
        self.last_action_error.take()
    }
}

impl Div {
    /// Handles custom accessibility requests. Set editable for SetValue support.
    /// Successful dispatch counts as handled. Focus and click use their normal routes.
    pub fn on_accessibility_action(
        self,
        editable: bool,
        action: UiAction<meneau_core::A11yActionKind>,
    ) -> Self {
        self.on_raw_accessibility_action(editable, move |kind, w, cx| {
            match action.input(kind, false, &mut EventControl::default(), w, cx) {
                Ok(()) => true,
                Err(error) => {
                    w.last_action_error = Some((action.mount.owner, error));
                    false
                }
            }
        })
    }
    /// Bind primary pointer or semantic activation to a model action.
    pub fn on_activate(self, action: UiAction<()>) -> Self {
        self.on_raw_click(move |event, control, window, cx| {
            if event.button != meneau_core::PointerButton::Left {
                return;
            }
            action.dispatch_input(&(), false, control, window, cx);
        })
    }
    /// Bind a click event to a model action.
    pub fn on_click(self, action: UiAction<ClickEvent>) -> Self {
        self.on_raw_click(move |event, control, window, cx| {
            action.dispatch_input(event, false, control, window, cx);
        })
    }
    /// Bind a bubble-phase pointer press to a model action.
    pub fn on_mouse_down(self, action: UiAction<MouseDownEvent>) -> Self {
        self.on_raw_mouse_down(move |event, control, window, cx| {
            action.dispatch_input(event, true, control, window, cx);
        })
    }
    /// Bind a capture-phase pointer press to a model action.
    pub fn on_mouse_down_capture(self, action: UiAction<MouseDownEvent>) -> Self {
        self.on_raw_mouse_down_capture(move |event, control, window, cx| {
            action.dispatch_input(event, true, control, window, cx);
        })
    }
    /// Bind a bubble-phase pointer motion event to a model action.
    pub fn on_mouse_move(self, action: UiAction<MouseMoveEvent>) -> Self {
        self.on_raw_mouse_move(move |event, control, window, cx| {
            action.dispatch_input(event, false, control, window, cx);
        })
    }
    /// Bind a bubble-phase pointer release to a model action.
    pub fn on_mouse_up(self, action: UiAction<MouseUpEvent>) -> Self {
        self.on_raw_mouse_up(move |event, control, window, cx| {
            action.dispatch_input(event, false, control, window, cx);
        })
    }
    /// Bind a scroll wheel or trackpad gesture to a model action.
    pub fn on_scroll(self, action: UiAction<ScrollEvent>) -> Self {
        self.on_raw_scroll(move |event, control, window, cx| {
            action.dispatch_input(
                event,
                control.scroll_pending && !control.is_default_prevented(),
                control,
                window,
                cx,
            );
        })
    }
    /// Bind a bubble-phase key press to a model action.
    pub fn on_key_down(self, action: UiAction<KeyDownEvent>) -> Self {
        self.on_raw_key_down(move |event, control, window, cx| {
            let pending = !control.is_default_prevented() && window.key_default_pending(event);
            action.dispatch_input(event, pending, control, window, cx);
        })
    }
    /// Bind a capture-phase key press before keybinding resolution.
    pub fn on_key_down_capture(self, action: UiAction<KeyDownEvent>) -> Self {
        self.on_raw_key_down_capture(move |event, control, window, cx| {
            action.dispatch_input(event, true, control, window, cx);
        })
    }
    /// Bind a bubble-phase key release to a model action.
    pub fn on_key_up(self, action: UiAction<KeyUpEvent>) -> Self {
        self.on_raw_key_up(move |event, control, window, cx| {
            action.dispatch_input(event, false, control, window, cx);
        })
    }
    /// Bind committed keyboard text input along the focus chain.
    pub fn on_text_input(self, action: UiAction<TextInputEvent>) -> Self {
        self.on_raw_text_input(move |event, control, window, cx| {
            action.dispatch_input(event, false, control, window, cx);
        })
    }
    /// Bind IME composition updates along the focus chain.
    pub fn on_ime(self, action: UiAction<ImeUpdate>) -> Self {
        self.on_raw_ime(move |event, control, window, cx| {
            action.dispatch_input(event, false, control, window, cx);
        })
    }
    /// Bind file drop events along the pointer or focus chain.
    pub fn on_file_drop(self, action: UiAction<FileDropEvent>) -> Self {
        self.on_raw_file_drop(move |event, control, window, cx| {
            action.dispatch_input(event, false, control, window, cx);
        })
    }
    /// Bind a typed [`KeyAction`] bubbling through this element.
    pub fn on_action<A: KeyAction>(self, action: UiAction<A>) -> Self {
        self.on_raw_action::<A>(move |typed, control, window, cx| {
            action.dispatch_input(typed, false, control, window, cx);
        })
    }
}
