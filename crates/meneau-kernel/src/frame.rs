use crate::*;
use serde::{Deserialize, Serialize};

/// Opaque presentation receipt valid for one kernel instance and sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameToken(pub(crate) u64, pub(crate) u64);

/// Causal record for an explicit region projection decision.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegionTrace {
    /// Region identity.
    pub region: RegionId,
    /// Previously accepted version.
    pub previous: Option<DataVersion>,
    /// Submitted version.
    pub version: Option<DataVersion>,
    /// Triggering transaction.
    pub transaction: TransactionId,
    /// Whether the component ran.
    pub projected: bool,
}

/// Per-frame evidence emitted by the execution path.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct KernelDiagnostics {
    /// Completed plugin measurements, possibly originating in previous frames.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub viewports: Vec<meneau_core::ViewportTiming>,
    /// Commit time on the host's monotonic clock, in microseconds.
    #[serde(default)]
    pub timestamp_us: u64,
    /// First layout box changes for bounded sampling.
    #[serde(default)]
    pub layout_sample: Vec<SemanticId>,
    /// First paint slot changes for bounded sampling.
    #[serde(default)]
    pub paint_sample: Vec<SemanticId>,
    /// Stage durations when a driver clock is attached.
    pub timings_us: FrameTimingsUs,
    /// Work executed by this frame.
    pub work_scope: FrameWorkScope,
    /// Ordered transactions included in this frame.
    pub transactions: Vec<TransactionId>,
    /// Projection decisions.
    pub regions: Vec<RegionTrace>,
    /// Component calls, including unversioned roots.
    pub regions_reprojected: u32,
    /// Descriptions visited.
    pub nodes_reconciled: u32,
    /// Layout boxes changed or explicitly invalidated.
    pub nodes_laid_out: u32,
    /// Persistent layout passes.
    pub layout_passes: u32,
    /// Fragment writes.
    pub paint_slots_patched: u32,
    /// Text measurements requested.
    pub text_measurements: u32,
    /// Changed node samples.
    pub changed: Vec<SemanticId>,
    /// Rejected stale callbacks.
    pub rejected: Vec<MountId>,
    /// Cause of full surface repaint.
    pub full_damage_reason: Option<String>,
    /// Current focus owner.
    pub focused_node: Option<SemanticId>,
    /// Current capture.
    pub pointer_capture: Option<SemanticId>,
    /// Current composition owner.
    pub active_ime_mount: Option<MountId>,
}
/// Serializable trace independent of renderer and platform.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameTraceRecord {
    /// Window of origin.
    pub window: WindowKey,
    /// CPU sequence.
    pub frame_id: u64,
    /// Frame work.
    pub diagnostics: KernelDiagnostics,
}
/// A prepared frame may only advance the visible baseline after successful presentation.
pub struct CommittedFrame {
    /// Receipt for acknowledge or retry.
    pub token: FrameToken,
    /// All damage since the last successful presentation.
    pub damage: core::Damage,
    /// Only nodes with changed semantics and the current focus.
    pub accessibility: accesskit::TreeUpdate,
    /// Removed semantic identities.
    pub removed: Vec<SemanticId>,
    /// Production diagnostics.
    pub trace: FrameTraceRecord,
}

/// Monotonic logical time supplied by the event-loop driver.
pub trait KernelClock {
    /// Time since the driver's own epoch.
    fn elapsed(&self) -> std::time::Duration;
}

/// Highest-cost stage reached during a commit.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameWorkScope {
    /// No visual updates.
    #[default]
    Idle,
    /// Paint or composition only.
    Paint,
    /// Incremental layout.
    Layout,
    /// Application projection and reconciliation.
    Projection,
}
/// Monotonic driver time accumulated across all included transactions.
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct FrameTimingsUs {
    /// Region component evaluation.
    pub projection: u64,
    /// Description diff.
    pub reconciliation: u64,
    /// Measurement, layout and box updates.
    pub layout: u64,
    /// Scene slots and accessibility deltas.
    pub commit: u64,
}
