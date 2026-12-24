//! Desktop operation outcomes and portable dialog contracts shared by hosts and controls.

use std::path::PathBuf;

/// Current availability of a desktop service.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum CapabilityStatus {
    /// A backend is ready to accept requests.
    Ready,
    /// Supported, but the service cannot currently be reached.
    Unavailable,
    /// The backend does not implement this capability.
    Unsupported,
}

/// A desktop operation could not be completed.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum DesktopError {
    /// The backend lacks this capability.
    #[error("unsupported desktop operation")]
    Unsupported,
    /// There is no usable service in this session.
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// Another client holds the resource or the per-window queue is full.
    #[error("busy: {0}")]
    Busy(String),
    /// The service rejected the operation or returned invalid data.
    #[error("failed: {0}")]
    Failed(String),
}

/// Outcome of a successfully presented picker or confirmation dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DialogOutcome<T> {
    /// User selection.
    Selected(T),
    /// Dismissed without a selection.
    Cancelled,
}

/// Result of a native file or message dialog request; cancellation leaves caller state untouched.
pub type Pick<T> = Result<DialogOutcome<T>, DesktopError>;

/// Monotonic identifier for an asynchronous desktop dialog request within an application.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct DialogRequestId(u64);

impl DialogRequestId {
    /// Wraps a raw monotonic request sequence number.
    #[must_use]
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns the raw monotonic request sequence number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A named extension filter for file dialogs (for example `"Markdown"` -> `["md", "markdown"]`).
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct FileFilter {
    /// Human-readable filter label shown in the picker.
    pub name: String,
    /// Lowercase or bare file extensions without leading dots.
    pub extensions: Vec<String>,
}

impl FileFilter {
    /// Creates a file extension filter.
    #[must_use]
    pub fn new<I, S>(name: impl Into<String>, extensions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            name: name.into(),
            extensions: extensions
                .into_iter()
                .map(|ext| ext.into().trim_start_matches('.').to_string())
                .filter(|ext| !ext.is_empty())
                .collect(),
        }
    }
}

/// Portable configuration for a file or folder picker dialog.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct FileDialogRequest {
    /// Optional dialog title.
    pub title: Option<String>,
    /// Optional starting directory.
    pub directory: Option<PathBuf>,
    /// Optional default file name (for save dialogs).
    pub file_name: Option<String>,
    /// Optional extension filters.
    pub filters: Vec<FileFilter>,
}

impl FileDialogRequest {
    /// Starts a file or folder dialog request with platform defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the dialog window/sheet title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the initial directory displayed by the picker.
    pub fn directory(mut self, path: impl Into<PathBuf>) -> Self {
        self.directory = Some(path.into());
        self
    }

    /// Sets the suggested file name (primarily used by save dialogs).
    pub fn file_name(mut self, name: impl Into<String>) -> Self {
        self.file_name = Some(name.into());
        self
    }

    /// Appends a file extension filter.
    pub fn filter<I, S>(mut self, name: impl Into<String>, extensions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.filters.push(FileFilter::new(name, extensions));
        self
    }
}

/// Severity icon/style for a native message dialog.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum MessageLevel {
    /// Informational message.
    #[default]
    Info,
    /// Warning message.
    Warning,
    /// Error message.
    Error,
}

/// Button set offered by a native message dialog.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum MessageChoices {
    /// Single `OK` acknowledgement button.
    #[default]
    Ok,
    /// `OK` and `Cancel` buttons.
    OkCancel,
    /// `Yes` and `No` buttons.
    YesNo,
    /// `Yes`, `No`, and `Cancel` buttons.
    YesNoCancel,
}

/// Non-cancelled button choice selected by the user in a message dialog.
///
/// Dismissal or `Cancel` is represented as [`DialogOutcome::Cancelled`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum MessageChoice {
    /// User clicked `OK`.
    Ok,
    /// User clicked `Yes`.
    Yes,
    /// User clicked `No`.
    No,
}

/// Portable configuration for a native message or confirmation dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct MessageDialogRequest {
    /// Dialog title or primary heading.
    pub title: String,
    /// Body text describing the prompt or condition.
    pub description: String,
    /// Severity level.
    pub level: MessageLevel,
    /// Button choices presented to the user.
    pub choices: MessageChoices,
    /// Whether native window-modal parenting is strictly required.
    ///
    /// When `true`, platforms whose native message-dialog backend cannot attach
    /// the dialog to the originating window (such as Linux Wayland without a
    /// portal message-box protocol) fail explicitly with
    /// [`DesktopError::Unsupported`] instead of opening an unparented dialog.
    pub require_parent: bool,
}

impl MessageDialogRequest {
    /// Creates an informational `OK` message dialog request.
    pub fn new(title: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            description: description.into(),
            level: MessageLevel::Info,
            choices: MessageChoices::Ok,
            require_parent: false,
        }
    }

    /// Sets the severity level.
    pub const fn level(mut self, level: MessageLevel) -> Self {
        self.level = level;
        self
    }

    /// Sets the button choices.
    pub const fn choices(mut self, choices: MessageChoices) -> Self {
        self.choices = choices;
        self
    }

    /// Controls whether unavailable window-modal parenting must fail with [`DesktopError::Unsupported`].
    pub const fn require_parent(mut self, required: bool) -> Self {
        self.require_parent = required;
        self
    }

    /// Returns whether strict window-modal parenting was requested.
    pub const fn is_parent_required(&self) -> bool {
        self.require_parent
    }
}

/// Portable asynchronous dialog operation requested from a window or view transaction.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DesktopDialogRequest {
    /// Pick a single existing file.
    PickFile(FileDialogRequest),
    /// Pick one or more existing files.
    PickFiles(FileDialogRequest),
    /// Pick a single directory.
    PickFolder(FileDialogRequest),
    /// Choose a destination file path for saving.
    SaveFile(FileDialogRequest),
    /// Present a native message or confirmation dialog.
    Message(MessageDialogRequest),
}

/// Typed result matching a [`DesktopDialogRequest`].
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DesktopDialogResponse {
    /// Result for [`DesktopDialogRequest::PickFile`], [`DesktopDialogRequest::PickFolder`], or [`DesktopDialogRequest::SaveFile`].
    Path(Pick<PathBuf>),
    /// Result for [`DesktopDialogRequest::PickFiles`].
    Paths(Pick<Vec<PathBuf>>),
    /// Result for [`DesktopDialogRequest::Message`].
    Message(Pick<MessageChoice>),
}

/// What the file manager did or accepted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum RevealOutcome {
    /// The file manager confirmed selection.
    SelectedFile,
    /// Only the containing directory was opened.
    OpenedParentDir,
    /// A selection request was sent without confirmation.
    Requested,
}

/// Clipboard representation to probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ClipboardFormat {
    /// Unicode text.
    PlainText,
    /// RGBA pixels.
    ImageRgba,
    /// Local file paths.
    FilePaths,
}

/// Process-unique identity of a tray instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct TrayLeaseId(u64);

impl TrayLeaseId {
    /// Issues a new identity, never reusing a retired one.
    pub fn issue() -> Result<Self, DesktopError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut current = NEXT.load(Ordering::Relaxed);
        loop {
            let next = current
                .checked_add(1)
                .ok_or_else(|| DesktopError::Failed("exhausted tray identities".into()))?;
            match NEXT.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(id) => return Ok(Self(id)),
                Err(value) => current = value,
            }
        }
    }
}
