//! Shared compact snapshots for the inspector and software assertions.
mod a11y_diff;
mod scene_diff;
use super::SemanticSnapshot;
pub use a11y_diff::SemanticChange;
use meneau_core::FrameReport;
pub use scene_diff::{CommandChange, SceneSummary, Signature};

/// An immutable view of a settled frame.
#[derive(Debug, Clone)]
pub struct FrameDiagnostics {
    /// Compact draw commands, without scene ownership.
    pub commands: SceneSummary,
    /// Semantic tree at the same boundary.
    pub semantics: SemanticSnapshot,
    /// Work and presentation counters.
    pub report: FrameReport,
}

/// Shared structural comparisons for recorded frames.
pub trait DiagnosticDiff {
    /// Added, removed or modified commands in display order.
    fn scene_diff(before: &SceneSummary, after: &SceneSummary) -> Vec<CommandChange>;
    /// Changed nodes in semantic order.
    fn semantic_diff(before: &SemanticSnapshot, after: &SemanticSnapshot) -> Vec<SemanticChange>;
}
impl DiagnosticDiff for FrameDiagnostics {
    fn scene_diff(before: &SceneSummary, after: &SceneSummary) -> Vec<CommandChange> {
        scene_diff::compare(before, after)
    }
    fn semantic_diff(before: &SemanticSnapshot, after: &SemanticSnapshot) -> Vec<SemanticChange> {
        a11y_diff::compare(before, after)
    }
}
