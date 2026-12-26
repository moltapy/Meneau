//! Native windows and desktop services with an application-supplied presenter.
#![warn(missing_docs)]

pub use accesskit_winit;
pub mod accessibility;
pub use raw_window_handle;
pub use winit;
pub mod desktop_open;
mod ime;
pub use ime::cancel_ime;
pub mod dialog;
mod locale;
mod tray;
pub use locale::system_locale_tag;
pub use tray::{SystemTray, TrayConfig, TrayError, TrayEvent, TrayMenuEntry};
#[cfg(windows)]
mod clipboard;
#[cfg(target_os = "linux")]
#[path = "clipboard_linux.rs"]
mod clipboard;
#[cfg(target_os = "macos")]
#[path = "clipboard_macos.rs"]
mod clipboard;
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
#[path = "clipboard_stub.rs"]
mod clipboard;
pub use clipboard::SystemClipboard;

#[cfg(windows)]
mod erase_background;
#[cfg(windows)]
mod snap;
#[cfg(windows)]
pub use erase_background::install_or_update as set_erase_background;
#[cfg(windows)]
pub use snap::{SnapLayout, install as install_snap_layout};

/// Host or presenter error with its original cause.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WindowError {
    /// Native creation or configuration failed.
    #[error("{0}")]
    Window(String),
    /// The application presenter could not complete the operation.
    #[error("presentation failed: {0}")]
    Surface(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// The application owns presentation resources and decides the backend.
pub trait SurfaceHost {
    /// Bind resources to the new native window.
    fn attach(&mut self, window: std::sync::Arc<winit::window::Window>) -> Result<(), WindowError>;
    /// Resize in physical pixels.
    fn resize(&mut self, size: (u32, u32)) -> Result<(), WindowError>;
    /// Return success only once the frame has been presented.
    fn present(&mut self) -> Result<(), WindowError>;
    /// Release the surface before destroying the window.
    fn detach(&mut self);
}
pub mod pointer;
pub mod protocol;
