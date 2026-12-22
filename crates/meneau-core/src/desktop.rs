//! Desktop operation outcomes shared by hosts and controls.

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
    /// Another client holds the resource.
    #[error("busy: {0}")]
    Busy(String),
    /// The service rejected the operation or returned invalid data.
    #[error("failed: {0}")]
    Failed(String),
}

/// Outcome of a successfully presented picker.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DialogOutcome<T> {
    /// User selection.
    Selected(T),
    /// Dismissed without a selection.
    Cancelled,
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
