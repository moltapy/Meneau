use meneau_core::identity::PaneId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Stable tab identity.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabId(pub u64);
/// Direction of a split.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Axis {
    /// Left to right.
    Horizontal,
    /// Top to bottom.
    Vertical,
}
/// Serializable workspace node, independent of a widget lifetime.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum PaneNode {
    /// Ordered child panes and normalized positive ratios.
    Split(Axis, Vec<PaneId>, Vec<f32>),
    /// Tab order and the active tab.
    Tabs(Vec<TabId>, TabId),
}
/// A validated operation on application-owned data.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DockOp {
    /// Change the ratios of an existing split.
    ResizeSplit(PaneId, Vec<f32>),
    /// Select a tab in its owning pane.
    ActivateTab(PaneId, TabId),
    /// Create a sibling and split parent with fresh identifiers.
    SplitPane(PaneId, Axis, PaneId, PaneId, TabId),
    /// Remove a tab and collapse empty branches.
    CloseTab(PaneId, TabId),
    /// Move a tab to a sibling's current index and make it active.
    ReorderTab(PaneId, TabId, TabId),
    /// Move to the end of another group.
    MoveTab(PaneId, TabId, PaneId),
}
/// Invalid operation, malformed persisted data or stale target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidDock;
/// Application data. Validate after deserializing untrusted input.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneGraph {
    /// Root of the current window.
    pub root: Option<PaneId>,
    /// Authoritative tree records.
    pub panes: BTreeMap<PaneId, PaneNode>,
}
impl PaneGraph {
    /// A single tab group.
    pub fn single(pane: PaneId, tab: TabId) -> Self {
        Self {
            root: Some(pane),
            panes: BTreeMap::from([(pane, PaneNode::Tabs(vec![tab], tab))]),
        }
    }
    /// Locate a tab by business identity after a move or split collapse.
    pub fn pane_for_tab(&self, tab: TabId) -> Option<PaneId> {
        self.panes.iter().find_map(|(&pane, node)| match node {
            PaneNode::Tabs(tabs, _) if tabs.contains(&tab) => Some(pane),
            _ => None,
        })
    }
    /// Plan a keyboard move between groups in visual traversal order, wrapping at either end.
    pub fn move_to_adjacent(&self, tab: TabId, forward: bool) -> Option<DockOp> {
        let source = self.pane_for_tab(tab)?;
        let mut panes = Vec::new();
        self.layout(meneau_kernel::Rect::new(0., 0., 1., 1.), |id, _, _, _| {
            panes.push(id)
        })
        .ok()?;
        if panes.len() < 2 {
            return None;
        }
        let i = panes.iter().position(|&p| p == source)?;
        let step = if forward { 1 } else { panes.len() - 1 };
        Some(DockOp::MoveTab(
            source,
            tab,
            panes[(i + step) % panes.len()],
        ))
    }
    /// Reject cycles, orphans, duplicate tabs and non-normalized ratios.
    pub fn validate(&self) -> Result<(), InvalidDock> {
        let mut seen = HashSet::new();
        let mut tabs = HashSet::new();
        let mut stack: Vec<_> = self.root.into_iter().collect();
        while let Some(p) = stack.pop() {
            if !seen.insert(p) {
                return Err(InvalidDock);
            }
            match self.panes.get(&p).ok_or(InvalidDock)? {
                PaneNode::Tabs(items, active) => {
                    if !items.contains(active) || items.iter().any(|t| !tabs.insert(*t)) {
                        return Err(InvalidDock);
                    }
                }
                PaneNode::Split(_, children, ratios) => {
                    if children.len() < 2
                        || children.len() != ratios.len()
                        || ratios.iter().any(|r| !r.is_finite() || *r <= 0.)
                        || (ratios.iter().sum::<f32>() - 1.).abs() > 0.00001
                    {
                        return Err(InvalidDock);
                    }
                    stack.extend(children);
                }
            }
        }
        if seen.len() != self.panes.len() {
            return Err(InvalidDock);
        }
        Ok(())
    }
    /// Visit visible tab groups in screen order, rounding the last edge to its parent.
    /// Coordinates are transient and never serialized into the graph.
    pub fn layout(
        &self,
        bounds: meneau_kernel::Rect,
        mut visit: impl FnMut(PaneId, meneau_kernel::Rect, &[TabId], TabId),
    ) -> Result<(), InvalidDock> {
        use meneau_kernel::Rect;
        self.validate()?;
        let mut stack: Vec<_> = self.root.map(|p| (p, bounds)).into_iter().collect();
        while let Some((id, b)) = stack.pop() {
            match &self.panes[&id] {
                PaneNode::Tabs(tabs, active) => visit(id, b, tabs, *active),
                PaneNode::Split(axis, children, ratios) => {
                    let mut end = 1f32;
                    for (i, &child) in children.iter().enumerate().rev() {
                        let start = if i == 0 {
                            0.
                        } else {
                            (end - ratios[i]).max(0.)
                        };
                        let r = match axis {
                            Axis::Horizontal => Rect::new(
                                b.x + start * b.width,
                                b.y,
                                (end - start) * b.width,
                                b.height,
                            ),
                            Axis::Vertical => Rect::new(
                                b.x,
                                b.y + start * b.height,
                                b.width,
                                (end - start) * b.height,
                            ),
                        };
                        stack.push((child, r));
                        end = start;
                    }
                }
            }
        }
        Ok(())
    }
    fn replace(&mut self, old: PaneId, new: PaneId) {
        if self.root == Some(old) {
            self.root = Some(new);
            return;
        }
        for n in self.panes.values_mut() {
            if let PaneNode::Split(_, children, _) = n
                && let Some(c) = children.iter_mut().find(|c| **c == old)
            {
                *c = new;
                return;
            }
        }
    }
    fn close(&mut self, p: PaneId, t: TabId) -> Result<(), InvalidDock> {
        let Some(PaneNode::Tabs(tabs, active)) = self.panes.get_mut(&p) else {
            return Err(InvalidDock);
        };
        let i = tabs.iter().position(|v| *v == t).ok_or(InvalidDock)?;
        tabs.remove(i);
        if !tabs.is_empty() {
            if *active == t {
                *active = tabs[i.min(tabs.len() - 1)]
            }
            return Ok(());
        }
        self.panes.remove(&p);
        if self.root == Some(p) {
            self.root = None;
            return Ok(());
        }
        let mut collapse = None;
        for (&parent, n) in &mut self.panes {
            if let PaneNode::Split(_, children, ratios) = n
                && let Some(i) = children.iter().position(|v| *v == p)
            {
                children.remove(i);
                ratios.remove(i);
                if children.len() == 1 {
                    collapse = Some((parent, children[0]))
                } else {
                    let total = ratios.iter().sum::<f32>();
                    for r in ratios {
                        *r /= total
                    }
                }
                break;
            }
        }
        if let Some((parent, child)) = collapse {
            self.panes.remove(&parent);
            self.replace(parent, child)
        }
        Ok(())
    }
    /// Commit all changes or leave the graph untouched. Returns the undo image.
    pub fn apply(&mut self, op: DockOp) -> Result<Self, InvalidDock> {
        self.validate()?;
        let mut next = self.clone();
        match op {
            DockOp::ActivateTab(p, t) => {
                let Some(PaneNode::Tabs(_, a)) = next.panes.get_mut(&p) else {
                    return Err(InvalidDock);
                };
                *a = t
            }
            DockOp::ResizeSplit(p, v) => {
                let Some(PaneNode::Split(_, _, r)) = next.panes.get_mut(&p) else {
                    return Err(InvalidDock);
                };
                *r = v
            }
            DockOp::SplitPane(p, axis, parent, sibling, tab) => {
                if parent == sibling
                    || next.panes.contains_key(&parent)
                    || next.panes.contains_key(&sibling)
                    || !next.panes.contains_key(&p)
                {
                    return Err(InvalidDock);
                }
                next.replace(p, parent);
                next.panes.insert(
                    parent,
                    PaneNode::Split(axis, vec![p, sibling], vec![0.5; 2]),
                );
                next.panes.insert(sibling, PaneNode::Tabs(vec![tab], tab));
            }
            DockOp::CloseTab(p, t) => next.close(p, t)?,
            DockOp::ReorderTab(p, t, target) => {
                let Some(PaneNode::Tabs(tabs, active)) = next.panes.get_mut(&p) else {
                    return Err(InvalidDock);
                };
                let from = tabs.iter().position(|id| *id == t).ok_or(InvalidDock)?;
                let to = tabs
                    .iter()
                    .position(|id| *id == target)
                    .ok_or(InvalidDock)?;
                tabs.remove(from);
                tabs.insert(to, t);
                *active = t;
            }
            DockOp::MoveTab(p, t, to) => {
                if p == to {
                    return Err(InvalidDock);
                }
                next.close(p, t)?;
                let Some(PaneNode::Tabs(tabs, active)) = next.panes.get_mut(&to) else {
                    return Err(InvalidDock);
                };
                tabs.push(t);
                *active = t;
            }
        }
        next.validate()?;
        Ok(std::mem::replace(self, next))
    }
}
