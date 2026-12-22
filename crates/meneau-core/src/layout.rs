//! Layout engine.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::{
    AlignContent as ElementAlignContent, AlignItems as ElementAlignItems,
    AlignSelf as ElementAlignSelf, AvailableSpace as MeasureSpace, Edges, Element, ElementKey,
    ElementKind, FlexWrap as ElementFlexWrap, GridAutoFlow as ElementGridAutoFlow,
    GridLine as ElementGridLine, GridPlacement as ElementGridPlacement,
    GridTrack as ElementGridTrack, Insets, JustifyContent as ElementJustifyContent,
    JustifyItems as ElementJustifyItems, Length, Measure, MeasureInput, Point, PopupSpec,
    Position as ElementPosition, QuarterTurn, Rect, Size, Style, TextDirection, TransformOrigin,
    place_popup,
};
use taffy::{
    AlignContent as TaffyAlignContent, AlignItems as TaffyAlignItems,
    AvailableSpace as TaffyAvailableSpace, Dimension, Display, FlexDirection,
    FlexWrap as TaffyFlexWrap, GridAutoFlow as TaffyGridAutoFlow,
    GridPlacement as TaffyGridPlacement, GridTemplateComponent, LengthPercentage,
    LengthPercentageAuto, NodeId, Position as TaffyPosition, Style as TaffyStyle, TaffyTree,
    TrackSizingFunction as TaffyTrack,
    style_helpers::{TaffyMaxContent, TaffyMinContent},
};

type LayoutTaffy = TaffyTree<Arc<dyn Measure>>;

/// A node identifier assigned during layout.
///
/// IDs are assigned in pre-order. They are stable while the tree and topology
/// are unchanged, but they may shift when elements are added, removed, or
/// reordered. Treat them as local to one layout result. Use [`ElementKey`] for
/// app-supplied identity that survives reordering and topology changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ElementId(u64);

impl ElementId {
    /// The root node id.
    pub const ROOT: Self = Self(0);

    /// Returns the raw numeric id.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Reconstructs an id from a raw value.
    ///
    /// Layout assigns ids positionally. A reconstructed id is only meaningful
    /// for the element/layout pair that produced the original id.
    pub const fn from_raw(value: u64) -> Self {
        Self(value)
    }
}

/// A laid-out element.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutNode {
    /// The element id assigned during layout.
    pub id: ElementId,
    /// The element's stable key, if it declared one.
    pub key: Option<ElementKey>,
    /// The element's border-box rectangle after post-layout rotation, scale,
    /// transform origin, and translation.
    ///
    /// The rectangle is always a positive-sized axis-aligned bounding box.
    /// Negative [`LayoutNode::scale`] components mirror the content inside it,
    /// and [`LayoutNode::rotation`] rotates it in quarter turns; the rectangle
    /// itself does not use negative width or height.
    pub rect: Rect,
    /// Accumulated per-axis scale applied to this node before rotation.
    ///
    /// The scale is already reflected in [`LayoutNode::rect`], with the
    /// element's `transform_origin` applied. Text hosts can use `y` for font
    /// size and both components for spacing or horizontal stretching; a
    /// negative component asks the host to mirror that axis. After applying
    /// this scale, apply [`LayoutNode::rotation`]. A text host that draws
    /// outside the scene applies both to its glyph geometry; a run painted
    /// through the scene carries the scale and rotation the element tree
    /// resolved.
    pub scale: Point,
    /// Accumulated clockwise quarter-turn rotation applied after scaling.
    ///
    /// The rotation is already reflected in [`LayoutNode::rect`]. Text hosts
    /// can apply [`LayoutNode::scale`] and then this rotation to their glyph
    /// geometry. Arbitrary angles are not represented.
    pub rotation: QuarterTurn,
    /// Laid-out children, in element order.
    pub children: Vec<Self>,
}

impl LayoutNode {
    /// Finds a descendant by id.
    pub fn find(&self, id: ElementId) -> Option<&Self> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    /// Finds the first descendant with `key` in pre-order.
    pub fn find_key(&self, key: ElementKey) -> Option<&Self> {
        if self.key == Some(key) {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find_key(key))
    }

    /// Iterates over the keys in this subtree in pre-order.
    ///
    /// Nodes without a key are skipped; duplicate keys are yielded more than
    /// once. This is the traversal used to decide which keyed view states are
    /// still mounted.
    pub fn keys(&self) -> impl Iterator<Item = ElementKey> + '_ {
        let mut stack = vec![self];
        std::iter::from_fn(move || {
            while let Some(node) = stack.pop() {
                stack.extend(node.children.iter().rev());
                if let Some(key) = node.key {
                    return Some(key);
                }
            }
            None
        })
    }
}

/// The result of laying out an element tree.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutTree {
    /// The root node.
    pub root: LayoutNode,
}

impl LayoutTree {
    /// Finds a node by id.
    pub fn find(&self, id: ElementId) -> Option<&LayoutNode> {
        self.root.find(id)
    }

    /// Finds the first node with `key` in pre-order.
    ///
    /// Keys only need to be unique among siblings for layout retention. Use
    /// globally unique keys if this lookup must be unambiguous.
    pub fn find_key(&self, key: ElementKey) -> Option<&LayoutNode> {
        let found = self.root.find_key(key);
        tracing::trace!(
            target: "meneau::layout",
            key = key.get(),
            found = found.is_some(),
            "find_key"
        );
        found
    }

    /// Iterates over all keys in pre-order.
    ///
    /// Nodes without a key are skipped; duplicate keys are yielded more than
    /// once.
    pub fn keys(&self) -> impl Iterator<Item = ElementKey> + '_ {
        self.root.keys()
    }
}

/// Cumulative work performed by a [`LayoutEngine`].
///
/// The counters are monotonic until [`LayoutEngine::clear`] is called.
/// `node_count` is the current number of retained Taffy nodes, not a counter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutStats {
    /// Calls to [`LayoutEngine::layout`].
    pub passes: u64,
    /// Passes that recomputed the Taffy layout and rebuilt the output tree.
    pub recomputes: u64,
    /// Passes that returned the previous layout unchanged.
    ///
    /// This includes paint-only style changes such as background or focusability.
    /// Key-only changes rebuild the output tree and are counted in
    /// [`LayoutStats::output_rebuilds`] instead.
    pub cache_hits: u64,
    /// Passes that rebuilt the output tree without recomputing Taffy layout.
    ///
    /// This happens when only output metadata, such as an element key, changed.
    pub output_rebuilds: u64,
    /// Retained nodes visited without rebuilding.
    pub nodes_reused: u64,
    /// Retained Taffy nodes created from scratch.
    pub nodes_rebuilt: u64,
    /// Retained nodes whose layout-affecting style was updated.
    pub nodes_updated: u64,
    /// Current number of retained Taffy nodes.
    pub node_count: usize,
}

/// A retained layout engine backed by a persistent Taffy tree.
///
/// The engine stores Taffy nodes and the previous [`LayoutTree`]. Calling
/// [`LayoutEngine::layout`] with an unchanged element tree and viewport
/// returns the cached layout without touching Taffy. Layout-affecting style
/// changes update only the affected nodes. Paint-only changes such as
/// background color, corner radius, clipping, focusability, and z-index reuse
/// the previous layout entirely. Key-only changes reuse the Taffy layout but
/// rebuild the output tree so [`LayoutNode::key`] stays current.
///
/// Keyed sibling lists reconcile by [`ElementKey`], so reordering, inserting,
/// or removing a sibling preserves unmatched Taffy nodes. In a list that
/// mixes keyed and unkeyed siblings, keyed children match by key and unkeyed
/// children match by their order among the unkeyed siblings; duplicate keys, or
/// keys on only one side, fall back to positional reconciliation. Topology changes
/// rebuild the children of the affected node. Leaves may supply intrinsic
/// content through [`Element::measure`](crate::Element::measure); the engine
/// stores the shared measurement handle in Taffy and treats a replaced handle
/// as a layout change. The high-level Taffy tree is retained here; migration to
/// the low-level `LayoutPartialTree` API remains a later optimization.
pub struct LayoutEngine {
    taffy: LayoutTaffy,
    root: Option<RetainedNode>,
    layout: Option<LayoutTree>,
    stats: LayoutStats,
}

impl Default for LayoutEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutEngine {
    /// Creates an empty engine.
    pub fn new() -> Self {
        let mut taffy = LayoutTaffy::new();
        taffy.disable_rounding();
        Self {
            taffy,
            root: None,
            layout: None,
            stats: LayoutStats::default(),
        }
    }

    /// Lays out `element` inside `viewport` and returns the retained result.
    ///
    /// The returned reference stays valid until the next call to `layout`,
    /// [`LayoutEngine::clear`], or until the engine is dropped. [`ElementId`]s
    /// are positional and may change when topology changes; see
    /// [`ElementId`].
    pub fn layout(&mut self, element: &Element, viewport: Size) -> &LayoutTree {
        let _span = tracing::trace_span!(
            target: "meneau::layout",
            "layout",
            width = viewport.width,
            height = viewport.height
        )
        .entered();
        let width = viewport.width.max(0.0);
        let height = viewport.height.max(0.0);
        let root_size = Size::new(width, height);
        self.stats.passes += 1;
        crate::frame_report::layout_pass();
        let mut output_dirty = false;

        let root_kind_changed = self
            .root
            .as_ref()
            .is_some_and(|root| root.kind != element.kind);
        let dirty = if root_kind_changed {
            self.taffy.clear();
            self.root = None;
            self.layout = None;
            let root = RetainedNode::build(
                &mut self.taffy,
                element,
                None,
                Some(root_size),
                &mut self.stats,
            );
            self.root = Some(root);
            true
        } else {
            match self.root.as_mut() {
                Some(root) => sync_node(
                    &mut self.taffy,
                    root,
                    element,
                    None,
                    Some(root_size),
                    &mut self.stats,
                    &mut output_dirty,
                ),
                None => {
                    let root = RetainedNode::build(
                        &mut self.taffy,
                        element,
                        None,
                        Some(root_size),
                        &mut self.stats,
                    );
                    self.root = Some(root);
                    true
                }
            }
        };

        if dirty || self.layout.is_none() {
            let root = self.root.as_ref().expect("layout engine has a root");
            compute_layout(&mut self.taffy, root.node, available_space(width, height));
            self.stats.recomputes += 1;
            crate::frame_report::layout_nodes(self.taffy.total_node_count());
            let root = self.root.as_ref().expect("layout engine has a root");
            self.layout = Some(to_layout_tree(&self.taffy, root, width, height));
        } else if output_dirty {
            let root = self.root.as_ref().expect("layout engine has a root");
            self.layout = Some(to_layout_tree(&self.taffy, root, width, height));
            self.stats.output_rebuilds += 1;
        } else {
            self.stats.cache_hits += 1;
        }

        self.stats.node_count = self.taffy.total_node_count();
        tracing::trace!(
            target: "meneau::layout",
            dirty,
            cache_hits = self.stats.cache_hits,
            recomputes = self.stats.recomputes,
            output_rebuilds = self.stats.output_rebuilds,
            nodes = self.stats.node_count,
            "layout result"
        );
        self.layout.as_ref().expect("layout was computed")
    }

    /// Returns a snapshot of the engine's work counters.
    pub fn stats(&self) -> LayoutStats {
        self.stats
    }

    /// Drops all retained nodes, cached geometry, and counters.
    pub fn clear(&mut self) {
        self.taffy.clear();
        self.root = None;
        self.layout = None;
        self.stats = LayoutStats::default();
    }
}

/// Lays out `element` inside `viewport` without retaining state.
///
/// Rows and columns use CSS Flexbox; containers overlap their children in a
/// single CSS Grid cell. The root always receives the full viewport rectangle.
///
/// Use [`LayoutEngine`] when the same tree is laid out repeatedly; this
/// function builds a fresh Taffy tree on every call.
pub fn layout(element: &Element, viewport: Size) -> LayoutTree {
    let width = viewport.width.max(0.0);
    let height = viewport.height.max(0.0);

    let mut taffy = LayoutTaffy::new();
    taffy.disable_rounding();
    let mut stats = LayoutStats::default();
    let root = RetainedNode::build(
        &mut taffy,
        element,
        None,
        Some(Size::new(width, height)),
        &mut stats,
    );
    compute_layout(&mut taffy, root.node, available_space(width, height));
    to_layout_tree(&taffy, &root, width, height)
}

/// Returns the intrinsic border-box size of an element.
///
/// Explicit `width` and `height` values take precedence. The result is the
/// element's max-content size under the same flexbox and grid rules used by
/// [`layout`], and it can exceed the available space.
pub fn intrinsic_size(element: &Element) -> Size {
    let mut taffy = LayoutTaffy::new();
    taffy.disable_rounding();
    let mut stats = LayoutStats::default();
    let root = RetainedNode::build(&mut taffy, element, None, None, &mut stats);
    compute_layout(
        &mut taffy,
        root.node,
        taffy::Size {
            width: TaffyAvailableSpace::MaxContent,
            height: TaffyAvailableSpace::MaxContent,
        },
    );

    let size = taffy
        .layout(root.node)
        .expect("layout exists after compute")
        .size;
    Size::new(size.width.max(0.0), size.height.max(0.0))
}

/// Lean subset of [`Style`] retained by [`LayoutEngine`] for incremental diffing
/// and post-layout geometry transforms.
///
/// Paint-only fields (`background`, `gradient`, `image`, `border_color`,
/// `shadow`, `opacity`, `blend_mode`, `cursor`, etc.) are omitted so retained
/// nodes stay small and never clone image/gradient handles or re-copy styles on
/// cache hits.
struct RetainedLayoutStyle {
    width: Length,
    height: Length,
    min_width: Length,
    min_height: Length,
    max_width: Length,
    max_height: Length,
    aspect_ratio: Option<f32>,
    position: ElementPosition,
    inset: Insets,
    padding: Edges,
    gap: f32,
    align_items: ElementAlignItems,
    align_self: ElementAlignSelf,
    justify_items: ElementJustifyItems,
    justify_self: ElementAlignSelf,
    align_content: ElementAlignContent,
    justify_content: ElementJustifyContent,
    flex_wrap: ElementFlexWrap,
    flex_grow: f32,
    flex_shrink: f32,
    grid_template_columns: Vec<ElementGridTrack>,
    grid_template_rows: Vec<ElementGridTrack>,
    grid_auto_columns: Vec<ElementGridTrack>,
    grid_auto_rows: Vec<ElementGridTrack>,
    grid_auto_flow: ElementGridAutoFlow,
    grid_column: ElementGridLine,
    grid_row: ElementGridLine,
    // Post-layout geometry fields
    translate: Point,
    scale: Point,
    rotation: QuarterTurn,
    transform_origin: TransformOrigin,
    popup: Option<PopupSpec>,
    direction: Option<TextDirection>,
    mirror_in_rtl: bool,
}

impl RetainedLayoutStyle {
    fn from_style(style: &Style) -> Self {
        Self {
            width: style.width,
            height: style.height,
            min_width: style.min_width,
            min_height: style.min_height,
            max_width: style.max_width,
            max_height: style.max_height,
            aspect_ratio: style.aspect_ratio,
            position: style.position,
            inset: style.inset,
            padding: style.padding,
            gap: style.gap,
            align_items: style.align_items,
            align_self: style.align_self,
            justify_items: style.justify_items,
            justify_self: style.justify_self,
            align_content: style.align_content,
            justify_content: style.justify_content,
            flex_wrap: style.flex_wrap,
            flex_grow: style.flex_grow,
            flex_shrink: style.flex_shrink,
            grid_template_columns: style.grid_template_columns.clone(),
            grid_template_rows: style.grid_template_rows.clone(),
            grid_auto_columns: style.grid_auto_columns.clone(),
            grid_auto_rows: style.grid_auto_rows.clone(),
            grid_auto_flow: style.grid_auto_flow,
            grid_column: style.grid_column,
            grid_row: style.grid_row,
            translate: style.translate,
            scale: style.scale,
            rotation: style.rotation,
            transform_origin: style.transform_origin,
            popup: style.popup,
            direction: style.direction,
            mirror_in_rtl: style.mirror_in_rtl,
        }
    }

    fn layout_eq(&self, right: &Style) -> bool {
        self.width == right.width
            && self.height == right.height
            && self.min_width == right.min_width
            && self.min_height == right.min_height
            && self.max_width == right.max_width
            && self.max_height == right.max_height
            && opt_f32_eq(self.aspect_ratio, right.aspect_ratio)
            && self.position == right.position
            && self.inset == right.inset
            && self.padding == right.padding
            && f32_eq(self.gap, right.gap)
            && self.align_items == right.align_items
            && self.align_self == right.align_self
            && self.justify_items == right.justify_items
            && self.justify_self == right.justify_self
            && self.align_content == right.align_content
            && self.justify_content == right.justify_content
            && self.flex_wrap == right.flex_wrap
            && f32_eq(self.flex_grow, right.flex_grow)
            && f32_eq(self.flex_shrink, right.flex_shrink)
            && self.grid_template_columns == right.grid_template_columns
            && self.grid_template_rows == right.grid_template_rows
            && self.grid_auto_columns == right.grid_auto_columns
            && self.grid_auto_rows == right.grid_auto_rows
            && self.grid_auto_flow == right.grid_auto_flow
            && self.grid_column == right.grid_column
            && self.grid_row == right.grid_row
    }

    fn transform_eq(&self, right: &Style) -> bool {
        self.translate == right.translate
            && self.scale == right.scale
            && self.rotation == right.rotation
            && self.transform_origin == right.transform_origin
            && self.popup == right.popup
            && self.direction == right.direction
            && self.mirror_in_rtl == right.mirror_in_rtl
    }

    fn update_layout_from(&mut self, style: &Style) {
        self.width = style.width;
        self.height = style.height;
        self.min_width = style.min_width;
        self.min_height = style.min_height;
        self.max_width = style.max_width;
        self.max_height = style.max_height;
        self.aspect_ratio = style.aspect_ratio;
        self.position = style.position;
        self.inset = style.inset;
        self.padding = style.padding;
        self.gap = style.gap;
        self.align_items = style.align_items;
        self.align_self = style.align_self;
        self.justify_items = style.justify_items;
        self.justify_self = style.justify_self;
        self.align_content = style.align_content;
        self.justify_content = style.justify_content;
        self.flex_wrap = style.flex_wrap;
        self.flex_grow = style.flex_grow;
        self.flex_shrink = style.flex_shrink;
        if self.grid_template_columns != style.grid_template_columns {
            self.grid_template_columns
                .clone_from(&style.grid_template_columns);
        }
        if self.grid_template_rows != style.grid_template_rows {
            self.grid_template_rows
                .clone_from(&style.grid_template_rows);
        }
        if self.grid_auto_columns != style.grid_auto_columns {
            self.grid_auto_columns.clone_from(&style.grid_auto_columns);
        }
        if self.grid_auto_rows != style.grid_auto_rows {
            self.grid_auto_rows.clone_from(&style.grid_auto_rows);
        }
        self.grid_auto_flow = style.grid_auto_flow;
        self.grid_column = style.grid_column;
        self.grid_row = style.grid_row;
    }

    fn update_transform_from(&mut self, style: &Style) {
        self.translate = style.translate;
        self.scale = style.scale;
        self.rotation = style.rotation;
        self.transform_origin = style.transform_origin;
        self.popup = style.popup;
        self.direction = style.direction;
        self.mirror_in_rtl = style.mirror_in_rtl;
    }

    fn effective_scale(&self) -> Point {
        Point::new(
            if self.scale.x.is_finite() {
                self.scale.x
            } else {
                1.0
            },
            if self.scale.y.is_finite() {
                self.scale.y
            } else {
                1.0
            },
        )
    }

    fn effective_transform_origin(&self) -> Point {
        Point::new(
            if self.transform_origin.x.is_finite() {
                self.transform_origin.x
            } else {
                0.0
            },
            if self.transform_origin.y.is_finite() {
                self.transform_origin.y
            } else {
                0.0
            },
        )
    }

    fn effective_translate(&self) -> Point {
        Point::new(
            if self.translate.x.is_finite() {
                self.translate.x
            } else {
                0.0
            },
            if self.translate.y.is_finite() {
                self.translate.y
            } else {
                0.0
            },
        )
    }
}

fn f32_eq(a: f32, b: f32) -> bool {
    (a.is_nan() && b.is_nan()) || a == b
}

fn opt_f32_eq(a: Option<f32>, b: Option<f32>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => f32_eq(x, y),
        _ => false,
    }
}

struct RetainedNode {
    node: NodeId,
    kind: ElementKind,
    key: Option<ElementKey>,
    style: RetainedLayoutStyle,
    measurement: Option<Arc<dyn Measure>>,
    root_size: Option<Size>,
    children: Vec<Self>,
}

impl RetainedNode {
    fn build(
        taffy: &mut LayoutTaffy,
        element: &Element,
        parent_kind: Option<ElementKind>,
        root_size: Option<Size>,
        stats: &mut LayoutStats,
    ) -> Self {
        let style = taffy_style(element, parent_kind, root_size);
        let node = match &element.measurement {
            Some(measurement) => taffy
                .new_leaf_with_context(style, Arc::clone(measurement))
                .expect("valid Taffy tree"),
            None => taffy.new_leaf(style).expect("valid Taffy tree"),
        };
        stats.nodes_rebuilt += 1;
        let children = if matches!(element.kind, ElementKind::Spacer | ElementKind::Text) {
            Vec::new()
        } else {
            element
                .children
                .iter()
                .map(|child| Self::build(taffy, child, Some(element.kind), None, stats))
                .collect()
        };
        for child in &children {
            taffy.add_child(node, child.node).expect("valid Taffy tree");
        }
        Self {
            node,
            kind: element.kind,
            key: element.key,
            style: RetainedLayoutStyle::from_style(&element.style),
            measurement: element.measurement.clone(),
            root_size,
            children,
        }
    }
}

fn sync_node(
    taffy: &mut LayoutTaffy,
    retained: &mut RetainedNode,
    element: &Element,
    parent_kind: Option<ElementKind>,
    root_size: Option<Size>,
    stats: &mut LayoutStats,
    output_dirty: &mut bool,
) -> bool {
    debug_assert_eq!(
        retained.kind, element.kind,
        "kind changes must be handled by the caller"
    );
    stats.nodes_reused += 1;
    let mut dirty = false;

    if !retained.style.layout_eq(&element.style) || retained.root_size != root_size {
        taffy
            .set_style(retained.node, taffy_style(element, parent_kind, root_size))
            .expect("valid Taffy tree");
        retained.style.update_layout_from(&element.style);
        retained.root_size = root_size;
        stats.nodes_updated += 1;
        dirty = true;
    }
    if !retained.style.transform_eq(&element.style) {
        // Translation, rotation, scale, transform origin, popup placement,
        // direction, and the mirror flag are applied while rebuilding
        // output geometry, not by Taffy. They change painted and hit-test
        // rectangles without reflowing.
        retained.style.update_transform_from(&element.style);
        *output_dirty = true;
    }
    if !measurement_eq(&retained.measurement, &element.measurement) {
        taffy
            .set_node_context(retained.node, element.measurement.clone())
            .expect("valid Taffy tree");
        retained.measurement = element.measurement.clone();
        stats.nodes_updated += 1;
        dirty = true;
    }
    if retained.key != element.key {
        *output_dirty = true;
    }
    retained.key = element.key;
    dirty | sync_children(taffy, retained, element, stats, output_dirty)
}

fn sync_children(
    taffy: &mut LayoutTaffy,
    retained: &mut RetainedNode,
    element: &Element,
    stats: &mut LayoutStats,
    output_dirty: &mut bool,
) -> bool {
    if matches!(element.kind, ElementKind::Spacer | ElementKind::Text) {
        let had_children = !retained.children.is_empty();
        for child in retained.children.drain(..) {
            remove_subtree(taffy, &child);
        }
        return had_children;
    }

    if can_reconcile_by_key(&retained.children, &element.children) {
        return sync_keyed_children(taffy, retained, element, stats, output_dirty);
    }

    let topology_changed = retained.children.len() != element.children.len()
        || retained
            .children
            .iter()
            .zip(&element.children)
            .any(|(retained, element)| retained.kind != element.kind);
    if topology_changed {
        rebuild_children(taffy, retained, element, stats);
        return true;
    }

    let child_parent_kind = element.kind;
    let mut dirty = false;
    for (retained, element) in retained.children.iter_mut().zip(&element.children) {
        dirty |= sync_node(
            taffy,
            retained,
            element,
            Some(child_parent_kind),
            None,
            stats,
            output_dirty,
        );
    }
    dirty
}

fn can_reconcile_by_key(retained: &[RetainedNode], elements: &[Element]) -> bool {
    let any_old = retained.iter().any(|r| r.key.is_some());
    let any_new = elements.iter().any(|e| e.key.is_some());
    if !any_old || !any_new {
        return false;
    }
    present_keys_unique(elements.iter().filter_map(|e| e.key))
        && present_keys_unique(retained.iter().filter_map(|r| r.key))
}

fn present_keys_unique(keys: impl Iterator<Item = ElementKey>) -> bool {
    let mut seen = HashSet::new();
    keys.into_iter().all(|key| seen.insert(key))
}

fn sync_keyed_children(
    taffy: &mut LayoutTaffy,
    retained: &mut RetainedNode,
    element: &Element,
    stats: &mut LayoutStats,
    output_dirty: &mut bool,
) -> bool {
    let old_ids: Vec<NodeId> = retained.children.iter().map(|child| child.node).collect();
    let old_children = std::mem::take(&mut retained.children);
    let mut old_slots: Vec<Option<RetainedNode>> = old_children.into_iter().map(Some).collect();
    let mut old_key_index = HashMap::new();
    let mut old_unkeyed: Vec<usize> = Vec::new();
    for (index, child) in old_slots.iter().enumerate() {
        if let Some(child) = child {
            if let Some(key) = child.key {
                old_key_index.insert(key, index);
            } else {
                old_unkeyed.push(index);
            }
        }
    }
    let mut next_unkeyed = 0usize;

    let mut children = Vec::with_capacity(element.children.len());
    let mut dirty = false;
    let mut structure_changed = false;
    for child_element in &element.children {
        let retained_child = if let Some(key) = child_element.key {
            old_key_index
                .remove(&key)
                .and_then(|index| old_slots[index].take())
        } else {
            let slot_idx = old_unkeyed.get(next_unkeyed).copied();
            next_unkeyed = next_unkeyed.saturating_add(1);
            slot_idx.and_then(|index| old_slots[index].take())
        };
        let child = match retained_child {
            Some(mut child) if child.kind == child_element.kind => {
                dirty |= sync_node(
                    taffy,
                    &mut child,
                    child_element,
                    Some(element.kind),
                    None,
                    stats,
                    output_dirty,
                );
                child
            }
            Some(child) => {
                remove_subtree(taffy, &child);
                structure_changed = true;
                RetainedNode::build(taffy, child_element, Some(element.kind), None, stats)
            }
            None => {
                structure_changed = true;
                RetainedNode::build(taffy, child_element, Some(element.kind), None, stats)
            }
        };
        children.push(child);
    }

    for child in old_slots.into_iter().flatten() {
        remove_subtree(taffy, &child);
        structure_changed = true;
    }

    let new_ids: Vec<NodeId> = children.iter().map(|child| child.node).collect();
    if structure_changed || new_ids != old_ids {
        taffy
            .set_children(retained.node, &new_ids)
            .expect("valid Taffy tree");
        dirty = true;
    }
    retained.children = children;
    dirty
}

fn rebuild_children(
    taffy: &mut LayoutTaffy,
    retained: &mut RetainedNode,
    element: &Element,
    stats: &mut LayoutStats,
) {
    for child in retained.children.drain(..) {
        remove_subtree(taffy, &child);
    }
    let children = if matches!(element.kind, ElementKind::Spacer | ElementKind::Text) {
        Vec::new()
    } else {
        element
            .children
            .iter()
            .map(|child| RetainedNode::build(taffy, child, Some(element.kind), None, stats))
            .collect()
    };
    for child in &children {
        taffy
            .add_child(retained.node, child.node)
            .expect("valid Taffy tree");
    }
    retained.children = children;
}

fn remove_subtree(taffy: &mut LayoutTaffy, retained: &RetainedNode) {
    for child in &retained.children {
        remove_subtree(taffy, child);
    }
    taffy.remove(retained.node).expect("valid Taffy tree");
}

fn measurement_eq(left: &Option<Arc<dyn Measure>>, right: &Option<Arc<dyn Measure>>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => Arc::ptr_eq(left, right),
        _ => false,
    }
}

fn compute_layout(
    taffy: &mut LayoutTaffy,
    root: NodeId,
    available_space: taffy::Size<TaffyAvailableSpace>,
) {
    taffy
        .compute_layout_with_measure(
            root,
            available_space,
            |inputs, _node, measurement, style| {
                let input = measurement.as_ref().map(|_| {
                    MeasureInput::new(
                        inputs.known_dimensions.width,
                        inputs.known_dimensions.height,
                        measure_space(inputs.available_space.width),
                        measure_space(inputs.available_space.height),
                    )
                });
                taffy::compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |_known, _available| match input {
                        Some(input) => {
                            let measurement =
                                measurement.expect("measurement input requires a handle");
                            let size = measurement.measure(input);
                            taffy::Size {
                                width: non_negative(size.width),
                                height: non_negative(size.height),
                            }
                        }
                        None => taffy::Size::ZERO,
                    },
                )
            },
        )
        .expect("valid Taffy tree");
}

fn measure_space(space: TaffyAvailableSpace) -> MeasureSpace {
    match space {
        TaffyAvailableSpace::Definite(value) => MeasureSpace::Definite(value),
        TaffyAvailableSpace::MinContent => MeasureSpace::MinContent,
        TaffyAvailableSpace::MaxContent => MeasureSpace::MaxContent,
    }
}

fn available_space(width: f32, height: f32) -> taffy::Size<TaffyAvailableSpace> {
    taffy::Size {
        width: TaffyAvailableSpace::Definite(width),
        height: TaffyAvailableSpace::Definite(height),
    }
}

fn taffy_style(
    element: &Element,
    parent_kind: Option<ElementKind>,
    root_size: Option<Size>,
) -> TaffyStyle {
    let style = &element.style;
    let padding = style.padding;
    let gap = non_negative(style.gap);
    let mut output = TaffyStyle {
        display: match element.kind {
            ElementKind::Row | ElementKind::Column | ElementKind::Spacer | ElementKind::Text => {
                Display::Flex
            }
            ElementKind::Container | ElementKind::Grid => Display::Grid,
        },
        box_sizing: taffy::BoxSizing::BorderBox,
        position: match style.position {
            ElementPosition::Relative => TaffyPosition::Relative,
            ElementPosition::Absolute => TaffyPosition::Absolute,
        },
        inset: taffy::Rect {
            left: inset_length(style.inset.left),
            right: inset_length(style.inset.right),
            top: inset_length(style.inset.top),
            bottom: inset_length(style.inset.bottom),
        },
        padding: taffy::Rect {
            left: LengthPercentage::length(non_negative(padding.left)),
            right: LengthPercentage::length(non_negative(padding.right)),
            top: LengthPercentage::length(non_negative(padding.top)),
            bottom: LengthPercentage::length(non_negative(padding.bottom)),
        },
        gap: taffy::Size {
            width: LengthPercentage::length(gap),
            height: LengthPercentage::length(gap),
        },
        flex_grow: non_negative(style.flex_grow),
        flex_shrink: non_negative(style.flex_shrink),
        flex_wrap: match style.flex_wrap {
            ElementFlexWrap::NoWrap => TaffyFlexWrap::NoWrap,
            ElementFlexWrap::Wrap => TaffyFlexWrap::Wrap,
            ElementFlexWrap::WrapReverse => TaffyFlexWrap::WrapReverse,
        },
        size: taffy::Size {
            width: dimension(style.width),
            height: dimension(style.height),
        },
        min_size: taffy::Size {
            width: length_percentage_auto(style.min_width),
            height: length_percentage_auto(style.min_height),
        },
        max_size: taffy::Size {
            width: length_percentage_auto(style.max_width),
            height: length_percentage_auto(style.max_height),
        },
        aspect_ratio: style
            .aspect_ratio
            .filter(|ratio| ratio.is_finite() && *ratio > 0.0),
        align_items: taffy_align_items(style.align_items),
        align_self: taffy_align_self(style.align_self),
        justify_items: taffy_justify_items(style.justify_items),
        justify_self: taffy_align_self(style.justify_self),
        align_content: taffy_align_content(style.align_content),
        justify_content: taffy_justify_content(style.justify_content),
        grid_template_columns: grid_template(&style.grid_template_columns),
        grid_template_rows: grid_template(&style.grid_template_rows),
        grid_auto_columns: style
            .grid_auto_columns
            .iter()
            .copied()
            .map(grid_track)
            .collect(),
        grid_auto_rows: style
            .grid_auto_rows
            .iter()
            .copied()
            .map(grid_track)
            .collect(),
        grid_auto_flow: match style.grid_auto_flow {
            ElementGridAutoFlow::Row => TaffyGridAutoFlow::Row,
            ElementGridAutoFlow::Column => TaffyGridAutoFlow::Column,
            ElementGridAutoFlow::RowDense => TaffyGridAutoFlow::RowDense,
            ElementGridAutoFlow::ColumnDense => TaffyGridAutoFlow::ColumnDense,
        },
        grid_column: grid_line(style.grid_column),
        grid_row: grid_line(style.grid_row),
        ..TaffyStyle::default()
    };

    match element.kind {
        ElementKind::Row => output.flex_direction = FlexDirection::Row,
        ElementKind::Column => output.flex_direction = FlexDirection::Column,
        ElementKind::Container => {
            output.grid_template_rows = vec![taffy::style_helpers::fr(1.0)];
            output.grid_template_columns = vec![taffy::style_helpers::fr(1.0)];
        }
        ElementKind::Grid | ElementKind::Spacer | ElementKind::Text => {}
    }

    if parent_kind == Some(ElementKind::Container) {
        output.grid_row = taffy::style_helpers::line(1);
        output.grid_column = taffy::style_helpers::line(1);
    }

    if let Some(size) = root_size {
        output.size = taffy::Size {
            width: Dimension::length(size.width),
            height: Dimension::length(size.height),
        };
    }

    output
}

fn non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn dimension(value: Length) -> Dimension {
    match value {
        Length::Auto => Dimension::auto(),
        Length::Px(value) => Dimension::length(non_negative(value)),
        Length::Percent(fraction) => Dimension::percent(non_negative(fraction)),
    }
}

fn length_percentage_auto(value: Length) -> LengthPercentageAuto {
    match value {
        Length::Auto => LengthPercentageAuto::auto(),
        Length::Px(value) => LengthPercentageAuto::length(non_negative(value)),
        Length::Percent(fraction) => LengthPercentageAuto::percent(non_negative(fraction)),
    }
}

fn inset_length(value: Length) -> LengthPercentageAuto {
    length_percentage_auto(value)
}

fn taffy_align_items(value: ElementAlignItems) -> TaffyAlignItems {
    match value {
        ElementAlignItems::Stretch => TaffyAlignItems::STRETCH,
        ElementAlignItems::Start => TaffyAlignItems::START,
        ElementAlignItems::Center => TaffyAlignItems::CENTER,
        ElementAlignItems::End => TaffyAlignItems::END,
        ElementAlignItems::Baseline => TaffyAlignItems::BASELINE,
    }
}

fn taffy_align_self(value: ElementAlignSelf) -> Option<TaffyAlignItems> {
    match value {
        ElementAlignSelf::Auto => None,
        ElementAlignSelf::Stretch => Some(TaffyAlignItems::STRETCH),
        ElementAlignSelf::Start => Some(TaffyAlignItems::START),
        ElementAlignSelf::Center => Some(TaffyAlignItems::CENTER),
        ElementAlignSelf::End => Some(TaffyAlignItems::END),
        ElementAlignSelf::Baseline => Some(TaffyAlignItems::BASELINE),
    }
}

fn taffy_justify_items(value: ElementJustifyItems) -> TaffyAlignItems {
    match value {
        ElementJustifyItems::Stretch => TaffyAlignItems::STRETCH,
        ElementJustifyItems::Start => TaffyAlignItems::START,
        ElementJustifyItems::Center => TaffyAlignItems::CENTER,
        ElementJustifyItems::End => TaffyAlignItems::END,
    }
}

fn taffy_align_content(value: ElementAlignContent) -> TaffyAlignContent {
    match value {
        ElementAlignContent::Start => TaffyAlignContent::START,
        ElementAlignContent::Center => TaffyAlignContent::CENTER,
        ElementAlignContent::End => TaffyAlignContent::END,
        ElementAlignContent::Stretch => TaffyAlignContent::STRETCH,
        ElementAlignContent::SpaceBetween => TaffyAlignContent::SPACE_BETWEEN,
        ElementAlignContent::SpaceAround => TaffyAlignContent::SPACE_AROUND,
        ElementAlignContent::SpaceEvenly => TaffyAlignContent::SPACE_EVENLY,
    }
}

fn taffy_justify_content(value: ElementJustifyContent) -> TaffyAlignContent {
    match value {
        ElementJustifyContent::Start => TaffyAlignContent::START,
        ElementJustifyContent::Center => TaffyAlignContent::CENTER,
        ElementJustifyContent::End => TaffyAlignContent::END,
        ElementJustifyContent::SpaceBetween => TaffyAlignContent::SPACE_BETWEEN,
        ElementJustifyContent::SpaceAround => TaffyAlignContent::SPACE_AROUND,
        ElementJustifyContent::SpaceEvenly => TaffyAlignContent::SPACE_EVENLY,
    }
}

fn grid_track(value: ElementGridTrack) -> TaffyTrack {
    match value {
        ElementGridTrack::Auto => TaffyTrack::from(Dimension::auto()),
        ElementGridTrack::Px(value) => TaffyTrack::from(Dimension::length(non_negative(value))),
        ElementGridTrack::Percent(fraction) => {
            TaffyTrack::from(Dimension::percent(non_negative(fraction)))
        }
        ElementGridTrack::Fr(fraction) => taffy::style_helpers::fr(non_negative(fraction)),
        ElementGridTrack::MinContent => TaffyTrack::MIN_CONTENT,
        ElementGridTrack::MaxContent => TaffyTrack::MAX_CONTENT,
    }
}

fn grid_template(tracks: &[ElementGridTrack]) -> Vec<GridTemplateComponent<String>> {
    tracks
        .iter()
        .copied()
        .map(|track| GridTemplateComponent::Single(grid_track(track)))
        .collect()
}

fn grid_placement(value: ElementGridPlacement) -> TaffyGridPlacement<String> {
    match value {
        ElementGridPlacement::Auto => TaffyGridPlacement::Auto,
        ElementGridPlacement::Line(0) => TaffyGridPlacement::Auto,
        ElementGridPlacement::Line(index) => TaffyGridPlacement::Line(index.into()),
        ElementGridPlacement::Span(0) => TaffyGridPlacement::Span(1),
        ElementGridPlacement::Span(tracks) => TaffyGridPlacement::Span(tracks),
    }
}

fn grid_line(value: ElementGridLine) -> taffy::geometry::Line<TaffyGridPlacement<String>> {
    taffy::geometry::Line {
        start: grid_placement(value.start),
        end: grid_placement(value.end),
    }
}

fn to_layout_tree(
    taffy: &LayoutTaffy,
    retained: &RetainedNode,
    width: f32,
    height: f32,
) -> LayoutTree {
    let mut next_id = 0;
    let mut root = to_layout_node(
        taffy,
        retained,
        Point::ZERO,
        TransformState::IDENTITY,
        TextDirection::Ltr,
        true,
        &mut next_id,
    );
    root.rect = Rect::new(0.0, 0.0, width, height);
    LayoutTree { root }
}

/// Composed post-layout transform state for a node.
#[derive(Clone, Copy, Debug)]
struct TransformState {
    affine: Affine,
    scale: Point,
    rotation: QuarterTurn,
}

impl TransformState {
    const IDENTITY: Self = Self {
        affine: Affine::IDENTITY,
        scale: Point::splat(1.0),
        rotation: QuarterTurn::None,
    };
}

/// A 2D affine transform in screen space.
///
/// [`LayoutNode::rotation`] is restricted to quarter turns, so this transform
/// remains a signed axis permutation with per-axis scale. That keeps every
/// transformed rectangle axis-aligned and lets the existing clip, hit, and
/// damage paths stay exact.
#[derive(Clone, Copy, Debug)]
struct Affine {
    xx: f32,
    xy: f32,
    yx: f32,
    yy: f32,
    tx: f32,
    ty: f32,
}

impl Affine {
    const IDENTITY: Self = Self {
        xx: 1.0,
        xy: 0.0,
        yx: 0.0,
        yy: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    /// Builds `translate * rotate * scale` around `pivot`.
    fn from_rotation_scale(
        rotation: QuarterTurn,
        scale: Point,
        pivot: Point,
        translate: Point,
    ) -> Self {
        let x_axis = rotation.apply(Point::new(scale.x, 0.0));
        let y_axis = rotation.apply(Point::new(0.0, scale.y));
        Self {
            xx: x_axis.x,
            xy: y_axis.x,
            yx: x_axis.y,
            yy: y_axis.y,
            tx: pivot.x + translate.x - (x_axis.x * pivot.x + y_axis.x * pivot.y),
            ty: pivot.y + translate.y - (x_axis.y * pivot.x + y_axis.y * pivot.y),
        }
    }

    /// Composes `self` after `child`.
    fn then(self, child: Self) -> Self {
        Self {
            xx: self.xx * child.xx + self.xy * child.yx,
            xy: self.xx * child.xy + self.xy * child.yy,
            yx: self.yx * child.xx + self.yy * child.yx,
            yy: self.yx * child.xy + self.yy * child.yy,
            tx: self.xx * child.tx + self.xy * child.ty + self.tx,
            ty: self.yx * child.tx + self.yy * child.ty + self.ty,
        }
    }

    fn map(self, point: Point) -> Point {
        Point::new(
            self.xx * point.x + self.xy * point.y + self.tx,
            self.yx * point.x + self.yy * point.y + self.ty,
        )
    }

    /// Returns the exact axis-aligned bounds of a transformed rectangle.
    ///
    /// Quarter-turn composition guarantees that the four corners map back to
    /// axis-aligned edges, so this is the visible rectangle rather than a
    /// conservative approximation.
    fn aabb(self, rect: Rect) -> Rect {
        let top_left = self.map(Point::new(rect.x, rect.y));
        let top_right = self.map(Point::new(rect.right(), rect.y));
        let bottom_right = self.map(Point::new(rect.right(), rect.bottom()));
        let bottom_left = self.map(Point::new(rect.x, rect.bottom()));

        let min_x = top_left
            .x
            .min(top_right.x)
            .min(bottom_right.x)
            .min(bottom_left.x);
        let min_y = top_left
            .y
            .min(top_right.y)
            .min(bottom_right.y)
            .min(bottom_left.y);
        let max_x = top_left
            .x
            .max(top_right.x)
            .max(bottom_right.x)
            .max(bottom_left.x);
        let max_y = top_left
            .y
            .max(top_right.y)
            .max(bottom_right.y)
            .max(bottom_left.y);

        Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }
}

/// Builds output geometry with composed post-layout rotation, scale,
/// transform origin, and translation.
///
/// A node's local transform is `translate * rotate * scale`, anchored at its
/// transform origin. It is composed inside its parent's transform, matching
/// CSS order: the child moves with the parent, and a child scale is
/// additionally scaled by the parent. The root is pinned to the viewport, so
/// its own transform is ignored. Quarter-turn rotation keeps every transformed
/// rectangle axis-aligned, so the reported rectangle is exact rather than a
/// conservative approximation.
fn to_layout_node(
    taffy: &LayoutTaffy,
    retained: &RetainedNode,
    origin: Point,
    parent: TransformState,
    direction: TextDirection,
    is_root: bool,
    next_id: &mut u64,
) -> LayoutNode {
    let layout = taffy
        .layout(retained.node)
        .expect("layout exists after compute");
    let local_x = origin.x + layout.location.x;
    let local_y = origin.y + layout.location.y;
    let untransformed = Rect::new(local_x, local_y, layout.size.width, layout.size.height);
    let direction = retained.style.direction.unwrap_or(direction);

    let (scale, rotation, mut affine) = if is_root {
        (
            Point::splat(1.0),
            QuarterTurn::None,
            TransformState::IDENTITY.affine,
        )
    } else {
        let local_scale = retained.style.effective_scale();
        let local_rotation = retained.style.rotation;
        let transform_origin = retained.style.effective_transform_origin();
        let pivot = Point::new(
            local_x + layout.size.width * transform_origin.x,
            local_y + layout.size.height * transform_origin.y,
        );
        let local = Affine::from_rotation_scale(
            local_rotation,
            local_scale,
            pivot,
            retained.style.effective_translate(),
        );

        // `L = parent * rotate * scale`. When the local rotation swaps axes,
        // the parent's scale applies to the opposite local axes first.
        let inherited_scale = if local_rotation.swaps_axes() {
            Point::new(parent.scale.y, parent.scale.x)
        } else {
            parent.scale
        };
        let scale = Point::new(
            inherited_scale.x * local_scale.x,
            inherited_scale.y * local_scale.y,
        );
        let rotation = parent.rotation.rotated(local_rotation.turns());
        let affine = parent.affine.then(local);

        (scale, rotation, affine)
    };

    if !is_root && let Some(spec) = retained.style.popup {
        let bounds = affine.aabb(untransformed);
        let size = Size::new(bounds.width, bounds.height);
        if let Some(geometry) = place_popup(spec.anchor, size, spec.bounds, spec.placement) {
            // Translate the whole transformed box to the chosen placement.
            // This also covers negative scale and quarter-turn rotation
            // without special-casing which local edge maps to the near edge.
            affine.tx += geometry.rect.x - bounds.x;
            affine.ty += geometry.rect.y - bounds.y;
        }
    }

    let id = ElementId(*next_id);
    *next_id += 1;

    let parent = TransformState {
        affine,
        scale,
        rotation,
    };
    // The inline axis of a right-to-left element runs from the right edge
    // towards the left one, so its children are mirrored inside the
    // content box. An absolutely positioned child keeps its physical
    // place, because the insets of one are physical.
    let content_left = local_x + retained.style.padding.left;
    let content_right = local_x + layout.size.width - retained.style.padding.right;
    let children = retained
        .children
        .iter()
        .map(|child| {
            let child_direction = child.style.direction.unwrap_or(direction);
            let mut child_origin_x = local_x;
            if direction.is_rtl() && child.style.position != ElementPosition::Absolute {
                let child_layout = taffy
                    .layout(child.node)
                    .expect("layout exists after compute");
                let mirrored = content_left
                    + (content_right
                        - (local_x + child_layout.location.x + child_layout.size.width));
                child_origin_x = mirrored - child_layout.location.x;
            }
            to_layout_node(
                taffy,
                child,
                Point::new(child_origin_x, local_y),
                parent,
                child_direction,
                false,
                next_id,
            )
        })
        .collect();

    // The mirror flag flips the content of the element itself. The box
    // stays where it is and the children keep their places, so a
    // direction-dependent icon flips without moving its label.
    let scale = if retained.style.mirror_in_rtl && direction.is_rtl() {
        Point::new(-scale.x, scale.y)
    } else {
        scale
    };

    LayoutNode {
        id,
        key: retained.key,
        rect: affine.aabb(untransformed),
        scale,
        rotation,
        children,
    }
}
