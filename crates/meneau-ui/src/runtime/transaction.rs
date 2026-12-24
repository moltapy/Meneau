//! Weak, mount-scoped updates and restricted input capabilities.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use meneau_core::desktop::{
    DesktopDialogRequest, DesktopDialogResponse, DialogRequestId, FileDialogRequest, MessageChoice,
    MessageDialogRequest, Pick,
};
use meneau_core::{
    ClipboardContent, DesktopError, FileDropEvent, ImageData, Rect, Size, TextDirection,
};
use meneau_theme::Theme;

use crate::motion::animation::{Animatable, MotionPreference};
use crate::motion::spec::{AnimationSpec, SpringConfig};

use super::animation::AnimationId;
use super::desktop::{DesktopWindowCommand, map_confirm_outcome, normalize_confirm_request};
use super::element::{LocalFileDropEvent, ViewMountId};
use super::{
    AppContext, AppWakeHandle, CaptureEndReason, ClickEvent, Div, Entity, EntityContext,
    EventControl, EventEmitter, FocusId, ImeUpdate, InteractKey, KeyAction, KeyDownEvent,
    KeyUpEvent, Memo, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PointerCaptureLease,
    ReadSignal, ScrollEvent, SharedString, Signal, SlotId, SurfaceEvent, Task, TaskError,
    TaskScope, TextInputEvent, Ui, View, WeakEntity, WindowContext, WindowScope,
};

#[allow(unused_imports)]
use DialogRequestId as _;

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

#[derive(Clone, Copy)]
enum PressCapability<'a> {
    Div,
    Surface(&'a InteractKey, &'a UiAction<SurfaceEvent>),
}

struct Input<'a> {
    window: &'a mut WindowContext,
    control: Option<&'a mut EventControl>,
    can_prevent: bool,
    press: Option<PressCapability<'a>>,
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
    dyn Fn(&E, TaskScope, Option<Input<'_>>, &mut AppContext) -> Result<(), ActionError>;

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
        window.sync_window_env(cx);
        (self.callback)(
            event,
            cx.view_scope(self.mount, window.task_scope()),
            None,
            cx,
        )
    }
    pub(crate) fn invoke_scoped(
        &self,
        event: &E,
        window_scope: Option<WindowScope>,
        cx: &mut AppContext,
    ) -> Result<(), ActionError> {
        validate(cx, self.mount.owner)?;
        if !cx.is_mount_active(self.mount) {
            return Err(ActionError::Unmounted);
        }
        if let Some(ws) = window_scope
            && !cx.valid_scope(TaskScope::Window(ws))
        {
            return Err(ActionError::Unmounted);
        }
        let scope = cx.view_scope(self.mount, window_scope.map(TaskScope::Window));
        if !cx.valid_scope(scope) {
            return Err(ActionError::Unmounted);
        }
        (self.callback)(event, scope, None, cx)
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
    fn dispatch_press(
        &self,
        event: &E,
        control: &mut EventControl,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        let res = self.check(window, cx).and_then(|()| {
            window.sync_window_env(cx);
            (self.callback)(
                event,
                cx.view_scope(self.mount, window.task_scope()),
                Some(Input {
                    window,
                    control: Some(control),
                    can_prevent: true,
                    press: Some(PressCapability::Div),
                }),
                cx,
            )
        });
        if let Err(error) = res {
            window.last_action_error = Some((self.mount.owner, error));
        }
    }
    pub(crate) fn dispatch_captured(
        &self,
        event: &E,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        let mut control = EventControl::default();
        if let Err(error) = self.input(event, false, &mut control, window, cx) {
            window.last_action_error = Some((self.mount.owner, error));
        }
    }
    fn dispatch_capture_end(&self, event: &E, window: &mut WindowContext, cx: &mut AppContext) {
        let res = self.check(window, cx).and_then(|()| {
            window.sync_window_env(cx);
            (self.callback)(
                event,
                cx.view_scope(self.mount, window.task_scope()),
                Some(Input {
                    window,
                    control: None,
                    can_prevent: false,
                    press: None,
                }),
                cx,
            )
        });
        if let Err(error) = res
            && !matches!(error, ActionError::Unmounted | ActionError::StaleTarget)
        {
            window.last_action_error = Some((self.mount.owner, error));
        }
    }

    pub(crate) fn dispatch_widget(
        &self,
        event: &E,
        can_prevent: bool,
        control: Option<&mut EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        let res = self.check(window, cx).and_then(|()| {
            window.sync_window_env(cx);
            (self.callback)(
                event,
                cx.view_scope(self.mount, window.task_scope()),
                Some(Input {
                    window,
                    control,
                    can_prevent,
                    press: None,
                }),
                cx,
            )
        });
        if let Err(error) = res {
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
        window.sync_window_env(cx);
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
        window.sync_window_env(cx);
        let press = matches!(event, SurfaceEvent::PointerDown(_))
            .then_some(PressCapability::Surface(key, self));
        let can_prevent = !control.is_default_prevented()
            && (press.is_some()
                || (control.scroll_pending && matches!(event, SurfaceEvent::Scroll(_)))
                || matches!(event, SurfaceEvent::KeyDown(ev) if window.key_default_pending(ev)));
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
    scope: TaskScope,
    entity: EntityContext<'a, V>,
    input: Option<Input<'a>>,
}

impl<V: 'static> Transaction<'_, V> {
    fn window_scope(&self) -> Option<WindowScope> {
        match self.scope {
            TaskScope::Window(w) => Some(w),
            TaskScope::View(v) => v.window(),
            TaskScope::App => self.input.as_ref().and_then(|i| i.window.window_scope()),
        }
    }

    /// Returns a weak handle to the entity currently being updated.
    pub fn weak_self(&self) -> Option<WeakEntity<V>> {
        self.entity.weak_entity()
    }

    /// Clones the current value of `signal` (recording a tracked read if active).
    pub fn get<T: Clone + 'static>(&self, signal: &Signal<T>) -> Option<T> {
        signal.get(self.entity.app_ref())
    }

    /// Clones the current value of a read-only `signal`.
    pub fn read_signal<T: Clone + 'static>(&self, signal: &ReadSignal<T>) -> Option<T> {
        signal.get(self.entity.app_ref())
    }

    /// Reads the cached derived output of `memo`.
    pub fn memo<T: Clone + PartialEq + 'static>(&self, memo: &Memo<T>) -> Option<T> {
        memo.get(self.entity.app_ref())
    }

    /// Allocates a new strong [`Entity<T>`] in this application.
    pub fn new_entity<T: 'static>(
        &mut self,
        build: impl FnOnce(&mut EntityContext<'_, T>) -> T,
    ) -> Entity<T> {
        self.entity.new_entity(build)
    }

    /// Allocates a new fine-grained [`Signal<T>`] in this application.
    pub fn signal<T: 'static>(&mut self, initial: T) -> Signal<T> {
        self.entity.signal(initial)
    }

    /// Creates a derived [`Memo<T>`] in this application.
    pub fn new_memo<T: Clone + PartialEq + 'static>(
        &mut self,
        compute: impl FnMut(&AppContext) -> T + 'static,
    ) -> Memo<T> {
        self.entity.memo(compute)
    }

    /// Mutates a [`Signal<T>`] in place via a cloned working copy, committing
    /// and notifying dependents only if the value changed by `PartialEq`.
    pub fn update_signal<T: Clone + PartialEq + 'static>(
        &mut self,
        signal: &Signal<T>,
        f: impl FnOnce(&mut T),
    ) -> Result<bool, ActionError> {
        let app = self.entity.app();
        validate(app, signal.id())?;
        Ok(signal.update(app, f))
    }

    /// Returns the active global [`Theme`].
    pub fn theme(&self) -> Theme {
        self.entity.theme()
    }

    /// Returns the global typography scale multiplier (`0.8..=1.6`).
    pub fn text_scale(&self) -> f32 {
        self.entity.app_ref().text_scale()
    }

    /// Returns the application's active BCP-47 locale tag.
    pub fn locale(&self) -> SharedString {
        self.entity.app_ref().locale()
    }

    /// Updates the application's active BCP-47 locale tag and schedules a redraw if changed.
    pub fn set_locale(&mut self, locale: impl Into<SharedString>) {
        self.entity.app().set_locale(locale);
    }

    /// Returns the application's primary [`TextDirection`].
    pub fn text_direction(&self) -> TextDirection {
        self.entity.app_ref().text_direction()
    }

    /// Updates the application's primary [`TextDirection`] and schedules a redraw if changed.
    pub fn set_text_direction(&mut self, direction: TextDirection) {
        self.entity.app().set_text_direction(direction);
    }

    /// Returns the active window's DPI scale factor, when available via input dispatch or [`WindowScope`].
    pub fn scale_factor(&self) -> Option<f32> {
        self.input
            .as_ref()
            .map(|i| i.window.scale_factor())
            .or_else(|| {
                self.window_scope()
                    .and_then(|ws| self.entity.app_ref().window_scale_factor(ws))
            })
    }

    /// Replaces an application global singleton and schedules a redraw.
    pub fn set_global<G: 'static>(&mut self, value: G) {
        self.entity.set_global(value);
    }

    /// Mutates an existing application global singleton and schedules a redraw.
    pub fn update_global<G: 'static, R>(&mut self, f: impl FnOnce(&mut G) -> R) -> Option<R> {
        self.entity.app().update_global(f)
    }

    /// Returns a thread-safe non-owning [`AppWakeHandle`] for posting background results.
    pub fn wake_handle(&self) -> AppWakeHandle {
        self.entity.app_ref().wake_handle()
    }

    /// Returns the application's current [`MotionPreference`].
    pub fn motion_preference(&self) -> MotionPreference {
        self.entity.app_ref().motion_preference()
    }

    /// The application clock used by the current update.
    pub fn now(&mut self) -> std::time::Instant {
        self.entity.app().now()
    }

    /// Scope of this action's originating view mount.
    pub fn task_scope(&self) -> TaskScope {
        self.scope
    }

    /// Start a future that is cancelled when this view leaves the window.
    pub fn spawn_local<T: 'static>(
        &mut self,
        future: impl Future<Output = T> + 'static,
    ) -> Task<T> {
        self.entity.app().spawn_local(self.scope, future)
    }

    /// Start cooperative worker computation scoped to this view.
    pub fn spawn_background<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(super::CancellationToken) -> T + Send + 'static,
    ) -> Result<Task<T>, TaskError> {
        self.entity.app().spawn_background(self.scope, work)
    }

    /// Run periodic updates for this mount's lifetime.
    pub fn interval(
        &mut self,
        period: Duration,
        run: impl FnMut(&mut AppContext) + 'static,
    ) -> Task<()> {
        self.entity.app().interval(self.scope, period, run)
    }

    /// Transfers ownership of `task` to this view mount's foreground completion
    /// registry and invokes `callback` on the UI thread when `task` resolves.
    ///
    /// - Holds only a [`WeakEntity<V>`] and the originating [`TaskScope`]; no
    ///   mutable borrow of `V` is retained across `await` points.
    /// - Unmounting the view or closing the window cancels `task` and drops
    ///   `callback` immediately without executing it.
    /// - Executes `callback` inside an `action_batch` with no input-phase privileges.
    pub fn on_complete<T: 'static>(
        &mut self,
        task: Task<T>,
        callback: impl FnOnce(&mut V, Result<T, TaskError>, &mut Transaction<'_, V>) + 'static,
    ) -> Result<(), ActionError> {
        let weak_self = self.weak_self().ok_or(ActionError::StaleTarget)?;
        let target_id = weak_self.id();
        let scope = self.scope;
        if !self.entity.app_ref().valid_scope(scope) {
            return Err(ActionError::Unmounted);
        }
        self.entity
            .app()
            .spawn_managed(scope, target_id, async move {
                let outcome = task.await;
                Box::new(move |cx: &mut AppContext| {
                    if !cx.valid_scope(scope) {
                        return;
                    }
                    let Some(target) = weak_self.upgrade(cx) else {
                        return;
                    };
                    cx.action_batch(|cx| {
                        let _ = cx.update_entity(
                            target.id(),
                            |model, entity: &mut EntityContext<'_, V>| {
                                let mut tx = Transaction {
                                    scope,
                                    entity: entity.reborrow(),
                                    input: None,
                                };
                                callback(model, outcome, &mut tx);
                            },
                        );
                    });
                }) as Box<dyn FnOnce(&mut AppContext)>
            });
        Ok(())
    }

    /// Requests an asynchronous native single-file picker parented to this transaction's window.
    pub fn pick_file(&mut self, request: FileDialogRequest) -> Task<Pick<PathBuf>> {
        let win = self.window_scope();
        let scope = self.scope;
        self.entity.app().enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::PickFile(request),
            |resp| match resp {
                DesktopDialogResponse::Path(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Requests an asynchronous native multi-file picker parented to this transaction's window.
    pub fn pick_files(&mut self, request: FileDialogRequest) -> Task<Pick<Vec<PathBuf>>> {
        let win = self.window_scope();
        let scope = self.scope;
        self.entity.app().enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::PickFiles(request),
            |resp| match resp {
                DesktopDialogResponse::Paths(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Requests an asynchronous native folder picker parented to this transaction's window.
    pub fn pick_folder(&mut self, request: FileDialogRequest) -> Task<Pick<PathBuf>> {
        let win = self.window_scope();
        let scope = self.scope;
        self.entity.app().enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::PickFolder(request),
            |resp| match resp {
                DesktopDialogResponse::Path(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Requests an asynchronous native save-file dialog parented to this transaction's window.
    pub fn save_file(&mut self, request: FileDialogRequest) -> Task<Pick<PathBuf>> {
        let win = self.window_scope();
        let scope = self.scope;
        self.entity.app().enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::SaveFile(request),
            |resp| match resp {
                DesktopDialogResponse::Path(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Presents an asynchronous native message dialog parented to this transaction's window.
    pub fn message_dialog(&mut self, request: MessageDialogRequest) -> Task<Pick<MessageChoice>> {
        let win = self.window_scope();
        let scope = self.scope;
        self.entity.app().enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::Message(request),
            |resp| match resp {
                DesktopDialogResponse::Message(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Presents an asynchronous native confirmation dialog parented to this transaction's window.
    ///
    /// Normalizes [`meneau_core::MessageChoices::Ok`] to [`meneau_core::MessageChoices::YesNoCancel`],
    /// mapping `Yes`/`Ok` to `Selected(true)`, `No` to `Selected(false)`, and `Cancel` to `Cancelled`.
    pub fn confirm_dialog(&mut self, request: MessageDialogRequest) -> Task<Pick<bool>> {
        let win = self.window_scope();
        let scope = self.scope;
        let normalized = normalize_confirm_request(request);
        self.entity.app().enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::Message(normalized),
            |resp| match resp {
                DesktopDialogResponse::Message(pick) => map_confirm_outcome(pick),
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Enqueues a native window title update for this transaction's window.
    pub fn set_window_title(&mut self, title: impl Into<String>) -> Result<(), ActionError> {
        let scope = self.scope;
        if !self.entity.app_ref().valid_scope(scope) {
            return Err(ActionError::Unmounted);
        }
        let win = self.window_scope().ok_or(ActionError::InvalidPhase)?;
        if self
            .entity
            .app()
            .enqueue_window_command(win, DesktopWindowCommand::SetTitle(title.into()))
        {
            Ok(())
        } else {
            Err(ActionError::InvalidPhase)
        }
    }

    /// Requests closing this transaction's window through the host's close-interception pipeline
    /// (`AppHandle::request_close` -> `CloseRequest` -> `CloseDecision`).
    pub fn request_close(&mut self) -> Result<(), ActionError> {
        let scope = self.scope;
        if !self.entity.app_ref().valid_scope(scope) {
            return Err(ActionError::Unmounted);
        }
        let win = self.window_scope().ok_or(ActionError::InvalidPhase)?;
        if self
            .entity
            .app()
            .enqueue_window_command(win, DesktopWindowCommand::RequestClose)
        {
            Ok(())
        } else {
            Err(ActionError::InvalidPhase)
        }
    }

    /// Advances keyboard focus to the next focusable element in tree order (wrapping).
    pub fn focus_next(&mut self) -> Result<Option<FocusId>, ActionError> {
        let before = self.focused();
        let next = self.window()?.focus_next();
        if next != before {
            self.request_redraw();
        }
        Ok(next)
    }

    /// Moves keyboard focus to the previous focusable element in tree order (wrapping).
    pub fn focus_previous(&mut self) -> Result<Option<FocusId>, ActionError> {
        let before = self.focused();
        let prev = self.window()?.focus_previous();
        if prev != before {
            self.request_redraw();
        }
        Ok(prev)
    }

    /// Animates `signal` from its current value to `to` over `duration` using [`crate::Easing::Linear`].
    ///
    /// Dropping the returned [`AnimationId`] does **not** cancel the animation.
    pub fn animate<T>(
        &mut self,
        signal: &Signal<T>,
        to: T,
        duration: Duration,
    ) -> Result<AnimationId, ActionError>
    where
        T: Animatable + PartialEq + 'static,
    {
        self.animate_with(signal, to, AnimationSpec::new(duration))
    }

    /// Animates `signal` from its current value to `to` using `spec`.
    ///
    /// Preempts any active animation on `signal` from its current interpolated value.
    /// Dropping the returned [`AnimationId`] does **not** cancel the animation.
    pub fn animate_with<T>(
        &mut self,
        signal: &Signal<T>,
        to: T,
        spec: AnimationSpec,
    ) -> Result<AnimationId, ActionError>
    where
        T: Animatable + PartialEq + 'static,
    {
        let scope = self.scope;
        self.entity
            .app()
            .start_tween_animation(signal, to, spec, scope)
    }

    /// Drives a scalar `signal` toward `target` using physical [`SpringConfig`] dynamics.
    ///
    /// Retargeting an active spring with the same configuration preserves its velocity.
    /// Dropping the returned [`AnimationId`] does **not** cancel the spring.
    pub fn spring(
        &mut self,
        signal: &Signal<f32>,
        target: f32,
        config: SpringConfig,
    ) -> Result<AnimationId, ActionError> {
        let scope = self.scope;
        self.entity
            .app()
            .start_spring_animation(signal, target, config, scope)
    }

    /// Cancels the animation identified by `id` if it is still the active writer,
    /// leaving the signal at its current value.
    pub fn cancel_animation(&mut self, id: AnimationId) -> Result<bool, ActionError> {
        self.entity.app().cancel_animation_by_id(id)
    }

    /// Stops any active animation or spring targeting `signal`, leaving it at its current value.
    pub fn stop_animation<T: 'static>(&mut self, signal: &Signal<T>) -> Result<bool, ActionError> {
        self.entity.app().stop_signal_animation(signal.id())
    }

    /// Returns whether `signal` currently has an active in-flight animation or spring.
    pub fn is_animating<T: 'static>(&self, signal: &Signal<T>) -> bool {
        self.entity.app_ref().is_signal_animating(signal.id())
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
    ///
    /// Inside the nested [`Transaction`]:
    /// - [`Self::weak_self`] points to `entity`.
    /// - [`Self::task_scope`] preserves the outer action's originating view mount.
    /// - Window service parentage remains the outer window.
    /// - Input-phase capabilities are inherited without granting elevated privileges.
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
    pub fn set_theme(&mut self, theme: Theme) {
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
    /// Logical viewport size of the active window, when available via input dispatch or [`WindowScope`].
    pub fn viewport(&self) -> Option<Size> {
        self.input
            .as_ref()
            .map(|i| i.window.viewport())
            .or_else(|| {
                self.window_scope()
                    .and_then(|ws| self.entity.app_ref().window_viewport(ws))
            })
    }
    /// Logical viewport size of the active window (alias for [`Self::viewport`]).
    pub fn viewport_size(&self) -> Option<Size> {
        self.viewport()
    }
    /// Returns whether the pointer currently rests inside `rect`.
    pub fn is_hovered(&self, rect: Rect) -> bool {
        self.input
            .as_ref()
            .is_some_and(|i| i.window.is_hovered(rect))
    }
    fn with_scoped_clipboard<R>(
        &self,
        f: impl FnOnce(&mut dyn meneau_core::Clipboard) -> R,
    ) -> Result<R, ActionError> {
        if !self.entity.app_ref().valid_scope(self.scope) {
            return Err(ActionError::Unmounted);
        }
        let ws = self.window_scope().ok_or(ActionError::InvalidPhase)?;
        let cb = self
            .entity
            .app_ref()
            .window_clipboard(ws)
            .ok_or(ActionError::InvalidPhase)?;
        let mut guard = cb.borrow_mut();
        Ok(f(&mut **guard))
    }
    /// Reads UTF-8 text from the active window's clipboard.
    pub fn read_clipboard_text(&mut self) -> Result<Option<String>, ActionError> {
        if let Some(input) = self.input.as_mut() {
            return Ok(input.window.read_clipboard_text());
        }
        self.with_scoped_clipboard(|cb| cb.read_text())
    }
    /// Like [`Self::read_clipboard_text`], preserving platform errors separately from phase errors.
    pub fn read_clipboard_text_result(
        &mut self,
    ) -> Result<Result<Option<String>, DesktopError>, ActionError> {
        if let Some(input) = self.input.as_mut() {
            return Ok(input.window.read_clipboard_text_result());
        }
        self.with_scoped_clipboard(|cb| cb.read_text_result())
    }
    /// Writes UTF-8 text to the active window's clipboard.
    pub fn write_clipboard_text(
        &mut self,
        text: &str,
    ) -> Result<Result<(), DesktopError>, ActionError> {
        if let Some(input) = self.input.as_mut() {
            return Ok(input.window.write_clipboard_text_result(text));
        }
        self.with_scoped_clipboard(|cb| cb.write_text_result(text))
    }
    /// Reads an RGBA image from the active window's clipboard.
    pub fn read_clipboard_image(
        &mut self,
    ) -> Result<Result<Option<ImageData>, DesktopError>, ActionError> {
        if let Some(input) = self.input.as_mut() {
            return Ok(input.window.read_clipboard_image_result());
        }
        self.with_scoped_clipboard(|cb| cb.read_image_result())
    }
    /// Writes an RGBA image to the active window's clipboard.
    pub fn write_clipboard_image(
        &mut self,
        image: &ImageData,
    ) -> Result<Result<(), DesktopError>, ActionError> {
        if let Some(input) = self.input.as_mut() {
            return Ok(input.window.write_clipboard_image_result(image));
        }
        self.with_scoped_clipboard(|cb| cb.write_image_result(image))
    }
    /// Reads copied file paths from the active window's clipboard.
    pub fn read_clipboard_files(
        &mut self,
    ) -> Result<Result<Vec<PathBuf>, DesktopError>, ActionError> {
        if let Some(input) = self.input.as_mut() {
            return Ok(input.window.read_clipboard_files_result());
        }
        self.with_scoped_clipboard(|cb| cb.read_files_result())
    }
    /// Writes file paths to the active window's clipboard.
    pub fn write_clipboard_files(
        &mut self,
        paths: &[PathBuf],
    ) -> Result<Result<(), DesktopError>, ActionError> {
        if let Some(input) = self.input.as_mut() {
            return Ok(input.window.write_clipboard_files_result(paths));
        }
        self.with_scoped_clipboard(|cb| cb.write_files_result(paths))
    }
    /// Writes a combined text/image payload to the active window's clipboard.
    pub fn write_clipboard_content(
        &mut self,
        content: &ClipboardContent,
    ) -> Result<Result<(), DesktopError>, ActionError> {
        if let Some(input) = self.input.as_mut() {
            return Ok(input.window.write_clipboard_content_result(content));
        }
        self.with_scoped_clipboard(|cb| cb.write_content_result(content))
    }
    /// Clears the active window's clipboard.
    pub fn clear_clipboard(&mut self) -> Result<Result<(), DesktopError>, ActionError> {
        if let Some(input) = self.input.as_mut() {
            return Ok(input.window.clear_clipboard_result());
        }
        self.with_scoped_clipboard(|cb| cb.clear_result())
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
    /// Capture this press for the [`Surface`](crate::runtime::Surface) region that received it.
    pub fn capture_pointer(
        &mut self,
        owner: InteractKey,
    ) -> Result<PointerCaptureLease, ActionError> {
        let input = self.input.as_mut().ok_or(ActionError::InvalidPhase)?;
        let Some(PressCapability::Surface(key, action)) = input.press else {
            return Err(ActionError::InvalidPhase);
        };
        if key != &owner {
            return Err(ActionError::InvalidCaptureOwner);
        }
        Ok(input.window.capture_surface(action.clone(), owner))
    }
    /// Captures pointer motion and button release for the [`Div`] handling the current
    /// [`Div::on_mouse_down`] or [`Div::on_mouse_down_capture`] press.
    ///
    /// - Delivers listener-relative `local_position` and `bounds` (including negative and
    ///   out-of-bounds coordinates) to `on_move` and `on_up`.
    /// - Suppresses synthetic click activation on release.
    /// - Pair with [`Div::on_capture_end`] to observe terminal [`CaptureEndReason`] transitions.
    pub fn capture_drag(
        &mut self,
        on_move: UiAction<MouseMoveEvent>,
        on_up: UiAction<MouseUpEvent>,
    ) -> Result<PointerCaptureLease, ActionError> {
        let app = self.entity.app_ref();
        let input = self.input.as_ref().ok_or(ActionError::InvalidPhase)?;
        if !matches!(input.press, Some(PressCapability::Div)) {
            return Err(ActionError::InvalidPhase);
        }
        let owner_gen = input
            .window
            .active_press_owner()
            .ok_or(ActionError::InvalidPhase)?;
        on_move.check(input.window, app)?;
        on_up.check(input.window, app)?;
        Ok(self.window()?.capture_div(owner_gen, on_move, on_up))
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
    /// Alias for [`Self::release_pointer_capture`].
    pub fn release_capture(&mut self, lease: PointerCaptureLease) -> Result<(), ActionError> {
        self.release_pointer_capture(lease)
    }
    /// Returns whether the active window currently holds a pointer capture lease.
    pub fn has_capture(&self) -> bool {
        self.input
            .as_ref()
            .is_some_and(|i| i.window.has_pointer_capture())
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
            action.dispatch_press(event, control, window, cx);
        })
    }
    /// Bind a capture-phase pointer press to a model action.
    pub fn on_mouse_down_capture(self, action: UiAction<MouseDownEvent>) -> Self {
        self.on_raw_mouse_down_capture(move |event, control, window, cx| {
            action.dispatch_press(event, control, window, cx);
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
    /// Bind a terminal pointer-capture transition callback for drags initiated via
    /// [`Transaction::capture_drag`] on this element.
    pub fn on_capture_end(self, action: UiAction<CaptureEndReason>) -> Self {
        self.on_raw_capture_end(move |reason, window, cx| {
            action.dispatch_capture_end(&reason, window, cx);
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
    /// Bind file drop events with listener-relative geometry along the pointer or focus chain.
    pub fn on_file_drop_local(self, action: UiAction<LocalFileDropEvent>) -> Self {
        self.on_raw_file_drop_local(move |event, control, window, cx| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::spec::Transition;
    use crate::runtime::{
        AnyView, HitRegion, IntoNode, MonospaceEstimateMeasurer, Node, Painter, Surface,
        SurfaceContext, SurfaceError, VirtualClock, div, surface, text,
    };
    use meneau_core::desktop::DialogOutcome;
    use meneau_core::{
        BoxShadow, ClickCount, Color, Corners, FallbackReason, InputEvent, Insets, LinearGradient,
        Point, PointerButton, PointerContact, PointerEvent, PointerId, SceneCommand,
    };
    use std::time::Instant;

    #[test]
    fn nested_transaction_identity_and_context_helpers() {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        struct Flag(u32);

        struct Child {
            seen_self: Option<SlotId>,
            seen_scope: Option<TaskScope>,
        }

        struct Parent {
            child: Entity<Child>,
            counter: Signal<u32>,
            last_memo: Option<u32>,
            global_seen: Option<Flag>,
        }

        impl View for Parent {
            fn view(&self, ui: &Ui<Self>) -> Node {
                let g = ui.global::<Flag>().copied();
                let _ = (ui.weak(), ui.focused(), ui.motion_preference(), g);
                div()
                    .key("btn")
                    .size_full()
                    .on_activate(ui.action(|this, tx| {
                        this.global_seen = tx.global::<Flag>().copied();
                        let _ = tx.update_signal(&this.counter, |n| *n += 5);
                        let derived = tx.new_memo({
                            let c = this.counter.clone();
                            move |cx| c.get(cx).unwrap_or(0) * 2
                        });
                        this.last_memo = tx.memo(&derived);
                        let outer_scope = tx.task_scope();
                        let child = this.child.clone();
                        tx.update(&child, |c, inner_tx| {
                            c.seen_self = inner_tx.weak_self().map(|w| w.id());
                            c.seen_scope = Some(inner_tx.task_scope());
                            // Click phase cannot prevent_default or capture_drag, even in nested tx.
                            assert_eq!(inner_tx.prevent_default(), Err(ActionError::InvalidPhase));
                            assert_eq!(inner_tx.task_scope(), outer_scope);
                            let _ = inner_tx.set_window_title("Nested Title");
                        })
                        .unwrap();
                    }))
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        cx.set_global(Flag(42));
        let win_scope = cx.open_window_scope();
        cx.attach_desktop_window(win_scope);
        let mut w = WindowContext::new(Size::new(200.0, 100.0), 2.0);
        w.bind_scope(win_scope);

        let child = cx.new_entity(|_| Child {
            seen_self: None,
            seen_scope: None,
        });
        let counter = cx.signal(10_u32);
        let parent = cx.new_entity(|_| Parent {
            child: child.clone(),
            counter: counter.clone(),
            last_memo: None,
            global_seen: None,
        });
        let root = AnyView::from_view(parent.clone());
        let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let pos = Point::new(50.0, 50.0);
        w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: pos,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: pos,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );

        let p = parent.read(&cx).unwrap();
        assert_eq!(p.global_seen, Some(Flag(42)));
        assert_eq!(p.last_memo, Some(30));
        let c = child.read(&cx).unwrap();
        assert_eq!(c.seen_self, Some(child.id()));
        assert!(c.seen_scope.is_some());
        assert_eq!(
            cx.take_desktop_commands(win_scope, 4),
            vec![DesktopWindowCommand::SetTitle("Nested Title".into())]
        );
    }

    #[test]
    fn bubble_and_capture_listeners_receive_current_target_local_coordinates() {
        #[derive(Default)]
        struct CoordView {
            log: Vec<(&'static str, Point, Rect)>,
        }

        impl View for CoordView {
            fn view(&self, ui: &Ui<Self>) -> Node {
                div()
                    .size_full()
                    .child(
                        div()
                            .absolute()
                            .inset(Insets::new(Some(50.0), None, None, Some(100.0)))
                            .w(300.0)
                            .h(200.0)
                            .on_mouse_down_capture(ui.action_with(
                                |this, ev: &MouseDownEvent, _| {
                                    this.log
                                        .push(("parent_capture", ev.local_position, ev.bounds));
                                },
                            ))
                            .on_mouse_down(ui.action_with(|this, ev: &MouseDownEvent, _| {
                                this.log
                                    .push(("parent_bubble", ev.local_position, ev.bounds));
                            }))
                            .child(
                                div()
                                    .absolute()
                                    .inset(Insets::new(Some(30.0), None, None, Some(40.0)))
                                    .w(120.0)
                                    .h(60.0)
                                    .on_mouse_down_capture(ui.action_with(
                                        |this, ev: &MouseDownEvent, _| {
                                            this.log.push((
                                                "child_capture",
                                                ev.local_position,
                                                ev.bounds,
                                            ));
                                        },
                                    ))
                                    .on_mouse_down(ui.action_with(
                                        |this, ev: &MouseDownEvent, _| {
                                            this.log.push((
                                                "child_bubble",
                                                ev.local_position,
                                                ev.bounds,
                                            ));
                                        },
                                    ))
                                    .child(
                                        div()
                                            .absolute()
                                            .inset(Insets::new(Some(10.0), None, None, Some(10.0)))
                                            .w(80.0)
                                            .h(30.0)
                                            .on_mouse_down(ui.action_with(
                                                |this, ev: &MouseDownEvent, _| {
                                                    this.log.push((
                                                        "leaf_target",
                                                        ev.local_position,
                                                        ev.bounds,
                                                    ));
                                                },
                                            )),
                                    ),
                            ),
                    )
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let mut w = WindowContext::new(Size::new(600.0, 400.0), 1.0);
        let view = cx.new_entity(|_| CoordView::default());
        let root = AnyView::from_view(view.clone());
        let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: Point::new(167.0, 103.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );

        let log = &view.read(&cx).unwrap().log;
        assert_eq!(
            log,
            &[
                (
                    "parent_capture",
                    Point::new(67.0, 53.0),
                    Rect::new(100.0, 50.0, 300.0, 200.0)
                ),
                (
                    "child_capture",
                    Point::new(27.0, 23.0),
                    Rect::new(140.0, 80.0, 120.0, 60.0)
                ),
                (
                    "leaf_target",
                    Point::new(17.0, 13.0),
                    Rect::new(150.0, 90.0, 80.0, 30.0)
                ),
                (
                    "child_bubble",
                    Point::new(27.0, 23.0),
                    Rect::new(140.0, 80.0, 120.0, 60.0)
                ),
                (
                    "parent_bubble",
                    Point::new(67.0, 53.0),
                    Rect::new(100.0, 50.0, 300.0, 200.0)
                ),
            ]
        );
    }

    #[test]
    fn div_capture_drag_supports_negative_coords_suppresses_click_and_emits_capture_end_once() {
        #[derive(Default)]
        struct DragBox {
            moves: Vec<(Point, bool)>,
            ups: Vec<Point>,
            clicks: usize,
            ended: Vec<CaptureEndReason>,
        }

        impl View for DragBox {
            fn view(&self, ui: &Ui<Self>) -> Node {
                let on_move = ui.action_with(|this, ev: &MouseMoveEvent, _| {
                    this.moves.push((ev.local_position, ev.is_inside()));
                });
                let on_up = ui.action_with(|this, ev: &MouseUpEvent, _| {
                    this.ups.push(ev.local_position);
                });
                div()
                    .size_full()
                    .child(
                        div()
                            .key("drag")
                            .absolute()
                            .inset(Insets::new(Some(50.0), None, None, Some(100.0)))
                            .w(200.0)
                            .h(100.0)
                            .on_mouse_down(ui.action_with(move |_, _, tx| {
                                let _ = tx.capture_drag(on_move.clone(), on_up.clone()).unwrap();
                            }))
                            .on_click(ui.action_with(|this, _: &ClickEvent, _| {
                                this.clicks += 1;
                            }))
                            .on_capture_end(ui.action_with(
                                |this, reason: &CaptureEndReason, _| {
                                    this.ended.push(*reason);
                                },
                            )),
                    )
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let mut w = WindowContext::new(Size::new(500.0, 400.0), 1.0);
        let view = cx.new_entity(|_| DragBox::default());
        let root = AnyView::from_view(view.clone());
        let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: Point::new(150.0, 80.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        // Move outside to negative coordinates, leave window, then release outside.
        w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Moved {
                pointer_id: PointerId::MOUSE,
                position: Point::new(75.0, 20.0),
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Left {
                pointer_id: PointerId::MOUSE,
            }),
            &mut cx,
        );
        w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: Point::new(75.0, 20.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );

        let state = view.read(&cx).unwrap();
        assert_eq!(state.moves, vec![(Point::new(-25.0, -30.0), false)]);
        assert_eq!(state.ups, vec![Point::new(-25.0, -30.0)]);
        assert_eq!(state.clicks, 0);
        assert_eq!(state.ended, vec![CaptureEndReason::Released]);
    }

    #[test]
    fn surface_region_preserves_unclipped_bounds_for_local_position() {
        struct OverhangingSurface {
            action: UiAction<SurfaceEvent>,
        }
        impl Surface for OverhangingSurface {
            type State = ();
            type Prepared = ();
            fn prepare(&self, _: &mut (), cx: &mut SurfaceContext<'_>) -> Result<(), SurfaceError> {
                // Surface is at (50, 50, 100, 100); region starts at (30, 40) overhanging top-left!
                cx.register_region(
                    HitRegion::new("item", Rect::new(30.0, 40.0, 80.0, 60.0))
                        .on_input(self.action.clone()),
                )
            }
            fn draw(&self, _: &(), _: &mut Painter<'_>) -> Result<(), SurfaceError> {
                Ok(())
            }
        }

        #[derive(Default)]
        struct Host {
            clicks: Vec<(Point, Rect)>,
        }
        impl View for Host {
            fn view(&self, ui: &Ui<Self>) -> Node {
                let action = ui.action_with(|this, ev: &SurfaceEvent, _| {
                    if let SurfaceEvent::Click(c) = ev {
                        this.clicks.push((c.local_position, c.bounds));
                    }
                });
                div()
                    .absolute()
                    .inset(Insets::new(Some(50.0), None, None, Some(50.0)))
                    .w(100.0)
                    .h(100.0)
                    .child(surface("surf", OverhangingSurface { action }).size_full())
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let mut w = WindowContext::new(Size::new(300.0, 300.0), 1.0);
        let host = cx.new_entity(|_| Host::default());
        let root = AnyView::from_view(host.clone());
        let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        // Outside surface (40, 60) -> clipped out of hit testing!
        for ev in [
            PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: Point::new(40.0, 60.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
            PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: Point::new(40.0, 60.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
        ] {
            w.dispatch_input(InputEvent::Pointer(ev), &mut cx);
        }
        assert!(host.read(&cx).unwrap().clicks.is_empty());

        // Inside visible intersection (60, 70) -> local_position relative to unclipped (30, 40)!
        for ev in [
            PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: Point::new(60.0, 70.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
            PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: Point::new(60.0, 70.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
        ] {
            w.dispatch_input(InputEvent::Pointer(ev), &mut cx);
        }
        assert_eq!(
            host.read(&cx).unwrap().clicks,
            vec![(Point::new(30.0, 30.0), Rect::new(30.0, 40.0, 80.0, 60.0))]
        );
    }

    #[test]
    fn on_complete_delivers_dialog_result_and_drops_on_unmount() {
        #[derive(Default)]
        struct PickerView {
            picked: Option<PathBuf>,
            show_child: bool,
        }

        #[derive(Default)]
        struct SubView {
            called: Rc<std::cell::Cell<usize>>,
        }

        impl View for SubView {
            fn view(&self, ui: &Ui<Self>) -> Node {
                div()
                    .key("sub")
                    .w(50.0)
                    .h(50.0)
                    .on_activate(ui.action(|this, tx| {
                        let task = tx.pick_file(FileDialogRequest::new());
                        let counter = this.called.clone();
                        tx.on_complete(task, move |_, _, _| {
                            counter.set(counter.get() + 1);
                        })
                        .unwrap();
                    }))
                    .into_node()
            }
        }

        struct RootView {
            picker: Entity<PickerView>,
            sub: Entity<SubView>,
        }

        impl View for PickerView {
            fn view(&self, ui: &Ui<Self>) -> Node {
                div()
                    .key("open")
                    .w(80.0)
                    .h(40.0)
                    .on_activate(ui.action(|_, tx| {
                        let task = tx.pick_file(FileDialogRequest::new().title("Pick"));
                        tx.on_complete(task, |this, res, tx| {
                            if let Ok(Ok(DialogOutcome::Selected(p))) = res {
                                this.picked = Some(p);
                                tx.notify();
                            }
                        })
                        .unwrap();
                    }))
                    .into_node()
            }
        }

        impl View for RootView {
            fn view(&self, ui: &Ui<Self>) -> Node {
                let show_sub = ui.read(&self.picker).is_some_and(|p| p.show_child);
                div()
                    .size_full()
                    .child(ui.child(&self.picker))
                    .when(show_sub, |d| d.child(ui.child(&self.sub)))
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let win = cx.open_window_scope();
        cx.attach_desktop_window(win);
        let mut w = WindowContext::new(Size::new(200.0, 200.0), 1.0);
        w.bind_scope(win);

        let called = Rc::new(std::cell::Cell::new(0));
        let picker = cx.new_entity(|_| PickerView {
            picked: None,
            show_child: true,
        });
        let sub = cx.new_entity({
            let called = called.clone();
            move |_| SubView { called }
        });
        let root_entity = cx.new_entity(|_| RootView {
            picker: picker.clone(),
            sub: sub.clone(),
        });
        let root = AnyView::from_view(root_entity);
        let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        // Click picker (at y=20)
        for ev in [
            PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: Point::new(20.0, 20.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
            PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: Point::new(20.0, 20.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
        ] {
            w.dispatch_input(InputEvent::Pointer(ev), &mut cx);
        }

        let cmds = cx.take_desktop_commands(win, 4);
        assert_eq!(cmds.len(), 1);
        let id1 = match &cmds[0] {
            DesktopWindowCommand::Dialog { id, .. } => *id,
            other => panic!("expected dialog, got {other:?}"),
        };
        cx.complete_desktop_dialog(
            id1,
            DesktopDialogResponse::Path(Ok(DialogOutcome::Selected(PathBuf::from("doc.md")))),
        )
        .unwrap();
        cx.update_foreground(Instant::now());
        assert_eq!(
            picker.read(&cx).unwrap().picked,
            Some(PathBuf::from("doc.md"))
        );

        // Click SubView (at y=60), then unmount SubView before dialog completes!
        for ev in [
            PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: Point::new(20.0, 60.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
            PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: Point::new(20.0, 60.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
        ] {
            w.dispatch_input(InputEvent::Pointer(ev), &mut cx);
        }
        let cmds2 = cx.take_desktop_commands(win, 4);
        let id2 = match &cmds2[0] {
            DesktopWindowCommand::Dialog { id, .. } => *id,
            other => panic!("expected dialog, got {other:?}"),
        };
        picker.update(&mut cx, |p, ecx| {
            p.show_child = false;
            ecx.notify();
        });
        let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        // Late completion after unmount is discarded cleanly.
        cx.complete_desktop_dialog(
            id2,
            DesktopDialogResponse::Path(Ok(DialogOutcome::Selected(PathBuf::from("late.md")))),
        )
        .unwrap();
        cx.update_foreground(Instant::now());
        assert_eq!(called.get(), 0);
    }

    #[test]
    fn imperative_animation_and_declarative_transition_hit_zero_layout_paint_slots() {
        struct Panel {
            active: bool,
            opacity: Signal<f32>,
        }

        impl View for Panel {
            fn view(&self, ui: &Ui<Self>) -> Node {
                let bg = if self.active {
                    Color::rgb(40, 120, 220)
                } else {
                    Color::rgb(30, 30, 30)
                };
                div()
                    .size_full()
                    .child(div().key("toggle").w(60.0).h(30.0).on_activate(ui.action(
                        |this, tx| {
                            let _ = tx.animate(&this.opacity, 0.5, Duration::from_millis(100));
                        },
                    )))
                    .child(
                        div()
                            .key("box")
                            .w(100.0)
                            .h(40.0)
                            .opacity(self.opacity.clone())
                            .bg(bg)
                            .transition(Transition::new(Duration::from_millis(100)).background())
                            .child(text("Hello")),
                    )
                    .into_node()
            }
        }

        let t0 = Instant::now();
        let clock = VirtualClock::new(t0);
        let mut cx = AppContext::with_clock(clock.clone());
        let mut w = WindowContext::new(Size::new(300.0, 200.0), 1.0);
        let opacity = cx.signal(1.0_f32);
        let panel = cx.new_entity(|_| Panel {
            active: false,
            opacity: opacity.clone(),
        });
        let root = AnyView::from_view(panel.clone());

        let init = w.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        w.acknowledge_frame(&mut cx, init.token);

        // Trigger imperative opacity animation via click (without tx.notify()!).
        for ev in [
            PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: Point::new(10.0, 10.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
            PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: Point::new(10.0, 10.0),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            },
        ] {
            w.dispatch_input(InputEvent::Pointer(ev), &mut cx);
        }

        // Settle the pointer hover change caused by entering (10, 10) at t0 before
        // advancing the animation clock so step1 measures the pure animation tick.
        let post_click = w.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        w.acknowledge_frame(&mut cx, post_click.token);

        clock.advance(Duration::from_millis(50));
        cx.update_foreground(clock.now());
        let step1 = w.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        w.acknowledge_frame(&mut cx, step1.token);
        assert_eq!(step1.report.views_rebuilt, 0);
        assert_eq!(step1.report.nodes_laid_out, 0);
        assert_eq!(step1.report.layout_passes, 0);
        assert_eq!(step1.report.text_lines_shaped, 0);
        assert_eq!(step1.report.full_scene_clones, 0);
        assert!(step1.report.paint_slots_changed > 0);
        assert!(step1.report.fallback.is_none());

        // Trigger declarative background transition by toggling `active` and notifying.
        panel.update(&mut cx, |p, ecx| {
            p.active = true;
            ecx.notify();
        });
        let rebuild_out = w.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        w.acknowledge_frame(&mut cx, rebuild_out.token);
        assert_eq!(rebuild_out.report.views_rebuilt, 1);

        // Next animation tick for the declarative background transition MUST hit PaintSlot fast path!
        clock.advance(Duration::from_millis(50));
        cx.update_foreground(clock.now());
        let tr_step = w.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        w.acknowledge_frame(&mut cx, tr_step.token);
        assert_eq!(tr_step.report.views_rebuilt, 0);
        assert_eq!(tr_step.report.nodes_laid_out, 0);
        assert_eq!(tr_step.report.layout_passes, 0);
        assert!(tr_step.report.paint_slots_changed > 0);
        assert!(tr_step.report.fallback.is_none());
    }

    #[test]
    fn div_gradients_and_layered_shadows_emit_expected_scene_and_invalidation() {
        struct Styled {
            grad: Signal<meneau_core::Gradient>,
        }
        impl View for Styled {
            fn view(&self, _: &Ui<Self>) -> Node {
                let s0 = BoxShadow::new(Color::rgb(10, 0, 0), Point::new(0.0, 2.0), 4.0, 0.0);
                let s1 = BoxShadow::new(Color::rgb(0, 20, 0), Point::new(0.0, 8.0), 16.0, 0.0);
                div()
                    .w(120.0)
                    .h(60.0)
                    .rounded_corners(Corners::new(8.0, 8.0, 0.0, 0.0))
                    .shadow(s0)
                    .add_shadow(s1)
                    .bg(Color::WHITE)
                    .bg_gradient_signal(self.grad.clone())
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let mut w = WindowContext::new(Size::new(200.0, 200.0), 1.0);
        let g1 = meneau_core::Gradient::from(
            LinearGradient::new(Point::ZERO, Point::new(1.0, 0.0))
                .with_stop(0.0, Color::rgb(255, 0, 0))
                .with_stop(1.0, Color::rgb(0, 0, 255)),
        );
        let grad = cx.signal(g1);
        let entity = cx.new_entity(|_| Styled { grad: grad.clone() });
        let root = AnyView::from_view(entity);

        let out1 = w.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        w.acknowledge_frame(&mut cx, out1.token);
        let cmds = out1.scene.commands();
        // Reverse CSS shadow painting: s1 (green=20) painted first, then s0 (red=10) on top!
        let shadow_colors: Vec<Color> = cmds
            .iter()
            .filter_map(|c| match c {
                SceneCommand::ShadowRect { color, .. } => Some(*color),
                _ => None,
            })
            .collect();
        assert_eq!(
            shadow_colors,
            vec![Color::rgb(0, 20, 0), Color::rgb(10, 0, 0)]
        );
        // Non-uniform rounded gradient uses PushRoundedClip + zero-radius GradientRect + PopClip.
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCommand::PushRoundedClip { .. }))
        );
        assert!(cmds.iter().any(|c| matches!(
            c,
            SceneCommand::GradientRect {
                radius: [0.0, 0.0],
                ..
            }
        )));

        // Updating ReadSignal<Gradient> falls back cleanly with UnsupportedBinding.
        grad.set(
            meneau_core::Gradient::from(
                LinearGradient::new(Point::ZERO, Point::new(0.0, 1.0))
                    .with_stop(0.0, Color::rgb(0, 255, 0))
                    .with_stop(1.0, Color::rgb(255, 255, 0)),
            ),
            &mut cx,
        );
        let out2 = w.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        w.acknowledge_frame(&mut cx, out2.token);
        assert_eq!(
            out2.report.fallback,
            Some(FallbackReason::UnsupportedBinding)
        );
    }
}
