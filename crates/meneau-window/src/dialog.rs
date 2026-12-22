//! Native pickers map any empty rfd result (including opaque failures) to cancellation.
use meneau_core::{CapabilityStatus, DesktopError, DialogOutcome};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
pub use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
use std::path::{Path, PathBuf};

/// A file dialog result; cancellation leaves caller state untouched.
pub type Pick<T> = Result<DialogOutcome<T>, DesktopError>;

/// Picker boundary for application services and headless tests.
pub trait DialogBackend {
    /// Availability in this desktop session.
    fn status(&self) -> CapabilityStatus;
    /// Pick one directory.
    fn pick_folder(&self) -> Pick<PathBuf>;
    /// Pick one existing file.
    fn pick_file(&self) -> Pick<PathBuf> {
        Err(DesktopError::Unsupported)
    }
    /// Pick existing files.
    fn pick_files(&self) -> Pick<Vec<PathBuf>> {
        Err(DesktopError::Unsupported)
    }
    /// Choose an output path.
    fn save_file(&self) -> Pick<PathBuf> {
        Err(DesktopError::Unsupported)
    }
}

fn ready(backend: &dyn DialogBackend) -> Result<(), DesktopError> {
    match backend.status() {
        CapabilityStatus::Ready => Ok(()),
        CapabilityStatus::Unsupported => Err(DesktopError::Unsupported),
        _ => Err(DesktopError::Unavailable("no desktop session".into())),
    }
}

/// Chooses one folder with a configured native picker or injected backend.
pub fn pick_folder(backend: &dyn DialogBackend) -> Pick<PathBuf> {
    ready(backend)?;
    backend.pick_folder()
}
/// Chooses one file with a configured native picker or injected backend.
pub fn pick_file(backend: &dyn DialogBackend) -> Pick<PathBuf> {
    ready(backend)?;
    backend.pick_file()
}
/// Chooses multiple files with a configured native picker or injected backend.
pub fn pick_files(backend: &dyn DialogBackend) -> Pick<Vec<PathBuf>> {
    ready(backend)?;
    backend.pick_files()
}
/// Chooses an output path with a configured native picker or injected backend.
pub fn save_file(backend: &dyn DialogBackend) -> Pick<PathBuf> {
    ready(backend)?;
    backend.save_file()
}

/// Native picker options. Keep the parent alive through the call.
#[derive(Default, Clone)]
#[must_use]
pub struct FileDialog(rfd::FileDialog);
impl FileDialog {
    /// Starts with platform defaults and no parent.
    pub fn new() -> Self {
        Self::default()
    }
    /// Associates the dialog with a live application window.
    pub fn set_parent<W: HasWindowHandle + HasDisplayHandle + ?Sized>(self, parent: &W) -> Self {
        Self(self.0.set_parent(parent))
    }
    /// Sets the title.
    pub fn set_title(self, title: impl Into<String>) -> Self {
        Self(self.0.set_title(title))
    }
    /// Sets the initial folder.
    pub fn set_directory(self, path: impl AsRef<Path>) -> Self {
        Self(self.0.set_directory(path))
    }
    /// Suggests a file name.
    pub fn set_file_name(self, name: impl Into<String>) -> Self {
        Self(self.0.set_file_name(name))
    }
    /// Appends a file extension filter.
    pub fn add_filter(self, name: impl Into<String>, extensions: &[&str]) -> Self {
        Self(self.0.add_filter(name, extensions))
    }
    fn run<T>(&self, show: impl FnOnce(rfd::FileDialog) -> Option<T>) -> Pick<T> {
        ready(self)?;
        // rfd exposes dismissal as None and has no separate native error channel.
        Ok(show(self.0.clone()).map_or(DialogOutcome::Cancelled, DialogOutcome::Selected))
    }
}
impl DialogBackend for FileDialog {
    fn status(&self) -> CapabilityStatus {
        #[cfg(target_os = "linux")]
        if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return CapabilityStatus::Unavailable;
        }
        CapabilityStatus::Ready
    }
    fn pick_folder(&self) -> Pick<PathBuf> {
        self.run(rfd::FileDialog::pick_folder)
    }
    fn pick_file(&self) -> Pick<PathBuf> {
        self.run(rfd::FileDialog::pick_file)
    }
    fn pick_files(&self) -> Pick<Vec<PathBuf>> {
        self.run(rfd::FileDialog::pick_files)
    }
    fn save_file(&self) -> Pick<PathBuf> {
        self.run(rfd::FileDialog::save_file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake(CapabilityStatus, Pick<PathBuf>);
    impl DialogBackend for Fake {
        fn status(&self) -> CapabilityStatus {
            self.0
        }
        fn pick_folder(&self) -> Pick<PathBuf> {
            assert_eq!(
                self.0,
                CapabilityStatus::Ready,
                "unavailable picker invoked"
            );
            self.1.clone()
        }
    }
    #[test]
    fn failures_do_not_invoke_unavailable_pickers() {
        let backend = Fake(CapabilityStatus::Unsupported, Ok(DialogOutcome::Cancelled));
        assert_eq!(pick_file(&backend), Err(DesktopError::Unsupported));
        assert_eq!(pick_files(&backend), Err(DesktopError::Unsupported));
        assert_eq!(save_file(&backend), Err(DesktopError::Unsupported));
        let native = FileDialog::new();
        if native.status() == CapabilityStatus::Ready {
            assert_eq!(
                native.run(|_| None::<PathBuf>),
                Ok(DialogOutcome::Cancelled)
            );
        }
    }

    #[test]
    fn picker_contract() {
        use CapabilityStatus::*;
        for (status, result) in [
            (Ready, Ok(DialogOutcome::Selected("folder".into()))),
            (Ready, Ok(DialogOutcome::Cancelled)),
            (Unsupported, Err(DesktopError::Unsupported)),
            (
                Unavailable,
                Err(DesktopError::Unavailable("no desktop session".into())),
            ),
            (Ready, Err(DesktopError::Busy("locked".into()))),
        ] {
            let fake = &Fake(status, result.clone()) as &dyn DialogBackend;
            assert_eq!(pick_folder(fake), result);
        }
    }
}
