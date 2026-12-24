//! Redacted, coherent snapshots independent of the timeline sample queue.
use meneau_kernel::{
    FrameTraceRecord, Kernel, Rect, WidgetKind, WindowKey,
    taffy::{Dimension, ExpandedDimension},
};
use serde::{Deserialize, Serialize};

/// Maximum rows per window snapshot, independent of timeline capacity.
pub const TREE_LIMIT: usize = 4096;
/// Maximum rows per newline-delimited transport packet.
pub const PAGE_LIMIT: usize = 6;

/// Numeric layout specification. Tag 0 is auto, 1 is pixels, 2 is percent,
/// 3 and 4 are intrinsic min and max, 5 is stretch, 6 is content, 7–9 are fit.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Constraint(pub u8, pub f32);
impl From<Dimension> for Constraint {
    fn from(d: Dimension) -> Self {
        use ExpandedDimension::*;
        let (kind, value) = match d.expand() {
            Auto => (0, 0.),
            Length(v) => (1, v),
            Percent(v) => (2, v * 100.),
            MinContent => (3, 0.),
            MaxContent => (4, 0.),
            Stretch => (5, 0.),
            Content => (6, 0.),
            FitContent => (7, 0.),
            FitContentPx(v) => (8, v),
            FitContentPercent(v) => (9, v * 100.),
        };
        Self(kind, if value.is_finite() { value } else { 0. })
    }
}
impl std::fmt::Display for Constraint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("auto"),
            1 => write!(f, "{:.1}px", self.1),
            2 => write!(f, "{:.1}%", self.1),
            3 => f.write_str("min-content"),
            4 => f.write_str("max-content"),
            5 => f.write_str("stretch"),
            6 => f.write_str("content"),
            7 => f.write_str("fit-content"),
            8 => write!(f, "fit {:.1}px", self.1),
            9 => write!(f, "fit {:.1}%", self.1),
            _ => f.write_str("?"),
        }
    }
}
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
            let style = k.layout_style(id)?;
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
                constraints: [
                    [style.size.width.into(), style.size.height.into()],
                    [
                        Dimension::from(style.min_size.width).into(),
                        Dimension::from(style.min_size.height).into(),
                    ],
                    [
                        Dimension::from(style.max_size.width).into(),
                        Dimension::from(style.max_size.height).into(),
                    ],
                ],
                absolute: style.position == meneau_kernel::taffy::Position::Absolute,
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
