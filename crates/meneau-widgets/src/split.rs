//! Transient divider interaction over an application-owned split.
use crate::WidgetExt;
use meneau_kernel::{
    Color, Kernel, NodeDesc, NodeId, PaneId, Point, TransactionId, WidgetKind,
    accesskit::Role,
    taffy::{self, Dimension, LengthPercentageAuto as Auto},
};
use meneau_view::{Axis, DockOp, InvalidDock, Node, PaneGraph, PaneNode, ViewBuilder};

/// Build a split with a clipped viewport per child and focusable divider handles.
/// The content must follow the order of the split's child panes.
pub fn split<A>(
    ui: &ViewBuilder<'_, A>,
    graph: &PaneGraph,
    pane: PaneId,
    children: Vec<Node>,
    color: Color,
) -> Result<Node, InvalidDock> {
    let Some(PaneNode::Split(axis, ids, ratios)) = graph.panes.get(&pane) else {
        return Err(InvalidDock);
    };
    let vertical = *axis == Axis::Vertical;
    if ids.len() != children.len()
        || ids.len() != ratios.len()
        || ids.len() < 2
        || ratios.iter().any(|r| !r.is_finite() || *r <= 0.)
        || (ratios.iter().sum::<f32>() - 1.).abs() > 1e-5
    {
        return Err(InvalidDock);
    }
    let mut nodes = Vec::with_capacity(2 * children.len() - 1);
    for ((id, ratio), child) in ids.iter().zip(ratios).zip(children) {
        let mut d = NodeDesc::new(WidgetKind::Scroll);
        d.key = Some(id.0);
        d.style.size.width = Dimension::percent(if vertical { 1. } else { *ratio });
        d.style.size.height = Dimension::percent(if vertical { *ratio } else { 1. });
        d.style.min_size = taffy::Size {
            width: Auto::length(0.),
            height: Auto::length(0.),
        };
        d.style.flex_shrink = 0.;
        nodes.push(ui.node(d, [child]));
    }
    let mut edge = 0.;
    for (i, r) in ratios.iter().take(ids.len() - 1).enumerate() {
        edge += r;
        let mut d = NodeDesc::new(WidgetKind::Button);
        d.props.role = Some(Role::Splitter);
        d.props.name = Some(format!("Resize panes {} / {}", i + 1, i + 2).into());
        d.props.fill = color;
        d.props.ink = ui.theme().focus;
        d.props.hover = Some(ui.theme().accent);
        d.props.pressed = Some(ui.theme().focus);
        d.style.position = taffy::Position::Absolute;
        d.style.inset.left = Auto::length(0.);
        d.style.inset.top = Auto::length(0.);
        if vertical {
            d.style.size.width = Dimension::percent(1.);
            d.style.size.height = Dimension::length(6.);
            d.style.inset.top = Auto::percent(edge);
            d.style.margin.top = Auto::length(-3.);
        } else {
            d.style.size.height = Dimension::percent(1.);
            d.style.size.width = Dimension::length(6.);
            d.style.inset.left = Auto::percent(edge);
            d.style.margin.left = Auto::length(-3.);
        }
        nodes.push(ui.node(d, []));
    }
    let root = if vertical {
        ui.column(nodes)
    } else {
        ui.row(nodes)
    };
    Ok(root.full_width().full_height().key(pane.0).build())
}

/// Temporary preview. Keep one per window while capture is active and cancel on blur.
pub struct DockResize {
    pane: PaneId,
    divider: NodeId,
    projected: TransactionId,
    index: usize,
    vertical: bool,
    origin: f32,
    length: f32,
    siblings: Vec<PaneId>,
    original: Vec<f32>,
    delta: f32,
}
impl DockResize {
    /// Start from a captured divider or a focused keyboard target.
    pub fn begin(k: &Kernel, graph: &PaneGraph, id: NodeId, point: Point) -> Option<Self> {
        if k.props(id)?.role != Some(Role::Splitter) || !k.interactive(id) {
            return None;
        }
        let node = k.node(id)?;
        let parent = k.node(node.parent?)?;
        let pane = PaneId(parent.key?);
        let PaneNode::Split(axis, ids, ratios) = graph.panes.get(&pane)? else {
            return None;
        };
        let index = parent
            .children
            .iter()
            .position(|v| *v == id)?
            .checked_sub(ids.len())?;
        if index + 1 >= ids.len()
            || ratios.len() != ids.len()
            || parent.children.len() != ids.len() * 2 - 1
        {
            return None;
        }
        let vertical = *axis == Axis::Vertical;
        let (origin, length) = if vertical {
            (point.y, parent.bounds.height)
        } else {
            (point.x, parent.bounds.width)
        };
        if length <= 0. || !length.is_finite() || !origin.is_finite() {
            return None;
        }
        Some(Self {
            pane,
            divider: id,
            projected: node.projected_at,
            index,
            vertical,
            origin,
            length,
            siblings: ids.clone(),
            original: ratios.clone(),
            delta: 0.,
        })
    }
    /// Whether this divider moves along the y axis.
    pub fn vertical(&self) -> bool {
        self.vertical
    }
    fn patch(&self, k: &mut Kernel, delta: f32) -> bool {
        if k.node(self.divider)
            .is_none_or(|n| n.projected_at != self.projected)
        {
            return false;
        }
        let i = self.index;
        let pair = [self.original[i] + delta, self.original[i + 1] - delta];
        let edge = self.original[..=i].iter().sum::<f32>() + delta;
        k.preview_split_pair(self.divider, self.vertical, pair, edge)
    }
    /// Preview a drag in absolute logical window coordinates, preserving other siblings.
    pub fn update(&mut self, k: &mut Kernel, p: Point) -> bool {
        if k.capture() != Some(self.divider) {
            return false;
        }
        self.nudge(k, if self.vertical { p.y } else { p.x } - self.origin)
    }
    /// Preview a keyboard displacement relative to the starting position.
    pub fn nudge(&mut self, k: &mut Kernel, pixels: f32) -> bool {
        if !pixels.is_finite() {
            return false;
        }
        let i = self.index;
        let min = (48. / self.length)
            .min(self.original[i])
            .min(self.original[i + 1]);
        let d = (pixels / self.length).clamp(min - self.original[i], self.original[i + 1] - min);
        if !self.patch(k, d) {
            return false;
        }
        self.delta = d;
        true
    }
    /// Restore the original pair without touching the model.
    pub fn cancel(self, k: &mut Kernel) -> bool {
        self.patch(k, 0.)
    }
    /// Produce one operation only when the same split and projection are still live.
    pub fn finish(self, k: &mut Kernel, graph: &PaneGraph) -> Option<DockOp> {
        if self.delta == 0.
            || k.node(self.divider)
                .is_none_or(|n| n.projected_at != self.projected)
        {
            return None;
        }
        if !matches!(graph.panes.get(&self.pane),Some(PaneNode::Split(axis,ids,r)) if ids==&self.siblings && r==&self.original && (*axis==Axis::Vertical)==self.vertical)
        {
            self.cancel(k);
            return None;
        }
        let mut ratios = self.original;
        ratios[self.index] += self.delta;
        ratios[self.index + 1] -= self.delta;
        Some(DockOp::ResizeSplit(self.pane, ratios))
    }
}
