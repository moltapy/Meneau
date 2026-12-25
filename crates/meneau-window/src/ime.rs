use winit::window::Window;

/// Cancel a composition before moving input between controls in one window.
/// Call on the window thread, after invalidating the old input owner. The OS
/// may deliver final IME events as part of cancellation.
pub fn cancel_ime(window: &Window) {
    #[cfg(windows)]
    if cancel_windows_ime(window) {
        return;
    }
    window.set_ime_allowed(false);
    window.set_ime_allowed(true);
}

#[cfg(windows)]
fn cancel_windows_ime(window: &Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::Input::Ime::{
        CPS_CANCEL, ImmGetContext, ImmNotifyIME, ImmReleaseContext, NI_COMPOSITIONSTR,
    };
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(native) = handle.as_raw() else {
        return false;
    };
    let hwnd = native.hwnd.get() as *mut _;
    // SAFETY: the window handle is borrowed for the duration of the calls.
    // Release the associated context on the acquiring thread even if cancellation fails.
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_null() {
            return false;
        }
        let cancelled = ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0) != 0;
        ImmReleaseContext(hwnd, context);
        cancelled
    }
}
