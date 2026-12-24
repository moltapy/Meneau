//! Passive, bounded observers of production frame records.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
use meneau_kernel::{FrameTimingsUs, WindowKey};
pub use meneau_kernel::{FrameTraceRecord, KernelDiagnostics, RegionTrace};
use std::collections::VecDeque;
/// Protocol shared with local diagnostic clients.
pub const PROTOCOL: &str = "meneau-devtools/v1";
/// A bounded timeline. No widget data or input payloads are retained.
pub struct Timeline {
    capacity: usize,
    records: VecDeque<FrameTraceRecord>,
    dropped: u64,
}
impl Timeline {
    /// Capacity zero disables recording.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            records: VecDeque::new(),
            dropped: 0,
        }
    }
    /// Record a frame without waiting for a consumer.
    pub fn observe(&mut self, frame: &FrameTraceRecord) {
        if self.capacity == 0 {
            return;
        }
        if self.records.len() == self.capacity {
            self.records.pop_front();
            self.dropped += 1;
        }
        self.records.push_back(frame.clone())
    }
    /// Number of overwritten frames.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
    /// Oldest through newest.
    pub fn records(&self) -> impl ExactSizeIterator<Item = &FrameTraceRecord> {
        self.records.iter()
    }
    /// Export the protocol and complete retained records.
    pub fn export(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&(PROTOCOL, &self.records))
    }
}

/// Numeric allowlist. No document data, free-form reasons or input payloads cross the wire.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    /// Originating window.
    pub window: WindowKey,
    /// Per-window frame sequence.
    pub frame: u64,
    /// Number of projected regions.
    pub projections: u32,
    /// Nodes visited during reconciliation.
    pub reconciled: u32,
    /// Number of layout boxes updated.
    pub layout: u32,
    /// Number of paint fragments updated.
    pub painted: u32,
    /// Number of stale deliveries.
    pub rejected: usize,
    /// Per-stage CPU timings in microseconds.
    pub timings: FrameTimingsUs,
    /// Cumulative server queue overruns.
    pub dropped: u64,
}
