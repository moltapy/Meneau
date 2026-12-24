//! Tab gestures refer to retained identities. Only the application applies a drop.
use meneau_kernel::{Kernel, NodeId, PaneId, Point, Rect, TransactionId, accesskit::Role};
use meneau_view::{DockOp, PaneGraph, PaneNode, TabId};

/// A proposed operation and the visible rectangle to highlight before release.
#[derive(Debug)]
pub struct DockDrop {
    /// Same-strip reorder or cross-panel move.
    pub operation: DockOp,
    /// Clipped window-local bounds of the destination tab or panel.
    pub highlight: Rect,
}

/// One drag within a window. Drop the value on cancellation or native focus loss.
/// Each pane must be keyed by pane ID with a tab list as its first child.
/// The strip contains tabs keyed by tab ID, as produced by `dock`.
pub struct DockDrag {
    origin: NodeId,
    projected: TransactionId,
    source: PaneId,
    tab: TabId,
}
fn group(k: &Kernel, id: NodeId) -> Option<PaneId> {
    let node = k.node(id)?;
    let pane = PaneId(node.key?);
    let strip = *node.children.first()?;
    (k.props(strip)?.role == Some(Role::TabList)).then_some(pane)
}
impl DockDrag {
    /// Identify an interactive tab from keyboard focus or pointer capture.
    pub fn identify(k: &Kernel, graph: &PaneGraph, id: NodeId) -> Option<(PaneId, TabId)> {
        let n = k.node(id)?;
        if !k.interactive(id) || k.props(id)?.role != Some(Role::Tab) {
            return None;
        }
        let strip = n.parent?;
        let parent = k.node(strip)?.parent?;
        if k.node(parent)?.children.first() != Some(&strip) {
            return None;
        }
        let pane = group(k, parent)?;
        let tab = TabId(n.key?);
        (graph.pane_for_tab(tab) == Some(pane)).then_some((pane, tab))
    }
    /// Resolve a tab in a newly projected dock, for example to restore keyboard focus.
    pub fn find(k: &Kernel, graph: &PaneGraph, root: NodeId, tab: TabId) -> Option<NodeId> {
        let pane = graph.pane_for_tab(tab)?;
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let node = k.node(id)?;
            if group(k, id) == Some(pane) {
                let target = k.child_by_key(*node.children.first()?, tab.0)?;
                return (Self::identify(k, graph, target) == Some((pane, tab))).then_some(target);
            }
            stack.extend(node.children.iter().copied());
        }
        None
    }
    /// Start only from a captured tab in the authoritative graph.
    pub fn begin(k: &Kernel, graph: &PaneGraph) -> Option<Self> {
        let origin = k.capture()?;
        let (source, tab) = Self::identify(k, graph, origin)?;
        Some(Self {
            origin,
            projected: k.node(origin)?.projected_at,
            source,
            tab,
        })
    }
    /// Retrieve the source for a native tear-off, rejecting stale projections.
    pub fn source(&self, k: &Kernel, graph: &PaneGraph) -> Option<(PaneId, TabId)> {
        if k.node(self.origin)?.projected_at != self.projected {
            return None;
        }
        let pair = Self::identify(k, graph, self.origin)?;
        (pair == (self.source, self.tab)).then_some(pair)
    }
    /// Resolve the live geometric hit. Recheck at release before applying the operation.
    /// The model and kernel remain unchanged during preview.
    pub fn preview(&self, k: &Kernel, graph: &PaneGraph, p: Point) -> Option<DockDrop> {
        let (source, tab) = self.source(k, graph)?;
        let mut id = k.hit_test(p)?;
        if !k.interactive(id) {
            return None;
        }
        loop {
            let n = k.node(id)?;
            if let Some((pane, target)) = Self::identify(k, graph, id)
                && pane == source
            {
                return (target != tab).then(|| DockDrop {
                    operation: DockOp::ReorderTab(source, tab, target),
                    highlight: n.bounds.intersect(n.clip),
                });
            }
            if let Some(dest) = group(k, id)
                && let Some(PaneNode::Tabs(tabs, _)) = graph.panes.get(&dest)
            {
                let strip = k.node(*n.children.first()?)?;
                if dest == source
                    || strip.children.len() != tabs.len()
                    || !strip
                        .children
                        .iter()
                        .zip(tabs)
                        .all(|(&child, t)| k.node(child).and_then(|n| n.key) == Some(t.0))
                {
                    return None;
                }
                return Some(DockDrop {
                    operation: DockOp::MoveTab(source, tab, dest),
                    highlight: n.bounds.intersect(n.clip),
                });
            }
            id = n.parent?;
        }
    }
}
