//! Windows 11 Snap Layouts support for an application-drawn maximize button.
//!
//! A custom title bar is painted in the client area, so Windows normally treats
//! the maximize button as an ordinary client hit. The system only shows the
//! Snap Layouts flyout when `WM_NCHITTEST` reports `HTMAXBUTTON` for that
//! rectangle. This module installs one window subclass per opted-in window and
//! keeps the current physical-pixel button rectangle in shared state.
//!
//! The rectangle is deliberately non-client while the flyout is available, so
//! the view does not receive pointer hover or press events for it. The system
//! owns the flyout and the maximize/restore click; the application only paints
//! the button. Clearing the rectangle with
//! [`SnapLayout::set_button`] restores ordinary client
//! hit-testing immediately.

use std::sync::{Arc, Mutex};

use meneau_core::Rect;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HTMAXBUTTON, IsZoomed, SC_MAXIMIZE, SC_RESTORE, SendMessageW, WM_NCDESTROY, WM_NCHITTEST,
    WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_SYSCOMMAND,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::WindowError;

/// Subclass id is arbitrary but must be unique for this window procedure.
const SUBCLASS_ID: usize = 0x4D45_4E53; // "MENS"

/// Shared by the event-loop side and every clone of the redraw handle.
#[derive(Default)]
pub struct SnapLayout {
    button: Mutex<Option<Rect>>,
}

impl SnapLayout {
    /// Start with no hit area.
    pub fn new() -> Self {
        Self {
            button: Mutex::new(None),
        }
    }

    /// Update the hit area in client pixels.
    pub fn set_button(&self, button: Option<Rect>) {
        let mut current = self
            .button
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *current = button;
    }

    fn button(&self) -> Option<Rect> {
        *self
            .button
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

struct SnapState {
    layout: Arc<SnapLayout>,
}

/// Installs the hit-test and non-client click subclass for `window`.
pub fn install(window: &Window, layout: &Arc<SnapLayout>) -> Result<(), WindowError> {
    let handle = window.window_handle().map_err(|error| {
        WindowError::Window(format!("failed to read the window handle: {error}"))
    })?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err(WindowError::Window(
            "the window did not expose a Win32 handle".into(),
        ));
    };
    let hwnd = handle.hwnd.get() as HWND;
    let state = Box::into_raw(Box::new(SnapState {
        layout: Arc::clone(layout),
    }));
    // SAFETY: `hwnd` is the window handle the platform gave winit, so it
    // names a live window. `subclass_proc` has the signature the shell API
    // requires, and `state` is the pointer `Box::into_raw` produced: the
    // subclass owns it until `WM_NCDESTROY` removes the subclass and frees
    // it.
    let installed =
        unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, state as usize) };
    if installed == 0 {
        // `SetWindowSubclass` did not take ownership of the reference data.
        // SAFETY: the call above failed, so the shell did not take the
        // reference data. `state` came from `Box::into_raw` and is not
        // aliased anywhere else, so reclaiming it here frees it once.
        unsafe {
            drop(Box::from_raw(state));
        }
        return Err(WindowError::Window(
            "failed to install the Snap Layouts window subclass".into(),
        ));
    }
    Ok(())
}

/// Reports the Snap Layouts button to the platform.
///
/// The procedure answers the hit test for the button with `HTMAXBUTTON`, so
/// the platform draws its own flyout, and swallows the clicks on it, so the
/// window procedure does not maximize the window as well. Every other
/// message is forwarded to the next procedure in the chain.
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
/// window the subclass was installed on, and that `reference_data` is the
/// reference data `install` handed to the shell, which keeps it alive until
/// the subclass is removed at `WM_NCDESTROY`.
unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    reference_data: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        // SAFETY: the subclass is removed before the reference data is
        // freed, so no later message can reach the state. No shared reference
        // to `SnapState` has been created in this call, and the pointer is the
        // one `Box::into_raw` produced and is freed exactly once.
        unsafe {
            RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
            drop(Box::from_raw(reference_data as *mut SnapState));
        }
        // SAFETY: the arguments are the ones the window procedure received,
        // and they are forwarded unchanged.
        return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    }
    // SAFETY: `reference_data` is the pointer `install` handed to the shell
    // API, which keeps it alive until `WM_NCDESTROY`. The callback only runs
    // while the subclass is installed, so the state is still alive here.
    let state = unsafe { &*(reference_data as *const SnapState) };
    match message {
        WM_NCHITTEST => {
            if let Some(button) = state.layout.button() {
                let point = point_from_lparam(lparam);
                let mut client = point;
                // SAFETY: `hwnd` is the window the procedure was called for
                // and `client` is an initialized point the call may overwrite.
                if unsafe { ScreenToClient(hwnd, &mut client) } != 0
                    && hit_test(button, client.x, client.y)
                {
                    return HTMAXBUTTON as LRESULT;
                }
            }
        }
        // Once hit-tested as non-client, the view never sees the button press.
        // Consume it so DefWindowProc does not also maximize on the down edge.
        WM_NCLBUTTONDOWN if wparam == HTMAXBUTTON as usize => return 0,
        WM_NCLBUTTONUP if wparam == HTMAXBUTTON as usize => {
            let point = point_from_lparam(lparam);
            let mut client = point;
            // SAFETY: `hwnd` is the window the procedure was called for and
            // `client` is an initialized point the call may overwrite.
            if unsafe { ScreenToClient(hwnd, &mut client) } != 0
                && state
                    .layout
                    .button()
                    .is_some_and(|button| hit_test(button, client.x, client.y))
            {
                // SAFETY: `hwnd` is the live window the procedure was called
                // for, and the query takes no other argument.
                let command = if unsafe { IsZoomed(hwnd) } != 0 {
                    SC_RESTORE
                } else {
                    SC_MAXIMIZE
                };
                // SAFETY: `hwnd` is the live window the procedure was called
                // for. The message carries no pointer, so nothing can outlive
                // this frame.
                unsafe {
                    SendMessageW(hwnd, WM_SYSCOMMAND, command as WPARAM, 0);
                }
            }
            return 0;
        }
        _ => {}
    }
    // SAFETY: the arguments are the ones the window procedure received, and
    // they are forwarded unchanged.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Decodes the signed screen coordinates in a non-client mouse message.
pub(crate) fn point_from_lparam(lparam: LPARAM) -> POINT {
    let packed = lparam as u32;
    POINT {
        x: (packed & 0xffff) as u16 as i16 as i32,
        y: ((packed >> 16) & 0xffff) as u16 as i16 as i32,
    }
}

/// Half-open physical-pixel hit test.
fn hit_test(rect: Rect, x: i32, y: i32) -> bool {
    rect.width > 0.0
        && rect.height > 0.0
        && (x as f32) >= rect.x
        && (x as f32) < rect.right()
        && (y as f32) >= rect.y
        && (y as f32) < rect.bottom()
}

#[cfg(test)]
mod tests {
    use super::{hit_test, point_from_lparam};
    use meneau_core::Rect;

    #[test]
    fn hit_test_uses_half_open_bounds() {
        let rect = Rect::new(10.0, 4.0, 20.0, 16.0);
        assert!(hit_test(rect, 10, 4));
        assert!(hit_test(rect, 29, 19));
        assert!(!hit_test(rect, 30, 19));
        assert!(!hit_test(rect, 29, 20));
        assert!(!hit_test(rect, 9, 4));
        assert!(!hit_test(Rect::new(10.0, 4.0, 0.0, 16.0), 10, 4));
    }

    #[test]
    fn point_from_lparam_sign_extends_both_words() {
        let packed = (-20i32 as u32) << 16 | 100u32;
        let point = point_from_lparam(packed as isize);
        assert_eq!(point.x, 100);
        assert_eq!(point.y, -20);
    }
}
