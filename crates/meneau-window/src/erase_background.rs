//! Fills the client area Windows erases with the application background.
//!
//! Windows erases the client area before the application paints it, and the
//! default window background is black, so the gap reads as an unpainted hole.
//! A small window subclass answers `WM_ERASEBKGND` with a brush in the
//! application background color, and limits the erase to the strips a resize
//! newly exposes. Existing pixels stay intact until the next presented frame
//! covers the whole client.
//!
//! This is not a Mica or Acrylic backdrop. The window stays opaque, the
//! platform never composites a system material behind it, and no system
//! backdrop type is requested. The module only keeps the unpainted gap from
//! reading as a black hole.

use std::cell::Cell;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, GetUpdateRect, HBRUSH, InvalidateRect,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, WM_ERASEBKGND, WM_NCDESTROY, WM_SIZE,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::WindowError;

/// Subclass id is arbitrary but must be unique for this window procedure.
const SUBCLASS_ID: usize = 0x4D45_4E42; // "MENB"

struct EraseState {
    brush: HBRUSH,
    width: Cell<i32>,
    height: Cell<i32>,
}

/// Fills newly exposed client strips with `color` until the next frame.
///
/// The color is the application background color, not a translucent
/// material: the window stays opaque.
pub(crate) fn install(window: &Window, color: [u8; 3]) -> Result<(), WindowError> {
    let handle = window.window_handle().map_err(|error| {
        WindowError::Window(format!("failed to read the window handle: {error}"))
    })?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err(WindowError::Window(
            "the window did not expose a Win32 handle".into(),
        ));
    };
    let hwnd = handle.hwnd.get() as HWND;
    // COLORREF is 0x00BBGGRR.
    let colorref = u32::from(color[0]) | (u32::from(color[1]) << 8) | (u32::from(color[2]) << 16);
    // SAFETY: the color is a COLORREF the module builds itself, and the
    // call either returns a brush the subclass owns or reports failure.
    let brush = unsafe { CreateSolidBrush(colorref) };
    if brush.is_null() {
        return Err(WindowError::Window(
            "failed to create the window background brush".into(),
        ));
    }
    let mut client = RECT::default();
    // SAFETY: `hwnd` is the live window and `client` is an initialized rect
    // the call fills in.
    let sized = unsafe { GetClientRect(hwnd, &mut client) } != 0;
    let state = Box::into_raw(Box::new(EraseState {
        brush,
        width: Cell::new(if sized { client.right } else { 0 }),
        height: Cell::new(if sized { client.bottom } else { 0 }),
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
        // SAFETY: the subclass was never installed, so the brush is still
        // owned here and the state pointer is not aliased. The brush is freed
        // once and the state is reclaimed from the pointer `Box::into_raw`
        // produced.
        unsafe {
            DeleteObject(brush);
            drop(Box::from_raw(state));
        }
        return Err(WindowError::Window(
            "failed to install the window background subclass".into(),
        ));
    }
    Ok(())
}

/// Erases the client area the platform asks to erase.
///
/// The procedure answers `WM_ERASEBKGND` with the background brush and
/// limits the erase to the strips a resize newly exposes. Every other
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
    match message {
        WM_SIZE => {
            // SAFETY: `data` is the pointer `install` handed to the shell API,
            // which keeps it alive until `WM_NCDESTROY`. Using a shared
            // reference with interior `Cell` fields stays sound even if a
            // Win32 call re-enters this window procedure synchronously.
            let state = unsafe { &*(data as *const EraseState) };
            let mut client = RECT::default();
            // SAFETY: `hwnd` is the live window the procedure was called for
            // and `client` is an initialized rect the call fills in.
            if unsafe { GetClientRect(hwnd, &mut client) } != 0 {
                let width = client.right;
                let height = client.bottom;
                let prev_width = state.width.get();
                let prev_height = state.height.get();
                // Erase only the strips that did not exist in the previous
                // client size. Never clear pixels that are already showing a
                // valid frame.
                if width > prev_width {
                    let strip = RECT {
                        left: prev_width,
                        top: 0,
                        right: width,
                        bottom: height,
                    };
                    // SAFETY: `hwnd` is the live window and `strip` is an
                    // initialized rect in client coordinates.
                    unsafe {
                        InvalidateRect(hwnd, &strip, 1);
                    }
                }
                if height > prev_height {
                    let strip = RECT {
                        left: 0,
                        top: prev_height,
                        right: prev_width.min(width),
                        bottom: height,
                    };
                    // SAFETY: `hwnd` is the live window and `strip` is an
                    // initialized rect in client coordinates.
                    unsafe {
                        InvalidateRect(hwnd, &strip, 1);
                    }
                }
                state.width.set(width);
                state.height.set(height);
            }
        }
        WM_ERASEBKGND => {
            // SAFETY: `data` is the pointer `install` handed to the shell API,
            // which keeps it alive until `WM_NCDESTROY`, so the state is still
            // alive while the subclass is installed.
            let state = unsafe { &*(data as *const EraseState) };
            let mut invalid = RECT::default();
            // SAFETY: `hwnd` is the live window and `invalid` is an
            // initialized rect the call fills in.
            if unsafe { GetUpdateRect(hwnd, &mut invalid, 0) } != 0 {
                // SAFETY: `wparam` is the device context Windows passed with
                // the erase message, `invalid` is an initialized rect, and the
                // brush is the one the subclass owns.
                unsafe {
                    FillRect(wparam as _, &invalid, state.brush);
                }
                return 1;
            }
        }
        // SAFETY: the subclass is removed before the reference data and the
        // brush are freed, so no later message can reach them. The pointer is
        // the one `Box::into_raw` produced and both are released once.
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
            let state = Box::from_raw(data as *mut EraseState);
            DeleteObject(state.brush);
        },
        _ => {}
    }
    // SAFETY: the arguments are the ones the window procedure received, and
    // they are forwarded unchanged.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}
