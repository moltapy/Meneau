//! Windows, surfaces, and the event loop for Meneau.
//!
//! Most desktop applications should start from the top-level `meneau` crate's
//! `Application` host rather than implementing [`WindowView`] directly. This
//! crate provides the lower-level `winit` window and `wgpu` surface plumbing,
//! where custom hosts implement [`WindowView`]: it receives a [`Viewport`] on
//! resize and returns a [`Frame`] when the window asks for a redraw.
//!
//! The window layer redraws on demand. It does not spin a frame loop while the
//! content is idle. A [`RedrawHandle`] lets views and background tasks ask for
//! another frame without owning the window. IME events are delivered as
//! [`ImeEvent`] values, with a physical-pixel cursor area supplied by the view.
//! Losing focus disables platform IME and emits [`ImeEvent::Disabled`] so the
//! view can clear its preedit state. The window reports the platform's
//! preferred light or dark appearance through
//! [`WindowView::system_color_scheme_changed`] when it opens and whenever the
//! user changes the system theme.
//!
//! Scroll, pointer, routed key events, and committed keyboard text arrive
//! through [`InputEvent`]; IME composition still arrives through
//! [`WindowView::ime_event`]. [`SystemClipboard`] implements the core
//! clipboard trait using the Windows clipboard, macOS pasteboard or Linux
//! Wayland/X11 selection. Headless callers can explicitly install
//! [`meneau_core::MemoryClipboard`]. Pointer positions are physical window
//! pixels, matching the coordinate space of the window viewport and painted
//! scenes. Before each
//! frame, [`WindowView::prepare`] runs and is timed separately from surface
//! acquisition, so views can shape newly visible lines in the measured phase.
//! After each presented frame, [`WindowView::frame_stats`] receives
//! [`FrameStats`] with CPU phase timings and renderer work counts.
//! [`FrameStats::input_to_present`] measures from the earliest input handled
//! since the previous presented frame through return of `Queue::present`;
//! [`FrameStats::since_last_frame`] measures present-return-to-present-return
//! spacing. These are in-process measurements, not OS queue or compositor
//! latency. [`ChromeTrace`] streams the presented frames as Chrome Trace Event
//! complete events; phase starts are reconstructed from the measured durations
//! and timestamps are relative to trace creation.
//!
//! A [`Frame`] can return explicit [`Damage`] regions. The window paints into
//! a retained offscreen target, clears and repaints only those regions, and
//! blits the full target to the surface. The first frame, resizes, and target
//! reconfiguration force a full repaint so undefined contents are never
//! presented. [`Damage::None`] acquires no surface texture and presents
//! nothing, so idle frames do not pay a full-surface blit. Damage is
//! view-supplied by default; [`Frame::with_automatic_damage`] opts into a
//! conservative scene diff.
//!
//! Accessibility uses AccessKit. Views return an [`A11yTree`] from
//! [`WindowView::accessibility`]; the window owns the platform adapter, sends
//! tree updates when it becomes active, and routes the actions the adapter
//! advertises back through [`WindowView::accessibility_action`] as
//! [`A11yAction`] values: `Click`, `Focus`, `Increment`, `Decrement`,
//! `Expand`, `Collapse`, `SetNumericValue`, `Scroll`, and
//! `SetScrollOffset`. A value-changing action that carries no usable payload
//! is dropped instead of being reported with a substitute. The adapter is
//! installed before the window becomes visible, so assistive technology never
//! sees a partially initialized tree.
//!
//! Pointer input carries a [`PointerId`] and, on presses and releases, a
//! [`ClickCount`]. The window tracks pressed buttons and emits
//! [`PointerEvent::Cancelled`] when it loses focus, so drag owners can release
//! their state even if the matching button-up never arrives. Moves and releases
//! outside the window still reach the view while the platform holds the pointer
//! capture; a final [`PointerEvent::Left`] follows the release that ends such a
//! drag outside.
//!
//! Native file drags reach [`WindowView::input`] as
//! [`InputEvent::FileDrop`]. The platform reports one path per event, so a
//! multi-file drop arrives as consecutive [`FileDropEvent::Dropped`] values;
//! [`FileDropEvent::Cancelled`] ends the hover state. These events do not carry
//! a pointer position, and internal drag-and-drop remains application-owned
//! pointer routing.
//!
//! # The graphics device
//!
//! Every window of an application shares one graphics device, so an
//! application with several windows still asks the driver for one device
//! instead of one per window. The driver can lose that device at any time.
//! The event loop pauses submissions and recreates graphics resources for all
//! windows together. Host and view state survive even a failed recovery.
//!
//! # Surface format
//!
//! By default the renderer blends in gamma space and requests a non-sRGB
//! surface format (`Bgra8Unorm` or `Rgba8Unorm`). Set
//! [`WindowOptions::with_srgb`] to request an sRGB surface instead; the
//! renderer then converts scene colors to linear space before blending, and
//! colors are encoded by the sRGB target.
//!
//! A surface that does not offer the requested color space is not a failure.
//! The window falls back to the 8-bit format of the opposite color space,
//! which the renderer detects through the format and adapts its blending to,
//! and then to any format the surface offers before it gives up. The surface
//! may therefore blend in the other color space than the one the option
//! asked for. [`WindowError::UnsupportedSurface`] is reported only when the
//! surface offers no usable format or no default configuration at all.
//!
//! Presentation defaults to FIFO vsync, which follows the monitor refresh rate
//! (including 120 Hz and 144 Hz displays). [`WindowOptions::with_present_mode`]
//! selects an adaptive or uncapped mode when the surface supports it. Variable
//! refresh rate itself is controlled by the graphics driver and display; the
//! requested present mode only permits pacing changes.

#![warn(missing_docs)]

mod accessibility;
mod chrome_trace;
#[cfg(windows)]
mod clipboard;
#[cfg(target_os = "linux")]
mod clipboard_linux;
#[cfg(target_os = "macos")]
mod clipboard_macos;
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod clipboard_stub;
#[cfg(target_os = "linux")]
pub use clipboard_linux::SystemClipboard;
#[cfg(windows)]
mod custom_resize;
mod damage;
pub mod desktop_open;
pub mod dialog;
#[cfg(windows)]
mod erase_background;
mod gpu;
mod input;
mod locale;
pub use locale::system_locale_tag;
#[cfg(target_os = "macos")]
mod macos_window;
mod options;
mod presentation;
pub use presentation::PresentationOutcome;
mod app;
mod event_loop;
mod handles;
#[cfg(windows)]
mod snap;
#[cfg(not(windows))]
mod snap_stub;
#[cfg(windows)]
mod system_events;
mod tray;
mod view;
mod window_state;

pub use chrome_trace::ChromeTrace;
#[cfg(windows)]
pub use clipboard::SystemClipboard;
#[cfg(target_os = "macos")]
pub use clipboard_macos::SystemClipboard;
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub use clipboard_stub::SystemClipboard;
pub use damage::Frame;
pub use input::{DeviceEvent, ImeEvent};
pub use meneau_core::{DesktopPoint, DeviceRect, WindowInput};
pub use options::{
    DeviceLostReason, FrameStats, PlatformFeature, TitlebarMetrics, Viewport, WindowError,
    WindowOptions, WindowPresentMode, WindowResizeDirection,
};
#[cfg(not(windows))]
use snap_stub as snap;
pub use tray::{SystemTray, TrayConfig, TrayError, TrayEvent, TrayMenuEntry};

pub use app::{DeviceGeneration, can_present};
pub use handles::{RedrawHandle, WindowHandle};
pub use meneau_core::{
    A11yScroll, ClickCount, CursorIcon, Damage, FileDropEvent, InputBatchId, InputEvent, InputKey,
    KeyState, Modifiers, PointerButton, PointerContact, PointerEvent, PointerId, PointerTilt,
    ScrollDelta, SystemColorScheme,
};
pub use meneau_render::{RenderLayer, RenderStats};
pub use view::WindowView;

#[cfg(doc)]
use meneau_core::{A11yAction, A11yTree, ElementId};
use meneau_text::CosmicTextEngine;
use winit::event_loop::EventLoop;

#[cfg(test)]
use app::RecoveryWindow;
use app::WindowApp;
pub(crate) use handles::{UpdateWake, WindowUserEvent};

/// Runs a window with `view` until it closes.
///
/// This blocks the calling thread. On platforms that require the event loop on
/// the main thread, call it from `main`.
///
/// This API serves exactly one window. A view that asks for another one
/// through [`WindowHandle::open`] has no second view to hand out, so the
/// run ends with [`WindowError::SingleWindow`] instead of failing inside
/// the event loop. Use [`run_multi`] when the application opens more
/// windows.
pub fn run<V: WindowView + 'static>(view: V, options: WindowOptions) -> Result<(), WindowError> {
    run_multi_with(vec![options], single_window_factory(view))
}

/// Creates the view factory of a single-window run.
///
/// The factory hands out the one view it owns and reports
/// [`WindowError::SingleWindow`] for every later request.
fn single_window_factory<V: WindowView + 'static>(
    view: V,
) -> impl FnMut(usize, &WindowOptions) -> Result<Box<dyn WindowView>, WindowError> + 'static {
    let mut view = Some(view);
    move |_index, _options| match view.take() {
        Some(view) => Ok(Box::new(view) as Box<dyn WindowView>),
        None => Err(WindowError::SingleWindow),
    }
}

/// Runs a multi-window application until the last window closes.
///
/// `options` creates the initial windows in order. Whenever the event loop
/// needs another view, `factory` receives a stable creation index and the
/// window options. Views can clone the [`WindowHandle`] from
/// [`WindowView::window_opened`] to open or close windows later.
///
/// This blocks the calling thread. On platforms that require the event loop on
/// the main thread, call it from `main`.
pub fn run_multi<F>(options: Vec<WindowOptions>, mut factory: F) -> Result<(), WindowError>
where
    F: FnMut(usize, &WindowOptions) -> Box<dyn WindowView> + 'static,
{
    run_multi_with(options, move |index, options| Ok(factory(index, options)))
}

/// Runs a multi-window application whose factory can refuse to create a view.
fn run_multi_with<F>(options: Vec<WindowOptions>, factory: F) -> Result<(), WindowError>
where
    F: FnMut(usize, &WindowOptions) -> Result<Box<dyn WindowView>, WindowError> + 'static,
{
    let event_loop = EventLoop::<WindowUserEvent>::with_user_event()
        .build()
        .map_err(|error| WindowError::EventLoop(error.to_string()))?;
    let proxy = event_loop.create_proxy();
    let mut app = WindowApp {
        factory: Box::new(factory),
        pending: options,
        next_index: 0,
        fonts: CosmicTextEngine::new(),
        proxy,
        slots: Vec::new(),
        gpu: None,
        generation: DeviceGeneration::default(),
        started: false,
        error: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|error| WindowError::EventLoop(error.to_string()))?;
    match app.error.take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
