//! Passive, bounded observers of production frame records.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
mod topology;
use meneau_kernel::{FrameTimingsUs, WindowKey};
pub use meneau_kernel::{FrameTraceRecord, KernelDiagnostics, RegionTrace};
use std::collections::VecDeque;
pub use topology::*;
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
    /// Export stage durations as Chrome Trace counters at actual commit timestamps.
    /// These counters do not infer overlapping spans from aggregated measurements.
    pub fn chrome_trace(&self) -> Result<String, serde_json::Error> {
        let mut events: Vec<_> = self
            .records
            .iter()
            .map(|r| {
                let d = &r.diagnostics;
                serde_json::json!({"ph":"C","cat":"meneau","name":"Stage time (us)","pid":1,
                "tid":r.window.0,"id":r.window.0,"ts":d.timestamp_us,"args":d.timings_us})
            })
            .collect();
        // Readback may arrive several frames later. Never charge an interval to
        // the receiving frame or guess a timestamp for an evicted one.
        let stamps: std::collections::HashMap<_, _> = self
            .records
            .iter()
            .map(|r| ((r.window.0, r.frame_id), r.diagnostics.timestamp_us))
            .collect();
        for r in &self.records {
            for v in &r.diagnostics.viewports {
                let Some(ts) = stamps.get(&(r.window.0, v.frame)) else {
                    continue;
                };
                let mut args = serde_json::json!({"encode":v.cpu_us});
                if let Some(ns) = v.gpu_ns {
                    args["gpu"] = serde_json::json!(ns as f64 / 1000.);
                }
                events.push(serde_json::json!({"ph":"C","cat":"meneau",
                    "name":format!("Viewport {} generation {} (us)",v.viewport,v.generation),
                    "pid":1,"tid":r.window.0,"id":r.window.0,"ts":ts,"args":args}));
            }
        }
        serde_json::to_string(&serde_json::json!({"traceEvents":events}))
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
    /// Read-only numeric diagnostics from the committed tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<Detail>,
    /// Latest completed viewport intervals with original frame identifiers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub viewports: Vec<meneau_core::ViewportTiming>,
    /// Cumulative server queue overruns.
    pub dropped: u64,
}

/// A node box in logical window coordinates. No names, keys or text are transferred.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeBox {
    /// Semantic identifier.
    pub id: u64,
    /// Direct parent, absent at the root.
    pub parent: Option<u64>,
    /// Rounded x, y, width, height.
    pub rect: [i32; 4],
    /// Whether observed in the layout sample.
    pub layout: bool,
    /// Whether observed in the paint sample.
    pub paint: bool,
}
/// Bounded production diagnostics. Regions and nodes are samples, not totals.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detail {
    /// Focus, capture and IME lifetime.
    pub owners: [Option<u64>; 3],
    /// First frame, resize, coverage, other or no full damage.
    pub damage: u8,
    /// Logical surface dimensions.
    pub size: [u32; 2],
    /// Live tree size.
    pub total: usize,
    /// Latest projection decisions.
    pub regions: Vec<RegionTrace>,
    /// Most recent rejected lifetime.
    pub rejected: Option<u64>,
    /// Sampled geometry, including interaction owners when available.
    pub nodes: Vec<NodeBox>,
}
impl Detail {
    /// Limit work independently of tree size. The tree and record must be from one presentation.
    pub fn capture(k: &meneau_kernel::Kernel, t: &FrameTraceRecord) -> Option<Self> {
        if k.window() != t.window {
            return None;
        }
        let d = &t.diagnostics;
        let mut nodes = vec![];
        for id in [d.focused_node, d.pointer_capture]
            .into_iter()
            .flatten()
            .chain(d.layout_sample.iter().take(8).copied())
            .chain(d.paint_sample.iter().take(8).copied())
            .chain(d.changed.iter().take(8).copied())
        {
            let Some(n) = k.resolve(id).and_then(|id| k.node(id)) else {
                continue;
            };
            if nodes.iter().any(|b: &NodeBox| b.id == id.0.get()) {
                continue;
            }
            let r = n.bounds;
            nodes.push(NodeBox {
                id: id.0.get(),
                parent: n.parent.and_then(|p| k.node(p)).map(|p| p.semantic.0.get()),
                rect: [r.x, r.y, r.width, r.height].map(|v| v.round() as i32),
                layout: d.layout_sample.iter().take(8).any(|s| *s == id),
                paint: d.paint_sample.iter().take(8).any(|s| *s == id),
            });
            if nodes.len() == 8 {
                break;
            }
        }
        Some(Self {
            owners: [
                d.focused_node.map(|i| i.0.get()),
                d.pointer_capture.map(|i| i.0.get()),
                d.active_ime_mount.map(|i| i.0),
            ],
            damage: match d.full_damage_reason.as_deref() {
                None => 0,
                Some("first frame") => 1,
                Some("resize") => 2,
                Some("damage coverage") => 3,
                _ => 4,
            },
            size: [k.viewport().width as u32, k.viewport().height as u32],
            total: k.node_count(),
            nodes,
            regions: d.regions.iter().rev().take(4).cloned().collect(),
            rejected: d.rejected.last().map(|m| m.0),
        })
    }
}
