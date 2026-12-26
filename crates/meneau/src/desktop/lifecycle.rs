use super::{DesktopProgram, EventLoopProxy, Host, Wake, WindowEvent, WindowKey, window};
use crate::core::{
    CapabilityStatus, DesktopDialogRequest, DesktopDialogResponse, DialogOutcome, MessageChoice,
    MessageChoices, MessageDialogRequest, MessageLevel,
};
use std::sync::{Arc, Weak};

/// How to handle a proposed native close. The default forwards the event to
/// DesktopProgram::observe, where the application removes its window intent.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloseDecision {
    /// Deliver the ordinary close notification.
    #[default]
    Allow,
    /// Leave this window open.
    KeepOpen,
    /// Retain the request and resolve it asynchronously.
    Defer,
    /// Ask a native Yes/No question before closing. Only Yes permits closing.
    Confirm(MessageDialogRequest),
    /// Keep the live surface and hide it until tray activation. A missing tray
    /// or explicit quit always fails closed (the window remains accessible).
    HideToTray,
}

impl CloseDecision {
    /// Show a warning using the window's asynchronous native dialog backend.
    /// Cancellation, failure and negative replies leave the window open.
    pub fn confirm(title: impl Into<String>, question: impl Into<String>) -> Self {
        Self::Confirm(
            MessageDialogRequest::new(title, question)
                .level(MessageLevel::Warning)
                .choices(MessageChoices::YesNo),
        )
    }
}
fn confirmed(response: DesktopDialogResponse) -> bool {
    matches!(
        response,
        DesktopDialogResponse::Message(Ok(DialogOutcome::Selected(MessageChoice::Yes)))
    )
}

/// A proposed close scoped to the current native window lifetime.
pub struct CloseRequest {
    window: WindowKey,
    quit: bool,
    tray: bool,
    token: Arc<()>,
    proxy: EventLoopProxy<Wake>,
}
impl CloseRequest {
    /// Logical window receiving this request.
    pub fn window(&self) -> WindowKey {
        self.window
    }
    /// Explicit quit from the managed tray menu.
    pub fn quitting(&self) -> bool {
        self.quit
    }
    /// A working managed tray is available and this is not an explicit quit.
    pub fn can_hide(&self) -> bool {
        self.tray && !self.quit
    }
    /// Resolve a deferred request, including from a worker. Returns whether
    /// delivery was queued. A late reply cannot close a replacement window.
    pub fn resolve(self, allow: bool) -> bool {
        self.proxy
            .send_event(Wake::CloseResolved(CloseResponse {
                window: self.window,
                token: self.token,
                allow,
            }))
            .is_ok()
    }
}

/// Opaque one-shot delivery produced by CloseRequest::resolve.
#[derive(Debug)]
pub struct CloseResponse {
    window: WindowKey,
    token: Arc<()>,
    allow: bool,
}

/// A managed notification icon. Activation restores windows and the optional
/// quit command requests close on each window through its ordinary guard.
#[derive(Clone, Debug)]
pub struct TrayOptions {
    config: window::TrayConfig,
    show: Option<u32>,
    quit: Option<u32>,
}
impl TrayOptions {
    /// Use an existing native icon and menu configuration.
    pub fn new(config: window::TrayConfig) -> Self {
        Self {
            config,
            show: None,
            quit: None,
        }
    }
    /// Bind existing menu item identifiers to Show and Quit.
    pub fn menu(mut self, show: u32, quit: u32) -> Self {
        self.show = Some(show);
        self.quit = Some(quit);
        self
    }
    fn action(&self, e: window::TrayEvent) -> Option<bool> {
        match e {
            window::TrayEvent::Activate => Some(false),
            window::TrayEvent::MenuItem(id) if Some(id) == self.show => Some(false),
            window::TrayEvent::MenuItem(id) if Some(id) == self.quit => Some(true),
            _ => None,
        }
    }
}

pub(super) struct ManagedTray {
    icon: window::SystemTray,
    options: TrayOptions,
}
impl ManagedTray {
    pub(super) fn start(
        app: &mut impl DesktopProgram,
        proxy: EventLoopProxy<Wake>,
    ) -> Option<Self> {
        let options = app.tray()?;
        match window::SystemTray::spawn(options.config.clone(), move |event| {
            let _ = proxy.send_event(Wake::Tray(event));
        }) {
            Ok(icon) => Some(Self { icon, options }),
            Err(error) => {
                app.tray_error(error);
                None
            }
        }
    }
    pub(super) fn handles(&self, event: window::TrayEvent) -> bool {
        self.options.action(event).is_some()
    }
    fn ready(&self) -> bool {
        self.icon.status() == CapabilityStatus::Ready
    }
}

#[derive(Default)]
pub(super) struct PendingClose(Weak<()>);
impl PendingClose {
    fn begin(&mut self) -> Option<Arc<()>> {
        if self.0.upgrade().is_some() {
            return None;
        }
        let token = Arc::new(());
        self.0 = Arc::downgrade(&token);
        Some(token)
    }
    fn finish(&mut self, token: &Arc<()>) -> bool {
        if !self.0.ptr_eq(&Arc::downgrade(token)) {
            return false;
        }
        self.0 = Weak::new();
        true
    }
}
impl<P: DesktopProgram> Host<P> {
    pub(super) fn propose_close(&mut self, key: WindowKey, quit: bool) -> bool {
        let Some(surface) = self.surfaces.get_mut(&key) else {
            return false;
        };
        let Some(token) = surface.pending_close.begin() else {
            self.quitting = false;
            return false;
        };
        let request = CloseRequest {
            window: key,
            quit,
            tray: self.tray.as_ref().is_some_and(ManagedTray::ready),
            token: token.clone(),
            proxy: self.proxy.clone(),
        };
        let decision = self.app.close_requested(request);
        surface.project = true;
        if let CloseDecision::Confirm(message) = decision {
            let proxy = self.proxy.clone();
            window::dialog::begin_native_dialog(
                Some(surface.window.clone()),
                DesktopDialogRequest::Message(message.choices(MessageChoices::YesNo)),
                Box::new(move |response| {
                    let _ = proxy.send_event(Wake::CloseResolved(CloseResponse {
                        window: key,
                        token,
                        allow: confirmed(response),
                    }));
                }),
            );
            return false;
        }
        if decision == CloseDecision::Defer {
            if Arc::strong_count(&token) == 1 {
                self.quitting = false;
            }
            return false;
        }
        surface.pending_close.finish(&token);
        match decision {
            CloseDecision::Allow => {
                self.app.observe(WindowEvent::CloseRequested(key));
                true
            }
            CloseDecision::HideToTray
                if !quit && self.tray.as_ref().is_some_and(ManagedTray::ready) =>
            {
                surface.hidden = true;
                surface.animate = false;
                surface.kernel.blur();
                surface.window.set_visible(false);
                false
            }
            _ => {
                self.quitting = false;
                false
            }
        }
    }
    pub(super) fn resolved(&mut self, response: CloseResponse) {
        if let Some(surface) = self.surfaces.get_mut(&response.window)
            && surface.pending_close.finish(&response.token)
        {
            surface.project = true;
            if !response.allow {
                self.quitting = false;
            }
            if response.allow {
                self.app
                    .observe(WindowEvent::CloseRequested(response.window));
            }
        }
    }
    pub(super) fn tray_event(&mut self, event: window::TrayEvent) {
        let Some(tray) = self.tray.as_ref() else {
            return;
        };
        let lost = matches!(event,window::TrayEvent::Invalidated(id) if id==tray.icon.lease_id());
        let action = tray.options.action(event);
        if !lost && action.is_none() {
            return;
        }
        if lost {
            self.tray = None;
        }
        let quit = action == Some(true);
        for s in self.surfaces.values_mut() {
            if s.hidden || !lost {
                s.hidden = false;
                s.window.set_visible(true);
                s.window.set_minimized(false);
                s.window.request_redraw();
                s.project = true;
                if !quit {
                    s.window.focus_window();
                }
            }
        }
        if quit {
            self.quitting = true;
            for key in self.surfaces.keys().copied().collect::<Vec<_>>() {
                self.propose_close(key, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirmation_fails_closed_on_cancel_error_or_wrong_answer() {
        use crate::core::DesktopError;
        use DesktopDialogResponse::Message;
        assert!(confirmed(Message(Ok(DialogOutcome::Selected(
            MessageChoice::Yes
        )))));
        assert!(!confirmed(Message(Ok(DialogOutcome::Selected(
            MessageChoice::No
        )))));
        assert!(!confirmed(Message(Ok(DialogOutcome::Selected(
            MessageChoice::Ok
        )))));
        assert!(!confirmed(Message(Ok(DialogOutcome::Cancelled))));
        assert!(!confirmed(Message(Err(DesktopError::Unsupported))));
    }
    #[test]
    fn repeated_requests_and_stale_replies_cannot_cross_lifetimes() {
        let mut first = PendingClose::default();
        let a = first.begin().unwrap();
        assert!(first.begin().is_none());
        assert!(first.finish(&a));
        assert!(!first.finish(&a));
        let b = first.begin().unwrap();
        assert!(!first.finish(&a));
        let mut reopened = PendingClose::default();
        let c = reopened.begin().unwrap();
        assert!(!reopened.finish(&b));
        assert!(reopened.finish(&c));
        drop(reopened.begin().unwrap());
        assert!(
            reopened.begin().is_some(),
            "abandoning a dialog must not block subsequent close requests"
        );
    }
    #[test]
    fn tray_commands_do_not_consume_custom_actions() {
        use window::TrayEvent::*;
        let tray = TrayOptions::new(window::TrayConfig::new("app", vec![0; 4], 1, 1)).menu(5, 6);
        assert_eq!(tray.action(Activate), Some(false));
        assert_eq!(tray.action(MenuItem(5)), Some(false));
        assert_eq!(tray.action(MenuItem(6)), Some(true));
        assert_eq!(tray.action(MenuItem(7)), None);
    }
}
