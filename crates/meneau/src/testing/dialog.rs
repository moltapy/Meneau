use super::{TestError, TestSession, TestWindowId};
use meneau_core::desktop::{
    DesktopDialogRequest, DesktopDialogResponse, DesktopError, DialogRequestId,
};
use meneau_ui::runtime::DesktopWindowCommand;

/// An in-flight native dialog request captured by [`TestSession`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TestDialogRequest {
    /// Monotonic application-unique request identifier.
    pub id: DialogRequestId,
    /// Target test window hosting the modal dialog.
    pub window: TestWindowId,
    /// Portable dialog configuration requested by the view or window context.
    pub request: DesktopDialogRequest,
}

pub(super) const fn dialog_response_matches(
    request: &DesktopDialogRequest,
    response: &DesktopDialogResponse,
) -> bool {
    matches!(
        (request, response),
        (
            DesktopDialogRequest::PickFile(_)
                | DesktopDialogRequest::PickFolder(_)
                | DesktopDialogRequest::SaveFile(_),
            DesktopDialogResponse::Path(_)
        ) | (
            DesktopDialogRequest::PickFiles(_),
            DesktopDialogResponse::Paths(_)
        ) | (
            DesktopDialogRequest::Message(_),
            DesktopDialogResponse::Message(_)
        )
    )
}

impl TestSession {
    /// Returns the last native window title requested via [`Transaction::set_window_title`](meneau_ui::runtime::Transaction::set_window_title), if any.
    pub fn window_title(&self, window: TestWindowId) -> Result<Option<&str>, TestError> {
        Ok(self.window(window)?.title.as_deref())
    }

    /// Returns the currently active modal dialog request(s) on `window` in FIFO order.
    pub fn pending_dialogs(
        &self,
        window: TestWindowId,
    ) -> Result<Vec<TestDialogRequest>, TestError> {
        let win = self.window(window)?;
        Ok(win
            .active_dialog
            .iter()
            .filter(|d| self.core.app.is_desktop_dialog_active(d.id))
            .cloned()
            .collect())
    }

    /// Pre-queues a deterministic dialog response for `window`.
    ///
    /// Queued responses are consumed in FIFO order on `window` whenever a dialog
    /// request is presented on that window. A protocol mismatch between the
    /// queued response variant and the requested dialog kind fails the session
    /// with [`TestError::Dialog`].
    pub fn queue_dialog_response(
        &mut self,
        window: TestWindowId,
        response: DesktopDialogResponse,
    ) -> Result<(), TestError> {
        let win = self
            .windows
            .get_mut(&window)
            .ok_or(TestError::WindowClosed)?;
        win.queued_dialog_responses.push_back(response);
        self.drain_desktop_commands()?;
        Ok(())
    }

    /// Delivers `response` to the active dialog identified by `id` and advances
    /// ready foreground task completions.
    ///
    /// Rejects unknown, expired, or already-completed request IDs, as well as
    /// response variants that do not match the original [`DesktopDialogRequest`].
    pub fn respond_dialog(
        &mut self,
        id: DialogRequestId,
        response: DesktopDialogResponse,
    ) -> Result<(), TestError> {
        self.prune_and_pull_desktop_commands();
        let Some((&win_id, _)) = self
            .windows
            .iter()
            .find(|(_, w)| w.active_dialog.as_ref().is_some_and(|d| d.id == id))
        else {
            return Err(TestError::Dialog(DesktopError::Failed(format!(
                "unknown, expired, or already completed dialog request {}",
                id.get()
            ))));
        };
        let matches_kind = self
            .windows
            .get(&win_id)
            .and_then(|w| w.active_dialog.as_ref())
            .is_some_and(|active| dialog_response_matches(&active.request, &response));
        if !matches_kind {
            return Err(TestError::Dialog(DesktopError::Failed(format!(
                "dialog response variant does not match request {}",
                id.get()
            ))));
        }
        if let Some(w) = self.windows.get_mut(&win_id) {
            w.active_dialog = None;
        }
        self.core.app.complete_desktop_dialog(id, response)?;
        self.tick();
        self.take_dialog_error()?;
        Ok(())
    }

    /// Fails if any live window still has an unanswered presented or queued dialog request,
    /// or if a pre-queued response failed protocol validation.
    pub fn assert_no_pending_dialogs(&self) -> Result<(), TestError> {
        if let Some(err) = &self.dialog_error {
            return Err(TestError::Dialog(err.clone()));
        }
        for (&win_id, win) in &self.windows {
            if let Some(active) = &win.active_dialog
                && self.core.app.is_desktop_dialog_active(active.id)
            {
                return Err(TestError::CheckFailed(format!(
                    "window {win_id:?} still has pending dialog request {}",
                    active.id.get()
                )));
            }
            let remaining = self.core.app.pending_desktop_dialog_count(win.scope);
            if remaining > 0 {
                return Err(TestError::CheckFailed(format!(
                    "window {win_id:?} still has {remaining} pending dialog request(s)"
                )));
            }
        }
        Ok(())
    }

    pub(super) fn take_dialog_error(&mut self) -> Result<(), TestError> {
        if let Some(err) = self.dialog_error.take() {
            return Err(TestError::Dialog(err));
        }
        Ok(())
    }

    pub(super) fn prune_and_pull_desktop_commands(&mut self) {
        let win_ids: Vec<TestWindowId> = self.windows.keys().copied().collect();
        for win_id in win_ids {
            let Some(scope) = self.windows.get(&win_id).map(|w| w.scope) else {
                continue;
            };
            let pruned = self.core.app.prune_inactive_desktop_dialogs(scope);
            if !pruned.is_empty()
                && let Some(w) = self.windows.get_mut(&win_id)
                && w.active_dialog
                    .as_ref()
                    .is_some_and(|active| pruned.contains(&active.id))
            {
                w.active_dialog = None;
            }
            let commands = self.core.app.take_desktop_commands(scope, 64);
            for cmd in commands {
                match cmd {
                    DesktopWindowCommand::SetTitle(title) => {
                        if let Some(w) = self.windows.get_mut(&win_id) {
                            w.title = Some(title);
                        }
                    }
                    DesktopWindowCommand::RequestClose => {
                        self.core.handle.request_close(win_id);
                    }
                    DesktopWindowCommand::Dialog { id, request } => {
                        if let Some(w) = self.windows.get_mut(&win_id) {
                            w.active_dialog = Some(TestDialogRequest {
                                id,
                                window: win_id,
                                request,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn drain_desktop_commands(&mut self) -> Result<(), TestError> {
        self.take_dialog_error()?;
        loop {
            self.prune_and_pull_desktop_commands();
            let mut auto_completed = false;
            let win_ids: Vec<TestWindowId> = self.windows.keys().copied().collect();
            for win_id in win_ids {
                let pair = self.windows.get_mut(&win_id).and_then(|w| {
                    if w.active_dialog.is_some() && !w.queued_dialog_responses.is_empty() {
                        let resp = w.queued_dialog_responses.pop_front()?;
                        let req = w.active_dialog.take()?;
                        Some((req, resp))
                    } else {
                        None
                    }
                });
                if let Some((active, response)) = pair {
                    if !dialog_response_matches(&active.request, &response) {
                        let err = DesktopError::Failed(format!(
                            "queued dialog response variant does not match request {}",
                            active.id.get()
                        ));
                        // Restore active_dialog so inspection remains truthful and surface the error.
                        if let Some(w) = self.windows.get_mut(&win_id) {
                            w.active_dialog = Some(active);
                        }
                        return Err(TestError::Dialog(err));
                    }
                    self.core.app.complete_desktop_dialog(active.id, response)?;
                    auto_completed = true;
                }
            }
            if !auto_completed {
                break;
            }
            self.core.app.update_foreground(self.clock_now());
        }
        Ok(())
    }
}
