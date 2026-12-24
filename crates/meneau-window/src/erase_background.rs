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
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, RemoveWindowSubclass, SUBCLASSPROC, SetWindowSubclass,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, WM_ERASEBKGND, WM_NCDESTROY, WM_SIZE,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::WindowError;

/// Subclass id is arbitrary but must be unique for this window procedure.
const SUBCLASS_ID: usize = 0x4D45_4E42; // "MENB"

struct EraseState {
    brush: Cell<HBRUSH>,
    width: Cell<i32>,
    height: Cell<i32>,
}

/// Packs `[r, g, b]` into a Win32 `COLORREF` (`0x00BBGGRR`).
pub(crate) const fn colorref_from_rgb(color: [u8; 3]) -> u32 {
    (color[0] as u32) | ((color[1] as u32) << 8) | ((color[2] as u32) << 16)
}

fn win32_hwnd(window: &Window) -> Result<HWND, WindowError> {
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

fn create_solid_brush(color: [u8; 3]) -> Result<HBRUSH, WindowError> {
    let colorref = colorref_from_rgb(color);
    // SAFETY: the color is a COLORREF built above, and the call either returns
    // a newly owned GDI brush or null on failure.
    let brush = unsafe { CreateSolidBrush(colorref) };
    if brush.is_null() {
        return Err(WindowError::Window(
            "failed to create the window background brush".into(),
        ));
    }
    Ok(brush)
}

/// Queries `comctl32!GetWindowSubclass` dynamically so binaries without a
/// ComCtl32 v6 side-by-side manifest (such as `cargo test` executables, where
/// `comctl32.dll` v5.82 exports `GetWindowSubclass` only by ordinal 411 and
/// not by name) do not fail at PE load time with `STATUS_ENTRYPOINT_NOT_FOUND`.
fn query_window_subclass(hwnd: HWND, data: &mut usize) -> bool {
    const COMCTL32: &[u16] = &[
        b'c' as u16,
        b'o' as u16,
        b'm' as u16,
        b'c' as u16,
        b't' as u16,
        b'l' as u16,
        b'3' as u16,
        b'2' as u16,
        b'.' as u16,
        b'd' as u16,
        b'l' as u16,
        b'l' as u16,
        0,
    ];
    const GET_WINDOW_SUBCLASS_ORDINAL: usize = 411;
    // SAFETY: caller must pass a live thread-owned `HWND` and a valid `usize` out-pointer.
    type SubclassQuery = unsafe extern "system" fn(HWND, SUBCLASSPROC, usize, *mut usize) -> i32;

    // SAFETY: `COMCTL32` is a static NUL-terminated UTF-16 module name;
    // `comctl32.dll` is already mapped because `SetWindowSubclass` links to it.
    let module = unsafe { GetModuleHandleW(COMCTL32.as_ptr()) };
    if module.is_null() {
        return false;
    }
    // SAFETY: `"GetWindowSubclass\0"` is a valid NUL-terminated ASCII export
    // name (present in ComCtl32 v6), and `411 as *const u8` is Microsoft's
    // documented ordinal `MAKEINTRESOURCEA(411)` for `GetWindowSubclass` in
    // ComCtl32 v5.82+.
    let proc = unsafe {
        GetProcAddress(module, c"GetWindowSubclass".as_ptr().cast())
            .or_else(|| GetProcAddress(module, GET_WINDOW_SUBCLASS_ORDINAL as *const u8))
    };
    let Some(proc) = proc else {
        return false;
    };
    // SAFETY: `proc` is `comctl32!GetWindowSubclass`, whose ABI matches `SubclassQuery`.
    let get_window_subclass: SubclassQuery = unsafe { core::mem::transmute(proc) };
    // SAFETY: `hwnd` names a live window on its owning thread, and `data` is
    // an initialized `usize` reference filled in when the subclass exists.
    unsafe { get_window_subclass(hwnd, Some(subclass_proc), SUBCLASS_ID, data) != 0 }
}

/// Fills newly exposed client strips with `color` until the next frame.
///
/// The color is the application background color, not a translucent
/// material: the window stays opaque.
pub(crate) fn install(window: &Window, color: [u8; 3]) -> Result<(), WindowError> {
    install_hwnd(win32_hwnd(window)?, color)
}

/// Installs the background subclass or atomically replaces its solid brush on
/// the window's owning thread without leaking GDI handles or subclass state.
pub(crate) fn install_or_update(window: &Window, color: [u8; 3]) -> Result<(), WindowError> {
    let hwnd = win32_hwnd(window)?;
    if try_update_hwnd(hwnd, color)? {
        return Ok(());
    }
    install(window, color)
}

fn try_update_hwnd(hwnd: HWND, color: [u8; 3]) -> Result<bool, WindowError> {
    let mut data: usize = 0;
    if query_window_subclass(hwnd, &mut data) && data != 0 {
        let new_brush = create_solid_brush(color)?;
        // SAFETY: `query_window_subclass` succeeded on the window's owning
        // thread for `(subclass_proc, SUBCLASS_ID)`, so `data` is the live
        // `*const EraseState` created by `install_hwnd` and kept alive until
        // `WM_NCDESTROY`. `EraseState` mutates only through `Cell`.
        let state = unsafe { &*(data as *const EraseState) };
        let old_brush = state.brush.replace(new_brush);
        if !old_brush.is_null() {
            // SAFETY: `old_brush` was created by `CreateSolidBrush`, is no
            // longer stored in `state`, and is never persistently selected
            // into a device context, so deleting it once releases the handle.
            unsafe {
                DeleteObject(old_brush);
            }
        }
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
fn install_or_update_hwnd(hwnd: HWND, color: [u8; 3]) -> Result<(), WindowError> {
    if try_update_hwnd(hwnd, color)? {
        return Ok(());
    }
    install_hwnd(hwnd, color)
}

fn install_hwnd(hwnd: HWND, color: [u8; 3]) -> Result<(), WindowError> {
    let brush = create_solid_brush(color)?;
    let mut client = RECT::default();
    // SAFETY: `hwnd` is the live window and `client` is an initialized rect
    // the call fills in.
    let sized = unsafe { GetClientRect(hwnd, &mut client) } != 0;
    let state = Box::into_raw(Box::new(EraseState {
        brush: Cell::new(brush),
        width: Cell::new(if sized { client.right.max(0) } else { 0 }),
        height: Cell::new(if sized { client.bottom.max(0) } else { 0 }),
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
                let width = client.right.max(0);
                let height = client.bottom.max(0);
                let prev_width = state.width.get();
                let prev_height = state.height.get();
                // Erase only the strips that did not exist in the previous
                // client size. Never clear pixels that are already showing a
                // valid frame.
                if width > prev_width && height > 0 {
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
                if height > prev_height && prev_width.min(width) > 0 {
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
            // SAFETY: `data` is the pointer `install_hwnd` handed to the shell
            // API, which keeps it alive until `WM_NCDESTROY`, so the state is
            // still alive while the subclass is installed.
            let state = unsafe { &*(data as *const EraseState) };
            let mut invalid = RECT::default();
            // SAFETY: `hwnd` is the live window and `invalid` is an
            // initialized rect the call fills in.
            if unsafe { GetUpdateRect(hwnd, &mut invalid, 0) } != 0 {
                let brush = state.brush.get();
                if !brush.is_null() {
                    // SAFETY: `wparam` is the device context Windows passed
                    // with the erase message, `invalid` is an initialized
                    // rect, and `brush` is the live solid brush owned by the
                    // subclass state.
                    unsafe {
                        FillRect(wparam as _, &invalid, brush);
                    }
                    return 1;
                }
            }
        }
        // SAFETY: the subclass is removed before the reference data and the
        // brush are freed, so no later message can reach them. No shared
        // reference to `EraseState` exists in this arm; `data` came from
        // `Box::into_raw` and both resources are released once.
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
            let state = Box::from_raw(data as *mut EraseState);
            let brush = state.brush.replace(core::ptr::null_mut());
            if !brush.is_null() {
                DeleteObject(brush);
            }
        },
        _ => {}
    }
    // SAFETY: the arguments are the ones the window procedure received, and
    // they are forwarded unchanged.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::{GetObjectType, GetObjectW, LOGBRUSH, OBJ_BRUSH};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, MoveWindow, SendMessageW, WS_POPUP,
    };

    #[test]
    fn colorref_packs_rgb_in_win32_byte_order() {
        assert_eq!(colorref_from_rgb([0x12, 0x34, 0x56]), 0x0056_3412);
        assert_eq!(colorref_from_rgb([0xFF, 0x00, 0x80]), 0x0080_00FF);
    }

    #[test]
    fn repeated_install_or_update_swaps_brush_without_duplicate_subclass_or_leak() {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "meneau-erase-test\0".encode_utf16().collect();
        // SAFETY: `"STATIC"` is a registered system window class and all
        // pointers are valid NUL-terminated UTF-16 strings for this call.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                320,
                240,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "failed to create hidden Win32 test window");

        install_or_update_hwnd(hwnd, [20, 24, 32]).unwrap();
        let mut first_data: usize = 0;
        assert!(query_window_subclass(hwnd, &mut first_data));
        assert_ne!(first_data, 0);

        // SAFETY: `first_data` points to the live `EraseState` on this thread.
        let first_brush = unsafe { (&*(first_data as *const EraseState)).brush.get() };
        assert!(!first_brush.is_null());
        // SAFETY: `GetObjectType` safely queries any GDI handle value.
        assert_eq!(unsafe { GetObjectType(first_brush as _) }, OBJ_BRUSH as u32);

        for i in 0..16u8 {
            install_or_update_hwnd(hwnd, [i.wrapping_mul(11), 120, 200]).unwrap();
            let mut next_data: usize = 0;
            assert!(query_window_subclass(hwnd, &mut next_data));
            assert_eq!(
                next_data, first_data,
                "EraseState allocation must be reused in-place without duplicate subclassing"
            );
            // SAFETY: `next_data` is the live `EraseState` pointer.
            let current_brush = unsafe { (&*(next_data as *const EraseState)).brush.get() };
            assert!(!current_brush.is_null());
            // SAFETY: `GetObjectType` safely queries any GDI handle value.
            let brush_kind = unsafe { GetObjectType(current_brush as _) };
            assert_eq!(brush_kind, OBJ_BRUSH as u32);
        }

        // Verify shrink then grow updates tracked client dimensions safely.
        // SAFETY: `hwnd` is a live window owned by this test thread.
        unsafe {
            MoveWindow(hwnd, 0, 0, 160, 120, 0);
            SendMessageW(hwnd, WM_SIZE, 0, (120 << 16) | 160);
        }
        // SAFETY: `first_data` is still live until `DestroyWindow` below.
        let shrunk = unsafe {
            let s = &*(first_data as *const EraseState);
            (s.width.get(), s.height.get())
        };
        assert_eq!(shrunk, (160, 120));

        // SAFETY: `hwnd` is a live window owned by this test thread.
        unsafe {
            MoveWindow(hwnd, 0, 0, 260, 180, 0);
            SendMessageW(hwnd, WM_SIZE, 0, (180 << 16) | 260);
        }
        // SAFETY: `first_data` is still live until `DestroyWindow` below.
        let grown = unsafe {
            let s = &*(first_data as *const EraseState);
            (s.width.get(), s.height.get())
        };
        assert_eq!(grown, (260, 180));

        // Verify the active brush inside `EraseState` carries the exact updated COLORREF.
        let expected_rgb = [0x2A, 0x7B, 0xCC];
        install_or_update_hwnd(hwnd, expected_rgb).unwrap();
        // SAFETY: `first_data` points to the live `EraseState` and `LOGBRUSH` is plain data.
        unsafe {
            let active_brush = (&*(first_data as *const EraseState)).brush.get();
            let mut logbrush: LOGBRUSH = core::mem::zeroed();
            let written = GetObjectW(
                active_brush as _,
                core::mem::size_of::<LOGBRUSH>() as i32,
                (&mut logbrush as *mut LOGBRUSH).cast(),
            );
            assert_eq!(written, core::mem::size_of::<LOGBRUSH>() as i32);
            assert_eq!(logbrush.lbColor, colorref_from_rgb(expected_rgb));
        }

        // SAFETY: `hwnd` was created above on this thread and destroying it
        // dispatches `WM_NCDESTROY`, releasing `EraseState` and its final brush.
        assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
    }
}
