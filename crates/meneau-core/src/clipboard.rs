//! Backend-neutral clipboard access.
//!
//! [`Clipboard`] is the small boundary between an editable control and the
//! platform clipboard. A window backend can implement it with the operating
//! system clipboard, while tests and headless applications can use
//! [`MemoryClipboard`]. System implementations live in meneau-window.
//!
//! The clipboard carries text, an image, or both at once. [`ClipboardContent`]
//! is the payload, and [`ClipboardFormats`] reports what the clipboard offers
//! without copying it.

use crate::{CapabilityStatus, ClipboardFormat, DesktopError};
use std::path::PathBuf;

use crate::image::ImageData;

/// The kinds of payload the clipboard offers.
///
/// A clipboard that carries both text and an image reports both kinds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct ClipboardFormats {
    text: bool,
    image: bool,
}

impl ClipboardFormats {
    /// Creates a set that offers nothing.
    pub const fn new() -> Self {
        Self {
            text: false,
            image: false,
        }
    }

    /// Returns whether the clipboard offers text.
    pub const fn has_text(&self) -> bool {
        self.text
    }

    /// Returns whether the clipboard offers an image.
    pub const fn has_image(&self) -> bool {
        self.image
    }

    /// Returns whether the clipboard offers nothing.
    pub const fn is_empty(&self) -> bool {
        !self.text && !self.image
    }

    /// Returns the same set with text offered.
    pub const fn with_text(mut self) -> Self {
        self.text = true;
        self
    }

    /// Returns the same set with an image offered.
    pub const fn with_image(mut self) -> Self {
        self.image = true;
        self
    }
}

/// The payload the clipboard carries.
///
/// Text and image are independent: a clipboard can hold text only, an image
/// only, or both at once. The latter is what a screenshot tool that also
/// copies the file name needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct ClipboardContent {
    text: Option<String>,
    image: Option<ImageData>,
}

impl ClipboardContent {
    /// Creates a payload that carries nothing.
    pub const fn new() -> Self {
        Self {
            text: None,
            image: None,
        }
    }

    /// Creates a payload that carries `text`.
    pub fn from_text(text: impl Into<String>) -> Self {
        Self {
            text: Some(text.into()),
            image: None,
        }
    }

    /// Creates a payload that carries `image`.
    pub fn from_image(image: ImageData) -> Self {
        Self {
            text: None,
            image: Some(image),
        }
    }

    /// Creates a payload that carries `text` and `image` at the same time.
    pub fn from_parts(text: impl Into<String>, image: ImageData) -> Self {
        Self {
            text: Some(text.into()),
            image: Some(image),
        }
    }

    /// The text the payload carries, when it carries one.
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// The image the payload carries, when it carries one.
    pub fn image(&self) -> Option<&ImageData> {
        self.image.as_ref()
    }

    /// Returns whether the payload carries nothing.
    pub fn is_empty(&self) -> bool {
        self.text.is_none() && self.image.is_none()
    }
}

/// Read and write the clipboard payload.
///
/// Use the fallible methods before destructive edits. An absent representation
/// is distinct from an error opening or decoding the clipboard. The original
/// convenience methods discard errors for compatibility with older callers.
/// Legacy backends must opt into confirmed writes to support cut.
///
/// The image and payload methods have defaults, so a backend that carries
/// text only keeps working. A backend that carries images overrides them, and
/// overrides [`Clipboard::read_content`] and [`Clipboard::write_content`]
/// so that the whole payload moves in one platform operation.
pub trait Clipboard {
    /// Reports support for a format independently of the current payload.
    fn capability(&self, _format: ClipboardFormat) -> CapabilityStatus {
        CapabilityStatus::Unsupported
    }
    /// Whether this backend exchanges data with other processes.
    fn is_cross_process(&self) -> bool {
        false
    }
    /// Reads text, distinguishing absent text from an access failure.
    fn read_text_result(&mut self) -> Result<Option<String>, DesktopError> {
        Err(DesktopError::Unsupported)
    }
    /// Publishes text. Legacy implementations must opt into confirmed writes.
    fn write_text_result(&mut self, _text: &str) -> Result<(), DesktopError> {
        Err(DesktopError::Unsupported)
    }
    /// Reads RGBA pixels if offered.
    fn read_image_result(&mut self) -> Result<Option<ImageData>, DesktopError> {
        Err(DesktopError::Unsupported)
    }
    /// Publishes an image.
    fn write_image_result(&mut self, _image: &ImageData) -> Result<(), DesktopError> {
        Err(DesktopError::Unsupported)
    }
    /// Reads local file paths if offered.
    fn read_files_result(&mut self) -> Result<Vec<PathBuf>, DesktopError> {
        Err(DesktopError::Unsupported)
    }
    /// Publishes local file paths.
    fn write_files_result(&mut self, _paths: &[PathBuf]) -> Result<(), DesktopError> {
        Err(DesktopError::Unsupported)
    }

    /// Writes a whole payload without silently discarding a representation.
    fn write_content_result(&mut self, content: &ClipboardContent) -> Result<(), DesktopError> {
        match (content.text(), content.image()) {
            (Some(text), None) => self.write_text_result(text),
            (None, Some(image)) => self.write_image_result(image),
            (None, None) => self.clear_result(),
            _ => Err(DesktopError::Unsupported),
        }
    }
    /// Clears the clipboard or reports failure.
    fn clear_result(&mut self) -> Result<(), DesktopError> {
        Err(DesktopError::Unsupported)
    }

    /// Returns the current clipboard text.
    fn read_text(&mut self) -> Option<String> {
        self.read_text_result().ok().flatten()
    }

    /// Replaces the clipboard contents with `text`.
    fn write_text(&mut self, text: &str) {
        let _ = self.write_text_result(text);
    }

    /// Returns the image the clipboard carries, if any.
    fn read_image(&mut self) -> Option<ImageData> {
        self.read_image_result().ok().flatten()
    }

    /// Returns file paths currently copied in the OS file manager (e.g. Finder
    /// on macOS or File Explorer on Windows), if any.
    fn read_files(&mut self) -> Vec<PathBuf> {
        self.read_files_result().unwrap_or_default()
    }

    /// Replaces the clipboard contents with the given image.
    ///
    /// The default ignores the payload: a backend that carries text only
    /// leaves the clipboard as it is.
    fn write_image(&mut self, image: &ImageData) {
        let _ = self.write_image_result(image);
    }

    /// Returns the kinds of payload the clipboard currently offers.
    ///
    /// The default reads the text to find out, which costs one platform
    /// operation. A backend that can answer the question without copying the
    /// payload overrides it.
    fn formats(&mut self) -> ClipboardFormats {
        if self.read_text().is_some() {
            ClipboardFormats::new().with_text()
        } else {
            ClipboardFormats::new()
        }
    }

    /// Returns the whole clipboard payload.
    ///
    /// An empty payload means the clipboard holds nothing, or that the
    /// platform refused the read.
    fn read_content(&mut self) -> ClipboardContent {
        match self.read_text() {
            Some(text) => ClipboardContent::from_text(text),
            None => ClipboardContent::new(),
        }
    }

    /// Replaces the clipboard with `content`.
    ///
    /// An empty payload clears the clipboard.
    fn write_content(&mut self, content: &ClipboardContent) {
        if let Some(text) = content.text() {
            self.write_text(text);
        }
        if let Some(image) = content.image() {
            self.write_image(image);
        }
        if content.is_empty() {
            self.clear();
        }
    }

    /// Removes the clipboard contents.
    fn clear(&mut self) {
        self.write_text("");
    }
}

/// An in-memory clipboard for tests and headless hosts.
///
/// The value lives only as long as this object. Use a platform implementation
/// when data must survive the process or be shared with other applications.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryClipboard {
    content: ClipboardContent,
}

impl MemoryClipboard {
    /// Creates an empty clipboard.
    pub const fn new() -> Self {
        Self {
            content: ClipboardContent::new(),
        }
    }

    /// Removes the stored payload.
    pub fn clear(&mut self) {
        self.content = ClipboardContent::new();
    }
}

impl Clipboard for MemoryClipboard {
    fn write_content_result(&mut self, content: &ClipboardContent) -> Result<(), DesktopError> {
        self.write_content(content);
        Ok(())
    }
    fn clear_result(&mut self) -> Result<(), DesktopError> {
        self.clear();
        Ok(())
    }
    fn capability(&self, format: ClipboardFormat) -> CapabilityStatus {
        match format {
            ClipboardFormat::PlainText | ClipboardFormat::ImageRgba => CapabilityStatus::Ready,
            ClipboardFormat::FilePaths => CapabilityStatus::Unsupported,
        }
    }
    fn read_text_result(&mut self) -> Result<Option<String>, DesktopError> {
        Ok(self.read_text())
    }
    fn write_text_result(&mut self, text: &str) -> Result<(), DesktopError> {
        self.write_text(text);
        Ok(())
    }
    fn read_image_result(&mut self) -> Result<Option<ImageData>, DesktopError> {
        Ok(self.read_image())
    }
    fn write_image_result(&mut self, image: &ImageData) -> Result<(), DesktopError> {
        self.write_image(image);
        Ok(())
    }

    fn read_text(&mut self) -> Option<String> {
        self.content.text().map(str::to_owned)
    }

    fn write_text(&mut self, text: &str) {
        self.content = ClipboardContent::from_text(text);
    }

    fn read_image(&mut self) -> Option<ImageData> {
        self.content.image().cloned()
    }

    fn write_image(&mut self, image: &ImageData) {
        self.content = ClipboardContent::from_image(image.clone());
    }

    fn formats(&mut self) -> ClipboardFormats {
        let mut formats = ClipboardFormats::new();
        if self.content.text().is_some() {
            formats = formats.with_text();
        }
        if self.content.image().is_some() {
            formats = formats.with_image();
        }
        formats
    }

    fn read_content(&mut self) -> ClipboardContent {
        self.content.clone()
    }

    fn write_content(&mut self, content: &ClipboardContent) {
        self.content = content.clone();
    }

    fn clear(&mut self) {
        self.content = ClipboardContent::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A two pixel wide, one pixel tall red image.
    fn red_image() -> ImageData {
        ImageData::from_rgba8(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap()
    }

    #[test]
    fn memory_clipboard_round_trips_text() {
        assert!(!MemoryClipboard::new().is_cross_process());
        let mut clipboard = MemoryClipboard::new();
        assert_eq!(clipboard.read_text(), None);
        clipboard.write_text("你好, Meneau");
        assert_eq!(clipboard.read_text().as_deref(), Some("你好, Meneau"));
        clipboard.write_text("");
        assert_eq!(clipboard.read_text().as_deref(), Some(""));
        clipboard.clear();
        assert_eq!(clipboard.read_text(), None);
    }

    #[test]
    fn memory_clipboard_round_trips_an_image() {
        let mut clipboard = MemoryClipboard::new();
        assert_eq!(clipboard.read_image(), None);
        let image = red_image();
        clipboard.write_image(&image);
        assert_eq!(clipboard.read_image(), Some(image.clone()));
        assert_eq!(clipboard.read_text(), None);
    }

    #[test]
    fn memory_clipboard_carries_text_and_an_image_at_once() {
        let mut clipboard = MemoryClipboard::new();
        let image = red_image();
        let content = ClipboardContent::from_parts("caption", image.clone());
        clipboard.write_content(&content);
        assert_eq!(clipboard.read_text().as_deref(), Some("caption"));
        assert_eq!(clipboard.read_image(), Some(image));
        let formats = clipboard.formats();
        assert!(formats.has_text());
        assert!(formats.has_image());
        assert!(!formats.is_empty());
    }

    #[test]
    fn writing_text_replaces_the_image() {
        let mut clipboard = MemoryClipboard::new();
        clipboard.write_image(&red_image());
        clipboard.write_text("only text");
        assert_eq!(clipboard.read_image(), None);
        let formats = clipboard.formats();
        assert!(formats.has_text());
        assert!(!formats.has_image());
    }

    #[test]
    fn an_empty_payload_clears_the_clipboard() {
        let mut clipboard = MemoryClipboard::new();
        clipboard.write_text("gone");
        clipboard.write_content(&ClipboardContent::new());
        assert!(clipboard.read_content().is_empty());
        assert!(clipboard.formats().is_empty());
    }

    #[test]
    fn a_text_only_backend_reads_text_as_the_whole_payload() {
        let mut clipboard = MemoryClipboard::new();
        clipboard.write_text("plain");
        let content = clipboard.read_content();
        assert_eq!(content.text(), Some("plain"));
        assert_eq!(content.image(), None);
    }
}
