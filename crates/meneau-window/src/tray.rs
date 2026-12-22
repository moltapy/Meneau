//! Native operating-system notification area (system tray) icon and context menu.
//!
//! On Windows this creates an invisible top-level helper window on a dedicated
//! background thread, registers a 32-bit RGBA icon via `Shell_NotifyIconW`,
//! re-registers automatically after `TaskbarCreated` (`explorer.exe` restarts),
//! serves native right-click popup menus, and guarantees `NIM_DELETE` cleanup
//! when dropped.

/// One entry in a [`SystemTray`] right-click context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrayMenuEntry {
    /// A clickable menu item.
    Item {
        /// Application-defined non-zero command identifier reported back via
        /// [`TrayEvent::MenuItem`].
        id: u32,
        /// Display label shown in the native popup menu.
        label: String,
        /// Whether this entry is styled as the bold default action.
        default: bool,
    },
    /// A horizontal visual separator between groups of items.
    Separator,
}

/// An interaction event raised by the native system tray icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrayEvent {
    /// The icon was lost. An old notification can be ignored by comparing IDs.
    Invalidated(meneau_core::TrayLeaseId),
    /// The user left-clicked or double-clicked the tray icon.
    Activate,
    /// The user selected the menu item with the given `id`.
    MenuItem(u32),
}

/// Configuration for creating a [`SystemTray`].
#[derive(Clone, Debug)]
#[non_exhaustive]
#[must_use]
pub struct TrayConfig {
    /// Hover tooltip text displayed when resting the pointer on the tray icon.
    pub tooltip: String,
    /// Straight-alpha RGBA8 pixels (`width * height * 4` bytes).
    pub icon_rgba: Vec<u8>,
    /// Width of `icon_rgba` in pixels.
    pub icon_width: u32,
    /// Height of `icon_rgba` in pixels.
    pub icon_height: u32,
    /// Native popup menu entries displayed on right-click.
    pub menu: Vec<TrayMenuEntry>,
}

impl TrayConfig {
    /// Creates a tray configuration with a tooltip, RGBA8 icon, and an empty menu.
    pub fn new(
        tooltip: impl Into<String>,
        icon_rgba: Vec<u8>,
        icon_width: u32,
        icon_height: u32,
    ) -> Self {
        Self {
            tooltip: tooltip.into(),
            icon_rgba,
            icon_width,
            icon_height,
            menu: Vec::new(),
        }
    }

    /// Sets the native right-click popup menu entries.
    pub fn with_menu(mut self, menu: Vec<TrayMenuEntry>) -> Self {
        self.menu = menu;
        self
    }
}

/// Failure returned by [`SystemTray::spawn`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TrayError {
    /// The current platform does not implement native system tray icons.
    #[error("system tray is currently supported on Windows only")]
    Unsupported,
    /// The supplied RGBA8 icon dimensions are zero, overflow, or do not match the buffer length.
    #[error("invalid tray icon RGBA buffer dimensions ({width}x{height}, {actual_bytes} bytes)")]
    InvalidIconDimensions {
        /// Requested icon width in pixels.
        width: u32,
        /// Requested icon height in pixels.
        height: u32,
        /// Actual byte length of `icon_rgba`.
        actual_bytes: usize,
    },
    /// The platform tray backend failed to initialize.
    #[error("{0}")]
    Platform(String),
}

/// Handle to a live native system tray icon.
///
/// Dropping the handle cleanly removes the icon from the notification area and
/// shuts down its background message loop.
pub struct SystemTray {
    lease: TrayLease,
    #[cfg(windows)]
    _inner: win32::Win32Tray,
    #[cfg(not(windows))]
    _unsupported: (),
}

impl std::fmt::Debug for SystemTray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SystemTray").finish_non_exhaustive()
    }
}

fn valid_icon_dimensions(width: u32, height: u32, len: usize) -> bool {
    // A 32-bit DIB uses signed dimensions and a DWORD byte count.
    len != 0
        && width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
            .is_some_and(|bytes| bytes as usize == len)
}

#[derive(Clone)]
struct TrayLease {
    id: meneau_core::TrayLeaseId,
    valid: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl TrayLease {
    #[cfg(any(test, windows))]
    fn new() -> Result<Self, String> {
        Ok(Self {
            id: meneau_core::TrayLeaseId::issue().map_err(|e| e.to_string())?,
            valid: std::sync::Arc::new(true.into()),
        })
    }
    fn invalidate(&self) {
        self.valid
            .store(false, std::sync::atomic::Ordering::Release);
    }
    fn status(&self) -> meneau_core::CapabilityStatus {
        if self.valid.load(std::sync::atomic::Ordering::Acquire) {
            meneau_core::CapabilityStatus::Ready
        } else {
            meneau_core::CapabilityStatus::Unavailable
        }
    }
}
impl Drop for SystemTray {
    fn drop(&mut self) {
        self.lease.invalidate();
    }
}
impl SystemTray {
    /// Identity of this instance, including after invalidation.
    pub fn lease_id(&self) -> meneau_core::TrayLeaseId {
        self.lease.id
    }
    /// Current lease state, independent of platform support.
    pub fn status(&self) -> meneau_core::CapabilityStatus {
        self.lease.status()
    }

    /// Returns `true` when the current platform implements native system tray
    /// icons.
    pub const fn is_supported() -> bool {
        cfg!(windows)
    }

    /// Spawns a native system tray icon and delivers interaction events to
    /// `on_event` from the tray's message thread.
    pub fn spawn<F>(config: TrayConfig, on_event: F) -> Result<Self, TrayError>
    where
        F: Fn(TrayEvent) + Send + 'static,
    {
        if !valid_icon_dimensions(
            config.icon_width,
            config.icon_height,
            config.icon_rgba.len(),
        ) {
            return Err(TrayError::InvalidIconDimensions {
                width: config.icon_width,
                height: config.icon_height,
                actual_bytes: config.icon_rgba.len(),
            });
        }
        #[cfg(windows)]
        {
            let lease = TrayLease::new().map_err(TrayError::Platform)?;
            let observer = lease.clone();
            let _inner = win32::Win32Tray::spawn(
                config,
                Box::new(move |event| {
                    if let TrayEvent::Invalidated(_) = event {
                        observer.invalidate();
                    }
                    on_event(event);
                }),
                lease.id,
            )
            .map_err(TrayError::Platform)?;
            Ok(Self { _inner, lease })
        }
        #[cfg(not(windows))]
        {
            let _ = (config, on_event);
            Err(TrayError::Unsupported)
        }
    }
}

#[cfg(windows)]
mod win32 {
    use std::cell::{Cell, OnceCell};
    use std::mem::size_of;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError, mpsc};
    use std::thread::{self, JoinHandle};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
        GetWindowThreadProcessId, HICON, ICONINFO, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
        PostQuitMessage, PostThreadMessageW, RegisterClassExW, RegisterWindowMessageW,
        SetForegroundWindow, SetMenuDefaultItem, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        TrackPopupMenuEx, TranslateMessage, UnregisterClassW, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
        WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCDESTROY, WM_NULL, WM_QUIT, WM_RBUTTONUP,
        WNDCLASSEXW, WS_OVERLAPPED,
    };

    use super::{TrayConfig, TrayEvent, TrayMenuEntry, valid_icon_dimensions};

    const WM_TRAY_CALLBACK: u32 = WM_APP + 0x42;
    const TRAY_ICON_ID: u32 = 1;
    static NEXT_CLASS_ID: AtomicUsize = AtomicUsize::new(1);

    pub(super) struct Win32Tray {
        hwnd: SharedWindow,
        thread: Option<JoinHandle<()>>,
    }

    impl Win32Tray {
        pub(super) fn spawn(
            config: TrayConfig,
            on_event: Box<dyn Fn(TrayEvent) + Send + 'static>,
            id: meneau_core::TrayLeaseId,
        ) -> Result<Self, String> {
            let (tx, rx) = mpsc::sync_channel(1);
            let thread = thread::Builder::new()
                .name("meneau-system-tray".into())
                .spawn(move || run_tray_thread(config, on_event, id, tx))
                .map_err(|err| format!("failed to spawn tray thread: {err}"))?;

            match rx.recv() {
                Ok(Ok(hwnd)) => Ok(Self {
                    hwnd,
                    thread: Some(thread),
                }),
                Ok(Err(err)) => {
                    let _ = thread.join();
                    Err(err)
                }
                Err(_) => {
                    let _ = thread.join();
                    Err("tray thread terminated during initialization".into())
                }
            }
        }
    }

    fn request_shutdown(close_posted: bool, quit: impl FnOnce() -> bool) -> bool {
        close_posted || quit()
    }

    #[cfg(test)]
    #[test]
    fn rejected_close_can_still_join_after_thread_quit() {
        assert!(request_shutdown(false, || true));
        assert!(!request_shutdown(false, || false));
        assert!(request_shutdown(true, || panic!("unexpected second post")));
    }

    impl Drop for Win32Tray {
        fn drop(&mut self) {
            {
                let window = self.hwnd.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(hwnd) = *window {
                    // SAFETY: WM_DESTROY clears this slot under the same lock
                    // before handle reuse. The asynchronous post borrows no data.
                    let posted = unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) } != 0;
                    let shutdown = request_shutdown(posted, || {
                        // SAFETY: Under the same lock the thread still owns this
                        // HWND. The loop also tears down the icon on WM_QUIT.
                        let tid = unsafe { GetWindowThreadProcessId(hwnd as HWND, null_mut()) };
                        // SAFETY: WM_QUIT carries no pointers.
                        tid != 0 && unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) } != 0
                    });
                    if !shutdown && self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
                        drop(window);
                        tracing::warn!(
                            "tray rejected both shutdown messages, detaching to avoid deadlock"
                        );
                        return;
                    }
                }
            }
            // A callback may drop the tray from the message thread itself.
            if let Some(handle) = self.thread.take()
                && handle.thread().id() != thread::current().id()
            {
                let _ = handle.join();
            }
        }
    }

    type SharedWindow = Arc<Mutex<Option<isize>>>;

    thread_local! {
        // Each tray has a dedicated thread. Publish only after CreateWindowExW
        // succeeds and retain state through all nested message dispatches.
        static TRAY: OnceCell<TrayWindowState> = const { OnceCell::new() };
    }

    struct TrayWindowState {
        window: SharedWindow,
        nid: NOTIFYICONDATAW,
        menu: Vec<TrayMenuEntry>,
        on_event: Box<dyn Fn(TrayEvent) + Send + 'static>,
        id: meneau_core::TrayLeaseId,
        taskbar_created_msg: u32,
        menu_open: Cell<bool>,
        adding: Cell<bool>,
    }

    impl TrayWindowState {
        fn live(&self) -> bool {
            self.window
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
        }

        fn add_icon(&self) -> bool {
            if self.adding.replace(true) {
                return false;
            }
            // SAFETY: The descriptor and thread-owned icon outlive the call,
            // including any nested dispatch by the shell.
            let added = unsafe { Shell_NotifyIconW(NIM_ADD, &self.nid) != 0 };
            self.adding.set(false);
            added && self.live()
        }

        fn shutdown(&self) {
            if self
                .window
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
                .is_none()
            {
                return;
            }
            // SAFETY: The descriptor and icon are still live. Invalidate the
            // handle before calling out so nested teardown cannot run twice.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &self.nid);
                PostQuitMessage(0);
            }
        }
    }

    struct OwnedIcon(HICON);

    impl Drop for OwnedIcon {
        fn drop(&mut self) {
            // SAFETY: CreateIconIndirect returned this unshared icon. The
            // thread owns it until all shell calls and dispatch have returned.
            unsafe {
                DestroyIcon(self.0);
            }
        }
    }

    fn to_wide_null(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn create_hicon_from_rgba(
        mut rgba: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<OwnedIcon, String> {
        // Keep the bounds check local to the raw copy as well as the public API.
        if !valid_icon_dimensions(width, height, rgba.len()) {
            return Err("invalid tray icon RGBA buffer dimensions".into());
        }
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits = null_mut();
        // SAFETY: `bi` is fully initialized with valid dimensions and `bits`
        // receives the allocated DIB buffer pointer on success.
        let color_bmp =
            unsafe { CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if color_bmp.is_null() {
            return Err("CreateDIBSection failed for tray icon".into());
        }
        if bits.is_null() {
            // SAFETY: The DIB is ours and was never selected into a DC.
            unsafe {
                DeleteObject(color_bmp);
            }
            return Err("CreateDIBSection returned no pixels".into());
        }

        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2); // RGBA to BGRA
        }
        // SAFETY: valid_icon_dimensions checked width * height * 4 without overflow. Each
        // 32-bit row is DWORD aligned. The new DIB and Vec cannot overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(rgba.as_ptr(), bits.cast(), rgba.len());
        }

        // SAFETY: creating a 1-bpp empty mask bitmap for the 32-bit ARGB icon.
        let mask_bmp = unsafe { CreateBitmap(width as i32, height as i32, 1, 1, null()) };
        if mask_bmp.is_null() {
            // SAFETY: We still own the unselected color bitmap.
            unsafe {
                DeleteObject(color_bmp);
            }
            return Err("CreateBitmap failed for tray icon mask".into());
        }

        let icon_info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        // SAFETY: `icon_info` references two live GDI bitmaps; `CreateIconIndirect`
        // copies their contents into a new `HICON`.
        let hicon = unsafe { CreateIconIndirect(&icon_info) };
        // SAFETY: Neither unselected bitmap is retained after the copy attempt.
        unsafe {
            DeleteObject(color_bmp);
            DeleteObject(mask_bmp);
        }
        if hicon.is_null() {
            return Err("CreateIconIndirect failed for tray icon".into());
        }
        Ok(OwnedIcon(hicon))
    }

    fn build_notify_icon_data(hwnd: HWND, hicon: HICON, tooltip: &str) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: hicon,
            ..Default::default()
        };
        let encoded: Vec<u16> = tooltip.encode_utf16().collect();
        let max_chars = nid.szTip.len().saturating_sub(1);
        let len = encoded.len().min(max_chars);
        nid.szTip[..len].copy_from_slice(&encoded[..len]);
        nid.szTip[len] = 0;
        nid
    }

    fn show_context_menu(hwnd: HWND, state: &TrayWindowState) {
        if state.menu.is_empty() {
            return;
        }
        // SAFETY: Win32 menu APIs are invoked on the thread that owns `hwnd`.
        let hmenu = unsafe { CreatePopupMenu() };
        if hmenu.is_null() {
            return;
        }
        let mut default_id: Option<u32> = None;
        for entry in &state.menu {
            match entry {
                // SAFETY: The private menu is live and separators ignore the null label.
                TrayMenuEntry::Separator => unsafe {
                    AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
                },
                TrayMenuEntry::Item { id, label, default } => {
                    let wide = to_wide_null(label);
                    // SAFETY: AppendMenuW copies the terminated label into our live menu.
                    unsafe {
                        AppendMenuW(hmenu, MF_STRING, *id as usize, wide.as_ptr());
                    }
                    if *default {
                        default_id = Some(*id);
                    }
                }
            }
        }
        if let Some(id) = default_id {
            // SAFETY: The menu is ours and id is passed by value as a command ID.
            unsafe {
                SetMenuDefaultItem(hmenu, id, 0);
            }
        }

        let mut pt = POINT { x: 0, y: 0 };
        // SAFETY: pt is writable and the helper belongs to this thread.
        // Reentry can destroy the owner but cannot free the thread-local
        // state or the standalone menu owned by this stack frame.
        let cmd = unsafe {
            GetCursorPos(&mut pt);
            SetForegroundWindow(hwnd);
            let cmd = if state.live() {
                TrackPopupMenuEx(
                    hmenu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                    pt.x,
                    pt.y,
                    hwnd,
                    null(),
                )
            } else {
                0
            };
            DestroyMenu(hmenu);
            cmd
        };
        if state.live() {
            // SAFETY: The owner survived the modal loop. Posting WM_NULL
            // completes the task switch after dismissing the menu.
            unsafe {
                PostMessageW(hwnd, WM_NULL, 0, 0);
            }
            if cmd != 0 {
                (state.on_event)(TrayEvent::MenuItem(cmd as u32));
            }
        }
    }

    fn run_tray_thread(
        config: TrayConfig,
        on_event: Box<dyn Fn(TrayEvent) + Send + 'static>,
        id: meneau_core::TrayLeaseId,
        tx: mpsc::SyncSender<Result<SharedWindow, String>>,
    ) {
        let hicon =
            match create_hicon_from_rgba(config.icon_rgba, config.icon_width, config.icon_height) {
                Ok(icon) => icon,
                Err(err) => {
                    let _ = tx.send(Err(err));
                    return;
                }
            };

        let class_seq = NEXT_CLASS_ID.fetch_add(1, Ordering::Relaxed);
        let class_name = to_wide_null(&format!("MeneauSystemTrayClass_{class_seq}"));
        let window_title = to_wide_null("MeneauSystemTrayHost");
        // SAFETY: A null name borrows the current executable module.
        let hinstance = unsafe { GetModuleHandleW(null()) };

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(tray_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: null_mut(),
        };
        // SAFETY: wc references a static procedure and a terminated class
        // name that remains alive until unregistration on this thread.
        if unsafe { RegisterClassExW(&wc) } == 0 {
            let _ = tx.send(Err("RegisterClassExW failed for system tray".into()));
            return;
        }

        let taskbar_msg_name = to_wide_null("TaskbarCreated");
        // SAFETY: The message name is terminated and lives through registration.
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(taskbar_msg_name.as_ptr()) };

        // An invisible top-level WS_OVERLAPPED window (not HWND_MESSAGE) is used
        // intentionally so Windows delivers broadcast `TaskbarCreated` messages
        // if `explorer.exe` restarts.
        // SAFETY: Both strings are terminated and the class is registered.
        // No ownership is passed into creation-time window messages.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_title.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinstance,
                null(),
            )
        };
        if hwnd.is_null() {
            let _ = tx.send(Err("CreateWindowExW failed for system tray".into()));
        } else {
            let window = Arc::new(Mutex::new(Some(hwnd as isize)));
            TRAY.with(|slot| {
                let state = slot.get_or_init(|| TrayWindowState {
                    window: window.clone(),
                    nid: build_notify_icon_data(hwnd, hicon.0, &config.tooltip),
                    menu: config.menu,
                    on_event,
                    id,
                    taskbar_created_msg,
                    menu_open: Cell::new(false),
                    adding: Cell::new(false),
                });

                if !state.add_icon() {
                    let _ = tx.send(Err("Shell_NotifyIconW(NIM_ADD) failed".into()));
                } else if tx.send(Ok(window)).is_ok() {
                    let mut msg = MSG::default();
                    // SAFETY: The MSG out-parameter is writable and the null
                    // filter retrieves messages on this thread only.
                    while state.live() && unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
                        // SAFETY: A positive GetMessageW result initialized msg.
                        // Only shared state is held across recursive dispatch.
                        unsafe {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                    (state.on_event)(TrayEvent::Invalidated(state.id));
                }
                // Also cover initialization failure, early WM_QUIT and GetMessageW errors.
                if state.live() {
                    // SAFETY: We created this still-live window on this thread.
                    unsafe {
                        DestroyWindow(hwnd);
                    }
                    state.shutdown();
                }
            });
        }

        // SAFETY: Creation and dispatch have finished. The original class
        // name and module are still valid.
        unsafe {
            UnregisterClassW(class_name.as_ptr(), hinstance);
        }
    }

    /// # Safety
    /// Win32 must call this procedure on the window's owning thread with
    /// parameters valid for the supplied message, including nested dispatch.
    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let handled = TRAY.try_with(|slot| {
            let Some(state) = slot.get() else {
                return false;
            };
            if hwnd != state.nid.hWnd || !state.live() {
                return false;
            }

            match msg {
                WM_TRAY_CALLBACK => {
                    match (lparam & 0xFFFF) as u32 {
                        WM_LBUTTONUP | WM_LBUTTONDBLCLK => (state.on_event)(TrayEvent::Activate),
                        WM_RBUTTONUP | WM_CONTEXTMENU if !state.menu_open.replace(true) => {
                            show_context_menu(hwnd, state);
                            state.menu_open.set(false);
                        }
                        _ => {}
                    }
                    true
                }
                WM_DESTROY | WM_NCDESTROY => {
                    state.shutdown();
                    false // Let DefWindowProcW complete non-client teardown.
                }
                _ if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg => {
                    if !state.add_icon() && !state.adding.get() {
                        // SAFETY: This is the current thread's live tray window.
                        unsafe {
                            PostQuitMessage(0);
                        }
                    }
                    true
                }
                _ => false,
            }
        });
        if matches!(handled, Ok(true)) {
            return 0;
        }
        // SAFETY: Forward the original parameters, including creation messages
        // before publication and WM_CLOSE for default synchronous destruction.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_lease_cannot_invalidate_a_replacement() {
        use meneau_core::CapabilityStatus::*;
        let original = TrayLease::new().unwrap();
        let replacement = TrayLease::new().unwrap();
        assert_ne!(original.id, replacement.id);
        assert_eq!(original.status(), Ready);
        original.clone().invalidate();
        assert_eq!(original.status(), Unavailable);
        assert_eq!(replacement.status(), Ready);
    }

    #[test]
    fn rejects_invalid_rgba_buffer_dimensions() {
        let err =
            SystemTray::spawn(TrayConfig::new("Test", vec![0u8; 8], 4, 4), |_| {}).unwrap_err();
        assert!(
            matches!(
                err,
                TrayError::InvalidIconDimensions {
                    width: 4,
                    height: 4,
                    actual_bytes: 8
                }
            ),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn rejects_overflowing_rgba_dimensions() {
        assert!(!valid_icon_dimensions(1 << 31, 1 << 31, 0));
        assert!(!valid_icon_dimensions(1 << 30, 1, 0));
        assert!(valid_icon_dimensions(2, 2, 16));
        let err = SystemTray::spawn(TrayConfig::new("", Vec::new(), 1 << 31, 1 << 31), |_| {})
            .unwrap_err();
        assert!(matches!(err, TrayError::InvalidIconDimensions { .. }));
    }

    #[test]
    fn bad_icon_never_starts_event_delivery() {
        let config = TrayConfig::new("", vec![255; 3], 1, 1);
        assert!(SystemTray::spawn(config, |_| panic!("invalid icon delivered event")).is_err());
    }

    #[test]
    fn reports_platform_support() {
        assert_eq!(SystemTray::is_supported(), cfg!(windows));
    }
}
