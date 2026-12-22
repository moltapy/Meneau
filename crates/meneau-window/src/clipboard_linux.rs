//! Keep the X11 selection owner alive across short-lived clipboard handles.
use arboard::Error;
use meneau_core::{CapabilityStatus, Clipboard, ClipboardFormat, DesktopError, ImageData};
use std::{path::PathBuf, sync::Mutex};

/// Wayland data-control or X11 clipboard for the current session.
#[derive(Default, Debug, Clone, Copy)]
pub struct SystemClipboard;
impl SystemClipboard {
    /// Constructs a handle without connecting to a display.
    pub const fn new() -> Self {
        Self
    }
}

fn access<T>(
    f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, Error>,
) -> Result<T, DesktopError> {
    static OWNER: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
    let mut owner = OWNER
        .try_lock()
        .map_err(|e| DesktopError::Busy(e.to_string()))?;
    let cb = match owner.as_mut() {
        Some(cb) => cb,
        None => owner.insert(
            arboard::Clipboard::new().map_err(|e| DesktopError::Unavailable(e.to_string()))?,
        ),
    };
    f(cb).map_err(|e| match e {
        Error::ClipboardOccupied => DesktopError::Busy(e.to_string()),
        Error::ClipboardNotSupported => DesktopError::Unsupported,
        _ => DesktopError::Failed(e.to_string()),
    })
}
fn optional<T>(r: Result<T, Error>) -> Result<Option<T>, Error> {
    match r {
        Err(Error::ContentNotAvailable) => Ok(None),
        r => r.map(Some),
    }
}
impl Clipboard for SystemClipboard {
    fn is_cross_process(&self) -> bool {
        true
    }
    fn capability(&self, format: ClipboardFormat) -> CapabilityStatus {
        match format {
            ClipboardFormat::PlainText
            | ClipboardFormat::ImageRgba
            | ClipboardFormat::FilePaths => {
                if access(|_| Ok(())).is_ok() {
                    CapabilityStatus::Ready
                } else {
                    CapabilityStatus::Unavailable
                }
            }
            _ => CapabilityStatus::Unsupported,
        }
    }
    fn read_text_result(&mut self) -> Result<Option<String>, DesktopError> {
        access(|c| optional(c.get_text()))
    }
    fn write_text_result(&mut self, text: &str) -> Result<(), DesktopError> {
        access(|c| c.set_text(text))
    }
    fn read_image_result(&mut self) -> Result<Option<ImageData>, DesktopError> {
        access(|c| optional(c.get_image()))?
            .map(|i| {
                let dimension = |v| {
                    u32::try_from(v).map_err(|_| DesktopError::Failed("image too large".into()))
                };
                ImageData::from_rgba8(
                    dimension(i.width)?,
                    dimension(i.height)?,
                    i.bytes.into_owned(),
                )
                .map_err(|e| DesktopError::Failed(e.to_string()))
            })
            .transpose()
    }
    fn write_image_result(&mut self, i: &ImageData) -> Result<(), DesktopError> {
        access(|c| {
            c.set_image(arboard::ImageData {
                width: i.width() as usize,
                height: i.height() as usize,
                bytes: i.pixels().into(),
            })
        })
    }
    fn read_files_result(&mut self) -> Result<Vec<PathBuf>, DesktopError> {
        access(|c| optional(c.get().file_list())).map(Option::unwrap_or_default)
    }
    fn write_files_result(&mut self, paths: &[PathBuf]) -> Result<(), DesktopError> {
        access(|c| c.set().file_list(paths))
    }
    fn formats(&mut self) -> meneau_core::ClipboardFormats {
        let mut formats = meneau_core::ClipboardFormats::new();
        if self.read_text().is_some() {
            formats = formats.with_text();
        }
        if self.read_image().is_some() {
            formats = formats.with_image();
        }
        formats
    }
    fn read_content(&mut self) -> meneau_core::ClipboardContent {
        use meneau_core::ClipboardContent;
        match (self.read_text(), self.read_image()) {
            (Some(t), Some(i)) => ClipboardContent::from_parts(t, i),
            (Some(t), None) => ClipboardContent::from_text(t),
            (None, Some(i)) => ClipboardContent::from_image(i),
            _ => ClipboardContent::new(),
        }
    }
    fn clear_result(&mut self) -> Result<(), DesktopError> {
        access(|c| c.clear())
    }
    fn clear(&mut self) {
        let _ = self.clear_result();
    }
}
