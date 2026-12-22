//! In-process semantic lookup and real input dispatch, independent of the host.
use super::{AppContext, ImeUpdate, SemanticSnapshot, WindowContext};
use crate::KeyChord;
use meneau_core::{AccessibilityRole, Rect, ScrollDelta};
mod driver;

/// Stable key or exact accessible role with optional label.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Locator {
    /// Application-provided key.
    Key(String),
    /// Accessible role, optionally restricted by accessible name.
    Role {
        /// Role to match.
        role: AccessibilityRole,
        /// Case-sensitive label.
        name: Option<String>,
    },
}
/// A uniquely resolved node in the current semantic tree.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ResolvedNode {
    /// Mount identity; valid only in the originating window.
    pub generation: u64,
    /// Authored key.
    pub key: Option<String>,
    /// Clipped logical bounds.
    pub bounds: Rect,
    /// Accessible role.
    pub role: AccessibilityRole,
    /// Accessible label.
    pub name: Option<String>,
    /// Current value.
    pub value: Option<String>,
    /// Whether interaction is prohibited.
    pub disabled: bool,
}
/// One user-level action.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum SemanticAction {
    /// Pointer press and release.
    Click(Locator),
    /// IME composition and commit.
    TypeIme {
        /// Editor or IME-capable surface region.
        target: Locator,
        /// Text to compose.
        text: String,
    },
    /// Native key press and release.
    KeyChord(KeyChord),
    /// Wheel input over the target.
    Scroll {
        /// Scrollable region.
        target: Locator,
        /// Logical wheel delta.
        delta: ScrollDelta,
    },
}
/// Input accepted by the window, pending host presentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DriveReceipt {
    /// Target mount identity.
    pub generation: u64,
    /// Host should present before replying.
    pub needs_frame: bool,
}
/// Safe lookup or dispatch failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DriveError {
    /// No matching node.
    #[error("not found")]
    NotFound,
    /// More than one match.
    #[error("ambiguous")]
    Ambiguous,
    /// Missing or expired mount.
    #[error("stale node")]
    StaleNode,
    /// Disabled, occluded, or missing input capability.
    #[error("not actionable")]
    NotActionable,
}
/// Platform-independent bridge shared by desktop and headless hosts.
pub trait SemanticDriver {
    /// Current immutable semantic tree.
    fn query_semantic_tree(&self) -> Result<SemanticSnapshot, DriveError>;
    /// Require one exact match.
    fn resolve(&self, locator: &Locator) -> Result<ResolvedNode, DriveError>;
    /// Send real events through the window.
    fn drive(
        &mut self,
        action: SemanticAction,
        cx: &mut AppContext,
    ) -> Result<DriveReceipt, DriveError>;
}
