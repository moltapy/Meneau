use crate::*;
use std::sync::Arc;

/// Index into one bottom-up projection buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node(pub(crate) u32);

/// Compact built-in primitives. Extension state is stored separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WidgetKind {
    /// Flex or grid parent.
    Container,
    /// Read-only text.
    Text,
    /// Focusable activation target.
    Button,
    /// Clips content and owns its scroll offset.
    Scroll,
    /// Native or embedded drawing surface.
    Viewport,
    /// Application-controlled horizontal range.
    Slider,
    /// Controlled editable text.
    Editor,
}

/// Character geometry in the coordinate space of a shaped text run.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRunMetrics {
    /// UTF-8 length of each character.
    pub lengths: Vec<u8>,
    /// Character advances.
    pub widths: Vec<f32>,
    /// Leading positions in logical pixels.
    pub positions: Vec<f32>,
}

/// Text typography shared by intrinsic sizing and paint.
/// Unspecified fields inherit the scene defaults.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Typography {
    /// Font family name or generic family.
    pub family: Option<String>,
    /// Font size in logical pixels.
    pub size: Option<f32>,
    /// Requested line height in logical pixels.
    pub line_height: Option<f32>,
    /// OpenType weight.
    pub weight: Option<u16>,
    /// Request an italic face.
    pub italic: bool,
    /// Wrap words against the available content width.
    pub wrap: bool,
    /// Additional logical pixels between letters.
    pub letter_spacing: f32,
}

/// Optional paint effects. Kept off the common property path.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Decoration {
    /// Opt-in smooth background interpolation. Zero snaps to the target.
    pub transition_ms: u16,
    /// Foreground silhouette expressed in the unit square.
    pub path: Option<core::kurbo::BezPath>,
    /// Shared immutable image drawn above the background.
    pub image: Option<(core::ImageData, core::ImageFit)>,
    /// Background when idle.
    pub gradient: Option<core::LinearGradient>,
    /// Outer shadow, including damage outside the border box.
    pub shadow: Option<core::BoxShadow>,
    /// Resolve the radius from the final shortest side.
    pub pill: bool,
}

/// Normalized application value and presentation for a range control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderPaint {
    /// Value between zero and one.
    pub fraction: f32,
    /// Inactive track.
    pub track: Color,
    /// Active track and thumb.
    pub accent: Color,
    /// Horizontal thumb-center inset.
    pub inset: f32,
}

/// Virtual collection metadata. Indices remain global as the viewport moves.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum CollectionInfo {
    /// Logical size, including any header rows.
    Grid {
        /// Total rows.
        rows: usize,
        /// Total columns.
        columns: usize,
    },
    /// Zero-based row index.
    Row(usize),
    /// Zero-based column index.
    Cell(usize),
    /// Column position and current sort order.
    Header(usize, Option<accesskit::SortDirection>),
    /// Total logical items, including items outside the mounted range.
    SetSize(usize),
    /// Zero-based item position in the full collection.
    Position(usize),
    /// Zero-based tree indentation level.
    Depth(u16),
}

/// Position for a floating scope appended after its trigger.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PopupAnchor {
    /// Follow the control focused before the popup opened.
    Opener,
    /// Use the secondary pointer position or the keyboard opener.
    Context,
    /// Explicit window-local position in logical pixels.
    At(Point),
}

/// Application-supplied values. Interaction state never lives here.
#[derive(Clone, Debug, PartialEq)]
pub struct Props {
    /// Foreground or accessible label.
    pub text: Arc<str>,
    /// Optional shared typography for the text leaf.
    pub typography: Option<Arc<Typography>>,
    /// Color runs sharing the text's layout and shaping cache.
    pub spans: Option<Arc<[core::TextStyleSpan]>>,
    /// Preserve the full accessible name while truncating visible text.
    pub ellipsis: bool,
    /// Accessible label for controls with decorative children.
    pub name: Option<Arc<str>>,
    /// Exclude a decorative child from the accessible tree.
    pub decorative: bool,
    /// Optional painting beyond a flat fill.
    pub decoration: Option<Arc<Decoration>>,
    /// Captured pointer fill.
    pub pressed: Option<Color>,
    /// Controlled toggle state, if applicable.
    pub selected: Option<bool>,
    /// Optional semantic specialization of a primitive.
    pub role: Option<accesskit::Role>,
    /// Position and size within a logical collection.
    pub collection: Option<CollectionInfo>,
    /// Whether a disclosure currently exposes its children.
    pub expanded: Option<bool>,
    /// Read-only normalized progress.
    pub progress: Option<f32>,
    /// Restrict interaction to this subtree until it is removed.
    pub modal: bool,
    /// Floating layout and outside-dismiss behavior, independent of dialogs.
    pub popup: Option<PopupAnchor>,
    /// Advertise the type of popup opened by an activation.
    pub opens: Option<accesskit::HasPopup>,
    /// Secondary click, keyboard menu or accessible context binding.
    pub context_action: Option<u64>,
    /// Controlled range.
    pub slider: Option<SliderPaint>,
    /// A normalized keyboard step opts into value-bearing range deliveries.
    pub slider_step: Option<f32>,
    /// Optional accessibility run for editable text.
    pub run: Option<Arc<TextRunMetrics>>,
    /// Window-local GPU viewport and its device generation.
    pub viewport: Option<(u64, u64)>,
    /// Optional local selection rectangle painted behind the text run.
    pub highlight: Option<(Rect, Color)>,
    /// Base fill.
    pub fill: Color,
    /// Pointer-over fill.
    pub hover: Option<Color>,
    /// Foreground.
    pub ink: Color,
    /// Corner radius.
    pub radius: f32,
    /// Activation binding in the projecting region.
    pub action: Option<u64>,
    /// Disable interaction.
    pub disabled: bool,
    /// Visual transform relative to the element's origin.
    pub transform: core::kurbo::Affine,
}
impl Props {
    pub(crate) fn text_run(&self, bounds: Rect) -> core::SceneTextRun {
        let mut run = core::SceneTextRun::new(bounds, self.text.clone(), self.ink);
        if let Some(t) = &self.typography {
            run.font_family.clone_from(&t.family);
            run.font_size = t.size.unwrap_or(run.font_size);
            run.line_height = t.line_height.unwrap_or(run.line_height);
            run.weight = t.weight.unwrap_or(run.weight);
            run.italic = t.italic;
            run.wrap = t.wrap && !self.ellipsis;
            run.letter_spacing = t.letter_spacing;
        }
        if let Some(spans) = &self.spans {
            run.spans.extend_from_slice(spans);
        }
        run
    }
}
impl Default for Props {
    fn default() -> Self {
        Self {
            text: "".into(),
            typography: None,
            spans: None,
            ellipsis: false,
            name: None,
            decorative: false,
            decoration: None,
            pressed: None,
            selected: None,
            role: None,
            collection: None,
            expanded: None,
            progress: None,
            modal: false,
            popup: None,
            opens: None,
            context_action: None,
            slider: None,
            slider_step: None,
            run: None,
            viewport: None,
            highlight: None,
            fill: Color::TRANSPARENT,
            hover: None,
            ink: Color::BLACK,
            radius: 0.,
            action: None,
            disabled: false,
            transform: core::kurbo::Affine::IDENTITY,
        }
    }
}
/// A type-erased projection record. Children are allocated by the arena.
#[derive(Clone, Debug)]
pub struct NodeDesc {
    /// Sibling-local key.
    pub key: Option<u64>,
    /// Primitive discriminator.
    pub kind: WidgetKind,
    /// Resolved layout constraints.
    pub style: taffy::Style,
    /// Values to copy into retained storage when changed.
    pub props: Props,
    /// Explicit invalidation boundary.
    pub region: Option<(RegionId, DataVersion)>,
    pub(crate) accessible_value: Option<Arc<str>>,
    pub(crate) run_selection: Option<[(usize, usize); 2]>,
    pub(crate) children: std::ops::Range<usize>,
}
impl NodeDesc {
    /// Position a primitive in an explicitly sized canvas or overlay.
    pub fn at(mut self, rect: Rect) -> Self {
        use taffy::{Dimension, LengthPercentageAuto, Position};
        self.style.position = Position::Absolute;
        self.style.inset.left = LengthPercentageAuto::length(rect.x);
        self.style.inset.top = LengthPercentageAuto::length(rect.y);
        self.style.size = taffy::Size {
            width: Dimension::length(rect.width.max(0.)),
            height: Dimension::length(rect.height.max(0.)),
        };
        self
    }
    /// Expose editable text independently of its label and painted glyphs.
    /// A text run may include an unpainted line ending in this value.
    pub fn set_text_value(&mut self, value: impl Into<Arc<str>>) {
        self.accessible_value = Some(value.into());
    }
    /// Resolve an editor's anchor and focus after its child runs are mounted.
    /// Each pair is a direct child index and a character index within that run.
    pub fn set_run_selection(&mut self, anchor: (usize, usize), focus: (usize, usize)) {
        self.run_selection = Some([anchor, focus]);
    }
    /// Empty primitive.
    pub fn new(kind: WidgetKind) -> Self {
        Self {
            key: None,
            kind,
            style: Default::default(),
            props: Props::default(),
            region: None,
            accessible_value: None,
            run_selection: None,
            children: 0..0,
        }
    }
}
/// Projection errors are detected before mutating the retained tree.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectionError {
    /// Invalid, shared or stale description index.
    InvalidNode,
    /// Keys must be unique among siblings.
    DuplicateKey,
    /// Projection target was removed.
    Unmounted,
}
/// Reusable contiguous description and edge buffers.
#[derive(Default)]
pub struct DescriptionArena {
    pub(crate) nodes: Vec<NodeDesc>,
    edges: Vec<Node>,
}
impl DescriptionArena {
    /// Recycle capacity after a projection.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.edges.clear();
    }
    /// Append children before their parent.
    pub fn push(&mut self, mut desc: NodeDesc, children: impl IntoIterator<Item = Node>) -> Node {
        let start = self.edges.len();
        self.edges.extend(children);
        desc.children = start..self.edges.len();
        let node = Node(self.nodes.len() as u32);
        self.nodes.push(desc);
        node
    }
    /// Annotate the emitted row itself, preserving specialized tree and grid metadata.
    pub fn list_item(&mut self, node: Node, key: Option<u64>, position: usize) {
        if let Some(d) = self.nodes.get_mut(node.0 as usize) {
            d.key = key.or(d.key);
            d.props
                .collection
                .get_or_insert(CollectionInfo::Position(position));
        }
    }
    /// Inspect a description before submission.
    pub fn get(&self, node: Node) -> Option<&NodeDesc> {
        self.nodes.get(node.0 as usize)
    }
    pub(crate) fn children(&self, desc: &NodeDesc) -> &[Node] {
        &self.edges[desc.children.clone()]
    }
    pub(crate) fn validate(&self, root: Node) -> Result<(), ProjectionError> {
        let mut visited = vec![false; self.nodes.len()];
        let mut stack = vec![root];
        let mut keys = std::collections::HashSet::new();
        while let Some(node) = stack.pop() {
            let desc = self.get(node).ok_or(ProjectionError::InvalidNode)?;
            if std::mem::replace(&mut visited[node.0 as usize], true) {
                return Err(ProjectionError::InvalidNode);
            }
            keys.clear();
            for &child in self.children(desc) {
                if child.0 >= node.0 {
                    return Err(ProjectionError::InvalidNode);
                }
                if let Some(k) = self.nodes[child.0 as usize].key
                    && !keys.insert(k)
                {
                    return Err(ProjectionError::DuplicateKey);
                }
                stack.push(child);
            }
        }
        Ok(())
    }
}

bitflags::bitflags! {
 /// Independent incremental work requirements.
 #[derive(Debug,Default,Clone,Copy,PartialEq,Eq)]
 pub struct DirtyFlags:u16{
 /// Changed Taffy constraint.
 const STYLE=1;
 /// Changed intrinsic measurement.
 const MEASURE=2;
 /// Contains changed geometry.
 const LAYOUT_SUBTREE=4;
 /// Patch existing properties.
 const PAINT_PROP=8;
 /// Record replacement paint fragment.
 const PAINT_STRUCTURE=16;
 /// Update hit geometry.
 const HIT_TREE=32;
 /// Update accessibility.
 const SEMANTICS=64;
 /// Sample a fresh surface.
 const VIEWPORT_FRAME=128;
 }
}
