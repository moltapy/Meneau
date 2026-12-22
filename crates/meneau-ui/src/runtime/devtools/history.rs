use meneau_core::{A11yTree, FrameReport, PaintSlotId, Scene};
use std::{
    collections::{HashSet, VecDeque},
    sync::Arc,
};

/// One invalidation path with no strong references to the store.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct InvalidationTrace {
    /// Stable printable identity of the source.
    pub source: String,
    /// Derived nodes between the source and consumer, in propagation order.
    pub memos: Vec<String>,
    /// Destination for paint bindings.
    pub slot: Option<PaintSlotId>,
}

/// Distinct affected nodes within the consumed batch.
#[derive(Debug)]
#[non_exhaustive]
pub struct ChangeSetSummary {
    /// Number of source identities.
    pub sources: usize,
    /// Number of derived identities.
    pub memos: usize,
    /// Number of paint slots reached before equal-value elimination.
    pub slots: usize,
}

pub use crate::runtime::diagnostics::SceneSummary as SceneCommandSummary;
use crate::runtime::diagnostics::{
    CommandChange, DiagnosticDiff, FrameDiagnostics, SemanticChange,
};

/// Changes between two arbitrary retained frames.
#[derive(Debug)]
#[non_exhaustive]
pub struct FrameDiff {
    /// Command and resource changes in draw order.
    pub commands: Vec<CommandChange>,
    /// Semantic node changes in preorder.
    pub semantics: Vec<SemanticChange>,
}

/// The requested frame was evicted or never recorded.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown inspector frame {0}")]
#[non_exhaustive]
pub struct HistoryError(pub u64);

/// A compact record of one frame in a single window.
#[derive(Debug)]
#[non_exhaustive]
pub struct InspectorFrame {
    /// Window-local sequence starting at one.
    pub frame_id: u64,
    /// Settled work counters.
    pub report: FrameReport,
    /// Unique consumer counts.
    pub changes: ChangeSetSummary,
    /// Distinct invalidation paths, bounded per target on large graphs.
    pub trace: Vec<InvalidationTrace>,
    /// Scene metadata without command payloads.
    pub commands: SceneCommandSummary,
    /// Shared when semantics are unchanged.
    pub accessibility: Option<Arc<A11yTree>>,
}

/// Rolling window of the last thirty prepared frames.
#[derive(Debug, Default)]
pub struct InspectorHistory {
    frames: VecDeque<InspectorFrame>,
    pub(super) browsing: bool,
    skip_finish: bool,
}

impl InspectorHistory {
    /// Maximum retained frames per window.
    pub const CAPACITY: usize = 30;
    /// Number of available records.
    pub fn len(&self) -> usize {
        self.frames.len()
    }
    /// Whether no frames have been prepared.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
    /// Read records from oldest to newest.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &InspectorFrame> {
        self.frames.iter()
    }
    /// Look up a frame by its window-local sequence number.
    pub fn get(&self, frame_id: u64) -> Option<&InspectorFrame> {
        self.frames.iter().find(|f| f.frame_id == frame_id)
    }

    /// Compare two retained frames without running the application.
    pub fn diff(&self, from: u64, to: u64) -> Result<FrameDiff, HistoryError> {
        let a = self.get(from).ok_or(HistoryError(from))?;
        let b = self.get(to).ok_or(HistoryError(to))?;
        let semantics = match (&a.accessibility, &b.accessibility) {
            (Some(l), Some(r)) => FrameDiagnostics::semantic_diff(l, r),
            (None, None) => Vec::new(),
            (before, after) => vec![SemanticChange {
                index: 0,
                before: before.as_ref().map(|v| format!("{v:?}")),
                after: after.as_ref().map(|v| format!("{v:?}")),
            }],
        };
        Ok(FrameDiff {
            commands: FrameDiagnostics::scene_diff(&a.commands, &b.commands),
            semantics,
        })
    }

    /// Most recent frame.
    pub fn latest(&self) -> Option<&InspectorFrame> {
        self.frames.back()
    }
    /// Drop all snapshots when the root is unmounted.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn finish(&mut self, report: &FrameReport) {
        if !self.skip_finish
            && let Some(frame) = self.frames.back_mut()
        {
            frame.report = report.clone();
        }
    }

    pub(super) fn record(
        &mut self,
        report: &FrameReport,
        scene: &Scene,
        mut trace: Vec<InvalidationTrace>,
        accessibility: Option<Arc<A11yTree>>,
    ) {
        self.skip_finish = std::mem::take(&mut self.browsing)
            && report.fallback.is_none()
            && report.paint_slots_changed == 0
            && report.damage.is_none()
            && trace.is_empty()
            && !self.is_empty();
        if self.skip_finish {
            return;
        }
        let frame_id = self.latest().map_or(1, |f| f.frame_id.saturating_add(1));
        if self.len() == Self::CAPACITY {
            self.frames.pop_front();
        }
        // Structure/layout/semantics can publish the same slotless path.
        // Coalesce only complete duplicates, never shared prefixes or suffixes.
        let mut seen = HashSet::new();
        trace.retain(|entry| entry.slot.is_some() || seen.insert(entry.clone()));
        let changes = ChangeSetSummary {
            sources: trace
                .iter()
                .map(|t| &t.source)
                .collect::<HashSet<_>>()
                .len(),
            memos: trace
                .iter()
                .flat_map(|t| &t.memos)
                .collect::<HashSet<_>>()
                .len(),
            slots: trace
                .iter()
                .filter_map(|t| t.slot)
                .collect::<HashSet<_>>()
                .len(),
        };
        let commands = match self.latest() {
            Some(prev)
                if report.fallback.is_none()
                    && (report.paint_slots_changed == 0 || changes.slots > 0) =>
            {
                prev.commands.updated(
                    scene,
                    trace
                        .iter()
                        .filter_map(|t| t.slot)
                        .map(|slot| slot.index() as usize),
                )
            }
            _ => SceneCommandSummary::capture(scene),
        };
        self.frames.push_back(InspectorFrame {
            frame_id,
            changes,
            report: report.clone(),
            trace,
            accessibility,
            commands,
        });
    }
}
