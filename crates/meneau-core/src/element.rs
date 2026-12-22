//! Layout element tree consumed by [`LayoutEngine`](crate::LayoutEngine).

use std::sync::Arc;

use crate::text::TextAttributes;
use crate::{
    AlignContent, AlignItems, AlignSelf, Edges, FlexWrap, GridAutoFlow, GridLine, GridTrack,
    Insets, JustifyContent, JustifyItems, Length, Measure, Point, PopupPlacement, PopupSpec,
    Position, QuarterTurn, Rect, Style, TextDirection, TransformOrigin,
};

/// A stable identity for an [`Element`] within one tree.
///
/// Keys are supplied by the application and are not assigned by layout. They
/// let [`LayoutEngine`](crate::LayoutEngine) reuse Taffy nodes when siblings
/// are reordered, inserted, or removed. Layout does not depend on keys; they
/// affect retention and lookup only.
///
/// A key only needs to be unique among its siblings for keyed reconciliation.
/// [`LayoutTree::find_key`](crate::LayoutTree::find_key) searches the whole
/// tree, so use globally unique keys when looking nodes up by key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ElementKey(u64);

impl ElementKey {
    /// Creates a key from a raw value.
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the raw key value.
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl From<u64> for ElementKey {
    fn from(value: u64) -> Self {
        Self::new(value)
    }
}

/// The layout role of an [`Element`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ElementKind {
    /// Lays out children left-to-right.
    ///
    /// Children grow and shrink along the horizontal axis using flexbox rules.
    Row,
    /// Lays out children top-to-bottom.
    ///
    /// Children grow and shrink along the vertical axis using flexbox rules.
    Column,
    /// Places children in the same content box.
    ///
    /// Axes without a fixed size stretch to fill the content box; fixed axes
    /// keep their size, aligned to the top-left. This is useful for overlays,
    /// badges, and layered content.
    Container,
    /// Lays out children on an explicit or implicit CSS Grid.
    ///
    /// Configure tracks with [`Style::grid_template_columns`] and
    /// [`Style::grid_template_rows`], and place individual items with
    /// [`Style::grid_column`] and [`Style::grid_row`]. Unplaced children are
    /// filled in by the grid auto-placement algorithm.
    Grid,
    /// A leaf that participates in layout only through its style.
    ///
    /// A spacer can take a fixed size or grow with `flex_grow`. Any children
    /// attached to a spacer are ignored by layout.
    Spacer,
    /// A leaf that carries a run of text for measurement.
    ///
    /// The characters live in [`Element::text`]. The core does not shape
    /// text, so the size of a text element comes from the measurement the
    /// runtime attaches with [`Element::measure`]. A text element never has
    /// children.
    Text,
}

/// A transient layout descriptor passed to [`LayoutEngine`](crate::LayoutEngine).
///
/// The element tree itself is not retained between frames;
/// [`LayoutEngine`](crate::LayoutEngine) retains only Taffy nodes and the
/// previous geometry. Set [`Element::key`] when an element needs a stable
/// identity across reordering, insertion, or removal.
///
/// A leaf can supply intrinsic content measurement with [`Element::measure`].
/// Children are still laid out normally; measurement is consulted only when
/// Taffy treats the element as a leaf for its own size.
#[derive(Clone, Debug)]
#[must_use]
#[non_exhaustive]
pub struct Element {
    /// The layout role of this element.
    pub kind: ElementKind,
    /// Optional stable identity used for keyed layout retention and lookup.
    pub key: Option<ElementKey>,
    /// Layout and post-layout transform style.
    pub style: Style,
    /// Intrinsic content measurement for a leaf.
    ///
    /// Measurement is compared by handle identity during retained layout.
    /// Share the same `Arc` across frames to keep cached geometry; create a
    /// new handle when the content changes.
    pub measurement: Option<Arc<dyn Measure>>,
    /// The characters of a text element.
    ///
    /// Only [`ElementKind::Text`] elements carry text. The core does not
    /// shape it; higher-level text hosts shape and measure the text.
    pub text: Option<String>,
    /// Measurement attributes of a text element.
    ///
    /// Only [`ElementKind::Text`] elements use them.
    pub text_attributes: TextAttributes,
    /// Child elements.
    ///
    /// Append to it with [`Element::child`] or [`Element::with_children`].
    pub children: Vec<Element>,
}

impl Element {
    fn new(kind: ElementKind) -> Self {
        Self {
            kind,
            key: None,
            style: Style::default(),
            measurement: None,
            text: None,
            text_attributes: TextAttributes::default(),
            children: Vec::new(),
        }
    }

    /// Creates a horizontal layout container.
    pub fn row() -> Self {
        Self::new(ElementKind::Row)
    }

    /// Creates a vertical layout container.
    pub fn column() -> Self {
        Self::new(ElementKind::Column)
    }

    /// Creates an overlay container.
    pub fn container() -> Self {
        Self::new(ElementKind::Container)
    }

    /// Creates a text element that holds `text`.
    ///
    /// The core does not shape text, so the element has no size until the
    /// application attaches a measurement with [`Element::measure`].
    pub fn text(text: impl Into<String>) -> Self {
        let mut element = Self::new(ElementKind::Text);
        element.text = Some(text.into());
        element
    }

    /// Creates a CSS Grid container.
    pub fn grid() -> Self {
        Self::new(ElementKind::Grid)
    }

    /// Creates a flexible spacer.
    pub fn spacer() -> Self {
        Self::new(ElementKind::Spacer)
    }

    /// Appends a child element.
    pub fn child(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }

    /// Appends all children from an iterator.
    ///
    /// ```
    /// # use meneau_core::Element;
    /// let ui = Element::row().with_children(Vec::<Element>::new());
    /// assert!(ui.children.is_empty());
    /// ```
    pub fn with_children<I>(mut self, children: I) -> Self
    where
        I: IntoIterator<Item = Element>,
    {
        self.children.extend(children);
        self
    }

    /// Sets a stable key for this element.
    ///
    /// Keyed sibling lists retain their Taffy nodes across reordering,
    /// insertion, and removal. In a list that mixes keyed and unkeyed siblings,
    /// keyed children match by key and unkeyed children match by their order
    /// among the unkeyed siblings. Duplicate keys among siblings, or keys on
    /// only one side of a change, fall back to positional reconciliation.
    pub fn key(mut self, key: impl Into<ElementKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the direction inline content advances in.
    ///
    /// The direction is inherited: an element without one follows the
    /// element that contains it, and the root starts left-to-right. See
    /// [`Style::direction`] for what a right-to-left element changes.
    pub fn direction(mut self, direction: TextDirection) -> Self {
        self.style.direction = Some(direction);
        self
    }

    /// Mirrors the element's own content in a right-to-left context.
    ///
    /// Use this for direction-dependent artwork. See
    /// [`Style::mirror_in_rtl`].
    pub fn mirror_in_rtl(mut self, mirror: bool) -> Self {
        self.style.mirror_in_rtl = mirror;
        self
    }

    /// Supplies intrinsic content measurement for this leaf.
    ///
    /// The measurement fills missing width and height after padding and style
    /// constraints are applied. It is ignored when both dimensions are fixed,
    /// and Taffy does not use it to size an element that has children.
    ///
    /// Retained layout compares measurement by handle identity. This
    /// convenience creates a new handle; use [`Element::share_measure`] to
    /// reuse one across frames.
    pub fn measure(mut self, measure: impl Measure + 'static) -> Self {
        self.measurement = Some(Arc::new(measure));
        self
    }

    /// Supplies intrinsic measurement through an existing handle.
    ///
    /// Reuse the same `Arc` while the content is unchanged; replacing it
    /// invalidates retained geometry. See [`Element::measure`].
    pub fn share_measure(mut self, measure: Arc<dyn Measure>) -> Self {
        self.measurement = Some(measure);
        self
    }

    /// Sets the padding on all sides.
    pub fn padding(mut self, padding: impl Into<Edges>) -> Self {
        self.style.padding = padding.into();
        self
    }

    /// Sets the gap between children.
    pub fn gap(mut self, gap: f32) -> Self {
        self.style.gap = gap;
        self
    }

    /// Sets cross-axis alignment for this element's children.
    pub fn align_items(mut self, align: AlignItems) -> Self {
        self.style.align_items = align;
        self
    }

    /// Overrides the parent's cross-axis alignment for this item.
    pub fn align_self(mut self, align: AlignSelf) -> Self {
        self.style.align_self = align;
        self
    }

    /// Sets inline-axis alignment for grid children.
    pub fn justify_items(mut self, align: JustifyItems) -> Self {
        self.style.justify_items = align;
        self
    }

    /// Overrides the parent's inline-axis grid alignment for this item.
    pub fn justify_self(mut self, align: AlignSelf) -> Self {
        self.style.justify_self = align;
        self
    }

    /// Sets distribution of flex lines or grid tracks on the cross axis.
    pub fn align_content(mut self, align: AlignContent) -> Self {
        self.style.align_content = align;
        self
    }

    /// Sets distribution of flex children along the main axis.
    pub fn justify_content(mut self, justify: JustifyContent) -> Self {
        self.style.justify_content = justify;
        self
    }

    /// Sets whether flex children stay on one line or wrap.
    pub fn flex_wrap(mut self, wrap: FlexWrap) -> Self {
        self.style.flex_wrap = wrap;
        self
    }

    /// Sets the explicit grid column tracks.
    pub fn grid_template_columns(mut self, tracks: impl IntoIterator<Item = GridTrack>) -> Self {
        self.style.grid_template_columns = tracks.into_iter().collect();
        self
    }

    /// Sets the explicit grid row tracks.
    pub fn grid_template_rows(mut self, tracks: impl IntoIterator<Item = GridTrack>) -> Self {
        self.style.grid_template_rows = tracks.into_iter().collect();
        self
    }

    /// Sets the sizing of implicitly created grid columns.
    pub fn grid_auto_columns(mut self, tracks: impl IntoIterator<Item = GridTrack>) -> Self {
        self.style.grid_auto_columns = tracks.into_iter().collect();
        self
    }

    /// Sets the sizing of implicitly created grid rows.
    pub fn grid_auto_rows(mut self, tracks: impl IntoIterator<Item = GridTrack>) -> Self {
        self.style.grid_auto_rows = tracks.into_iter().collect();
        self
    }

    /// Sets the auto-placement direction.
    pub fn grid_auto_flow(mut self, flow: GridAutoFlow) -> Self {
        self.style.grid_auto_flow = flow;
        self
    }

    /// Places this item on a column line or span.
    pub fn grid_column(mut self, column: impl Into<GridLine>) -> Self {
        self.style.grid_column = column.into();
        self
    }

    /// Places this item on a row line or span.
    pub fn grid_row(mut self, row: impl Into<GridLine>) -> Self {
        self.style.grid_row = row.into();
        self
    }

    /// Places this item at a column and row line.
    pub fn grid_placement(mut self, column: impl Into<GridLine>, row: impl Into<GridLine>) -> Self {
        self.style.grid_column = column.into();
        self.style.grid_row = row.into();
        self
    }

    /// Sets the border-box width.
    ///
    /// Accepts a pixel value or a [`Length`]. Percentages are fractions of the
    /// containing block.
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.style.width = width.into();
        self
    }

    /// Sets the border-box height.
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.style.height = height.into();
        self
    }

    /// Sets the border-box width as a fraction of the containing block.
    pub fn width_percent(mut self, fraction: f32) -> Self {
        self.style.width = Length::percent(fraction);
        self
    }

    /// Sets the border-box height as a fraction of the containing block.
    pub fn height_percent(mut self, fraction: f32) -> Self {
        self.style.height = Length::percent(fraction);
        self
    }

    /// Sets the border-box size.
    pub fn size(mut self, width: impl Into<Length>, height: impl Into<Length>) -> Self {
        self.style.width = width.into();
        self.style.height = height.into();
        self
    }

    /// Sets the minimum border-box width.
    pub fn min_width(mut self, width: impl Into<Length>) -> Self {
        self.style.min_width = width.into();
        self
    }

    /// Sets the minimum border-box height.
    pub fn min_height(mut self, height: impl Into<Length>) -> Self {
        self.style.min_height = height.into();
        self
    }

    /// Sets the maximum border-box width.
    pub fn max_width(mut self, width: impl Into<Length>) -> Self {
        self.style.max_width = width.into();
        self
    }

    /// Sets the maximum border-box height.
    pub fn max_height(mut self, height: impl Into<Length>) -> Self {
        self.style.max_height = height.into();
        self
    }

    /// Sets both minimum dimensions.
    pub fn min_size(mut self, width: impl Into<Length>, height: impl Into<Length>) -> Self {
        self.style.min_width = width.into();
        self.style.min_height = height.into();
        self
    }

    /// Sets both maximum dimensions.
    pub fn max_size(mut self, width: impl Into<Length>, height: impl Into<Length>) -> Self {
        self.style.max_width = width.into();
        self.style.max_height = height.into();
        self
    }

    /// Sets the preferred width divided by height.
    ///
    /// Values that are zero, negative, or non-finite are ignored.
    pub fn aspect_ratio(mut self, ratio: f32) -> Self {
        self.style.aspect_ratio = (ratio.is_finite() && ratio > 0.0).then_some(ratio);
        self
    }

    /// Sets the positioning scheme.
    pub fn position(mut self, position: Position) -> Self {
        self.style.position = position;
        self
    }

    /// Removes this element from flow and positions it against its parent.
    ///
    /// This is shorthand for [`Position::Absolute`]. Pair it with
    /// [`Element::inset`] to anchor the element. An absolute child does not
    /// contribute to its parent's intrinsic size.
    pub fn absolute(mut self) -> Self {
        self.style.position = Position::Absolute;
        self
    }

    /// Sets offsets for a positioned element.
    ///
    /// Accepts a single value, [`Edges`], or [`Insets`]. Relative elements
    /// shift without moving siblings; absolute elements use insets as anchors
    /// against their parent's padding box.
    pub fn inset(mut self, inset: impl Into<Insets>) -> Self {
        self.style.inset = inset.into();
        self
    }

    /// Shifts this element and its descendants after layout.
    ///
    /// Translation is applied to paint and hit-test geometry only; it does not
    /// reflow the parent or siblings. This is the primitive ScrollView uses to
    /// move arbitrary content behind a viewport clip. The root's translation is
    /// ignored because the root always fills the viewport.
    pub fn translate(mut self, translate: Point) -> Self {
        self.style.translate = Point::new(
            if translate.x.is_finite() {
                translate.x
            } else {
                0.0
            },
            if translate.y.is_finite() {
                translate.y
            } else {
                0.0
            },
        );
        self
    }

    /// Places this element near an anchor after layout.
    ///
    /// This makes the element absolute so it does not contribute to its
    /// parent's size. Its natural size is laid out first, then its border box
    /// is translated to the best side of `anchor` inside `bounds`. Both
    /// rectangles are in window coordinates. Placement never reflows siblings.
    /// The root ignores placement, matching [`Element::translate`].
    ///
    /// Popups remain subject to ancestor clipping. Put them in a root-level
    /// overlay when they need to escape a panel's clip.
    pub fn popup(mut self, anchor: Rect, bounds: Rect, placement: PopupPlacement) -> Self {
        self.style.position = Position::Absolute;
        self.style.popup = Some(PopupSpec {
            anchor,
            bounds,
            placement,
        });
        self
    }

    /// Scales this element and its descendants equally on both axes.
    ///
    /// The scale is anchored at [`Element::transform_origin`], which defaults
    /// to the top-left corner. It changes paint, clip, and hit-test geometry
    /// without reflowing siblings. Non-finite values fall back to `1.0`; a
    /// negative value mirrors the subtree on both axes. The root's scale is
    /// ignored.
    pub fn scale(mut self, scale: f32) -> Self {
        self.style.scale = Point::splat(if scale.is_finite() { scale } else { 1.0 });
        self
    }

    /// Scales this element's axes independently after layout.
    ///
    /// This is the non-uniform counterpart of [`Element::scale`]. Each
    /// component is sanitized independently: non-finite values fall back to
    /// `1.0`, zero collapses that axis, and a negative value mirrors that
    /// axis. Rounded corners become elliptical when the axes differ. The
    /// root's scale is ignored.
    pub fn scale_xy(mut self, x: f32, y: f32) -> Self {
        self.style.scale = Point::new(
            if x.is_finite() { x } else { 1.0 },
            if y.is_finite() { y } else { 1.0 },
        );
        self
    }

    /// Rotates this element and its descendants in exact quarter turns.
    ///
    /// The rotation is clockwise, is anchored at
    /// [`Element::transform_origin`], and is applied after scaling. Quarter
    /// turns preserve axis-aligned rectangles, so clips, hit testing,
    /// accessibility bounds, and damage remain exact. Arbitrary angles are not
    /// accepted because they would require transformed clipping and glyph
    /// geometry. The root's rotation is ignored.
    pub fn rotate_quarter_turns(mut self, rotation: QuarterTurn) -> Self {
        self.style.rotation = rotation;
        self
    }

    /// Sets the point that [`Element::scale`], [`Element::scale_xy`], and
    /// [`Element::rotate_quarter_turns`] are anchored at.
    ///
    /// Coordinates are fractions of this element's border box:
    /// [`TransformOrigin::TOP_LEFT`] is the default, [`TransformOrigin::CENTER`]
    /// scales around the center, and values outside `[0, 1]` place the origin
    /// outside the element. Non-finite components behave as zero. The origin
    /// is ignored when the effective scale is `(1, 1)` and on the root.
    pub fn transform_origin(mut self, origin: TransformOrigin) -> Self {
        self.style.transform_origin = origin;
        self
    }

    /// Sets the logical font size for a text element.
    pub fn font_size(mut self, size: impl Into<crate::Pixels>) -> Self {
        self.text_attributes.font_size = Some(size.into().get());
        self
    }

    /// Sets the OpenType font weight (e.g. `400`, `600`, `700`).
    pub fn font_weight(mut self, weight: u16) -> Self {
        self.text_attributes.weight = Some(weight);
        self
    }

    /// Sets the font family name for a text element.
    pub fn font_family(mut self, family: impl Into<String>) -> Self {
        self.text_attributes.font_family = Some(family.into());
        self
    }

    /// Sets the logical line height for a text element.
    pub fn line_height(mut self, height: impl Into<crate::Pixels>) -> Self {
        self.text_attributes.line_height = Some(height.into().get());
        self
    }

    /// Enables or disables italic styling for a text element.
    pub fn italic(mut self, italic: bool) -> Self {
        self.text_attributes.italic = italic;
        self
    }

    /// Enables or disables text wrapping within the element width.
    pub fn wrap_text(mut self, wrap: bool) -> Self {
        self.text_attributes.wrap = wrap;
        self
    }

    /// Enables or disables single-line ellipsis truncation within the element width.
    pub fn truncate_text(mut self, truncate: bool) -> Self {
        self.text_attributes.truncate = truncate;
        self
    }

    /// Sets how much extra main-axis space this element receives.
    pub fn flex_grow(mut self, factor: f32) -> Self {
        self.style.flex_grow = factor;
        self
    }

    /// Sets how readily this element shrinks when the main axis overflows.
    pub fn flex_shrink(mut self, factor: f32) -> Self {
        self.style.flex_shrink = factor;
        self
    }
}

impl PartialEq for Element {
    /// Compares element description and measurement handle identity.
    ///
    /// Two elements with equivalent but separately allocated measurements are
    /// not equal. Retained layout uses this comparison to decide whether a
    /// measured leaf must be recomputed.
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.key == other.key
            && self.style == other.style
            && self.text == other.text
            && self.text_attributes == other.text_attributes
            && self.children == other.children
            && match (&self.measurement, &other.measurement) {
                (None, None) => true,
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                _ => false,
            }
    }
}
