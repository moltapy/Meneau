//! Opt-in diagnostics. No scene, callback or entity handle is retained.
mod history;
mod timeline;
pub use history::{
    ChangeSetSummary, FrameDiff, HistoryError, InspectorFrame, InspectorHistory, InvalidationTrace,
    SceneCommandSummary,
};
pub use timeline::Timeline;

use super::WindowContext;
use meneau_core::{FrameReport, Scene};

impl WindowContext {
    /// Recent logical frames, in preparation order.
    pub fn inspector_history(&self) -> &InspectorHistory {
        &self.history
    }

    pub(crate) fn record_history(
        &mut self,
        report: &FrameReport,
        scene: &Scene,
        trace: Vec<InvalidationTrace>,
    ) {
        let previous = self.history.latest().and_then(|f| f.accessibility.as_ref());
        let accessibility = self.accessibility().map(|tree| match previous {
            Some(snapshot) if report.fallback.is_none() || snapshot.as_ref() == tree => {
                snapshot.clone()
            }
            _ => std::sync::Arc::new(tree.clone()),
        });
        self.history.record(report, scene, trace, accessibility);
    }

    /// Exclude the next overlay-only redraw from the business history.
    #[doc(hidden)]
    pub fn browsing_inspector(&mut self) {
        self.history.browsing = true;
    }

    /// Finalize the current record with physical damage before presentation.
    #[doc(hidden)]
    pub fn finish_inspector_frame(&mut self, report: &FrameReport) {
        self.history.finish(report);
    }
}
