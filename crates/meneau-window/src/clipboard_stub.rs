//! Clipboard access for platforms without a system clipboard.
//!
//! Only compiled outside Windows, macOS and Linux.

use std::sync::{LazyLock, Mutex};

use meneau_core::{Clipboard, ClipboardContent, ClipboardFormats, ImageData};

/// The clipboard of the current process.
///
/// The handle holds no OS resource. The payload lives in the process, so it
/// is shared by every handle and does not reach other applications.
///
/// Writes cannot fail in a way an editor can act on: the payload is
/// replaced and reading it back returns what was written.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClipboard;

/// The payload this process last wrote to the clipboard.
static CONTENT: LazyLock<Mutex<ClipboardContent>> =
    LazyLock::new(|| Mutex::new(ClipboardContent::new()));

impl SystemClipboard {
    /// Creates a clipboard handle.
    ///
    /// The handle holds no OS resource; the payload is shared by the process.
    pub const fn new() -> Self {
        Self
    }
}

/// Runs `action` with the shared payload.
///
/// A poisoned lock still holds a usable value, so the payload is read rather
/// than dropped.
fn with_content<T>(action: impl FnOnce(&ClipboardContent) -> T) -> T {
    let guard = CONTENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    action(&guard)
}

/// Replaces the shared payload.
fn set_content(content: ClipboardContent) {
    let mut guard = CONTENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = content;
}

impl Clipboard for SystemClipboard {
    fn read_text(&mut self) -> Option<String> {
        with_content(|content| content.text().map(str::to_owned))
    }

    fn write_text(&mut self, text: &str) {
        set_content(ClipboardContent::from_text(text));
    }

    fn read_image(&mut self) -> Option<ImageData> {
        with_content(|content| content.image().cloned())
    }

    fn write_image(&mut self, image: &ImageData) {
        set_content(ClipboardContent::from_image(image.clone()));
    }

    fn formats(&mut self) -> ClipboardFormats {
        with_content(|content| {
            let mut formats = ClipboardFormats::new();
            if content.text().is_some() {
                formats = formats.with_text();
            }
            if content.image().is_some() {
                formats = formats.with_image();
            }
            formats
        })
    }

    fn read_content(&mut self) -> ClipboardContent {
        with_content(Clone::clone)
    }

    fn write_content(&mut self, content: &ClipboardContent) {
        set_content(content.clone());
    }

    fn clear(&mut self) {
        set_content(ClipboardContent::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The payload lives in the process, so the tests share it. The lock
    /// keeps one test from replacing the payload another one is reading.
    static LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    #[test]
    fn round_trips_text_through_the_process_clipboard() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut clipboard = SystemClipboard::new();
        clipboard.write_text("你好, Meneau");
        assert_eq!(clipboard.read_text().as_deref(), Some("你好, Meneau"));
        clipboard.write_text("");
        assert_eq!(clipboard.read_text().as_deref(), Some(""));
    }

    #[test]
    fn a_second_handle_sees_the_same_text() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut first = SystemClipboard::new();
        let mut second = SystemClipboard::new();
        first.write_text("shared");
        assert_eq!(second.read_text().as_deref(), Some("shared"));
    }

    #[test]
    fn round_trips_an_image_through_the_process_clipboard() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut clipboard = SystemClipboard::new();
        let image =
            ImageData::from_rgba8(1, 1, vec![1, 2, 3, 4]).unwrap_or_else(|_| unreachable!());
        clipboard.write_image(&image);
        assert_eq!(clipboard.read_image(), Some(image));
        assert_eq!(clipboard.read_text(), None);
    }

    #[test]
    fn carries_text_and_an_image_at_the_same_time() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut clipboard = SystemClipboard::new();
        let image =
            ImageData::from_rgba8(1, 1, vec![1, 2, 3, 4]).unwrap_or_else(|_| unreachable!());
        let content = ClipboardContent::from_parts("caption", image.clone());
        clipboard.write_content(&content);
        assert_eq!(clipboard.read_text().as_deref(), Some("caption"));
        assert_eq!(clipboard.read_image(), Some(image));
        let formats = clipboard.formats();
        assert!(formats.has_text());
        assert!(formats.has_image());
    }
}
