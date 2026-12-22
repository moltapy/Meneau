//! Reports display changes and power transitions to the application.
//!
//! Winit reports the arrival and the removal of input devices, but it
//! does not report a display that was plugged in or a machine that goes to
//! sleep. Both arrive as window messages, so the window layer answers them
//! through a small window subclass that forwards them to the event loop.
//!
//! This module is Windows only. On other platforms the suspend and resume
//! transitions come from the window framework's own application lifecycle,
//! and a display change is not reported at all.

use std::cell::Cell;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PBT_APMQUERYSUSPEND, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
    WM_DISPLAYCHANGE, WM_NCDESTROY, WM_POWERBROADCAST,
};
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use crate::{DeviceEvent, WindowError, WindowUserEvent};

/// Subclass id is arbitrary but must be unique for this window procedure.
const SUBCLASS_ID: usize = 0x4D45_4E45; // "MENE"

/// The state the subclass owns for the window it is installed on.
struct SystemEventState {
    /// The window the observations belong to.
    id: WindowId,
    /// The event loop the observations are forwarded to.
    proxy: EventLoopProxy<WindowUserEvent>,
    /// The power state of the machine.
    power: PowerState,
}

/// Remembers whether the machine is suspended.
///
/// The operating system reports a resume twice when the user resumes the
/// machine: once when the system wakes up, and once more when it handles the
/// request that started the resume. The window layer reports the resume on
/// the edge from suspended to awake, so the second message does not report a
/// second resume.
#[derive(Debug, Default)]
struct PowerState {
    /// Whether the machine was suspended when the last message arrived.
    suspended: Cell<bool>,
}

impl PowerState {
    /// Records that the machine is about to suspend.
    fn suspend(&self) {
        self.suspended.set(true);
    }

    /// Records a resume and returns whether it continues a suspend.
    ///
    /// The first resume after a suspend continues it, and the window layer
    /// reports it. A resume that arrives without a suspend before it wakes
    /// the machine up on its own, and the window layer does not report it.
    fn resume(&self) -> bool {
        self.suspended.replace(false)
    }
}

/// Installs the subclass that observes display and power changes.
///
/// The subclass answers no message on its own: it only reports what it
/// sees and forwards everything else unchanged.
pub(crate) fn install(
    window: &Window,
    id: WindowId,
    proxy: EventLoopProxy<WindowUserEvent>,
) -> Result<(), WindowError> {
    let handle = window.window_handle().map_err(|error| {
        WindowError::Window(format!("failed to read the window handle: {error}"))
    })?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err(WindowError::Window(
            "the window did not expose a Win32 handle".into(),
        ));
    };
    let hwnd = handle.hwnd.get() as HWND;
    let state = Box::into_raw(Box::new(SystemEventState {
        id,
        proxy,
        power: PowerState::default(),
    }));
    // SAFETY: `hwnd` is the window handle the platform gave winit, so it
    // names a live window. `subclass_proc` has the signature the shell API
    // requires, and `state` is the pointer `Box::into_raw` produced: the
    // subclass owns it until `WM_NCDESTROY` removes the subclass and frees
    // it.
    let installed =
        unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, state as usize) };
    if installed == 0 {
        // SAFETY: the call above failed, so the shell did not take ownership
        // of the reference data. `state` came from `Box::into_raw` and is not
        // aliased anywhere else, so reclaiming it here frees it once.
        unsafe {
            drop(Box::from_raw(state));
        }
        return Err(WindowError::Window(
            "failed to install the system event subclass".into(),
        ));
    }
    Ok(())
}

/// Reports one observation to the event loop.
///
/// The observation is queued rather than delivered directly, because the
/// window procedure runs on the event loop thread and cannot call into the
/// view while the window is being torn down.
fn report(state: &SystemEventState, event: DeviceEvent) {
    let _ = state.proxy.send_event(WindowUserEvent::Device {
        id: state.id,
        event,
    });
}

/// Observes the display and power messages of its window.
///
/// The shell calls this procedure for every message the window receives, so
/// it forwards every message it does not handle to the next procedure in the
/// chain and reports only the observations it was installed for.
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
        WM_DISPLAYCHANGE => {
            // SAFETY: `data` is the pointer `install` handed to the shell
            // API, which keeps it alive until `WM_NCDESTROY`. The callback
            // only runs while the subclass is installed, so the state is
            // still alive here and no other reference to it exists.
            let state = unsafe { &*(data as *const SystemEventState) };
            report(state, DeviceEvent::DisplaysChanged);
        }
        WM_POWERBROADCAST => {
            // SAFETY: `data` is the pointer `install` handed to the shell
            // API, which keeps it alive until `WM_NCDESTROY`, so the state
            // is still alive while the subclass is installed. Using a shared
            // reference with `Cell` stays sound across re-entrant messages.
            let state = unsafe { &*(data as *const SystemEventState) };
            let event = match wparam as u32 {
                PBT_APMSUSPEND => {
                    state.power.suspend();
                    DeviceEvent::Suspending
                }
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                    // A resume the user triggered arrives twice: once when
                    // the system wakes up and once more when it handles the
                    // request. Only the resume that continues a suspend is
                    // reported, so the machine wakes the application up
                    // once.
                    if !state.power.resume() {
                        // SAFETY: the arguments are the ones the window
                        // procedure received, and they are forwarded
                        // unchanged.
                        return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
                    }
                    DeviceEvent::Resumed
                }
                PBT_APMQUERYSUSPEND => {
                    // The system asks the foreground window whether it may
                    // suspend. The answer is yes: the window layer has no
                    // reason to keep the machine awake, and refusing would
                    // cancel the suspend for the whole system.
                    return 1;
                }
                _ => {
                    // Any other power code keeps the default behaviour.
                    // SAFETY: the arguments are the ones the window
                    // procedure received, and they are forwarded unchanged.
                    return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
                }
            };
            report(state, event);
        }
        // SAFETY: the subclass is removed before the reference data is
        // freed, so no later message can reach it. The pointer is the one
        // `Box::into_raw` produced and it is released exactly once.
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
            drop(Box::from_raw(data as *mut SystemEventState));
        },
        _ => {}
    }
    // SAFETY: the arguments are the ones the window procedure received, and
    // they are forwarded unchanged.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::PowerState;

    #[test]
    fn a_resume_the_user_triggered_reports_one_resume() {
        // A resume the user triggered arrives twice: the automatic message
        // the system sends when it wakes up, and the message that follows
        // the request that started the resume.
        let power = PowerState::default();
        power.suspend();
        assert!(power.resume(), "the automatic resume continues the suspend");
        assert!(
            !power.resume(),
            "the resume that follows the request repeats the first one"
        );
    }

    #[test]
    fn a_resume_without_a_suspend_is_not_reported() {
        let power = PowerState::default();
        assert!(
            !power.resume(),
            "nothing was suspended, so there is nothing to wake up from"
        );
    }

    #[test]
    fn every_suspend_produces_its_own_resume() {
        let power = PowerState::default();
        for _ in 0..3 {
            power.suspend();
            assert!(power.resume(), "the suspend is reported once");
            assert!(!power.resume(), "and only once");
        }
    }
}
