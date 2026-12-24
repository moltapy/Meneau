//! Window-partitioned asynchronous desktop dialog and window-service command queue.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use meneau_core::desktop::{
    DesktopDialogRequest, DesktopDialogResponse, DesktopError, DialogOutcome, DialogRequestId,
    FileDialogRequest, MessageChoice, MessageChoices, MessageDialogRequest, Pick,
};
use meneau_core::{Clipboard, Size};

use super::element::WindowContext;
use super::executor::{Ready, Task, TaskError, TaskScope, WindowScope};
use super::store::AppContext;

/// Maximum queued (unpresented) modal dialog requests per window before returning [`DesktopError::Busy`].
pub(crate) const MAX_QUEUED_DIALOGS_PER_WINDOW: usize = 32;

/// Maximum buffered non-dialog window service commands per window.
const MAX_WINDOW_COMMANDS: usize = 256;

/// Host-facing window and native dialog commands queued by UI transactions.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DesktopWindowCommand {
    /// Present an asynchronous native file or message dialog parented to the window.
    Dialog {
        /// Monotonic application-unique request identifier.
        id: DialogRequestId,
        /// Portable dialog configuration.
        request: DesktopDialogRequest,
    },
    /// Set the native window title.
    SetTitle(String),
    /// Request window closure through the host's close-interception pipeline.
    RequestClose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DialogResponseKind {
    Path,
    Paths,
    Message,
    Unknown,
}

impl DialogResponseKind {
    const fn of_request(request: &DesktopDialogRequest) -> Self {
        match request {
            DesktopDialogRequest::PickFile(_)
            | DesktopDialogRequest::PickFolder(_)
            | DesktopDialogRequest::SaveFile(_) => Self::Path,
            DesktopDialogRequest::PickFiles(_) => Self::Paths,
            DesktopDialogRequest::Message(_) => Self::Message,
            _ => Self::Unknown,
        }
    }

    const fn matches(self, response: &DesktopDialogResponse) -> bool {
        matches!(
            (self, response),
            (Self::Path, DesktopDialogResponse::Path(_))
                | (Self::Paths, DesktopDialogResponse::Paths(_))
                | (Self::Message, DesktopDialogResponse::Message(_))
        )
    }
}

type DialogDeliverFn = Box<dyn FnOnce(Result<DesktopDialogResponse, TaskError>)>;

struct PendingDialog {
    id: DialogRequestId,
    scope: TaskScope,
    request: DesktopDialogRequest,
    expected: DialogResponseKind,
    signal: Arc<Ready>,
    deliver: Option<DialogDeliverFn>,
}

impl PendingDialog {
    fn is_cancelled(&self) -> bool {
        self.signal.cancelled.load(Ordering::Acquire)
    }
}

struct PresentedDialog {
    id: DialogRequestId,
    scope: TaskScope,
    expected: DialogResponseKind,
    signal: Arc<Ready>,
    deliver: Option<DialogDeliverFn>,
}

impl PresentedDialog {
    fn is_cancelled(&self) -> bool {
        self.signal.cancelled.load(Ordering::Acquire)
    }
}

#[derive(Default)]
struct WindowDesktopState {
    commands: VecDeque<DesktopWindowCommand>,
    presented: Option<PresentedDialog>,
    queued_dialogs: VecDeque<PendingDialog>,
}

impl WindowDesktopState {
    fn prune_queued(&mut self, cx: &AppContext) {
        let mut kept = VecDeque::with_capacity(self.queued_dialogs.len());
        while let Some(mut item) = self.queued_dialogs.pop_front() {
            if item.is_cancelled() {
                if let Some(deliver) = item.deliver.take() {
                    deliver(Err(TaskError::Cancelled));
                }
            } else if !cx.valid_scope(item.scope) {
                if let Some(deliver) = item.deliver.take() {
                    deliver(Err(TaskError::ScopeExpired));
                }
            } else {
                kept.push_back(item);
            }
        }
        self.queued_dialogs = kept;
    }
}

pub(crate) struct WindowEnv {
    viewport: Cell<Size>,
    scale_factor: Cell<f32>,
    clipboard: Rc<RefCell<Box<dyn Clipboard>>>,
}

impl WindowEnv {
    pub(crate) fn new(
        viewport: Size,
        scale_factor: f32,
        clipboard: Rc<RefCell<Box<dyn Clipboard>>>,
    ) -> Self {
        Self {
            viewport: Cell::new(viewport),
            scale_factor: Cell::new(scale_factor),
            clipboard,
        }
    }

    pub(crate) fn set_metrics(&self, viewport: Size, scale_factor: f32) {
        self.viewport.set(viewport);
        self.scale_factor.set(scale_factor);
    }

    pub(crate) fn viewport(&self) -> Size {
        self.viewport.get()
    }

    pub(crate) fn scale_factor(&self) -> f32 {
        self.scale_factor.get()
    }

    pub(crate) fn clipboard(&self) -> Rc<RefCell<Box<dyn Clipboard>>> {
        Rc::clone(&self.clipboard)
    }
}

#[derive(Default)]
pub(crate) struct DesktopQueue {
    windows: HashMap<WindowScope, WindowDesktopState>,
    window_envs: HashMap<WindowScope, Rc<WindowEnv>>,
    in_flight_by_id: HashMap<DialogRequestId, WindowScope>,
    next_request_id: u64,
}

impl DesktopQueue {
    fn next_id(&mut self) -> Result<DialogRequestId, DesktopError> {
        let next = self
            .next_request_id
            .checked_add(1)
            .ok_or_else(|| DesktopError::Failed("exhausted dialog request identities".into()))?;
        self.next_request_id = next;
        Ok(DialogRequestId::from_raw(next))
    }

    pub(crate) fn is_attached(&self, window: WindowScope) -> bool {
        self.windows.contains_key(&window)
    }

    pub(crate) fn revoke(&mut self, ends: impl Fn(TaskScope) -> bool) {
        for state in self.windows.values_mut() {
            if let Some(presented) = state.presented.as_mut()
                && ends(presented.scope)
                && let Some(deliver) = presented.deliver.take()
            {
                deliver(Err(TaskError::ScopeExpired));
            }
            let mut kept = VecDeque::with_capacity(state.queued_dialogs.len());
            while let Some(mut item) = state.queued_dialogs.pop_front() {
                if ends(item.scope) {
                    if let Some(deliver) = item.deliver.take() {
                        deliver(Err(TaskError::ScopeExpired));
                    }
                } else {
                    kept.push_back(item);
                }
            }
            state.queued_dialogs = kept;
        }
    }

    pub(crate) fn detach_window(&mut self, window: WindowScope) {
        self.window_envs.remove(&window);
        let Some(mut state) = self.windows.remove(&window) else {
            return;
        };
        if let Some(mut presented) = state.presented.take() {
            self.in_flight_by_id.remove(&presented.id);
            if let Some(deliver) = presented.deliver.take() {
                deliver(Err(TaskError::ScopeExpired));
            }
        }
        while let Some(mut pending) = state.queued_dialogs.pop_front() {
            if let Some(deliver) = pending.deliver.take() {
                deliver(Err(TaskError::ScopeExpired));
            }
        }
    }
}

pub(crate) fn normalize_confirm_request(mut request: MessageDialogRequest) -> MessageDialogRequest {
    if request.choices == MessageChoices::Ok {
        request.choices = MessageChoices::YesNoCancel;
    }
    request
}

pub(crate) fn map_confirm_outcome(pick: Pick<MessageChoice>) -> Pick<bool> {
    match pick {
        Ok(DialogOutcome::Selected(MessageChoice::Yes | MessageChoice::Ok)) => {
            Ok(DialogOutcome::Selected(true))
        }
        Ok(DialogOutcome::Selected(MessageChoice::No)) => Ok(DialogOutcome::Selected(false)),
        Ok(DialogOutcome::Cancelled) => Ok(DialogOutcome::Cancelled),
        Ok(_) => Err(DesktopError::Failed("unsupported message choice".into())),
        Err(err) => Err(err),
    }
}

impl AppContext {
    pub(crate) fn set_window_env(&mut self, window: WindowScope, env: Rc<WindowEnv>) {
        if self.valid_scope(TaskScope::Window(window)) {
            self.desktop.window_envs.insert(window, env);
        }
    }

    pub(crate) fn window_scale_factor(&self, window: WindowScope) -> Option<f32> {
        if !self.valid_scope(TaskScope::Window(window)) {
            return None;
        }
        self.desktop
            .window_envs
            .get(&window)
            .map(|env| env.scale_factor())
    }

    pub(crate) fn window_viewport(&self, window: WindowScope) -> Option<Size> {
        if !self.valid_scope(TaskScope::Window(window)) {
            return None;
        }
        self.desktop
            .window_envs
            .get(&window)
            .map(|env| env.viewport())
    }

    pub(crate) fn window_clipboard(
        &self,
        window: WindowScope,
    ) -> Option<Rc<RefCell<Box<dyn Clipboard>>>> {
        if !self.valid_scope(TaskScope::Window(window)) {
            return None;
        }
        self.desktop
            .window_envs
            .get(&window)
            .map(|env| env.clipboard())
    }

    /// Registers a host-backed desktop window so transactions in `window` can
    /// enqueue native dialog and window-service commands.
    #[doc(hidden)]
    pub fn attach_desktop_window(&mut self, window: WindowScope) {
        if self.valid_scope(TaskScope::Window(window)) {
            self.desktop.windows.entry(window).or_default();
        }
    }

    /// Detaches a desktop window host, failing any pending or in-flight dialog receivers.
    #[doc(hidden)]
    pub fn detach_desktop_window(&mut self, window: WindowScope) {
        self.desktop.detach_window(window);
    }

    /// Returns whether `window` currently has an attached desktop window host.
    #[doc(hidden)]
    pub fn is_desktop_window_attached(&self, window: WindowScope) -> bool {
        self.valid_scope(TaskScope::Window(window)) && self.desktop.is_attached(window)
    }

    /// Drains up to `limit` queued commands for `window`, enforcing at most one
    /// concurrently presented modal dialog per window in FIFO order.
    #[doc(hidden)]
    pub fn take_desktop_commands(
        &mut self,
        window: WindowScope,
        limit: usize,
    ) -> Vec<DesktopWindowCommand> {
        if limit == 0 || !self.valid_scope(TaskScope::Window(window)) {
            return Vec::new();
        }
        // Validate queued entries before mutably borrowing `self.desktop.windows`.
        if self.desktop.windows.contains_key(&window) {
            let mut temp = self.desktop.windows.remove(&window);
            if let Some(state) = temp.as_mut() {
                state.prune_queued(self);
            }
            if let Some(state) = temp {
                self.desktop.windows.insert(window, state);
            }
        }
        let Some(state) = self.desktop.windows.get_mut(&window) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while out.len() < limit {
            if let Some(cmd) = state.commands.pop_front() {
                out.push(cmd);
            } else {
                break;
            }
        }
        if out.len() < limit
            && state.presented.is_none()
            && let Some(pending) = state.queued_dialogs.pop_front()
        {
            let id = pending.id;
            let request = pending.request;
            state.presented = Some(PresentedDialog {
                id,
                scope: pending.scope,
                expected: pending.expected,
                signal: pending.signal,
                deliver: pending.deliver,
            });
            self.desktop.in_flight_by_id.insert(id, window);
            out.push(DesktopWindowCommand::Dialog { id, request });
        }
        out
    }

    /// Completes a previously presented native dialog request and schedules
    /// foreground delivery if the requesting view mount is still alive.
    #[doc(hidden)]
    pub fn complete_desktop_dialog(
        &mut self,
        id: DialogRequestId,
        response: DesktopDialogResponse,
    ) -> Result<(), DesktopError> {
        let Some(window) = self.desktop.in_flight_by_id.remove(&id) else {
            return Err(DesktopError::Failed(format!(
                "unknown or expired dialog request {}",
                id.get()
            )));
        };
        let Some(state) = self.desktop.windows.get_mut(&window) else {
            return Err(DesktopError::Unavailable("no desktop window host".into()));
        };
        let Some(mut presented) = state.presented.take_if(|in_flight| in_flight.id == id) else {
            return Err(DesktopError::Failed(format!(
                "dialog request {} is no longer active",
                id.get()
            )));
        };
        let has_more = !state.queued_dialogs.is_empty() || !state.commands.is_empty();
        if !presented.expected.matches(&response) {
            let err = DesktopError::Failed("mismatched desktop dialog response".into());
            if !presented.is_cancelled()
                && self.valid_scope(presented.scope)
                && let Some(deliver) = presented.deliver.take()
            {
                deliver(Ok(match presented.expected {
                    DialogResponseKind::Path => DesktopDialogResponse::Path(Err(err.clone())),
                    DialogResponseKind::Paths => DesktopDialogResponse::Paths(Err(err.clone())),
                    DialogResponseKind::Message | DialogResponseKind::Unknown => {
                        DesktopDialogResponse::Message(Err(err.clone()))
                    }
                }));
            }
            if has_more {
                self.executor.wake();
            }
            return Err(err);
        }
        if !presented.is_cancelled()
            && self.valid_scope(presented.scope)
            && let Some(deliver) = presented.deliver.take()
        {
            deliver(Ok(response));
        }
        if has_more {
            self.executor.wake();
        }
        Ok(())
    }

    /// Returns whether `id` is currently the live, uncancelled presented modal dialog on its window.
    #[doc(hidden)]
    pub fn is_desktop_dialog_active(&self, id: DialogRequestId) -> bool {
        let Some(&window) = self.desktop.in_flight_by_id.get(&id) else {
            return false;
        };
        if !self.valid_scope(TaskScope::Window(window)) {
            return false;
        }
        self.desktop
            .windows
            .get(&window)
            .and_then(|s| s.presented.as_ref())
            .is_some_and(|p| {
                p.id == id && !p.is_cancelled() && self.valid_scope(p.scope) && p.deliver.is_some()
            })
    }

    /// Returns the number of live (presented + queued) dialog requests currently pending on `window`.
    #[doc(hidden)]
    pub fn pending_desktop_dialog_count(&self, window: WindowScope) -> usize {
        if !self.valid_scope(TaskScope::Window(window)) {
            return 0;
        }
        let Some(state) = self.desktop.windows.get(&window) else {
            return 0;
        };
        let active = usize::from(state.presented.as_ref().is_some_and(|p| {
            !p.is_cancelled() && self.valid_scope(p.scope) && p.deliver.is_some()
        }));
        let queued = state
            .queued_dialogs
            .iter()
            .filter(|d| !d.is_cancelled() && self.valid_scope(d.scope))
            .count();
        active + queued
    }

    /// Prunes cancelled or out-of-scope queued and presented dialogs on `window`,
    /// returning the identifiers of any presented dialogs that became inactive.
    #[doc(hidden)]
    pub fn prune_inactive_desktop_dialogs(&mut self, window: WindowScope) -> Vec<DialogRequestId> {
        let mut pruned = Vec::new();
        if !self.valid_scope(TaskScope::Window(window)) {
            return pruned;
        }
        let Some(mut state) = self.desktop.windows.remove(&window) else {
            return pruned;
        };
        state.prune_queued(self);
        let expired_presented = state
            .presented
            .as_ref()
            .is_some_and(|p| p.is_cancelled() || !self.valid_scope(p.scope) || p.deliver.is_none());
        if expired_presented && let Some(mut presented) = state.presented.take() {
            self.desktop.in_flight_by_id.remove(&presented.id);
            pruned.push(presented.id);
            if let Some(deliver) = presented.deliver.take() {
                if presented.is_cancelled() {
                    deliver(Err(TaskError::Cancelled));
                } else {
                    deliver(Err(TaskError::ScopeExpired));
                }
            }
        }
        let wake_next = state.presented.is_none()
            && (!state.queued_dialogs.is_empty() || !state.commands.is_empty());
        self.desktop.windows.insert(window, state);
        if wake_next {
            self.executor.wake();
        }
        pruned
    }

    pub(crate) fn enqueue_window_command(
        &mut self,
        window: WindowScope,
        command: DesktopWindowCommand,
    ) -> bool {
        if !self.is_desktop_window_attached(window) {
            return false;
        }
        let Some(state) = self.desktop.windows.get_mut(&window) else {
            return false;
        };
        match &command {
            DesktopWindowCommand::SetTitle(_) => {
                if let Some(DesktopWindowCommand::SetTitle(last)) = state.commands.back_mut() {
                    if let DesktopWindowCommand::SetTitle(next) = command {
                        *last = next;
                    }
                    self.executor.wake();
                    return true;
                }
            }
            DesktopWindowCommand::RequestClose => {
                if matches!(
                    state.commands.back(),
                    Some(DesktopWindowCommand::RequestClose)
                ) {
                    self.executor.wake();
                    return true;
                }
            }
            DesktopWindowCommand::Dialog { .. } => {}
        }
        if state.commands.len() >= MAX_WINDOW_COMMANDS {
            state.commands.pop_front();
        }
        state.commands.push_back(command);
        self.executor.wake();
        true
    }

    pub(crate) fn enqueue_dialog_task<T: 'static>(
        &mut self,
        window: Option<WindowScope>,
        scope: TaskScope,
        request: DesktopDialogRequest,
        extract: fn(DesktopDialogResponse) -> Pick<T>,
    ) -> Task<Pick<T>> {
        let Some(window) = window else {
            return self.executor.ready_task(
                scope,
                Ok(Err(DesktopError::Unavailable(
                    "no desktop window host".into(),
                ))),
            );
        };
        if !self.valid_scope(scope) || !self.is_desktop_window_attached(window) {
            return self.executor.ready_task(
                scope,
                Ok(Err(DesktopError::Unavailable(
                    "no desktop window host".into(),
                ))),
            );
        }
        // Prune cancelled/expired entries before checking per-window queue capacity.
        if let Some(mut state) = self.desktop.windows.remove(&window) {
            state.prune_queued(self);
            self.desktop.windows.insert(window, state);
        }
        let queue_len = self
            .desktop
            .windows
            .get(&window)
            .map_or(0, |s| s.queued_dialogs.len());
        if queue_len >= MAX_QUEUED_DIALOGS_PER_WINDOW {
            return self.executor.ready_task(
                scope,
                Ok(Err(DesktopError::Busy(
                    "window dialog queue is full".into(),
                ))),
            );
        }
        let id = match self.desktop.next_id() {
            Ok(id) => id,
            Err(err) => return self.executor.ready_task(scope, Ok(Err(err))),
        };
        let expected = DialogResponseKind::of_request(&request);
        let (task, slot, signal) = self.executor.pending_task(scope);
        let deliver: DialogDeliverFn = Box::new(move |res| {
            let outcome = res.map(extract);
            super::executor::complete_task_slot(&slot, outcome);
        });
        if let Some(state) = self.desktop.windows.get_mut(&window) {
            state.queued_dialogs.push_back(PendingDialog {
                id,
                scope,
                request,
                expected,
                signal,
                deliver: Some(deliver),
            });
            self.executor.wake();
        }
        task
    }
}

impl WindowContext {
    fn window_dialog_scope(&self) -> (Option<WindowScope>, TaskScope) {
        match self.window_scope() {
            Some(w) => (Some(w), TaskScope::Window(w)),
            None => (None, TaskScope::App),
        }
    }

    /// Requests an asynchronous native single-file picker parented to this window.
    pub fn pick_file(
        &self,
        request: FileDialogRequest,
        cx: &mut AppContext,
    ) -> Task<Pick<PathBuf>> {
        let (win, scope) = self.window_dialog_scope();
        cx.enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::PickFile(request),
            |resp| match resp {
                DesktopDialogResponse::Path(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Requests an asynchronous native multi-file picker parented to this window.
    pub fn pick_files(
        &self,
        request: FileDialogRequest,
        cx: &mut AppContext,
    ) -> Task<Pick<Vec<PathBuf>>> {
        let (win, scope) = self.window_dialog_scope();
        cx.enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::PickFiles(request),
            |resp| match resp {
                DesktopDialogResponse::Paths(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Requests an asynchronous native folder picker parented to this window.
    pub fn pick_folder(
        &self,
        request: FileDialogRequest,
        cx: &mut AppContext,
    ) -> Task<Pick<PathBuf>> {
        let (win, scope) = self.window_dialog_scope();
        cx.enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::PickFolder(request),
            |resp| match resp {
                DesktopDialogResponse::Path(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Requests an asynchronous native save-file dialog parented to this window.
    pub fn save_file(
        &self,
        request: FileDialogRequest,
        cx: &mut AppContext,
    ) -> Task<Pick<PathBuf>> {
        let (win, scope) = self.window_dialog_scope();
        cx.enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::SaveFile(request),
            |resp| match resp {
                DesktopDialogResponse::Path(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Presents an asynchronous native message dialog parented to this window.
    pub fn message_dialog(
        &self,
        request: MessageDialogRequest,
        cx: &mut AppContext,
    ) -> Task<Pick<MessageChoice>> {
        let (win, scope) = self.window_dialog_scope();
        cx.enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::Message(request),
            |resp| match resp {
                DesktopDialogResponse::Message(pick) => pick,
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }

    /// Presents an asynchronous native confirmation dialog parented to this window.
    ///
    /// Defaults [`MessageChoices::Ok`] to [`MessageChoices::YesNoCancel`], mapping
    /// `Yes`/`Ok` to `Selected(true)`, `No` to `Selected(false)`, and `Cancel` to `Cancelled`.
    pub fn confirm_dialog(
        &self,
        request: MessageDialogRequest,
        cx: &mut AppContext,
    ) -> Task<Pick<bool>> {
        let (win, scope) = self.window_dialog_scope();
        let normalized = normalize_confirm_request(request);
        cx.enqueue_dialog_task(
            win,
            scope,
            DesktopDialogRequest::Message(normalized),
            |resp| match resp {
                DesktopDialogResponse::Message(pick) => map_confirm_outcome(pick),
                _ => Err(DesktopError::Failed("unexpected dialog response".into())),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau_core::Size;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Instant;

    #[test]
    fn unattached_window_returns_unavailable_immediately() {
        let mut cx = AppContext::new();
        let w = WindowContext::new(Size::new(400.0, 300.0), 1.0);
        let task = w.pick_file(FileDialogRequest::new(), &mut cx);
        let out = Rc::new(RefCell::new(None));
        let out_clone = out.clone();
        let _runner = cx.spawn_local(TaskScope::App, async move {
            *out_clone.borrow_mut() = Some(task.await);
        });
        cx.update_foreground(Instant::now());
        assert_eq!(
            *out.borrow(),
            Some(Ok(Err(DesktopError::Unavailable(
                "no desktop window host".into()
            ))))
        );
    }

    #[test]
    fn single_active_modal_fifo_and_busy_limit_per_window() {
        let mut cx = AppContext::new();
        let win = cx.open_window_scope();
        cx.attach_desktop_window(win);
        let mut w = WindowContext::new(Size::new(400.0, 300.0), 1.0);
        w.bind_scope(win);

        let mut tasks = Vec::new();
        for i in 0..32 {
            tasks.push(w.pick_file(FileDialogRequest::new().title(format!("d{i}")), &mut cx));
        }
        // 33rd queued dialog returns Busy immediately.
        let overflow = w.pick_file(FileDialogRequest::new().title("overflow"), &mut cx);
        let overflow_out = Rc::new(RefCell::new(None));
        let overflow_clone = overflow_out.clone();
        let _r = cx.spawn_local(TaskScope::App, async move {
            *overflow_clone.borrow_mut() = Some(overflow.await);
        });
        cx.update_foreground(Instant::now());
        assert!(matches!(
            *overflow_out.borrow(),
            Some(Ok(Err(DesktopError::Busy(_))))
        ));

        // Taking commands emits at most ONE modal dialog while it is presented.
        let cmds = cx.take_desktop_commands(win, 10);
        assert_eq!(cmds.len(), 1);
        let first_id = match &cmds[0] {
            DesktopWindowCommand::Dialog { id, .. } => *id,
            other => panic!("expected dialog, got {other:?}"),
        };
        assert!(cx.take_desktop_commands(win, 10).is_empty());

        // Cancel the 2nd queued dialog before presentation -> skipped cleanly!
        let second = tasks.remove(1);
        drop(second);

        let first_task = tasks.remove(0);
        let first_res = Rc::new(RefCell::new(None));
        let first_clone = first_res.clone();
        let _r1 = cx.spawn_local(TaskScope::App, async move {
            *first_clone.borrow_mut() = Some(first_task.await);
        });
        cx.complete_desktop_dialog(
            first_id,
            DesktopDialogResponse::Path(Ok(DialogOutcome::Selected(PathBuf::from("a.md")))),
        )
        .unwrap();
        cx.update_foreground(Instant::now());
        assert_eq!(
            *first_res.borrow(),
            Some(Ok(Ok(DialogOutcome::Selected(PathBuf::from("a.md")))))
        );

        // Next dialog promoted is d2 (since d1 was dropped before presentation).
        let next_cmds = cx.take_desktop_commands(win, 10);
        assert_eq!(next_cmds.len(), 1);
        match &next_cmds[0] {
            DesktopWindowCommand::Dialog {
                request: DesktopDialogRequest::PickFile(req),
                ..
            } => assert_eq!(req.title.as_deref(), Some("d2")),
            other => panic!("expected d2 dialog, got {other:?}"),
        }
    }
}
