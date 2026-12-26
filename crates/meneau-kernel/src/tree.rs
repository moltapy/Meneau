use crate::*;
use DirtyFlags as D;
use meneau_core::{Damage, Scene, SceneCommand, SceneTextRun, kurbo::Affine};
use meneau_text::{CosmicTextEngine, scene_text_style};
use slotmap::{SecondaryMap, SlotMap};
use smallvec::SmallVec;
use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU64,
    sync::atomic::{AtomicU64, Ordering},
};

slotmap::new_key_type! {struct Slot;}
/// A generation-checked slot qualified by the owning window instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(u64, Slot);
fn unique() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut current = NEXT.load(Ordering::Relaxed);
    loop {
        let next = current.checked_add(1).expect("identity space exhausted");
        match NEXT.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(id) => return id,
            Err(observed) => current = observed,
        }
    }
}
/// Contiguous properties indexed by generation-checked slot.
type PropsArena = SecondaryMap<Slot, Props>;

/// State for a single mounted primitive.
pub struct WidgetNode {
    /// Owning parent.
    pub parent: Option<NodeId>,
    /// Direct children in paint order.
    pub children: SmallVec<[NodeId; 4]>,
    /// Sibling identity.
    pub key: Option<u64>,
    /// Stable accessibility identity.
    pub semantic: SemanticId,
    /// Identity of this lifetime.
    pub mount: MountId,
    /// Transaction that last installed this node's action table entry.
    pub projected_at: TransactionId,
    /// Primitive class.
    pub kind: WidgetKind,
    /// Effective bounds in window coordinates.
    pub bounds: Rect,
    /// Accumulated ancestor clip.
    pub clip: Rect,
    /// Projection metadata.
    pub region: Option<(RegionId, Option<DataVersion>)>,
    pub(crate) transform: Affine,
    pub(crate) scroll: f64,
    pub(crate) accessible_value: Option<std::sync::Arc<str>>,
    pub(crate) selection: Option<accesskit::TextSelection>,
    caret: Option<Rect>,
    caret_visible: bool,
    animated_fill: Option<Color>,
    pub(crate) dirty: D,
    layout: taffy::NodeId,
    local: Rect,
}
/// Lifecycle hook for optional specialized surfaces.
pub trait CustomWidgetHost {
    /// Cancel pending work and release window resources before destruction.
    fn unmount(&mut self, mount: MountId);
}
/// Retained paint slot. Ordinary updates replace only this record.
struct Transition {
    start: u64,
    from: Color,
    to: Color,
    length: u64,
}
impl Transition {
    fn sample(&self, now: u64) -> Color {
        let t = (now.saturating_sub(self.start) as f32 / self.length as f32).min(1.);
        let ease = t * t * (3. - 2. * t);
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * ease).round() as u8;
        let (a, b) = (self.from, self.to);
        Color::rgba(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), mix(a.a, b.a))
    }
}
#[derive(Clone)]
struct Fragment {
    fill: Color,
    radius: f32,
    damage: Rect,
    gradient: bool,
    text: Option<SceneTextRun>,
}

/// Intrinsic size in logical pixels using the renderer's shaping cache.
pub fn measure_text(engine: &mut CosmicTextEngine, run: &SceneTextRun) -> Size {
    let style = scene_text_style(run);
    let mut size = Size::new(0., 0.);
    let mut offset = 0;
    for raw in run.text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let measured = if run.wrap && run.bounds.width > 0. && !line.is_empty() {
            engine
                .shape_styled_wrapped_line_shared(
                    line,
                    &style,
                    run.bounds.width,
                    &run.spans,
                    offset,
                )
                .map(|rows| (rows.width, rows.height.max(style.line_height)))
        } else {
            engine
                .shape_styled_line_shared(line, &style, &run.spans, offset)
                .map(|line| (line.width, line.line_height))
        };
        let (width, height) = measured.unwrap_or((0., style.line_height));
        size.width = size.width.max(width);
        size.height += height;
        offset += raw.len() + 1;
    }
    size
}

/// One persistent window tree, including the presentation state machine.
pub struct Kernel {
    pub(crate) window: WindowKey,
    owner: u64,
    pub(crate) root: Option<NodeId>,
    nodes: SlotMap<Slot, WidgetNode>,
    props: PropsArena,
    layout: taffy::TaffyTree<Slot>,
    fonts: Box<dyn FnMut(&SceneTextRun) -> Size>,
    mounts: HashMap<MountId, NodeId>,
    pub(crate) semantics: HashMap<SemanticId, NodeId>,
    extensions: HashMap<NodeId, Box<dyn CustomWidgetHost>>,
    slots: SecondaryMap<Slot, Fragment>,
    pub(crate) interaction: Interaction,
    dirty: HashSet<NodeId>,
    geometry: bool,
    viewport: Size,
    removed: Vec<SemanticId>,
    pub(crate) stats: KernelDiagnostics,
    pub(crate) damage: Damage,
    seq: u64,
    presented: u64,
    pending: Option<(FrameToken, Damage)>,
    pub(crate) full_semantics: bool,
    transitions: HashMap<NodeId, Transition>,
    clock: Option<Box<dyn KernelClock>>,
}
impl Kernel {
    /// Start an empty logical window.
    pub fn new(window: WindowKey, viewport: Size) -> Self {
        let mut engine = None;
        Self::with_text_measure(window, viewport, move |run| {
            let engine = engine.get_or_insert_with(|| {
                if cfg!(miri) {
                    CosmicTextEngine::new_empty()
                } else {
                    CosmicTextEngine::new()
                }
            });
            measure_text(engine, run)
        })
    }
    /// Create a window with a host-supplied intrinsic text measurer.
    /// Use the same font database for measurement and rendering throughout its lifetime.
    pub fn with_text_measure(
        window: WindowKey,
        viewport: Size,
        fonts: impl FnMut(&SceneTextRun) -> Size + 'static,
    ) -> Self {
        let mut layout = taffy::TaffyTree::new();
        layout.disable_rounding();
        Self {
            window,
            owner: unique(),
            root: None,
            nodes: SlotMap::with_key(),
            props: SecondaryMap::new(),
            fonts: Box::new(fonts),
            layout,
            mounts: HashMap::new(),
            semantics: HashMap::new(),
            extensions: HashMap::new(),
            slots: SecondaryMap::new(),
            interaction: Interaction::default(),
            dirty: HashSet::new(),
            geometry: false,
            viewport,
            removed: Vec::new(),
            stats: KernelDiagnostics::default(),
            damage: Damage::Full,
            seq: 0,
            presented: 0,
            pending: None,
            full_semantics: true,
            transitions: HashMap::new(),
            clock: None,
        }
    }
    /// Set the monotonic timing source for diagnostics.
    pub fn set_clock(&mut self, clock: impl KernelClock + 'static) {
        self.clock = Some(Box::new(clock));
    }
    fn micros(&self) -> u64 {
        self.clock
            .as_ref()
            .map_or(0, |c| c.elapsed().as_micros() as u64)
    }
    /// Logical window.
    pub fn window(&self) -> WindowKey {
        self.window
    }
    /// Root node.
    pub fn root(&self) -> Option<NodeId> {
        self.root
    }
    /// Number of active nodes.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
    /// Lookup rejects stale and foreign slots.
    pub fn node(&self, id: NodeId) -> Option<&WidgetNode> {
        if id.0 != self.owner {
            return None;
        }
        self.nodes.get(id.1)
    }
    /// Borrow the effective layout constraints, including transient previews.
    pub fn layout_style(&self, id: NodeId) -> Option<&taffy::Style> {
        self.layout.style(self.node(id)?.layout).ok()
    }
    /// Properties currently installed.
    pub fn props(&self, id: NodeId) -> Option<&Props> {
        self.node(id)?;
        self.props.get(id.1)
    }
    /// Resolve a stable accessibility identifier.
    pub fn resolve(&self, id: SemanticId) -> Option<NodeId> {
        self.semantics.get(&id).copied()
    }
    /// Validate the exact lifetime associated with a delayed result.
    pub fn is_mount_alive(&self, m: MountId) -> bool {
        self.mounts.contains_key(&m)
    }
    /// Resolve or reject a delayed event in transaction order.
    pub fn deliver(&mut self, m: MountId) -> Option<NodeId> {
        self.begin();
        let id = self.mounts.get(&m).copied();
        if id.is_none() {
            self.stats.rejected.push(m)
        }
        id
    }
    /// Attach state to an extension node.
    pub fn attach(&mut self, id: NodeId, host: Box<dyn CustomWidgetHost>) -> bool {
        let Some(m) = self.node(id).map(|n| n.mount) else {
            return false;
        };
        if let Some(mut old) = self.extensions.insert(id, host) {
            old.unmount(m)
        }
        true
    }
    pub(crate) fn begin(&mut self) -> TransactionId {
        let tx = TransactionId(unique());
        self.stats.transactions.push(tx);
        tx
    }
    pub(crate) fn mark(&mut self, id: NodeId, d: D) {
        self.nodes[id.1].dirty |= d;
        self.dirty.insert(id);
        if d.intersects(D::STYLE | D::MEASURE) {
            self.geometry = true;
            let mut next = Some(id);
            while let Some(n) = next {
                let node = &mut self.nodes[n.1];
                if node.dirty.contains(D::LAYOUT_SUBTREE) {
                    break;
                }
                node.dirty |= D::LAYOUT_SUBTREE;
                self.dirty.insert(n);
                next = node.parent;
            }
        }
    }
    /// Submit a whole projection with optional forced version invalidation.
    pub fn project(
        &mut self,
        a: &DescriptionArena,
        root: Node,
        force: bool,
    ) -> Result<NodeId, ProjectionError> {
        a.validate(root)?;
        let tx = self.begin();
        self.stats.regions_reprojected += 1;
        let current = self.root;
        let t = self.micros();
        let id = self.reconcile(a, root, None, current, force, tx);
        self.stats.timings_us.reconciliation += self.micros().saturating_sub(t);
        self.root = Some(id);
        if current != self.root {
            self.full_semantics = true
        }
        self.sync_scope();
        Ok(id)
    }
    /// Set the version accepted by an initial projection.
    pub fn bind_region(
        &mut self,
        id: NodeId,
        region: RegionId,
        version: Option<DataVersion>,
    ) -> Result<(), ProjectionError> {
        if self.node(id).is_none() {
            return Err(ProjectionError::Unmounted);
        }
        self.nodes[id.1].region = Some((region, version));
        Ok(())
    }
    /// Project just one mounted boundary. An unchanged version skips even the closure.
    pub fn project_region(
        &mut self,
        id: NodeId,
        region: RegionId,
        version: Option<DataVersion>,
        force: bool,
        build: impl FnOnce(&mut DescriptionArena) -> Node,
    ) -> Result<NodeId, ProjectionError> {
        let old = self.node(id).ok_or(ProjectionError::Unmounted)?;
        let (parent, prev) = (
            old.parent,
            old.region.filter(|r| r.0 == region).and_then(|r| r.1),
        );
        let tx = self.begin();
        let skip = !force && version.is_some() && version == prev;
        self.stats.regions.push(RegionTrace {
            region,
            previous: prev,
            version,
            transaction: tx,
            projected: !skip,
        });
        if skip {
            return Ok(id);
        }
        let mut a = DescriptionArena::default();
        let t = self.micros();
        let node = build(&mut a);
        self.stats.timings_us.projection += self.micros().saturating_sub(t);
        a.validate(node)?;
        if let Some(parent) = parent
            && let Some(key) = a.nodes[node.0 as usize].key
            && self.nodes[parent.1]
                .children
                .iter()
                .any(|c| *c != id && self.nodes[c.1].key == Some(key))
        {
            return Err(ProjectionError::DuplicateKey);
        }
        self.stats.regions_reprojected += 1;
        let t = self.micros();
        let next = self.reconcile(&a, node, parent, Some(id), true, tx);
        self.stats.timings_us.reconciliation += self.micros().saturating_sub(t);
        self.nodes[next.1].region = Some((region, version));
        if next != id {
            if let Some(p) = parent {
                let children = &mut self.nodes[p.1].children;
                if let Some(slot) = children.iter_mut().find(|c| **c == id) {
                    *slot = next
                }
                self.sync_children(p);
            } else {
                self.root = Some(next);
                self.full_semantics = true;
            }
        }
        self.sync_scope();
        Ok(next)
    }
    fn mount(&mut self, d: &NodeDesc, parent: Option<NodeId>, tx: TransactionId) -> NodeId {
        let mount = MountId(unique());
        let semantic = SemanticId(NonZeroU64::new(unique()).expect("nonzero sequence"));
        let layout = self
            .layout
            .new_leaf(d.style.clone())
            .expect("valid new leaf");
        let key = self.nodes.insert(WidgetNode {
            key: d.key,
            kind: d.kind,
            projected_at: tx,
            parent,
            children: SmallVec::new(),
            mount,
            semantic,
            layout,
            region: d.region.map(|(key, v)| (key, Some(v))),
            dirty: D::empty(),
            bounds: Rect::ZERO,
            local: Rect::ZERO,
            clip: Rect::ZERO,
            transform: Affine::IDENTITY,
            scroll: 0.,
            accessible_value: d.accessible_value.clone(),
            selection: None,
            caret: None,
            caret_visible: false,
            animated_fill: None,
        });
        let id = NodeId(self.owner, key);
        self.props.insert(key, d.props.clone());
        self.layout
            .set_node_context(layout, Some(key))
            .expect("live leaf");
        self.mounts.insert(mount, id);
        self.semantics.insert(semantic, id);
        self.mark(
            id,
            D::STYLE | D::PAINT_STRUCTURE | D::HIT_TREE | D::SEMANTICS,
        );
        id
    }
    fn remove(&mut self, id: NodeId) {
        let children = std::mem::take(&mut self.nodes[id.1].children);
        for child in children {
            self.remove(child)
        }
        let n = self.nodes.remove(id.1).expect("live child");
        if let Some(mut host) = self.extensions.remove(&id) {
            host.unmount(n.mount)
        }
        self.layout.remove(n.layout).expect("live layout");
        if let Some(old) = self.slots.remove(id.1) {
            self.invalidate(old.damage);
        }
        self.transitions.remove(&id);
        self.interaction.toolbar_focus.remove(&id);
        self.props.remove(id.1);
        self.dirty.remove(&id);
        self.mounts.remove(&n.mount);
        self.semantics.remove(&n.semantic);
        self.removed.push(n.semantic);
        self.invalidate(n.bounds.intersect(n.clip));
        if self.interaction.hover == Some(id) {
            self.interaction.hover = None
        }
        if self.interaction.capture == Some(id) {
            self.interaction.capture = None
        }
        if self.interaction.focus == Some(id) {
            self.interaction.focus = n.parent;
            if self.interaction.ime == Some(n.mount) {
                self.cancel_ime(n.mount);
            }
            if let Some(parent) = n.parent {
                self.mark(parent, D::PAINT_PROP)
            }
        }
    }
    fn sync_children(&mut self, id: NodeId) {
        let n = &self.nodes[id.1];
        let keys: SmallVec<[taffy::NodeId; 4]> =
            n.children.iter().map(|c| self.nodes[c.1].layout).collect();
        self.layout
            .set_children(n.layout, &keys)
            .expect("live children");
        self.mark(
            id,
            D::STYLE | D::SEMANTICS | D::PAINT_STRUCTURE | D::HIT_TREE,
        )
    }
    fn reconcile(
        &mut self,
        a: &DescriptionArena,
        desc: Node,
        parent: Option<NodeId>,
        old: Option<NodeId>,
        force: bool,
        tx: TransactionId,
    ) -> NodeId {
        let d = &a.nodes[desc.0 as usize];
        let id = if let Some(id) = old
            && self.matches(id, d)
        {
            let node = &self.nodes[id.1];
            let layout = node.layout;
            if let Some((region, version)) = d.region {
                let previous = node.region.filter(|r| r.0 == region).and_then(|r| r.1);
                let skip = !force && previous == Some(version);
                self.stats.regions.push(RegionTrace {
                    region,
                    previous,
                    version: Some(version),
                    transaction: tx,
                    projected: !skip,
                });
                if skip {
                    return id;
                }
            }
            self.nodes[id.1].projected_at = tx;
            let mut changes = D::empty();
            if self.layout.style(layout).ok() != Some(&d.style) {
                self.layout
                    .set_style(layout, d.style.clone())
                    .expect("live layout");
                changes |= D::STYLE;
            }
            if self.nodes[id.1].accessible_value != d.accessible_value {
                if d.accessible_value.is_none() && d.kind == WidgetKind::Editor {
                    self.nodes[id.1].selection = None;
                }
                self.nodes[id.1]
                    .accessible_value
                    .clone_from(&d.accessible_value);
                changes |= D::SEMANTICS;
            }
            let props = &self.props[id.1];
            if *props != d.props {
                fn font_spans(
                    props: &Props,
                ) -> impl Iterator<Item = (&std::ops::Range<usize>, Option<u16>, Option<bool>)>
                {
                    props
                        .spans
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .filter(|span| span.weight.is_some() || span.italic.is_some())
                        .map(|span| (&span.range, span.weight, span.italic))
                }
                let geometry_spans_changed =
                    props.spans != d.props.spans && font_spans(props).ne(font_spans(&d.props));
                if props.text != d.props.text
                    || props.typography != d.props.typography
                    || props.ellipsis != d.props.ellipsis
                    || geometry_spans_changed
                {
                    self.layout.mark_dirty(layout).expect("live layout");
                    changes |= D::MEASURE | D::SEMANTICS | D::PAINT_STRUCTURE;
                }
                if props.run != d.props.run
                    || props.disabled != d.props.disabled
                    || props.action.is_some() != d.props.action.is_some()
                    || props.name != d.props.name
                    || props.selected != d.props.selected
                    || props.role != d.props.role
                    || props.collection != d.props.collection
                    || props.expanded != d.props.expanded
                    || props.opens != d.props.opens
                    || props.context_action.is_some() != d.props.context_action.is_some()
                    || props.modal != d.props.modal
                    || props.progress != d.props.progress
                    || props.slider != d.props.slider
                    || props.slider_step != d.props.slider_step
                    || props.decorative != d.props.decorative
                {
                    changes |= D::SEMANTICS;
                }
                if props.transform != d.props.transform || props.popup != d.props.popup {
                    changes |= D::HIT_TREE | D::STYLE;
                }
                let changed_visibility = props.decorative != d.props.decorative;
                if d.props.disabled != props.disabled || changed_visibility {
                    self.full_semantics = true;
                    self.interaction.modal_dirty = true;
                    if d.props.disabled || d.props.decorative {
                        self.deactivate(id);
                    }
                }
                if changed_visibility && let Some(p) = parent {
                    self.mark(p, D::SEMANTICS);
                }
                self.props[id.1] = d.props.clone();
                changes |= D::PAINT_PROP;
            }
            self.nodes[id.1].region = d.region.map(|(key, v)| (key, Some(v)));
            if !changes.is_empty() {
                self.mark(id, changes)
            }
            id
        } else {
            if let Some(old) = old {
                self.remove(old)
            }
            self.mount(d, parent, tx)
        };
        self.interaction.modal_dirty |= d.props.modal;
        self.stats.nodes_reconciled += 1;
        let prev = std::mem::take(&mut self.nodes[id.1].children);
        let new = a.children(d);
        let same = |i: usize, j: usize| self.matches(prev[i], &a.nodes[new[j].0 as usize]);
        let mut start = 0;
        let (mut end, mut tail) = (prev.len(), new.len());
        while start < end && start < tail && same(start, start) {
            start += 1;
        }
        while start < end && start < tail && same(end - 1, tail - 1) {
            end -= 1;
            tail -= 1;
        }
        let mut middle = HashMap::new();
        if start < tail {
            for &c in &prev[start..end] {
                if let Some(k) = self.nodes[c.1].key {
                    middle.insert(k, c);
                }
            }
        }
        let mut children = SmallVec::new();
        for (i, &child) in new.iter().enumerate() {
            let candidate = if i < start {
                Some(prev[i])
            } else if i >= tail {
                Some(prev[end + (i - tail)])
            } else {
                a.nodes[child.0 as usize]
                    .key
                    .and_then(|k| middle.remove(&k))
            };
            children.push(self.reconcile(a, child, Some(id), candidate, force, tx));
        }
        for &c in &prev[start..end] {
            if let Some(n) = self.node(c)
                && (start == tail
                    || n.key.is_none()
                    || n.key.is_some_and(|k| middle.contains_key(&k)))
            {
                self.remove(c)
            }
        }
        let changed = children != prev;
        self.nodes[id.1].children = children;
        if changed {
            self.sync_children(id)
        }
        if let Some([anchor, focus]) = d.run_selection {
            let resolve = |(index, character_index): (usize, usize)| {
                let child = *self.nodes[id.1].children.get(index)?;
                Some(accesskit::TextPosition {
                    node: accesskit::NodeId::from(self.nodes[child.1].semantic.0.get()),
                    character_index,
                })
            };
            let selection = resolve(anchor)
                .zip(resolve(focus))
                .map(|(anchor, focus)| accesskit::TextSelection { anchor, focus });
            if !self.set_text_selection(id, selection) {
                self.set_text_selection(id, None);
            }
        }
        id
    }
    fn matches(&self, id: NodeId, d: &NodeDesc) -> bool {
        let n = &self.nodes[id.1];
        n.key == d.key && n.kind == d.kind
    }
    pub(crate) fn invalidate(&mut self, rect: Rect) {
        self.damage = std::mem::take(&mut self.damage).union(Damage::rect(rect));
    }
    /// Logical window bounds.
    pub fn viewport(&self) -> Rect {
        Rect::new(0., 0., self.viewport.width, self.viewport.height)
    }
    /// Resize without projecting application data.
    pub fn resize(&mut self, size: Size) {
        if size != self.viewport {
            self.begin();
            self.viewport = size;
            self.damage = Damage::Full;
            self.stats.full_damage_reason = Some("resize".into());
            if let Some(root) = self.root {
                self.mark(root, D::STYLE | D::HIT_TREE)
            }
        }
    }
    fn layout(&mut self, root: NodeId) {
        let props = &self.props;
        let fonts = &mut self.fonts;
        let stats = &mut self.stats;
        stats.layout_passes += 1;
        let space = taffy::Size {
            width: taffy::AvailableSpace::Definite(self.viewport.width),
            height: taffy::AvailableSpace::Definite(self.viewport.height),
        };
        self.layout
            .compute_layout_with_measure(
                self.nodes[root.1].layout,
                space,
                |input, _, slot, style| {
                    taffy::compute_leaf_layout(
                        input,
                        style,
                        |_, _| 0.,
                        |known, available| {
                            let Some(key) = slot else {
                                return taffy::Size::ZERO;
                            };
                            let leaf = &props[*key];
                            if leaf.text.is_empty() {
                                return taffy::Size::ZERO;
                            }
                            stats.text_measurements += 1;
                            let mut run = leaf.text_run(Rect::ZERO);
                            if run.wrap {
                                run.bounds.width =
                                    known.width.unwrap_or_else(|| match available.width {
                                        taffy::AvailableSpace::Definite(w) => w.max(1.),
                                        taffy::AvailableSpace::MinContent => 1.,
                                        taffy::AvailableSpace::MaxContent => 0.,
                                    });
                            }
                            let size = fonts(&run);
                            taffy::Size {
                                width: size.width,
                                height: size.height,
                            }
                        },
                    )
                },
            )
            .expect("retained layout root");
        self.geometry = false;
        self.write_bounds(root, Affine::IDENTITY, self.viewport(), false);
    }
    pub(crate) fn write_bounds(
        &mut self,
        id: NodeId,
        parent: Affine,
        clip: Rect,
        ancestor_changed: bool,
    ) {
        let n = &self.nodes[id.1];
        let l = self.layout.layout(n.layout).expect("live box");
        let mut local = Rect::new(l.location.x, l.location.y, l.size.width, l.size.height);
        if let Some(anchor) = self.props[id.1].popup {
            let point = self.popup_origin(id, anchor, Size::new(local.width, local.height), clip);
            let origin =
                parent.inverse() * meneau_core::kurbo::Point::new(point.x.into(), point.y.into());
            if origin.x.is_finite() && origin.y.is_finite() {
                local.x = origin.x as f32;
                local.y = origin.y as f32;
            }
        }
        let changed = ancestor_changed || local != n.local || n.dirty.contains(D::HIT_TREE);
        if !changed && !n.dirty.contains(D::LAYOUT_SUBTREE) {
            return;
        }
        if n.dirty.intersects(D::STYLE | D::MEASURE) || local != n.local {
            self.stats.nodes_laid_out += 1;
            if self.stats.layout_sample.len() < 8 {
                self.stats.layout_sample.push(n.semantic);
            }
        }
        let transform = parent
            * Affine::translate((local.x as f64, local.y as f64))
            * self.props[id.1].transform;
        let b = transform.transform_rect_bbox(meneau_core::kurbo::Rect::new(
            0.,
            0.,
            local.width as f64,
            local.height as f64,
        ));
        let bounds = Rect::new(
            b.x0 as f32,
            b.y0 as f32,
            b.width() as f32,
            b.height() as f32,
        );
        if bounds != n.bounds || clip != n.clip || transform != n.transform {
            self.invalidate(n.bounds.intersect(n.clip));
            self.mark(id, D::PAINT_STRUCTURE | D::HIT_TREE | D::SEMANTICS);
        }
        let n = &mut self.nodes[id.1];
        n.bounds = bounds;
        n.clip = clip;
        n.local = local;
        n.transform = transform;
        let clip = if matches!(n.kind, WidgetKind::Scroll | WidgetKind::Editor) {
            clip.intersect(bounds)
        } else {
            clip
        };
        let transform = transform * Affine::translate((0., -n.scroll));
        for c in n.children.clone() {
            self.write_bounds(c, transform, clip, changed)
        }
    }
    fn patch(&mut self, id: NodeId) {
        let n = &self.nodes[id.1];
        let props = &self.props[id.1];
        let active = if props.disabled {
            None
        } else if self.interaction.capture == Some(id) {
            props.pressed.or(props.hover)
        } else if self.interaction.hover == Some(id) {
            props.hover
        } else {
            None
        };
        let target = n.animated_fill.or(active).unwrap_or(props.fill);
        let effects = props.decoration.as_deref();
        let length = effects.map_or(0, |fx| u64::from(fx.transition_ms) * 1000);
        let mut fill = target;
        if length != 0
            && self.clock.is_some()
            && !props.disabled
            && n.animated_fill.is_none()
            && effects.is_some_and(|fx| fx.gradient.is_none())
            && let Some(prev) = self.slots.get(id.1)
        {
            let now = self.micros();
            if let Some(tween) = self.transitions.get(&id)
                && tween.to == target
                && tween.length == length
            {
                if now.saturating_sub(tween.start) < length {
                    fill = tween.sample(now);
                } else {
                    self.transitions.remove(&id);
                }
            } else {
                fill = self
                    .transitions
                    .remove(&id)
                    .map_or(prev.fill, |old| old.sample(now));
                if fill != target {
                    self.transitions.insert(
                        id,
                        Transition {
                            from: fill,
                            to: target,
                            start: now,
                            length,
                        },
                    );
                }
            }
        } else if !self.transitions.is_empty() {
            self.transitions.remove(&id);
        }
        let radius = if effects.is_some_and(|e| e.pill) {
            n.bounds.width.min(n.bounds.height) * 0.5
        } else {
            props.radius
        };
        let mut damage = n.bounds;
        if let Some(shadow) = effects.and_then(|e| e.shadow) {
            let pad = shadow.effective_blur() * 2. + shadow.effective_spread().max(0.);
            let dx = pad + shadow.offset.x.abs();
            let dy = pad + shadow.offset.y.abs();
            damage = Rect::new(
                damage.x - dx,
                damage.y - dy,
                damage.width + 2. * dx,
                damage.height + 2. * dy,
            );
        }
        let damage = damage.intersect(n.clip);
        let text = (!props.text.is_empty()).then(|| {
            let mut run = props.text_run(n.bounds);
            if props.ellipsis {
                crate::paint::truncate(&mut run, &mut self.fonts);
            }
            run
        });
        let previous = self.slots.insert(
            id.1,
            Fragment {
                fill,
                radius,
                damage,
                text,
                gradient: active.is_none() && n.animated_fill.is_none() && !props.disabled,
            },
        );
        if let Some(old) = previous
            && old.damage != damage
        {
            self.invalidate(old.damage)
        }
        self.stats.paint_slots_patched += 1;
        if self.stats.paint_sample.len() < 8 {
            self.stats.paint_sample.push(self.nodes[id.1].semantic);
        }
        self.invalidate(damage);
    }
    fn paint_primitive(&self, id: NodeId, scene: &mut Scene) {
        let n = &self.nodes[id.1];
        if let Some(p) = self.slots.get(id.1) {
            let props = &self.props[id.1];
            let effects = props.decoration.as_deref();
            if let Some(shadow) = effects.and_then(|e| e.shadow) {
                scene.push(SceneCommand::ShadowRect {
                    rect: n.bounds,
                    radius: [p.radius; 2],
                    color: shadow.color,
                    offset: shadow.offset,
                    blur: shadow.effective_blur(),
                    spread: shadow.effective_spread(),
                });
            }
            if p.gradient
                && let Some(g) = effects.and_then(|e| e.gradient.as_ref())
            {
                scene.push_gradient(n.bounds, [p.radius; 2], g.clone());
            } else if p.fill.a > 0 {
                scene.push(SceneCommand::FillRect {
                    rect: n.bounds,
                    color: p.fill,
                    radius: [p.radius; 2],
                });
            }
            if let Some((image, fit)) = effects.and_then(|e| e.image.as_ref()) {
                scene.push_image(n.bounds, [p.radius; 2], image.clone(), *fit);
            }
            if let Some(path) = effects.and_then(|e| e.path.as_ref()) {
                let transform =
                    crate::core::kurbo::Affine::translate((n.bounds.x as f64, n.bounds.y as f64))
                        * crate::core::kurbo::Affine::scale_non_uniform(
                            n.bounds.width as f64,
                            n.bounds.height as f64,
                        );
                let path = scene.add_path(transform * path);
                scene.push(SceneCommand::FillPath {
                    path,
                    color: props.ink,
                });
            }
            if let Some(slider) = props.slider {
                crate::paint::slider(scene, n.bounds, slider);
            }
            if n.kind == WidgetKind::Viewport
                && let Some((viewport, generation)) = self.props[id.1].viewport
            {
                scene.push(SceneCommand::ViewportTexture {
                    rect: n.bounds,
                    radius: [p.radius; 2],
                    viewport,
                    generation,
                });
            }
            if let Some((r, color)) = self.props[id.1].highlight {
                let rect = Rect::new(n.bounds.x + r.x, n.bounds.y + r.y, r.width, r.height)
                    .intersect(n.bounds);
                if !rect.is_empty() {
                    scene.push(SceneCommand::FillRect {
                        rect,
                        color,
                        radius: [0.; 2],
                    })
                }
            }
            if let Some(text) = &p.text {
                scene.push_text(text.clone());
            }
            if self.interaction.focus == Some(id) {
                scene.push(SceneCommand::StrokeRect {
                    rect: n.bounds,
                    color: self.props[id.1].ink,
                    radius: [p.radius; 2],
                    width: 1.,
                });
            }
        }
    }
    fn paint(&self, id: NodeId, scene: &mut Scene) {
        self.paint_primitive(id, scene);
        let n = &self.nodes[id.1];
        if matches!(n.kind, WidgetKind::Scroll | WidgetKind::Editor) {
            scene.push_clip(n.bounds)
        }
        for &child in &n.children {
            self.paint(child, scene)
        }
        if n.caret_visible
            && let Some(caret) = self.caret_rect(id)
        {
            scene.push(SceneCommand::FillRect {
                rect: caret,
                color: self.props[id.1].ink,
                radius: [0.; 2],
            });
        }
        if matches!(n.kind, WidgetKind::Scroll | WidgetKind::Editor) {
            scene.pop_clip()
        }
    }
    /// Composite committed primitives into an application's ordered drawing.
    /// Each pair inserts a single node at a command boundary, in nondecreasing
    /// order. The caller supplies clipping, child order and custom editor carets.
    /// Stale mounts, foreign windows and invalid command offsets are skipped.
    pub fn compose(&self, artwork: &Scene, slots: &[(usize, NodeId)]) -> Scene {
        let mut pending = slots.iter().peekable();
        artwork.interleave(|i, out| {
            while let Some(&&(at, id)) = pending.peek() {
                if at > i {
                    break;
                }
                pending.next();
                if at == i && self.node(id).is_some() {
                    self.paint_primitive(id, out);
                }
            }
        })
    }

    /// Materialize the current display list on demand from the retained paint slots.
    pub fn scene(&self) -> Scene {
        let mut s = Scene::new();
        if let Some(root) = self.root {
            self.paint(root, &mut s)
        }
        s
    }
    /// Rebuild the full accessibility snapshot on adapter activation.
    pub fn request_accessibility_snapshot(&mut self) {
        self.full_semantics = true
    }
    /// Uncommitted kernel work, independent of exposure events and application overlays.
    pub fn has_pending_changes(&self) -> bool {
        self.geometry
            || !self.dirty.is_empty()
            || !self.damage.is_none()
            || self.full_semantics
            || !self.removed.is_empty()
            || self.has_transitions()
    }
    /// True until the last animated fill reaches its target or is unmounted.
    pub fn has_transitions(&self) -> bool {
        !self.transitions.is_empty()
    }
    /// Prepare a frame. Only one presentation may be outstanding at a time.
    pub fn prepare_frame(&mut self) -> Option<CommittedFrame> {
        if self.pending.is_some() {
            return None;
        }
        let root = self.root?;
        if self.has_transitions() {
            self.begin();
            for &id in self.transitions.keys() {
                self.nodes[id.1].dirty |= D::PAINT_PROP;
                self.dirty.insert(id);
            }
        }
        let start = self.micros();
        if self.geometry {
            self.layout(root)
        }
        let commit_start = self.micros();
        self.stats.timings_us.layout = commit_start.saturating_sub(start);
        let mut delta = vec![];
        let mut work = std::mem::take(&mut self.dirty);
        for id in work.drain() {
            let node = &mut self.nodes[id.1];
            let flags = std::mem::take(&mut node.dirty);
            if self.stats.changed.len() < 32 {
                self.stats.changed.push(node.semantic)
            }
            if flags.intersects(D::PAINT_STRUCTURE | D::PAINT_PROP | D::VIEWPORT_FRAME) {
                self.patch(id)
            }
            if flags.contains(D::SEMANTICS) && !self.full_semantics {
                delta.push(self.accessible(id))
            }
        }
        self.dirty = work;
        if self.full_semantics {
            delta.extend(
                self.nodes
                    .keys()
                    .map(|k| self.accessible(NodeId(self.owner, k))),
            );
        }
        delta.sort_by_key(|e| e.0.0);
        let to_semantic = |id: NodeId| self.nodes[id.1].semantic;
        self.stats.focused_node = self.interaction.focus.map(to_semantic);
        self.stats.pointer_capture = self.interaction.capture.map(to_semantic);
        self.stats.active_ime_mount = self.interaction.ime;
        let root_id = accesskit::NodeId::from(to_semantic(root).0.get());
        let accessibility = accesskit::TreeUpdate {
            nodes: delta,
            tree_id: accesskit::TreeId::ROOT,
            tree: self.full_semantics.then(|| accesskit::TreeInfo {
                root: root_id,
                toolkit_name: Some("Meneau".into()),
                toolkit_version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
            focus: accesskit::NodeId::from(
                self.stats.focused_node.unwrap_or(to_semantic(root)).0.get(),
            ),
        };
        self.full_semantics = false;
        self.seq += 1;
        let token = FrameToken(self.owner, self.seq);
        let damage = std::mem::take(&mut self.damage).normalized(self.viewport());
        if damage.is_full() && self.stats.full_damage_reason.is_none() {
            self.stats.full_damage_reason = Some(
                if self.seq == 1 {
                    "first frame"
                } else {
                    "damage coverage"
                }
                .into(),
            );
        }
        self.stats.work_scope = if self.stats.regions_reprojected > 0 {
            FrameWorkScope::Projection
        } else if self.stats.layout_passes > 0 {
            FrameWorkScope::Layout
        } else if !damage.is_none() {
            FrameWorkScope::Paint
        } else {
            FrameWorkScope::Idle
        };
        self.stats.timestamp_us = self.micros();
        self.stats.timings_us.commit = self.stats.timestamp_us.saturating_sub(commit_start);
        self.pending = Some((token, damage.clone()));
        Some(CommittedFrame {
            token,
            damage,
            accessibility,
            removed: std::mem::take(&mut self.removed),
            trace: FrameTraceRecord {
                frame_id: self.seq,
                window: self.window,
                diagnostics: std::mem::take(&mut self.stats),
            },
        })
    }
    /// Advance only the acknowledged presentation baseline.
    pub fn acknowledge_frame(&mut self, token: FrameToken) -> bool {
        if self.pending.as_ref().map(|p| p.0) != Some(token) {
            return false;
        }
        self.pending = None;
        self.presented = token.1;
        true
    }
    /// Carry the unpresented damage into the next commit.
    pub fn retry_frame(&mut self, token: FrameToken) -> bool {
        if self.pending.as_ref().map(|p| p.0) != Some(token) {
            return false;
        }
        if let Some((_, damage)) = self.pending.take() {
            self.damage = std::mem::take(&mut self.damage).union(damage)
        }
        true
    }
    /// Last successfully presented frame sequence.
    pub fn presented(&self) -> u64 {
        self.presented
    }
    /// Read a locally resolved hit position.
    pub fn local_point(&self, id: NodeId, point: Point) -> Option<Point> {
        let n = self.node(id)?;
        let p =
            n.transform.inverse() * meneau_core::kurbo::Point::new(point.x as f64, point.y as f64);
        (p.x.is_finite() && p.y.is_finite()).then_some(Point::new(p.x as f32, p.y as f32))
    }
    pub(crate) fn inside(&self, id: NodeId, p: Point) -> bool {
        let n = &self.nodes[id.1];
        n.clip.contains(p.x, p.y)
            && self.local_point(id, p).is_some_and(|pt| {
                Rect::new(0., 0., n.local.width, n.local.height).contains(pt.x, pt.y)
            })
    }
    /// Project an editor selection relative to the current set of live text runs.
    pub fn set_text_selection(
        &mut self,
        id: NodeId,
        selection: Option<accesskit::TextSelection>,
    ) -> bool {
        let Some(n) = self.node(id) else { return false };
        if n.kind != WidgetKind::Editor {
            return false;
        }
        if let Some(s) = selection {
            for pos in [s.anchor, s.focus] {
                if !n.children.iter().any(|&c| {
                    self.nodes[c.1].semantic.0.get() == pos.node.0
                        && self.props[c.1]
                            .run
                            .as_ref()
                            .is_some_and(|m| pos.character_index <= m.lengths.len())
                }) {
                    return false;
                }
            }
        }
        if n.selection != selection {
            self.begin();
            self.nodes[id.1].selection = selection;
            self.mark(id, D::SEMANTICS);
        }
        true
    }
    /// Visible logical rectangle for native candidate positioning.
    pub fn caret_rect(&self, id: NodeId) -> Option<Rect> {
        let n = self.node(id)?;
        let r = n.caret?;
        Some(
            Rect::new(r.x + n.bounds.x, r.y + n.bounds.y, r.width, r.height)
                .intersect(n.clip)
                .intersect(n.bounds),
        )
    }
    /// Update the logical caret geometry without remeasuring text.
    pub fn set_caret(&mut self, id: NodeId, rect: Option<Rect>) -> bool {
        if self.node(id).is_none_or(|n| n.kind != WidgetKind::Editor) {
            return false;
        }
        self.begin();
        if let Some(old) = self.caret_rect(id) {
            self.invalidate(old)
        }
        self.nodes[id.1].caret = rect;
        self.nodes[id.1].caret_visible = rect.is_some();
        if let Some(new) = self.caret_rect(id) {
            self.invalidate(new)
        }
        true
    }
    /// Toggle the caret overlay without touching the text paint slot.
    pub fn tick_caret_blink(&mut self, id: NodeId) -> bool {
        let Some(r) = self.caret_rect(id) else {
            return false;
        };
        self.begin();
        self.nodes[id.1].caret_visible ^= true;
        self.invalidate(r);
        true
    }
    /// Patch an animation sample, or clear it at completion.
    pub fn tick_paint_animation(&mut self, id: NodeId, fill: Option<Color>) -> bool {
        let Some(n) = self.node(id) else { return false };
        if n.animated_fill != fill {
            self.begin();
            self.nodes[id.1].animated_fill = fill;
            self.mark(id, D::PAINT_PROP)
        }
        true
    }
    /// Damage rows of a streamed cell surface. The host owns the cell data.
    pub fn apply_cell_damage(
        &mut self,
        id: NodeId,
        rows: std::ops::Range<u32>,
        line_height: f32,
    ) -> bool {
        let Some(n) = self.node(id) else { return false };
        if rows.is_empty()
            || !line_height.is_finite()
            || line_height <= 0.
            || n.kind != WidgetKind::Viewport
        {
            return false;
        }
        let r = Rect::new(
            n.bounds.x,
            n.bounds.y + rows.start as f32 * line_height,
            n.bounds.width,
            (rows.end - rows.start) as f32 * line_height,
        );
        let damage = r.intersect(n.bounds).intersect(n.clip);
        self.begin();
        self.invalidate(damage);
        true
    }
    /// Apply scrolling as a transform. Virtualization can then project only new rows.
    pub fn apply_scroll_delta(&mut self, id: NodeId, delta: f64) -> bool {
        if !delta.is_finite() || !self.node(id).is_some_and(|n| n.kind == WidgetKind::Scroll) {
            return false;
        }
        self.begin();
        let n = &mut self.nodes[id.1];
        n.scroll = (n.scroll + delta).max(0.);
        let tx = n.transform * Affine::translate((0., -n.scroll));
        let clip = n.bounds.intersect(n.clip);
        for child in n.children.clone() {
            self.write_bounds(child, tx, clip, true)
        }
        self.mark(id, D::PAINT_PROP | D::SEMANTICS);
        true
    }
    /// Resolve a direct keyed child. Cache the returned ID for repeated paint updates.
    pub fn child_by_key(&self, parent: NodeId, key: u64) -> Option<NodeId> {
        self.node(parent)?
            .children
            .iter()
            .copied()
            .find(|&id| self.node(id).is_some_and(|n| n.key == Some(key)))
    }
    /// Patch a plain, absolutely positioned label with fixed dimensions.
    /// Returns false for intrinsic layout or rich text, which require re-projection.
    pub fn set_fixed_text(&mut self, id: NodeId, value: &str) -> bool {
        let Some(n) = self.node(id) else { return false };
        let Ok(style) = self.layout.style(n.layout) else {
            return false;
        };
        if n.kind != WidgetKind::Text
            || !n.children.is_empty()
            || self.props[id.1].spans.is_some()
            || style.position != taffy::Position::Absolute
            || style.size.width.into_option().is_none()
            || style.size.height.into_option().is_none()
        {
            return false;
        }
        if self.props[id.1].text.as_ref() != value {
            self.props[id.1].text = value.into();
            self.begin();
            self.mark(id, D::PAINT_PROP | D::SEMANTICS);
        }
        true
    }
    /// Resolve a horizontal slider in local coordinates, including captured drags.
    pub fn slider_fraction(&self, id: NodeId, point: Point) -> Option<f32> {
        let n = self.node(id)?;
        let p = self.props(id)?;
        let track = p.slider?;
        if !self.interactive(id)
            || !point.x.is_finite()
            || !point.y.is_finite()
            || n.kind != WidgetKind::Slider
        {
            return None;
        }
        let x = self.local_point(id, point)?.x;
        let width = n.local.width - 2. * track.inset;
        (width > 0.).then(|| ((x - track.inset) / width).clamp(0., 1.))
    }
    /// Refresh the displayed fraction without a projection or layout pass.
    pub fn set_slider_fraction(&mut self, id: NodeId, value: f32) -> bool {
        if !value.is_finite() || self.node(id).is_none_or(|n| n.kind != WidgetKind::Slider) {
            return false;
        }
        let Some(p) = self.props[id.1].slider.as_mut() else {
            return false;
        };
        let value = value.clamp(0., 1.);
        if value != p.fraction {
            p.fraction = value;
            self.begin();
            self.mark(id, D::PAINT_PROP | D::SEMANTICS);
        }
        true
    }
    /// Preview an adjacent pair and its absolute divider in one layout transaction.
    /// The original descriptions are retained by the owner for cancellation.
    pub fn preview_split_pair(
        &mut self,
        divider: NodeId,
        vertical: bool,
        ratios: [f32; 2],
        edge: f32,
    ) -> bool {
        if !self.interactive(divider)
            || !ratios.iter().all(|r| *r > 0. && *r <= 1.)
            || !(0.0..=1.0).contains(&edge)
            || self.props(divider).and_then(|p| p.role) != Some(accesskit::Role::Splitter)
        {
            return false;
        }
        let Some(parent) = self
            .node(divider)
            .and_then(|n| n.parent)
            .and_then(|p| self.node(p))
        else {
            return false;
        };
        let count = parent.children.len().div_ceil(2);
        let Some(i) = parent
            .children
            .iter()
            .position(|&id| id == divider)
            .and_then(|j| j.checked_sub(count))
        else {
            return false;
        };
        if i + 1 >= count {
            return false;
        }
        let ids = [parent.children[i], parent.children[i + 1], divider];
        let mut started = false;
        for (index, id) in ids.into_iter().enumerate() {
            let key = self.nodes[id.1].layout;
            let old = self.layout.style(key).expect("mounted pane");
            let mut style = old.clone();
            if index == 2 {
                let offset = taffy::LengthPercentageAuto::percent(edge);
                if vertical {
                    style.inset.top = offset
                } else {
                    style.inset.left = offset
                }
            } else {
                let dim = taffy::Dimension::percent(ratios[index]);
                if vertical {
                    style.size.height = dim
                } else {
                    style.size.width = dim
                }
            }
            if *old != style {
                if !started {
                    self.begin();
                    started = true;
                }
                self.layout.set_style(key, style).expect("mounted pane");
                self.mark(id, D::STYLE);
            }
        }
        true
    }
    /// Update a divider preview without changing the application's graph.
    pub fn update_split_preview(&mut self, id: NodeId, ratio: f32) -> bool {
        if !(0.0..=1.0).contains(&ratio) {
            return false;
        }
        let Some(n) = self.node(id) else { return false };
        let key = n.layout;
        let mut style = self.layout.style(key).expect("live layout").clone();
        let width = taffy::Dimension::percent(ratio);
        if style.size.width != width {
            self.begin();
            style.size.width = width;
            self.layout.set_style(key, style).expect("live layout");
            self.mark(id, D::STYLE)
        }
        true
    }
}
impl Drop for Kernel {
    fn drop(&mut self) {
        if let Some(id) = self.root.take() {
            self.remove(id)
        }
    }
}
