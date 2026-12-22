//! Application-driven window resizing.
//!
//! The native Windows resize loop is modal: it runs inside `DefWindowProc`
//! until the mouse is released, and it resizes the window before the
//! application has a frame for the new size. This module removes the native
//! sizing frame, turns border hits into client hits (including the top band
//! of the caption, which would otherwise move the window), and drives the
//! resize itself.
//!
//! Each pointer move runs one *resize step* synchronously, inside the window
//! procedure:
//!
//! 1. read the pointer and compute the rectangle it asks for,
//! 2. lay out and paint the content for that size,
//! 3. commit the new window rectangle and the new frame back to back.
//!
//! The window never changes size without a matching frame, so there is no
//! exposed strip to fill and no content that visibly catches up afterwards.
//! The step is delivered as a `WM_PAINT` sent with `RDW_UPDATENOW`: pointer
//! messages outrank queued paint messages, so a resize that waits for the
//! regular `WM_PAINT` is starved for as long as the pointer keeps moving.
//!
//! The pointer is read when the step starts painting, not when its message
//! was queued, and queued pointer moves are collapsed into one step.
//!
//! "Back to back" is not enough on its own. The compositor picks up a new
//! window rectangle until just before a refresh, but a presented frame has to
//! arrive several milliseconds earlier to be shown at that refresh. Committed
//! together late in a refresh interval, the rectangle is shown one refresh
//! before its frame. [`FrameClock`] therefore times the step against the
//! refresh: painting ends shortly before a refresh, a growing frame is
//! presented at once, and the rectangle follows right after the refresh. The
//! compositor then has both for the same frame, with the frame a few
//! milliseconds ahead. The pointer is read as late as that schedule allows.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows_sys::Win32::Graphics::Gdi::{
    RDW_INTERNALPAINT, RDW_UPDATENOW, RedrawWindow, ScreenToClient,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowRect, HTBORDER, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, IsZoomed, MSG, PM_NOREMOVE, PeekMessageW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WM_CAPTURECHANGED,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDOWN,
    WS_THICKFRAME,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::options::resize_inner_bounds_px;
use crate::{WindowError, WindowOptions};
// The helper lives in the Windows `snap` module, which is Windows-only like
// this module; the non-Windows placeholder does not provide it. Importing it
// here keeps that dependency visible instead of hiding it in a qualified
// call.
use crate::snap::point_from_lparam;

const SUBCLASS_ID: usize = 0x4D45_4E52; // "MENR"
/// Resize edge hit-band depth in logical pixels (scaled by live window DPI).
///
/// Kept narrow (6 logical px) so client edge controls such as scrollbars keep
/// their interactive strip while still giving a comfortable grab zone on
/// high-DPI displays.
const EDGE_LOGICAL: f64 = 6.0;

/// Depth, in logical pixels, of the caption band that resizes the top edge.
///
/// Matches the thickness Windows gives the native sizing border, so the top
/// edge of the window behaves like a frame even though the frame is stripped.
const CAPTION_TOP_BAND_LOGICAL: f64 = 8.0;

fn sanitize_scale(scale_factor: f64) -> f64 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    }
}

fn scale_logical(logical: f64, scale_factor: f64) -> i32 {
    (logical * sanitize_scale(scale_factor)).round().max(1.0) as i32
}

fn edge_px(scale_factor: f64) -> i32 {
    scale_logical(EDGE_LOGICAL, scale_factor)
}

fn caption_top_band_px(scale_factor: f64) -> i32 {
    scale_logical(CAPTION_TOP_BAND_LOGICAL, scale_factor)
}

/// Share of a refresh interval, counted from the refresh, in which a
/// rectangle may be committed.
///
/// Measured on a 60 Hz desktop that renders on one adapter and displays on
/// another: a present issued in the first 8 ms after a refresh shared a
/// compositor frame with the rectangle committed after it in 42 of 44
/// frames; issued 12 ms or later, in 2 of 13. A commit spends about 1 ms
/// before its present call, so commits are limited to the first quarter of
/// the interval. Other refresh rates use the same share of their interval,
/// which has not been measured.
const COMMIT_WINDOW_PER_MILLE: i64 = 250;

/// Point in the refresh interval that painting aims to finish at.
///
/// Shortly before a refresh. A growing frame is presented right there and
/// its rectangle is committed after the refresh, which puts the present this
/// far ahead of the rectangle, on top of the room the commit window leaves.
/// A paint that overruns still commits inside the window.
const COMMIT_AIM_PER_MILLE: i64 = 900;

/// Distance kept from the refresh itself when waiting for the window to
/// open, so a late wake-up or a slightly stale clock cannot commit just
/// before the refresh.
const COMMIT_GUARD_PER_MILLE: i64 = 30;

/// Longest paint, as a share of the refresh interval, that is still delayed
/// to end on the aim point. A slower paint cannot commit every refresh
/// anyway, so it starts immediately.
const PACED_WORK_PER_MILLE: i64 = 800;

/// Largest relative difference between the compositor's refresh period and
/// the monitor's for the two to count as the same clock.
const REFRESH_TOLERANCE: f64 = 0.05;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Direction {
    pub(crate) left: bool,
    pub(crate) right: bool,
    pub(crate) top: bool,
    pub(crate) bottom: bool,
}

impl Direction {
    pub(crate) fn any(self) -> bool {
        self.left || self.right || self.top || self.bottom
    }
}

#[derive(Clone, Copy, Debug)]
struct Outer {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

impl Outer {
    fn right(self) -> i32 {
        self.left + self.width
    }

    fn bottom(self) -> i32 {
        self.top + self.height
    }

    fn rect(self) -> (i32, i32, i32, i32) {
        (self.left, self.top, self.width, self.height)
    }
}

/// A window rectangle requested by the pointer, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResizeTarget {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    /// Client size the window has at this rectangle.
    ///
    /// The step paints this size before the window is resized, so it has to
    /// be known without asking the window.
    pub(crate) inner_width: u32,
    pub(crate) inner_height: u32,
}

impl ResizeTarget {
    pub(crate) fn outer(self) -> (i32, i32, i32, i32) {
        (self.left, self.top, self.width, self.height)
    }

    pub(crate) fn inner(self) -> (u32, u32) {
        (self.inner_width, self.inner_height)
    }
}

/// Resize state shared between the window procedure and the event loop.
///
/// Both run on the window's thread. The lock is never held across a call that
/// can send window messages, because those re-enter the window procedure.
pub(crate) struct ResizeStatus {
    /// The border drag that owns mouse capture.
    drag: Option<Drag>,
    /// Rectangle the next resize step commits.
    target: Option<ResizeTarget>,
    /// Live window DPI scale factor used to convert logical resize bounds into physical pixels.
    scale_factor: f64,
    /// Minimum inner client size from the window options, in logical pixels.
    ///
    /// `None` leaves the drag free to shrink the window arbitrarily small.
    min_size: Option<(u32, u32)>,
    /// Maximum inner client size from the window options, in logical pixels.
    ///
    /// `None` leaves the upper bound open.
    max_size: Option<(u32, u32)>,
}

impl Default for ResizeStatus {
    fn default() -> Self {
        Self {
            drag: None,
            target: None,
            scale_factor: 1.0,
            min_size: None,
            max_size: None,
        }
    }
}

pub(crate) type ResizeShared = Arc<Mutex<ResizeStatus>>;

fn lock(shared: &ResizeShared) -> MutexGuard<'_, ResizeStatus> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

struct SubclassState {
    status: ResizeShared,
}

#[derive(Clone, Copy)]
struct Drag {
    direction: Direction,
    start: Outer,
    start_cursor: POINT,
    min_width: i32,
    min_height: i32,
    max_width: i32,
    max_height: i32,
    border_width: i32,
    border_height: i32,
}

fn hwnd(window: &Window) -> Result<HWND, WindowError> {
    let handle = window.window_handle().map_err(|error| {
        WindowError::Window(format!("failed to read the window handle: {error}"))
    })?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err(WindowError::Window(
            "the window did not expose a Win32 handle".into(),
        ));
    };
    Ok(handle.hwnd.get() as HWND)
}

fn outer_rect(hwnd: HWND) -> Option<Outer> {
    let mut rect = RECT::default();
    // SAFETY: `hwnd` is the live window and `rect` is an initialized rect
    // the call fills in.
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return None;
    }
    Some(Outer {
        left: rect.left,
        top: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    })
}

/// Whether a caption hit at `screen_y` belongs to the top resize band of a
/// window whose outer top edge is `outer`.
fn caption_top_resizes(screen_y: i32, outer: Option<Outer>, scale_factor: f64) -> bool {
    let Some(outer) = outer else {
        return false;
    };
    screen_y < outer.top + caption_top_band_px(scale_factor)
}

/// Removes the native sizing frame so Windows cannot start the modal resize
/// loop. The caption and maximize button remain native.
pub(crate) fn strip_native_frame(window: &Window) -> Result<(), WindowError> {
    let hwnd = hwnd(window)?;
    // SAFETY: `hwnd` is the live window the subclass is installed on. The
    // style is read and written through that same window, and the change is
    // applied with `SetWindowPos` so the window keeps its size and position.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let thick_frame = WS_THICKFRAME as isize;
        if style & thick_frame != 0 {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style & !thick_frame);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    Ok(())
}

/// `options` supplies the inner client size bounds the drag clamps to, so a
/// window keeps the minimum and maximum it was opened with instead of a
/// minimum of the resize path's own.
pub(crate) fn install(
    window: &Window,
    options: &WindowOptions,
) -> Result<ResizeShared, WindowError> {
    let hwnd = hwnd(window)?;
    strip_native_frame(window)?;
    let status = Arc::new(Mutex::new(ResizeStatus {
        scale_factor: sanitize_scale(window.scale_factor()),
        min_size: options.min_size,
        max_size: options.max_size,
        ..ResizeStatus::default()
    }));
    let state = Box::into_raw(Box::new(SubclassState {
        status: Arc::clone(&status),
    }));
    // SAFETY: `hwnd` is the window handle the platform gave winit, so it
    // names a live window. `subclass_proc` has the signature the shell API
    // requires, and `state` is the pointer `Box::into_raw` produced: the
    // subclass owns it until `WM_NCDESTROY` removes the subclass and frees
    // it.
    let installed =
        unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, state as usize) };
    if installed == 0 {
        // SAFETY: the call above failed, so the shell did not take the
        // reference data. `state` came from `Box::into_raw` and is not
        // aliased anywhere else, so reclaiming it here frees it once.
        unsafe {
            drop(Box::from_raw(state));
        }
        return Err(WindowError::Window(
            "failed to install the custom resize subclass".into(),
        ));
    }
    Ok(status)
}

/// Returns the rectangle the next resize step should commit.
///
/// While a drag is active this reads the pointer again, so the step paints
/// the newest position instead of the one that queued it.
pub(crate) fn pending_target(shared: &ResizeShared) -> Option<ResizeTarget> {
    let drag = lock(shared).drag;
    let live = drag.and_then(|drag| drag.propose());
    let mut status = lock(shared);
    if live.is_some() && status.drag.is_some() {
        status.target = live;
    }
    status.target
}

/// Marks `target` as handled unless a newer rectangle replaced it.
pub(crate) fn finish_target(shared: &ResizeShared, target: ResizeTarget) {
    let mut status = lock(shared);
    if status.target == Some(target) {
        status.target = None;
    }
}

/// Updates the live DPI scale factor used for logical-to-physical resize metrics.
pub(crate) fn set_scale_factor(shared: &ResizeShared, scale_factor: f64) {
    lock(shared).scale_factor = sanitize_scale(scale_factor);
}

/// Drops the pending rectangle without committing it.
pub(crate) fn discard_target(shared: &ResizeShared) {
    lock(shared).target = None;
}

/// Edges moved by the drag that currently owns mouse capture.
pub(crate) fn active_direction(shared: &ResizeShared) -> Option<Direction> {
    lock(shared).drag.map(|drag| drag.direction)
}

/// True while a border drag is in progress.
pub(crate) fn is_dragging(shared: &ResizeShared) -> bool {
    lock(shared).drag.is_some()
}

/// True while a rectangle is waiting for a resize step.
pub(crate) fn has_target(shared: &ResizeShared) -> bool {
    lock(shared).target.is_some()
}

pub(crate) fn current_outer(window: &Window) -> Option<(i32, i32, i32, i32)> {
    let hwnd = hwnd(window).ok()?;
    outer_rect(hwnd).map(Outer::rect)
}

/// Moves the window to `target`.
pub(crate) fn set_outer(window: &Window, target: ResizeTarget) {
    let Ok(hwnd) = hwnd(window) else {
        return;
    };
    // SAFETY: `hwnd` is the live window and the call only moves and resizes
    // it. The null insert-after window keeps the z-order unchanged.
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            target.left,
            target.top,
            target.width,
            target.height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

/// The compositor's refresh clock, in performance-counter ticks.
///
/// Read once per resize step. The refresh time is extrapolated from the last
/// one the compositor reported, so the clock stays usable between its
/// updates.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameClock {
    refresh: i64,
    period: i64,
    frequency: i64,
}

impl FrameClock {
    /// Reads the compositor timing for a window on a monitor refreshing at
    /// `monitor_millihertz`.
    ///
    /// Returns `None` when composition timing is unavailable, or when it
    /// describes another refresh rate than the monitor's. The compositor
    /// reports the timing of one monitor, and its phase means nothing on a
    /// monitor that refreshes at a different rate.
    pub(crate) fn read(monitor_millihertz: Option<u32>) -> Option<Self> {
        let mut timing = DWM_TIMING_INFO {
            cbSize: size_of::<DWM_TIMING_INFO>() as u32,
            ..DWM_TIMING_INFO::default()
        };
        // SAFETY: `timing` is an initialized struct with its size field set,
        // and the null window asks for the timing of the primary monitor.
        if unsafe { DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut timing) } != 0 {
            return None;
        }
        let mut frequency = 0i64;
        // SAFETY: `frequency` is an initialized counter the call fills in.
        if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 || frequency <= 0 {
            return None;
        }
        // Copy out of the packed struct before use.
        let refresh = timing.qpcVBlank;
        let period = timing.qpcRefreshPeriod;
        if period == 0 || period > i64::MAX as u64 || refresh > i64::MAX as u64 {
            return None;
        }
        if let Some(millihertz) = monitor_millihertz
            && !period_matches(period as i64, frequency, millihertz)
        {
            return None;
        }
        Some(Self {
            refresh: refresh as i64,
            period: period as i64,
            frequency,
        })
    }

    fn now() -> i64 {
        let mut ticks = 0i64;
        // SAFETY: `ticks` is an initialized counter the call fills in.
        unsafe {
            QueryPerformanceCounter(&mut ticks);
        }
        ticks
    }

    fn phase(&self, now: i64) -> i64 {
        (now - self.refresh).rem_euclid(self.period)
    }

    fn ticks(&self, duration: Duration) -> i64 {
        (duration.as_secs_f64() * self.frequency as f64) as i64
    }

    /// Delays the start of a paint that takes about `work`, so it finishes
    /// shortly before a refresh.
    ///
    /// The pointer is read after this returns. Waiting first keeps that read
    /// as late as the frame allows, instead of painting early and holding a
    /// finished frame until the window opens.
    pub(crate) fn wait_to_start(&self, work: Duration) {
        let now = Self::now();
        let delay = start_delay(self.phase(now), self.period, self.ticks(work));
        self.wait_until(now + delay);
    }

    /// Blocks until a rectangle committed now is first shown at the refresh
    /// after next, the one a frame presented shortly before can still make.
    pub(crate) fn wait_for_commit_window(&self) {
        let now = Self::now();
        let delay = commit_delay(self.phase(now), self.period);
        self.wait_until(now + delay);
    }

    fn wait_until(&self, deadline: i64) {
        let remaining = (deadline - Self::now()).min(self.period);
        if remaining <= 0 {
            return;
        }
        let capped_deadline = Self::now() + remaining;
        // Sleep for the bulk (bounded by one refresh period so a stale DWM
        // clock can never stall the UI thread) and spin for the last millisecond.
        let spin = self.frequency / 1000;
        if remaining > spin {
            let seconds = (remaining - spin) as f64 / self.frequency as f64;
            std::thread::sleep(Duration::from_secs_f64(seconds.min(0.02)));
        }
        while Self::now() < capped_deadline {
            std::hint::spin_loop();
        }
    }
}

/// Whether a refresh period of `period` ticks belongs to a monitor that
/// refreshes at `millihertz`.
fn period_matches(period: i64, frequency: i64, millihertz: u32) -> bool {
    if millihertz == 0 || frequency <= 0 {
        return false;
    }
    let refreshes_per_period = period as f64 / frequency as f64 * f64::from(millihertz) / 1000.0;
    (refreshes_per_period - 1.0).abs() <= REFRESH_TOLERANCE
}

/// Ticks to wait before starting a commit at `phase` ticks after a refresh.
///
/// Zero inside the commit window. Outside it, the wait runs to the next
/// refresh plus a guard distance.
fn commit_delay(phase: i64, period: i64) -> i64 {
    if phase <= period * COMMIT_WINDOW_PER_MILLE / 1000 {
        return 0;
    }
    period - phase + period * COMMIT_GUARD_PER_MILLE / 1000
}

/// Ticks to wait before starting a paint that takes `work` ticks, so it ends
/// where its frame can be committed with the freshest pointer position.
///
/// A paint that would end between the aim point and the end of the following
/// commit window starts now. Any other paint is delayed to end on the next
/// aim point, instead of starting now and holding a finished, older frame
/// until the window opens.
///
/// Returns zero for a paint too long to commit on every refresh: delaying it
/// would only lower the step rate further.
fn start_delay(phase: i64, period: i64, work: i64) -> i64 {
    if work < 0 || work > period * PACED_WORK_PER_MILLE / 1000 {
        return 0;
    }
    let aim = period * COMMIT_AIM_PER_MILLE / 1000;
    let window = period * COMMIT_WINDOW_PER_MILLE / 1000;
    // How far past the aim point the paint ends when it starts now.
    let past_aim = (phase + work - aim).rem_euclid(period);
    if past_aim <= period - aim + window {
        0
    } else {
        period - past_aim
    }
}

/// Drives the application-driven resize.
///
/// The procedure turns the border of the window into a client area the
/// application handles, so a drag on the border resizes the window without
/// the native modal resize loop. Every message it does not consume is
/// forwarded to the next procedure in the chain.
///
/// The `extern "system"` calling convention is the one the shell API
/// declares, so the procedure has to use it: the shell calls it with the
/// arguments of a window procedure and reads the result in the same
/// convention. The procedure runs on the thread that owns the window, which
/// is the event loop thread, so it only touches the state it was given.
///
/// # Safety
///
/// The procedure is an unsafe extern function because the shell calls it
/// through a raw function pointer. The caller guarantees that `hwnd` is the
/// window the subclass was installed on, and that `data` is the reference
/// data `install` handed to the shell, which keeps it alive until the
/// subclass is removed at `WM_NCDESTROY`.
unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        // Free the state before any reference to it exists.
        // SAFETY: the subclass is removed before the reference data is
        // freed, so no later message can reach the state. The pointer is the
        // one `Box::into_raw` produced and it is freed exactly once. The call
        // forwards the message unchanged.
        unsafe {
            RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
            drop(Box::from_raw(data as *mut SubclassState));
            return DefSubclassProc(hwnd, message, wparam, lparam);
        }
    }
    // A shared reference only: a resize step sends messages that re-enter
    // this procedure while the outer call is still running.
    // SAFETY: `data` is the pointer `install` handed to the shell API, which
    // keeps it alive until `WM_NCDESTROY`. The callback only runs while the
    // subclass is installed, so the state is still alive here.
    let state = unsafe { &*(data as *const SubclassState) };
    match message {
        WM_NCHITTEST => {
            // SAFETY: the arguments are the ones the window procedure
            // received, and they are forwarded unchanged.
            let hit = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) } as u32;
            // SAFETY: `hwnd` is the live window the procedure was called for,
            // and the query takes no other argument.
            if unsafe { IsZoomed(hwnd) } != 0 {
                return hit as LRESULT;
            }
            if matches!(
                hit,
                HTBORDER
                    | HTLEFT
                    | HTRIGHT
                    | HTTOP
                    | HTTOPLEFT
                    | HTTOPRIGHT
                    | HTBOTTOM
                    | HTBOTTOMLEFT
                    | HTBOTTOMRIGHT
            ) {
                return HTCLIENT as LRESULT;
            }
            // Without the native sizing frame the whole top strip of the
            // window is caption, so a press on the visible top border would
            // move the window instead of resizing it. The top band of the
            // caption joins the resize edges instead.
            let scale = lock(&state.status).scale_factor;
            if hit == HTCAPTION
                && caption_top_resizes(point_from_lparam(lparam).y, outer_rect(hwnd), scale)
            {
                return HTCLIENT as LRESULT;
            }
            return hit as LRESULT;
        }
        WM_NCLBUTTONDOWN => {
            // SAFETY: `hwnd` is the live window the procedure was called for,
            // and the query takes no other argument.
            if unsafe { IsZoomed(hwnd) } == 0
                && matches!(
                    wparam as u32,
                    HTLEFT
                        | HTRIGHT
                        | HTTOP
                        | HTTOPLEFT
                        | HTTOPRIGHT
                        | HTBOTTOM
                        | HTBOTTOMLEFT
                        | HTBOTTOMRIGHT
                )
                && begin_drag(state, hwnd)
            {
                return 0;
            }
        }
        WM_LBUTTONDOWN => {
            if begin_drag(state, hwnd) {
                return 0;
            }
        }
        WM_MOUSEMOVE => {
            if is_dragging(&state.status) {
                step(state, hwnd);
                return 0;
            }
        }
        WM_LBUTTONUP => {
            if end_drag(state, hwnd) {
                return 0;
            }
        }
        // Capture can be lost before the button-up message (focus loss,
        // another window claiming the mouse). Stop following the pointer
        // but keep the last rectangle so the window still settles on it.
        WM_CAPTURECHANGED if lparam as HWND != hwnd => {
            lock(&state.status).drag = None;
        }
        _ => {}
    }
    // SAFETY: the arguments are the ones the window procedure received, and
    // they are forwarded unchanged.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn begin_drag(state: &SubclassState, hwnd: HWND) -> bool {
    let (scale, min_size, max_size) = {
        let status = lock(&state.status);
        if status.drag.is_some() {
            return false;
        }
        (status.scale_factor, status.min_size, status.max_size)
    };
    let Some(drag) = Drag::begin_at(hwnd, scale, min_size, max_size) else {
        return false;
    };
    // SAFETY: `hwnd` is the live window that owns the drag. The capture is
    // released again when the drag ends or when the capture changes.
    unsafe {
        SetCapture(hwnd);
    }
    let mut status = lock(&state.status);
    status.drag = Some(drag);
    status.target = None;
    true
}

/// Runs one resize step for the current pointer position.
fn step(state: &SubclassState, hwnd: HWND) {
    let Some(drag) = lock(&state.status).drag else {
        return;
    };
    let Some(proposal) = drag.propose() else {
        return;
    };
    lock(&state.status).target = Some(proposal);
    if outer_rect(hwnd).map(Outer::rect) == Some(proposal.outer()) {
        return;
    }
    // A newer pointer position is already queued. Let that message run the
    // step, so a burst of moves costs one frame instead of one frame each.
    if pointer_move_queued(hwnd) {
        return;
    }
    paint_now(hwnd);
}

fn end_drag(state: &SubclassState, hwnd: HWND) -> bool {
    let Some(drag) = lock(&state.status).drag.take() else {
        return false;
    };
    // The release position is the final rectangle, even when the last move
    // was collapsed into a later message that never arrived.
    if let Some(proposal) = drag.propose() {
        lock(&state.status).target = Some(proposal);
    }
    // SAFETY: the capture this window took is released once, and the call
    // reports failure instead of touching another window's capture.
    unsafe {
        ReleaseCapture();
    }
    paint_now(hwnd);
    true
}

fn pointer_move_queued(hwnd: HWND) -> bool {
    let mut message = MSG::default();
    // SAFETY: `message` is an initialized message the call fills in, and the
    // query only reads the queue of `hwnd`.
    unsafe { PeekMessageW(&mut message, hwnd, WM_MOUSEMOVE, WM_MOUSEMOVE, PM_NOREMOVE) != 0 }
}

/// Paints the window before returning.
///
/// The event loop receives a redraw request and runs the pending resize step
/// from it.
fn paint_now(hwnd: HWND) {
    // SAFETY: `hwnd` is the live window the drag resizes, and the call asks
    // the platform to repaint that window only.
    unsafe {
        RedrawWindow(
            hwnd,
            std::ptr::null(),
            std::ptr::null_mut(),
            RDW_INTERNALPAINT | RDW_UPDATENOW,
        );
    }
}

/// Returns the edges a press at `point` resizes, for a client area of
/// `client_width` x `client_height`. Both are in client coordinates.
///
/// A maximized window has no resize edges: its client area reaches the screen
/// edge, where presses belong to the content (a scrollbar, for example).
fn edge_direction(
    point: POINT,
    client_width: i32,
    client_height: i32,
    edge: i32,
    maximized: bool,
) -> Option<Direction> {
    if maximized {
        return None;
    }
    let direction = Direction {
        left: point.x <= edge,
        right: point.x >= client_width - edge,
        top: point.y <= edge,
        bottom: point.y >= client_height - edge,
    };
    direction.any().then_some(direction)
}

/// Returns the resize edges under `screen_point`, if any.
fn direction_at(hwnd: HWND, screen_point: POINT, scale_factor: f64) -> Option<Direction> {
    let mut client = RECT::default();
    // SAFETY: `hwnd` is the live window and `client` is an initialized rect
    // the call fills in.
    if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
        return None;
    }
    let mut point = screen_point;
    // SAFETY: `hwnd` is the live window and `point` is an initialized point
    // the call overwrites.
    if unsafe { ScreenToClient(hwnd, &mut point) } == 0 {
        return None;
    }
    // SAFETY: `hwnd` is the live window and the query takes no other
    // argument.
    let maximized = unsafe { IsZoomed(hwnd) } != 0;
    edge_direction(
        point,
        client.right,
        client.bottom,
        edge_px(scale_factor),
        maximized,
    )
}

/// Returns the resize edge under the current cursor, if any.
pub(crate) fn direction_at_cursor(window: &Window) -> Option<Direction> {
    let hwnd = hwnd(window).ok()?;
    let mut point = POINT::default();
    // SAFETY: `point` is an initialized point the call fills in.
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return None;
    }
    direction_at(hwnd, point, window.scale_factor())
}

impl Drag {
    /// Starts a drag, clamping it to `min_size` and `max_size`.
    ///
    /// The logical bounds are scaled here, so a DPI change that arrived
    /// before the press reaches the clamp.
    fn begin_at(
        hwnd: HWND,
        scale_factor: f64,
        min_size: Option<(u32, u32)>,
        max_size: Option<(u32, u32)>,
    ) -> Option<Self> {
        let mut point = POINT::default();
        // SAFETY: `point` is an initialized point the call fills in.
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return None;
        }
        let direction = direction_at(hwnd, point, scale_factor)?;
        let mut client = RECT::default();
        // SAFETY: `hwnd` is the live window and `client` is an initialized
        // rect the call fills in.
        if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
            return None;
        }
        let start = outer_rect(hwnd)?;
        let border_width = (start.width - client.right).max(0);
        let border_height = (start.height - client.bottom).max(0);
        let (min_inner, max_inner) = resize_inner_bounds_px(min_size, max_size, scale_factor);
        Some(Self {
            direction,
            start,
            start_cursor: point,
            min_width: min_inner.0.saturating_add(border_width),
            min_height: min_inner.1.saturating_add(border_height),
            max_width: max_inner.0.saturating_add(border_width),
            max_height: max_inner.1.saturating_add(border_height),
            border_width,
            border_height,
        })
    }

    /// Computes the rectangle for the current cursor position.
    fn propose(&self) -> Option<ResizeTarget> {
        let mut cursor = POINT::default();
        // SAFETY: `cursor` is an initialized point the call fills in.
        if unsafe { GetCursorPos(&mut cursor) } == 0 {
            return None;
        }
        Some(self.propose_at(cursor))
    }

    /// Computes the rectangle for `cursor` without touching the cursor.
    fn propose_at(&self, cursor: POINT) -> ResizeTarget {
        let dx = cursor.x - self.start_cursor.x;
        let dy = cursor.y - self.start_cursor.y;
        let mut left = self.start.left;
        let mut top = self.start.top;
        let mut width = self.start.width;
        let mut height = self.start.height;

        if self.direction.left {
            left = self.start.left + dx;
            width = self.start.right() - left;
            if width < self.min_width {
                width = self.min_width;
                left = self.start.right() - width;
            } else if width > self.max_width {
                width = self.max_width;
                left = self.start.right() - width;
            }
        } else if self.direction.right {
            width = (self.start.width + dx)
                .max(self.min_width)
                .min(self.max_width);
        }

        if self.direction.top {
            top = self.start.top + dy;
            height = self.start.bottom() - top;
            if height < self.min_height {
                height = self.min_height;
                top = self.start.bottom() - height;
            } else if height > self.max_height {
                height = self.max_height;
                top = self.start.bottom() - height;
            }
        } else if self.direction.bottom {
            height = (self.start.height + dy)
                .max(self.min_height)
                .min(self.max_height);
        }

        ResizeTarget {
            left,
            top,
            width,
            height,
            inner_width: (width - self.border_width).max(1) as u32,
            inner_height: (height - self.border_height).max(1) as u32,
        }
    }
}

/// Releases Win32 mouse capture. The subclass ends its drag from
/// `WM_CAPTURECHANGED`.
pub(crate) fn cancel() {
    // SAFETY: the call releases the capture of the calling thread and reports
    // failure when there is none, so it cannot drop another window's capture.
    unsafe {
        ReleaseCapture();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_drag(direction: Direction, start: (i32, i32, i32, i32), border: i32) -> Drag {
        build_drag_with_bounds(direction, start, border, Some((320, 240)), None)
    }

    /// Builds the drag a press starts for a window opened with `min_size` and
    /// `max_size` in logical pixels.
    fn build_drag_with_bounds(
        direction: Direction,
        start: (i32, i32, i32, i32),
        border: i32,
        min_size: Option<(u32, u32)>,
        max_size: Option<(u32, u32)>,
    ) -> Drag {
        let (min_inner, max_inner) = resize_inner_bounds_px(min_size, max_size, 1.0);
        Drag {
            direction,
            start: Outer {
                left: start.0,
                top: start.1,
                width: start.2,
                height: start.3,
            },
            start_cursor: POINT { x: 500, y: 500 },
            min_width: min_inner.0.saturating_add(border),
            min_height: min_inner.1.saturating_add(border),
            max_width: max_inner.0.saturating_add(border),
            max_height: max_inner.1.saturating_add(border),
            border_width: border,
            border_height: border,
        }
    }

    fn right() -> Direction {
        Direction {
            right: true,
            ..Direction::default()
        }
    }

    fn left() -> Direction {
        Direction {
            left: true,
            ..Direction::default()
        }
    }

    fn bottom() -> Direction {
        Direction {
            bottom: true,
            ..Direction::default()
        }
    }

    fn top() -> Direction {
        Direction {
            top: true,
            ..Direction::default()
        }
    }

    fn target(rect: (i32, i32, i32, i32), inner: (u32, u32)) -> ResizeTarget {
        ResizeTarget {
            left: rect.0,
            top: rect.1,
            width: rect.2,
            height: rect.3,
            inner_width: inner.0,
            inner_height: inner.1,
        }
    }

    #[test]
    fn the_caption_top_band_belongs_to_the_top_edge() {
        let outer = Some(Outer {
            left: 40,
            top: 60,
            width: 800,
            height: 600,
        });
        let band_1x = caption_top_band_px(1.0);
        assert!(caption_top_resizes(60, outer, 1.0));
        assert!(caption_top_resizes(60 + band_1x - 1, outer, 1.0));
        assert!(!caption_top_resizes(60 + band_1x, outer, 1.0));
        assert!(
            !caption_top_resizes(60 + 20, outer, 1.0),
            "the rest of the caption moves the window"
        );
        // At 200% DPI the band doubles in physical pixels.
        assert!(caption_top_resizes(60 + band_1x, outer, 2.0));
        assert!(!caption_top_resizes(
            60 + caption_top_band_px(2.0),
            outer,
            2.0
        ));
        assert!(caption_top_resizes(59, outer, 1.0));
        assert!(!caption_top_resizes(60, None, 1.0));
    }

    #[test]
    fn logical_resize_metrics_scale_with_dpi() {
        assert_eq!(edge_px(1.0), 6);
        assert_eq!(edge_px(2.0), 12);
        // Invalid scale factors fall back to 1.0.
        assert_eq!(edge_px(0.0), 6);
        assert_eq!(edge_px(f64::NAN), 6);
    }

    #[test]
    fn presses_near_an_edge_resize_that_edge() {
        let (width, height) = (800, 600);
        let edge = edge_px(1.0);
        let at = |x, y| edge_direction(POINT { x, y }, width, height, edge, false);

        assert_eq!(at(400, 300), None, "the middle of the window");
        assert_eq!(at(797, 300), Some(right()));
        assert_eq!(at(3, 300), Some(left()));
        assert_eq!(at(400, 2), Some(top()));
        assert_eq!(at(400, 598), Some(bottom()));
        // The zone is `edge` physical pixels deep, measured from each client edge.
        assert_eq!(at(width - edge, 300), Some(right()));
        assert_eq!(at(width - edge - 1, 300), None);
        assert_eq!(at(edge, 300), Some(left()));
        assert_eq!(at(edge + 1, 300), None);
    }

    #[test]
    fn presses_in_a_corner_resize_both_edges() {
        let edge = edge_px(1.0);
        let corner = edge_direction(POINT { x: 798, y: 597 }, 800, 600, edge, false)
            .expect("the bottom-right corner resizes");
        assert!(corner.right && corner.bottom && !corner.left && !corner.top);

        let corner = edge_direction(POINT { x: 1, y: 1 }, 800, 600, edge, false)
            .expect("the top-left corner");
        assert!(corner.left && corner.top && !corner.right && !corner.bottom);
    }

    #[test]
    fn a_maximized_window_has_no_resize_edges() {
        let edge = edge_px(1.0);
        // Its client area reaches the screen edge; a press there belongs to
        // the content, such as a scrollbar thumb.
        for (x, y) in [(797, 300), (3, 300), (400, 2), (400, 598), (798, 597)] {
            assert_eq!(edge_direction(POINT { x, y }, 800, 600, edge, true), None);
        }
    }

    #[test]
    fn propose_right_edge_grows_width() {
        let drag = build_drag(right(), (100, 100, 800, 600), 0);
        assert_eq!(
            drag.propose_at(POINT { x: 600, y: 500 }),
            target((100, 100, 900, 600), (900, 600))
        );
    }

    #[test]
    fn propose_left_edge_moves_origin() {
        let drag = build_drag(left(), (100, 100, 800, 600), 0);
        assert_eq!(
            drag.propose_at(POINT { x: 450, y: 500 }),
            target((50, 100, 850, 600), (850, 600))
        );
    }

    #[test]
    fn propose_left_edge_respects_minimum_width() {
        let drag = build_drag(left(), (100, 100, 800, 600), 0);
        let proposal = drag.propose_at(POINT { x: 5000, y: 500 });
        let min_w = 320;
        assert_eq!(proposal.width, min_w);
        assert_eq!(proposal.left, 900 - min_w);
    }

    #[test]
    fn the_drag_minimum_follows_the_configured_minimum_size() {
        // A window opened with a minimum of its own shrinks to that minimum
        // instead of the resize path's 320x240.
        let drag = build_drag_with_bounds(right(), (100, 100, 800, 600), 0, Some((120, 90)), None);
        let proposal = drag.propose_at(POINT { x: -5000, y: 500 });
        assert_eq!(proposal.width, 120);
        assert_eq!(proposal.height, 600);
        assert_eq!(
            proposal.left, 100,
            "the origin stays where the drag started"
        );
    }

    #[test]
    fn a_window_without_a_minimum_shrinks_to_a_single_pixel() {
        // `min_size: None` is documented as allowing arbitrarily small
        // windows, so the drag must not impose one of its own.
        let drag = build_drag_with_bounds(right(), (100, 100, 800, 600), 0, None, None);
        assert_eq!(drag.propose_at(POINT { x: -5000, y: 500 }).width, 1);
        let drag = build_drag_with_bounds(bottom(), (100, 100, 800, 600), 0, None, None);
        assert_eq!(drag.propose_at(POINT { x: 500, y: -5000 }).height, 1);
    }

    #[test]
    fn the_drag_maximum_follows_the_configured_maximum_size() {
        let corner = Direction {
            right: true,
            bottom: true,
            ..Direction::default()
        };
        let drag = build_drag_with_bounds(
            corner,
            (100, 100, 800, 600),
            0,
            Some((320, 240)),
            Some((900, 700)),
        );
        let proposal = drag.propose_at(POINT { x: 5000, y: 5000 });
        assert_eq!(proposal.width, 900);
        assert_eq!(proposal.height, 700);
        // The maximum is a clamp, so it does not grow past the drag either.
        assert_eq!(proposal.left, 100);
        assert_eq!(proposal.top, 100);
    }

    #[test]
    fn propose_bottom_and_top_edges() {
        let drag = build_drag(bottom(), (100, 100, 800, 600), 0);
        assert_eq!(
            drag.propose_at(POINT { x: 500, y: 550 }),
            target((100, 100, 800, 650), (800, 650))
        );

        let drag = build_drag(top(), (100, 100, 800, 600), 0);
        assert_eq!(
            drag.propose_at(POINT { x: 500, y: 470 }),
            target((100, 70, 800, 630), (800, 630))
        );
    }

    #[test]
    fn propose_top_edge_respects_minimum_height() {
        let drag = build_drag(top(), (100, 100, 800, 600), 0);
        let proposal = drag.propose_at(POINT { x: 500, y: 5000 });
        let min_h = 240;
        assert_eq!(proposal.height, min_h);
        assert_eq!(proposal.top, 700 - min_h);
    }

    #[test]
    fn propose_without_movement_returns_the_start_rectangle() {
        // The start rectangle is still a rectangle to commit: a drag that
        // returns to its origin has to pull the window back with it.
        let drag = build_drag(right(), (100, 100, 800, 600), 0);
        assert_eq!(
            drag.propose_at(POINT { x: 500, y: 500 }),
            target((100, 100, 800, 600), (800, 600))
        );
    }

    #[test]
    fn propose_reports_the_client_size_inside_the_border() {
        let drag = build_drag(right(), (100, 100, 800, 600), 8);
        let proposal = drag.propose_at(POINT { x: 600, y: 500 });
        assert_eq!(proposal.outer(), (100, 100, 900, 600));
        assert_eq!(proposal.inner(), (892, 592));
    }

    #[test]
    fn finish_target_keeps_a_newer_rectangle() {
        let shared: ResizeShared = Arc::new(Mutex::new(ResizeStatus::default()));
        let first = target((0, 0, 800, 600), (800, 600));
        let second = target((0, 0, 900, 600), (900, 600));

        lock(&shared).target = Some(second);
        finish_target(&shared, first);
        assert!(has_target(&shared), "a newer rectangle must survive");

        finish_target(&shared, second);
        assert!(!has_target(&shared));
    }

    #[test]
    fn pending_target_without_a_drag_returns_the_stored_rectangle() {
        let shared: ResizeShared = Arc::new(Mutex::new(ResizeStatus::default()));
        assert_eq!(pending_target(&shared), None);

        let settled = target((0, 0, 800, 600), (800, 600));
        lock(&shared).target = Some(settled);
        assert_eq!(pending_target(&shared), Some(settled));

        discard_target(&shared);
        assert_eq!(pending_target(&shared), None);
    }

    /// A 60 Hz interval in ticks of a 10 MHz counter.
    const PERIOD: i64 = 166_667;

    fn ms(value: f64) -> i64 {
        (value * 10_000.0) as i64
    }

    #[test]
    fn compositor_period_must_match_the_monitor() {
        let frequency = 10_000_000;
        assert!(period_matches(PERIOD, frequency, 60_000));
        // 59.94 Hz is the same clock for pacing purposes.
        assert!(period_matches(PERIOD, frequency, 59_940));
        // The compositor times a 60 Hz monitor; this window is on a 144 Hz one.
        assert!(!period_matches(PERIOD, frequency, 144_000));
        assert!(!period_matches(PERIOD, frequency, 30_000));
        assert!(!period_matches(PERIOD, frequency, 0));
    }

    #[test]
    fn commit_starts_immediately_inside_the_window() {
        assert_eq!(commit_delay(0, PERIOD), 0);
        assert_eq!(commit_delay(ms(2.0), PERIOD), 0);
        assert_eq!(commit_delay(ms(4.0), PERIOD), 0);
    }

    #[test]
    fn commit_outside_the_window_waits_past_the_next_refresh() {
        // 10 ms into the interval: 6.67 ms to the refresh, plus the guard.
        let delay = commit_delay(ms(10.0), PERIOD);
        assert_eq!(
            delay,
            PERIOD - ms(10.0) + PERIOD * COMMIT_GUARD_PER_MILLE / 1000
        );
        // The commit then starts inside the next window.
        let phase = (ms(10.0) + delay) % PERIOD;
        assert!(phase > 0 && phase <= PERIOD * COMMIT_WINDOW_PER_MILLE / 1000);

        // Just before the refresh is the worst place to commit.
        let delay = commit_delay(PERIOD - 1, PERIOD);
        assert!(delay > 0);
        assert!((PERIOD - 1 + delay) % PERIOD <= PERIOD * COMMIT_WINDOW_PER_MILLE / 1000);
    }

    #[test]
    fn paint_is_delayed_to_finish_on_the_aim_point() {
        let aim = PERIOD * COMMIT_AIM_PER_MILLE / 1000;
        // Right after a commit, 3 ms into the interval, an 8 ms paint would
        // end mid-interval. It is delayed to end just before the refresh.
        let phase = ms(3.0);
        let work = ms(8.0);
        let delay = start_delay(phase, PERIOD, work);
        assert_eq!((phase + delay + work) % PERIOD, aim);
        assert!(delay > 0 && delay < PERIOD);
    }

    #[test]
    fn paint_that_ends_between_the_aim_and_the_window_end_does_not_wait() {
        let aim = PERIOD * COMMIT_AIM_PER_MILLE / 1000;
        let window = PERIOD * COMMIT_WINDOW_PER_MILLE / 1000;
        let work = ms(8.0);
        // Ending exactly on the aim point.
        let phase = aim - work;
        assert_eq!(start_delay(phase, PERIOD, work), 0);
        // Ending just before the refresh.
        assert_eq!(start_delay(phase + ms(1.0), PERIOD, work), 0);
        // Ending after the refresh, at the end of the commit window.
        let phase = (PERIOD + window - work) % PERIOD;
        assert_eq!(start_delay(phase, PERIOD, work), 0);
    }

    #[test]
    fn paint_that_would_miss_the_window_waits_for_the_next_aim_point() {
        let aim = PERIOD * COMMIT_AIM_PER_MILLE / 1000;
        let window = PERIOD * COMMIT_WINDOW_PER_MILLE / 1000;
        // 14 ms into the interval, an 8 ms paint ends just past the window.
        // Starting now would hold that frame for most of a refresh, so the
        // paint is delayed and reads the pointer later instead.
        let phase = ms(14.0);
        let work = ms(8.0);
        let end = (phase + work) % PERIOD;
        assert!(end > window && end < aim);
        let delay = start_delay(phase, PERIOD, work);
        assert!(delay > 0);
        assert_eq!((phase + delay + work) % PERIOD, aim);
    }

    #[test]
    fn slow_paint_starts_immediately() {
        // A 15 ms paint cannot commit on every 60 Hz refresh.
        assert_eq!(start_delay(ms(5.0), PERIOD, ms(15.0)), 0);
        // Neither can a 9 ms paint on a 144 Hz display.
        assert_eq!(start_delay(ms(1.0), 69_444, ms(9.0)), 0);
    }

    #[test]
    fn paced_paint_commits_at_the_next_refresh_at_the_latest() {
        // Whatever the starting phase, a paced paint ends either inside the
        // commit window or so shortly before the refresh that the rectangle
        // only has to wait for that refresh.
        let aim = PERIOD * COMMIT_AIM_PER_MILLE / 1000;
        let guard = PERIOD * COMMIT_GUARD_PER_MILLE / 1000;
        let work = ms(8.0);
        for step in 0..100 {
            let phase = PERIOD * step / 100;
            let delay = start_delay(phase, PERIOD, work);
            let end = (phase + delay + work) % PERIOD;
            let wait = commit_delay(end, PERIOD);
            assert!(wait <= PERIOD - aim + guard, "phase {phase}: waits {wait}");
        }
    }

    #[test]
    fn steady_drag_runs_one_step_per_refresh() {
        // A step that committed right after a refresh starts the next paint
        // so that it ends before the following refresh.
        let aim = PERIOD * COMMIT_AIM_PER_MILLE / 1000;
        for work in [ms(4.0), ms(7.0), ms(10.0), ms(12.0)] {
            let after_commit = ms(2.5);
            let delay = start_delay(after_commit, PERIOD, work);
            assert_eq!(after_commit + delay + work, aim, "work {work}");
        }
    }
}
