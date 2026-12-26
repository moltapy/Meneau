//! Redacted, coherent snapshots independent of the timeline sample queue.
pub use meneau_kernel::LayoutConstraint as Constraint;
use meneau_kernel::{FrameTraceRecord, Kernel, Rect, WidgetKind, WindowKey};
use serde::{Deserialize, Serialize};

/// Maximum rows per window snapshot, independent of timeline capacity.
pub const TREE_LIMIT: usize = 4096;
/// Maximum rows per newline-delimited transport packet.
pub const PAGE_LIMIT: usize = 6;

/// One logical widget box. Names, application keys and content are excluded.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeRow {
    /// Semantic node identity.
    pub id: u64,
    /// Lifetime identity.
    pub mount: u64,
    /// Direct parent, if present.
    pub parent: Option<u64>,
    /// Depth in the retained tree.
    pub depth: u16,
    /// Primitive class.
    pub kind: u8,
    /// Absolute geometry before clipping.
    pub bounds: [i32; 4],
    /// Portion of this box within all ancestor clips.
    pub visible: [i32; 4],
    /// Preferred, minimum and maximum width and height pairs.
    pub constraints: [[Constraint; 2]; 3],
    /// True when positioned absolutely.
    pub absolute: bool,
    /// Number of direct children.
    pub children: usize,
}
impl TreeRow {
    /// Stable built-in primitive label.
    pub fn label(&self) -> &'static str {
        match self.kind {
            1 => "Container",
            2 => "Text",
            3 => "Button",
            4 => "Scroll",
            5 => "Viewport",
            6 => "Slider",
            7 => "Editor",
            _ => "Other",
        }
    }
}
/// One contiguous part of a preorder tree. The client publishes only complete snapshots.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeSnapshot {
    /// Source window.
    pub window: WindowKey,
    /// Presentation sequence when captured.
    pub frame: u64,
    /// Number of mounted nodes, before the hard cap.
    pub total: usize,
    /// Logical surface dimensions.
    pub size: [u32; 2],
    /// First row offset for wire pages. Zero for a complete snapshot.
    pub start: usize,
    /// Parent-before-child traversal in painting order.
    pub rows: Vec<TreeRow>,
}
fn rect(r: Rect) -> [i32; 4] {
    [r.x, r.y, r.width, r.height].map(|n| n.round() as i32)
}
impl TreeSnapshot {
    /// Capture explicitly from a matching, acknowledged presentation.
    pub fn capture(k: &Kernel, t: &FrameTraceRecord) -> Option<Self> {
        if k.window() != t.window {
            return None;
        }
        let limit = k.node_count().min(TREE_LIMIT);
        let mut rows = Vec::with_capacity(limit);
        let mut stack = Vec::new();
        let mut id = k.root()?;
        loop {
            let depth = stack.len() as u16;
            let n = k.node(id)?;
            let inputs = k.layout_inputs(id)?;
            rows.push(TreeRow {
                id: n.semantic.0.get(),
                mount: n.mount.0,
                parent: n.parent.and_then(|p| k.node(p)).map(|p| p.semantic.0.get()),
                depth,
                kind: match n.kind {
                    WidgetKind::Container => 1,
                    WidgetKind::Text => 2,
                    WidgetKind::Button => 3,
                    WidgetKind::Scroll => 4,
                    WidgetKind::Viewport => 5,
                    WidgetKind::Slider => 6,
                    WidgetKind::Editor => 7,
                    _ => 0,
                },
                bounds: rect(n.bounds),
                visible: rect(n.bounds.intersect(n.clip)),
                constraints: inputs.constraints,
                absolute: inputs.absolute,
                children: n.children.len(),
            });
            if rows.len() == limit {
                break;
            }
            stack.push(n.children.iter());
            while stack.last().is_some_and(|it| it.len() == 0) {
                stack.pop();
            }
            let Some(next) = stack.last_mut().and_then(|it| it.next()) else {
                break;
            };
            id = *next;
        }
        Some(Self {
            window: t.window,
            frame: t.frame_id,
            total: k.node_count(),
            size: [k.viewport().width as u32, k.viewport().height as u32],
            start: 0,
            rows,
        })
    }
    /// Split on the transport worker, never on the rendering thread.
    pub fn pages(&self) -> impl Iterator<Item = Self> + '_ {
        self.rows
            .chunks(PAGE_LIMIT)
            .enumerate()
            .map(|(i, chunk)| Self {
                window: self.window,
                frame: self.frame,
                total: self.total,
                size: self.size,
                start: i * PAGE_LIMIT,
                rows: chunk.to_vec(),
            })
    }
}
