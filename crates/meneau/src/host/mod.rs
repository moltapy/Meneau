mod application;
#[cfg(feature = "devtools")]
mod devtools;
#[cfg(feature = "devtools")]
pub use devtools::LiveInspector;
#[cfg(test)]
mod tests;
mod window_host;
use crate::close::*;
use crate::session::Session;
pub use application::Application;
pub use window_host::{WindowHost, WindowUpdate};

use meneau_core::{
    CapabilityStatus, DesktopDialogRequest, DesktopDialogResponse, DesktopError, DialogRequestId,
    Scene, TrayLeaseId,
};
use meneau_text::CosmicTextEngine;
use meneau_ui::runtime::{AppContext, DesktopWindowCommand};
use meneau_window::{
    DeviceLostReason, FrameStats, RedrawHandle, SystemTray, TrayError, TrayEvent, Viewport,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::mpsc,
    time::Instant,
};

/// Desktop options, including native chrome, icon, size and presentation policy.
pub type WindowSpec = meneau_window::WindowOptions;
/// Configuration for a host-managed tray.
pub type TraySpec = meneau_window::TrayConfig;

/// Information delivered once per application update.
#[derive(Debug)]
#[non_exhaustive]
pub struct UpdateContext {
    /// Current monotonic time.
    pub now: Instant,
    /// Can also be retained by background workers.
    pub handle: AppHandle,
    /// Interactions and lease changes since the last update.
    pub tray_events: Vec<TrayEvent>,
    /// Valid lease at delivery.
    pub tray: Option<TrayLeaseId>,
    /// Live windows in creation order.
    pub windows: Vec<WindowId>,
    /// Optional next update deadline.
    pub deadline: Option<Instant>,
}

/// Size, scale or logical desktop position change.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct WindowGeometryEvent {
    /// Window concerned.
    pub window: WindowId,
    /// Physical viewport and OS scale.
    pub viewport: Viewport,
    /// Last reported outer position in logical pixels.
    pub position: Option<meneau_core::DesktopPoint>,
}
/// Device failure reported to the host.
#[derive(Debug)]
#[non_exhaustive]
pub enum DeviceRecoveryEvent {
    /// Submissions paused while the shared device is recreated.
    Lost {
        /// Affected window.
        window: WindowId,
        /// Platform reason.
        reason: DeviceLostReason,
        /// Backend diagnostic.
        message: String,
    },
    /// All graphics resources are ready for a full repaint.
    Recovered {
        /// Affected window.
        window: WindowId,
        /// New generation.
        generation: meneau_window::DeviceGeneration,
    },
    /// All rebuild attempts failed. Save unsaved state here.
    Unrecoverable {
        /// Affected window.
        window: WindowId,
        /// Last failed attempt.
        generation: meneau_window::DeviceGeneration,
        /// Last backend error.
        message: String,
    },
}
/// Borrowed, read-only snapshot of a presented scene.
#[non_exhaustive]
pub struct FrameObservation<'a> {
    /// Presenting window.
    pub window: WindowId,
    /// Physical scene, valid during this callback.
    pub scene: &'a Scene,
    /// Presentation measurements.
    pub stats: FrameStats,
    /// Business scene counters frozen before observer access, in target pixels.
    pub report: &'a meneau_core::FrameReport,
}

type FontHook = Box<dyn FnOnce(&mut CosmicTextEngine)>;
type FrameHook = Box<dyn FnMut(&FrameObservation)>;
type Hook<T> = Box<dyn FnMut(T, &mut AppContext)>;
type CloseHook = Box<dyn FnMut(CloseRequest, &mut AppContext) -> CloseDecision>;
type WindowUpdateHook = Box<dyn FnMut(&mut WindowUpdate)>;
type UpdateHook = Box<dyn FnMut(&mut AppContext, &mut UpdateContext)>;
type TrayErrorHook = Box<dyn FnMut(TrayError)>;
#[derive(Default)]
struct Hooks {
    #[cfg(feature = "automation")]
    automation: Option<crate::automation::DesktopAutomation>,
    fonts: Option<FontHook>,
    close: Option<CloseHook>,
    update: Option<UpdateHook>,
    window_update: Option<WindowUpdateHook>,
    geometry: Option<Hook<WindowGeometryEvent>>,
    device: Option<Hook<DeviceRecoveryEvent>>,
    tray_error: Option<TrayErrorHook>,
    #[cfg(feature = "asset-reload")]
    shader: Option<Hook<(WindowId, Option<meneau_render::ShaderDevice>)>>,
    frame: Option<FrameHook>,
    #[cfg(feature = "devtools")]
    shortcut: Option<Option<meneau_ui::KeyChord>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BackgroundPolicy {
    /// Opaque window tracking `AppContext::theme().background`.
    FollowTheme { last_rgb: [u8; 3] },
    /// Explicit `.background(...)` or transparent window without explicit background.
    Fixed,
}

impl BackgroundPolicy {
    pub(super) fn from_options(options: &WindowSpec, theme_rgb: [u8; 3]) -> Self {
        if options.background.is_some() || options.transparent {
            Self::Fixed
        } else {
            Self::FollowTheme {
                last_rgb: theme_rgb,
            }
        }
    }
}

#[derive(Clone, Copy)]
enum DialogFallbackKind {
    Path,
    Paths,
    Message,
}

impl DialogFallbackKind {
    const fn of(request: &DesktopDialogRequest) -> Self {
        match request {
            DesktopDialogRequest::PickFile(_)
            | DesktopDialogRequest::PickFolder(_)
            | DesktopDialogRequest::SaveFile(_) => Self::Path,
            DesktopDialogRequest::PickFiles(_) => Self::Paths,
            DesktopDialogRequest::Message(_) | _ => Self::Message,
        }
    }

    fn into_error_response(self, err: DesktopError) -> DesktopDialogResponse {
        match self {
            Self::Path => DesktopDialogResponse::Path(Err(err)),
            Self::Paths => DesktopDialogResponse::Paths(Err(err)),
            Self::Message => DesktopDialogResponse::Message(Err(err)),
        }
    }
}

// Shared only on the UI thread. The oldest live window drives updates.
// Rebinding wakes the successor so timers survive closing the first window.
struct HostedWindow {
    scope: meneau_ui::runtime::WindowScope,
    redraw: Option<RedrawHandle>,
    background_policy: BackgroundPolicy,
}
struct DesktopSession {
    core: Session,
    hooks: Hooks,
    windows: BTreeMap<WindowId, HostedWindow>,
    hidden: BTreeSet<WindowId>,
    tray: Option<SystemTray>,
    dialog_tx: mpsc::Sender<(DialogRequestId, DesktopDialogResponse)>,
    dialog_rx: mpsc::Receiver<(DialogRequestId, DesktopDialogResponse)>,
}
impl DesktopSession {
    fn new(app: AppContext, mut hooks: Hooks, tray: Option<TraySpec>) -> Self {
        let core = Session::new(app);
        let sender = core.handle.clone();
        let tray = tray.and_then(|config| {
            match SystemTray::spawn(config, move |event| sender.tray_event(event)) {
                Ok(tray) => Some(tray),
                Err(error) => {
                    tracing::warn!(?error, "System tray initialization failed");
                    if let Some(handler) = hooks.tray_error.as_mut() {
                        handler(error);
                    }
                    None
                }
            }
        });
        let (dialog_tx, dialog_rx) = mpsc::channel();
        Self {
            core,
            hooks,
            windows: Default::default(),
            hidden: Default::default(),
            tray,
            dialog_tx,
            dialog_rx,
        }
    }
    fn bind(&self) {
        if let Some(redraw) = self.windows.values().find_map(|w| w.redraw.as_ref()) {
            let wake = redraw.clone();
            self.core.app.set_update_waker(move || wake.wake_update());
        }
    }
    fn drain_dialog_completions(&mut self) {
        while let Ok((id, response)) = self.dialog_rx.try_recv() {
            let _ = self.core.app.complete_desktop_dialog(id, response);
        }
    }
    fn sync_window_backgrounds(&mut self) {
        let bg = self.core.app.theme().background;
        let rgb = [bg.r, bg.g, bg.b];
        for window in self.windows.values_mut() {
            if let BackgroundPolicy::FollowTheme { last_rgb } = &mut window.background_policy
                && *last_rgb != rgb
                && let Some(redraw) = window.redraw.as_ref()
            {
                *last_rgb = rgb;
                redraw.set_background_color(rgb);
            }
        }
    }
    fn lease(&self) -> Option<TrayLeaseId> {
        self.tray
            .as_ref()
            .filter(|t| t.status() == CapabilityStatus::Ready)
            .map(SystemTray::lease_id)
    }
    fn restore(&mut self) {
        for id in std::mem::take(&mut self.hidden) {
            if let Some(h) = self.windows.get(&id).and_then(|w| w.redraw.as_ref()) {
                h.show_and_focus();
            }
        }
    }
    fn update(&mut self, now: Instant) -> Option<Instant> {
        let tray_events = self.core.handle.events();
        for event in &tray_events {
            match event {
                TrayEvent::Invalidated(id)
                    if self.tray.as_ref().is_some_and(|t| t.lease_id() == *id) =>
                {
                    self.tray = None;
                    self.restore();
                }
                TrayEvent::Activate => self.restore(),
                _ => {}
            }
        }
        if self.lease().is_none() {
            self.restore();
        }
        let mut update = UpdateContext {
            now,
            handle: self.core.handle.clone(),
            windows: self.windows.keys().copied().collect(),
            tray_events,
            tray: self.lease(),
            deadline: None,
        };
        // Resolve close decisions before draining background results for this turn.
        for (&id, window) in &self.windows {
            if let Some(req) = self.core.handle.begin(id, self.lease()) {
                let decision = self
                    .hooks
                    .close
                    .as_mut()
                    .map_or(CloseDecision::Allow, |f| f(req, &mut self.core.app));
                if decision != CloseDecision::Defer(req.ticket) {
                    let decision = if matches!(decision, CloseDecision::Defer(_)) {
                        CloseDecision::KeepOpen
                    } else {
                        decision
                    };
                    self.core.handle.resolve_close(req.ticket, decision);
                }
            }
            match self.core.handle.finish(id, self.lease()) {
                Some(CloseDecision::Allow) => {
                    self.core.app.close_window_scope(window.scope);
                    self.core.handle.remove(id);
                    if let Some(redraw) = &window.redraw {
                        let _ = redraw.close();
                    }
                }
                Some(CloseDecision::HideToTray(_)) => {
                    self.hidden.insert(id);
                    if let Some(redraw) = &window.redraw {
                        redraw.set_visible(false);
                    }
                }
                _ => {}
            }
        }
        self.drain_dialog_completions();
        if let Some(f) = &mut self.hooks.update {
            f(&mut self.core.app, &mut update);
        }
        let timer = self.core.app.update_foreground(now);
        self.sync_window_backgrounds();
        if self.core.app.needs_redraw() {
            for redraw in self
                .windows
                .values()
                .skip(1)
                .filter(|w| self.core.app.window_needs_redraw(w.scope))
                .filter_map(|w| w.redraw.as_ref())
            {
                redraw.request_redraw();
            }
        }
        timer.into_iter().chain(update.deadline).min()
    }
}

/// Drains and dispatches pending window-service and native-dialog commands across
/// all opened windows outside any `Rc<RefCell<DesktopSession>>` borrow.
fn flush_desktop_commands(shared: &Rc<RefCell<DesktopSession>>) {
    let (batch, app_handle, dialog_tx, app_wake) = {
        let mut session = shared.borrow_mut();
        session.drain_dialog_completions();
        session.sync_window_backgrounds();
        let ready_windows: Vec<(WindowId, meneau_ui::runtime::WindowScope, RedrawHandle)> = session
            .windows
            .iter()
            .filter_map(|(&id, hosted)| {
                hosted
                    .redraw
                    .as_ref()
                    .map(|redraw| (id, hosted.scope, redraw.clone()))
            })
            .collect();
        let mut batch = Vec::new();
        for (win_id, scope, redraw) in ready_windows {
            for cmd in session.core.app.take_desktop_commands(scope, 64) {
                batch.push((win_id, redraw.clone(), cmd));
            }
        }
        (
            batch,
            session.core.handle.clone(),
            session.dialog_tx.clone(),
            session.core.app.wake_handle(),
        )
    };
    for (win_id, redraw, cmd) in batch {
        match cmd {
            DesktopWindowCommand::SetTitle(title) => {
                redraw.set_title(title);
            }
            DesktopWindowCommand::RequestClose => {
                app_handle.request_close(win_id);
            }
            DesktopWindowCommand::Dialog { id, request } => {
                let fallback_kind = DialogFallbackKind::of(&request);
                let tx = dialog_tx.clone();
                let wake_handle = app_wake.clone();
                let wake_redraw = redraw.clone();
                if let Err(err) = redraw.begin_dialog(request, move |response| {
                    let _ = tx.send((id, response));
                    wake_handle.wake();
                    wake_redraw.wake_update();
                }) {
                    let fallback = fallback_kind.into_error_response(err);
                    let _ = shared
                        .borrow_mut()
                        .core
                        .app
                        .complete_desktop_dialog(id, fallback);
                    app_wake.wake();
                    redraw.wake_update();
                }
            }
            _ => {}
        }
    }
}
