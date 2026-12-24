//! Window control handles, thread-safe redraw wake handles, and internal user events.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Instant;

use meneau_core::Rect;
use winit::event_loop::EventLoopProxy;
use winit::window::{Window, WindowId};

use crate::app::DeviceGeneration;
#[cfg(windows)]
use crate::input::DeviceEvent;
use crate::options::{
    DeviceLostReason, TitlebarMetrics, WindowError, WindowOptions, WindowResizeDirection,
};
use crate::snap;
#[cfg(doc)]
use crate::{SystemTray, WindowView, run, run_multi};

/// A cloneable handle that asks a live window for another frame.
///
/// The handle holds only a weak reference to the window. Calling
/// [`RedrawHandle::request_redraw`] after the window has closed is a no-op.
#[derive(Clone)]
pub struct RedrawHandle {
    pub(crate) id: WindowId,
    pub(crate) window: Weak<Window>,
    pub(crate) proxy: EventLoopProxy<WindowUserEvent>,
    pub(crate) snap: Arc<snap::SnapLayout>,
    pub(crate) wake_pending: Arc<UpdateWake>,
    pub(crate) redraw_queued: Arc<AtomicBool>,
    pub(crate) fullscreen: Arc<AtomicBool>,
}

// Producers publish their work before arm. Clear before polling so work
// arriving during the drain owns a fresh event, even on a budget boundary.
#[derive(Default)]
pub(crate) struct UpdateWake(AtomicBool);
impl UpdateWake {
    pub(crate) fn arm(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }
    pub(crate) fn begin(&self) {
        self.0.store(false, Ordering::Release);
    }
}

impl RedrawHandle {
    /// Wakes the update phase without requesting a frame. Enqueue work first.
    pub fn wake_update(&self) {
        if self.window.strong_count() != 0 && self.wake_pending.arm() {
            let _ = self.proxy.send_event(WindowUserEvent::WakeUpdate(self.id));
        }
    }

    /// Requests one redraw on the window's event loop.
    ///
    /// This is safe to call from any thread without blocking. On macOS, calling
    /// `winit::Window::request_redraw` from a non-main thread dispatches
    /// synchronously onto the main queue (`dispatch_sync`), which can stall or
    /// deadlock background workers; routing through the `EventLoopProxy` wakes
    /// the main `CFRunLoop` asynchronously instead. Multiple requests are
    /// coalesced into a single wakeup.
    pub fn request_redraw(&self) {
        if self.window.strong_count() == 0 {
            return;
        }
        if !self.redraw_queued.swap(true, Ordering::AcqRel) {
            let _ = self
                .proxy
                .send_event(WindowUserEvent::RequestRedraw(self.id));
        }
    }

    /// Asks the event loop to wake at `deadline`.
    ///
    /// The deadline triggers an update even if drawing is suppressed.
    /// A view that wants a frame signals this via [`WindowView::needs_redraw`].
    /// The handle holds
    /// only a weak reference to the window, so calling this after the
    /// window has closed is a no-op.
    ///
    /// A later deadline replaces an earlier one: the application knows
    /// which timer is next and publishes that deadline.
    pub fn request_wake_at(&self, deadline: Instant) {
        if self.window.strong_count() == 0 {
            return;
        }
        let _ = self.proxy.send_event(WindowUserEvent::WakeAt {
            id: self.id,
            deadline,
        });
    }

    /// Starts an operating-system window drag.
    ///
    /// Call this after a primary-button press in a custom title bar. The
    /// platform keeps the drag until the button is released and handles
    /// snapping and edge resize where supported.
    ///
    /// On macOS this must be called on the main thread (where the active
    /// `NSEvent` lives); calling from a background thread returns an error
    /// immediately rather than blocking on the main queue.
    pub fn drag_window(&self) -> Result<(), WindowError> {
        #[cfg(target_os = "macos")]
        if objc2_foundation::MainThreadMarker::new().is_none() {
            return Err(WindowError::EventLoop(
                "drag_window must be called on the main thread".into(),
            ));
        }
        let window = self
            .window
            .upgrade()
            .ok_or_else(|| WindowError::EventLoop("window is closed".into()))?;
        window
            .drag_window()
            .map_err(|error| WindowError::EventLoop(error.to_string()))
    }

    /// Starts an operating-system resize drag from `direction`.
    ///
    /// Call this after a primary-button press in a custom resize border.
    ///
    /// On macOS this must be called on the main thread; calling from a
    /// background thread returns an error immediately rather than blocking on
    /// the main queue.
    pub fn resize_window(&self, direction: WindowResizeDirection) -> Result<(), WindowError> {
        #[cfg(target_os = "macos")]
        if objc2_foundation::MainThreadMarker::new().is_none() {
            return Err(WindowError::EventLoop(
                "resize_window must be called on the main thread".into(),
            ));
        }
        let window = self
            .window
            .upgrade()
            .ok_or_else(|| WindowError::EventLoop("window is closed".into()))?;
        window
            .drag_resize_window(direction.into())
            .map_err(|error| WindowError::EventLoop(error.to_string()))
    }

    /// Minimizes the window.
    ///
    /// Safe to call from any thread; the operation is queued on the event loop
    /// so background workers never block on the main thread.
    pub fn minimize(&self) {
        if self.window.strong_count() > 0 {
            let _ = self
                .proxy
                .send_event(WindowUserEvent::MinimizeWindow(self.id));
        }
    }

    /// Toggles the maximized state.
    ///
    /// Safe to call from any thread; the operation is queued on the event loop
    /// so background workers never block on the main thread.
    pub fn toggle_maximized(&self) {
        if self.window.strong_count() > 0 {
            let _ = self
                .proxy
                .send_event(WindowUserEvent::ToggleMaximizeWindow(self.id));
        }
    }

    /// Sets the application-drawn maximize/restore button rectangle.
    ///
    /// The rectangle is in physical client pixels and uses half-open bounds.
    /// It takes effect only when the window was opened with
    /// [`WindowOptions::with_snap_layouts`] on Windows; on other platforms this
    /// is a no-op. Update it whenever the button moves, including after a
    /// resize or DPI change, and pass `None` when the button is hidden.
    ///
    /// While set, the rectangle is non-client: Windows can show the Snap
    /// Layouts flyout on hover, and clicks maximize or restore the window. The
    /// view does not receive pointer hover or press events inside it, so the
    /// button should be painted with a platform-managed system appearance.
    pub fn set_snap_layout_button(&self, rect: Option<Rect>) {
        self.snap.set_button(rect);
    }

    /// Queues closing the window.
    pub fn close(&self) -> Result<(), WindowError> {
        if self.window.strong_count() == 0 {
            return Err(WindowError::EventLoop("window is closed".into()));
        }
        self.proxy
            .send_event(WindowUserEvent::CloseWindow(self.id))
            .map_err(|_| WindowError::EventLoop("event loop closed".into()))
    }

    /// Shows or hides the window (for example, minimizing to a system tray).
    ///
    /// Safe to call from any thread; the visibility change is executed on the
    /// window's event loop.
    pub fn set_visible(&self, visible: bool) {
        if self.window.strong_count() > 0 {
            let _ = self.proxy.send_event(WindowUserEvent::SetVisible {
                id: self.id,
                visible,
            });
        }
    }

    /// Restores the window from a hidden or minimized state, brings it to the
    /// foreground, focuses it, and requests a fresh redraw.
    ///
    /// Safe to call from any thread (such as a [`SystemTray`] callback).
    pub fn show_and_focus(&self) {
        if self.window.strong_count() > 0 {
            let _ = self
                .proxy
                .send_event(WindowUserEvent::ShowAndFocus(self.id));
        }
    }

    /// Returns `true` when the window is currently in fullscreen mode.
    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen.load(Ordering::Acquire)
    }

    /// Toggles fullscreen mode on the window.
    pub fn toggle_fullscreen(&self) {
        if self.window.strong_count() > 0 {
            let _ = self
                .proxy
                .send_event(WindowUserEvent::ToggleFullscreen(self.id));
        }
    }

    /// Performs the platform's native titlebar double-click action (on macOS,
    /// honors `AppleActionOnDoubleClick` for Zoom / Minimize / None; elsewhere
    /// toggles maximized).
    pub fn perform_titlebar_double_click(&self) {
        if self.window.strong_count() > 0 {
            let _ = self
                .proxy
                .send_event(WindowUserEvent::TitlebarDoubleClick(self.id));
        }
    }

    /// Updates the native window chrome appearance (`true` = dark, `false` = light).
    ///
    /// On macOS this switches `NSWindow.appearance` between Dark Aqua and Aqua
    /// so traffic lights, shadows, and native sheets match the app theme.
    pub fn set_window_appearance(&self, dark: bool) {
        if self.window.strong_count() > 0 {
            let _ = self
                .proxy
                .send_event(WindowUserEvent::SetAppearance { id: self.id, dark });
        }
    }

    /// Updates the native window background color used during resize and behind
    /// unpainted pixels.
    pub fn set_background_color(&self, color: [u8; 3]) {
        if self.window.strong_count() > 0 {
            let _ = self
                .proxy
                .send_event(WindowUserEvent::SetBackgroundColor { id: self.id, color });
        }
    }

    /// Updates the integrated titlebar height (in logical points) so platform
    /// window controls (such as macOS traffic lights) stay vertically centered
    /// after live UI zoom changes. No-op on platforms without OS-drawn
    /// integrated titlebar controls.
    pub fn set_integrated_titlebar_height(&self, height: f32) {
        self.set_unified_titlebar_height(height);
    }

    /// Returns platform-resolved integrated titlebar layout metrics (leading
    /// traffic-light safe area and whether the application should draw window
    /// control buttons) adjusted for `ui_scale`.
    pub fn titlebar_metrics(&self, ui_scale: f32) -> TitlebarMetrics {
        TitlebarMetrics::for_current_platform(self.is_fullscreen(), ui_scale)
    }

    /// Updates the macOS unified titlebar height (in logical points) so the
    /// native traffic lights stay vertically centered after UI zoom changes.
    pub fn set_unified_titlebar_height(&self, height: f32) {
        if self.window.strong_count() > 0 {
            let _ = self
                .proxy
                .send_event(WindowUserEvent::SetUnifiedTitlebarHeight {
                    id: self.id,
                    height,
                });
        }
    }

    /// Updates the window title asynchronously on the event loop thread.
    ///
    /// Safe to call from any thread; calling after the window has closed is a
    /// no-op.
    pub fn set_title(&self, title: impl Into<String>) {
        if self.window.strong_count() > 0 {
            let _ = self.proxy.send_event(WindowUserEvent::SetTitle {
                id: self.id,
                title: title.into(),
            });
        }
    }

    /// Starts an asynchronous native file, folder, or message dialog parented
    /// to this window.
    ///
    /// Safe to call from any thread without blocking the event loop. Returns
    /// `Err(DesktopError::Unavailable(_))` immediately if the window or event
    /// loop has already closed; once `Ok(())` is returned, `complete` is
    /// guaranteed to be called once with the dialog result.
    pub fn begin_dialog(
        &self,
        request: meneau_core::DesktopDialogRequest,
        complete: impl FnOnce(meneau_core::DesktopDialogResponse) + Send + 'static,
    ) -> Result<(), meneau_core::DesktopError> {
        if self.window.strong_count() == 0 {
            return Err(meneau_core::DesktopError::Unavailable(
                "window is closed".into(),
            ));
        }
        self.proxy
            .send_event(WindowUserEvent::BeginDialog {
                id: self.id,
                request,
                complete: Box::new(complete),
            })
            .map_err(|_| meneau_core::DesktopError::Unavailable("event loop closed".into()))
    }
}

impl fmt::Debug for RedrawHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RedrawHandle")
            .field("window_refs", &self.window.strong_count())
            .finish()
    }
}

/// A cloneable handle to one window in a multi-window event loop.
///
/// The handle can open and close windows from any thread. Requests are queued
/// on the event loop and may be processed after the current callback returns.
#[derive(Clone)]
pub struct WindowHandle {
    pub(crate) id: WindowId,
    pub(crate) index: usize,
    pub(crate) proxy: EventLoopProxy<WindowUserEvent>,
}

impl WindowHandle {
    /// The application-assigned index of this window.
    ///
    /// Indices are allocated in creation order and are stable for the life of
    /// the window, even after other windows close.
    pub const fn index(&self) -> usize {
        self.index
    }

    /// Queues a new window with `options`.
    ///
    /// The view factory supplied to [`run_multi`] creates the new view. This
    /// returns once the request is queued, not when the window exists.
    ///
    /// A run started with [`run`] has no second view to hand out; the
    /// request ends the run with [`WindowError::SingleWindow`].
    pub fn open(&self, options: WindowOptions) -> Result<(), WindowError> {
        self.proxy
            .send_event(WindowUserEvent::OpenWindow(options))
            .map_err(|_| WindowError::EventLoop("event loop closed".into()))
    }

    /// Queues closing this window.
    ///
    /// The event loop exits after the last window closes.
    pub fn close(&self) -> Result<(), WindowError> {
        self.send(WindowUserEvent::CloseWindow(self.id))
    }

    /// Queues focusing this window.
    ///
    /// The operating system may refuse focus requests from a background
    /// process; this reports only that the request was queued.
    pub fn focus(&self) -> Result<(), WindowError> {
        self.send(WindowUserEvent::FocusWindow(self.id))
    }

    /// Queues minimizing this window.
    pub fn minimize(&self) -> Result<(), WindowError> {
        self.send(WindowUserEvent::MinimizeWindow(self.id))
    }

    /// Queues toggling this window's maximized state.
    pub fn toggle_maximized(&self) -> Result<(), WindowError> {
        self.send(WindowUserEvent::ToggleMaximizeWindow(self.id))
    }

    fn send(&self, event: WindowUserEvent) -> Result<(), WindowError> {
        self.proxy
            .send_event(event)
            .map_err(|_| WindowError::EventLoop("event loop closed".into()))
    }
}

impl fmt::Debug for WindowHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WindowHandle")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

pub(crate) enum WindowUserEvent {
    Accessibility(accesskit_winit::Event),
    OpenWindow(WindowOptions),
    CloseWindow(WindowId),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    QuitRequested,
    FocusWindow(WindowId),
    MinimizeWindow(WindowId),
    ToggleMaximizeWindow(WindowId),
    WakeUpdate(WindowId),
    RequestRedraw(WindowId),
    ToggleFullscreen(WindowId),
    TitlebarDoubleClick(WindowId),
    SetAppearance {
        id: WindowId,
        dark: bool,
    },
    SetBackgroundColor {
        id: WindowId,
        color: [u8; 3],
    },
    SetUnifiedTitlebarHeight {
        id: WindowId,
        height: f32,
    },
    /// The graphics device the windows share was lost.
    DeviceLost {
        generation: DeviceGeneration,
        reason: DeviceLostReason,
        message: String,
    },
    /// A device or power state change observed by one window.
    ///
    /// The Windows system-event subclass is the only source of these: on the
    /// other platforms the framework reports suspend and resume through the
    /// application lifecycle instead, so the variant does not exist there.
    #[cfg(windows)]
    Device {
        /// The window that observed the change.
        id: WindowId,
        /// The change itself.
        event: DeviceEvent,
    },
    /// Asks the event loop to wake at a deadline so a timer fires on time.
    WakeAt {
        id: WindowId,
        deadline: Instant,
    },
    SetVisible {
        id: WindowId,
        visible: bool,
    },
    ShowAndFocus(WindowId),
    SetTitle {
        id: WindowId,
        title: String,
    },
    BeginDialog {
        id: WindowId,
        request: meneau_core::DesktopDialogRequest,
        complete: crate::dialog::DialogCompletion,
    },
}

impl From<accesskit_winit::Event> for WindowUserEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Accessibility(event)
    }
}
