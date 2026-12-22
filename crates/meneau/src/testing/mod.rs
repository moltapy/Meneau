//! Deterministic UI sessions using the production scheduler and presentation path.
mod input;
mod report;
mod session;
mod snapshot;

pub use crate::verification::CaptureError;
pub use session::{TestError, TestOptions, TestSession, TestWindowId};
pub use snapshot::Snapshot;
