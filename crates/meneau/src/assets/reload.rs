use std::path::PathBuf;

/// Kind of input bound to an asset identity for its entire lifetime.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[non_exhaustive]
pub enum AssetKind {
    /// Theme configuration, including per-component patches.
    Theme,
    /// Keymap using registered action names.
    Keymap,
    /// Locale and message table.
    Catalog,
    /// Standalone GPU shader source.
    Wgsl,
}

/// Identity of a single registration, independent of the spelling of its path.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct AssetId(pub(super) u64);

/// Monotonic successful installation count for one asset.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub struct AssetRevision(pub u64);

/// Result of a single attempted exchange. Only a success invalidates consumers.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[must_use]
#[non_exhaustive]
pub enum ReloadOutcome {
    /// The new asset is installed.
    Applied {
        /// Registered source.
        asset: AssetId,
        /// Newly visible revision.
        revision: AssetRevision,
    },
    /// No active state changed. Consult the registry's diagnostic for details.
    Rejected {
        /// Registered source.
        asset: AssetId,
        /// Last successful installation, if any.
        retained_revision: Option<AssetRevision>,
        /// Machine-readable reason for rejection.
        error: ReloadError,
    },
}

/// Cause of a failed exchange.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[non_exhaustive]
#[derive(thiserror::Error)]
pub enum ReloadError {
    /// Cannot read the source or start a polling worker.
    #[error("Cannot read the source or start a polling worker")]
    Io,
    /// Source is not valid UTF-8.
    #[error("Source is not valid UTF-8")]
    InvalidEncoding,
    /// TOML syntax or schema violation.
    #[error("TOML syntax or schema violation")]
    InvalidToml,
    /// A reachable theme fails its contrast floor.
    #[error("A reachable theme fails its contrast floor")]
    ContrastViolation,
    /// The keymap references an unregistered action.
    #[error("The keymap references an unregistered action")]
    UnknownAction,
    /// A duplicate or overlapping prefix prevents deterministic dispatch.
    #[error("A duplicate or overlapping prefix prevents deterministic dispatch")]
    KeyConflict,
    /// The catalog locale cannot be parsed.
    #[error("The catalog locale cannot be parsed")]
    InvalidLocale,
    /// Invalid message table.
    #[error("Invalid message table")]
    InvalidCatalog,
    /// WGSL module failed validation.
    #[error("WGSL module failed validation")]
    ShaderValidation,
    /// WGSL entry point or binding layout failed pipeline creation.
    #[error("WGSL entry point or binding layout failed pipeline creation")]
    PipelineCreation,
    /// Device loss invalidated preparation.
    #[error("Device loss invalidated preparation")]
    DeviceChanged,
    /// A shader was supplied without a GPU backend.
    #[error("A shader was supplied without a GPU backend")]
    UnsupportedBackend,
    /// The source has been superseded or consumed.
    #[error("The source has been superseded or consumed")]
    StaleCandidate,
}

/// Detailed failure for the latest attempt on this registration.
#[derive(Debug, Clone, Eq, PartialEq)]
#[non_exhaustive]
pub struct ReloadDiagnostic {
    /// Affected registration.
    pub asset: AssetId,
    /// Registered source path.
    pub path: PathBuf,
    /// Reason for rejection.
    pub error: ReloadError,
    /// Parser or backend detail.
    pub message: String,
    /// One-based line and Unicode column, when a source span is available.
    pub location: Option<(usize, usize)>,
}

pub(super) struct Failure {
    pub error: ReloadError,
    pub message: String,
    pub offset: Option<usize>,
}

impl Failure {
    pub fn new(error: ReloadError, message: impl ToString) -> Self {
        Self {
            error,
            message: message.to_string(),
            offset: None,
        }
    }
    pub fn toml(error: &toml::de::Error) -> Self {
        Self {
            offset: error.span().map(|s| s.start),
            ..Self::new(ReloadError::InvalidToml, error)
        }
    }
}
