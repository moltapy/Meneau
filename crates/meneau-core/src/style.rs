//! Element style.

use crate::{Color, Edges, Insets, Point, PopupSpec, TextDirection};

/// A drop shadow painted behind an element's background.
///
/// The shadow uses the element's border box and corner radii, offset by
/// [`BoxShadow::offset`] and grown by [`BoxShadow::spread`]. A positive blur
/// softens the outside edge; the shadow is visible through a transparent
/// background, as with CSS `box-shadow`.
///
/// This is a single box shadow, not a list. Inset shadows are not supported.
/// The renderer approximates the soft edge with a distance-field falloff
/// rather than a Gaussian blur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxShadow {
    /// Shadow color, including alpha.
    pub color: Color,
    /// Displacement in logical pixels before the element transform.
    pub offset: Point,
    /// Soft-edge width in logical pixels before the element transform.
    ///
    /// Zero produces a hard-edged shadow. Negative or non-finite values are
    /// treated as zero.
    pub blur: f32,
    /// Expansion of the shadow rectangle before blur in logical pixels.
    ///
    /// Negative values shrink the shadow; non-finite values are treated as
    /// zero.
    pub spread: f32,
}

impl BoxShadow {
    /// Creates a shadow.
    pub const fn new(color: Color, offset: Point, blur: f32, spread: f32) -> Self {
        Self {
            color,
            offset,
            blur,
            spread,
        }
    }

    /// Returns whether the shadow can contribute any pixels.
    pub fn is_visible(&self) -> bool {
        self.color.a > 0
    }

    /// Returns the effective blur, with invalid values collapsed to zero.
    pub fn effective_blur(&self) -> f32 {
        if self.blur.is_finite() {
            self.blur.max(0.0)
        } else {
            0.0
        }
    }

    /// Returns the effective spread, with invalid values collapsed to zero.
    pub fn effective_spread(&self) -> f32 {
        if self.spread.is_finite() {
            self.spread
        } else {
            0.0
        }
    }
}

/// A size or offset contributed by an element's style.
///
/// Lengths are resolved against a containing block during layout. Percentage
/// values are fractions: `Length::percent(0.5)` means 50%.
///
/// Negative, NaN, and infinite pixel values are treated as zero. Percentages
/// resolve against a non-negative reference; non-finite percentages and
/// results are also treated as zero.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub enum Length {
    /// Derive the value from content or from the default for the property.
    #[default]
    Auto,
    /// A fixed value in logical pixels.
    Px(f32),
    /// A fraction of the containing block.
    Percent(f32),
}

impl Length {
    /// The automatic value.
    pub const AUTO: Self = Self::Auto;

    /// A fixed length in logical pixels.
    pub const fn px(value: f32) -> Self {
        Self::Px(value)
    }

    /// A percentage of the containing block, expressed as a fraction.
    pub const fn percent(fraction: f32) -> Self {
        Self::Percent(fraction)
    }

    /// Returns `true` for [`Length::Auto`].
    pub const fn is_auto(self) -> bool {
        matches!(self, Self::Auto)
    }

    /// Resolves this length against `reference`, or returns `None` when auto.
    ///
    /// Invalid numeric values resolve to zero rather than propagating NaN or
    /// infinity into Taffy.
    pub fn resolve(self, reference: f32) -> Option<f32> {
        match self {
            Self::Auto => None,
            Self::Px(value) => Some(non_negative(value)),
            Self::Percent(fraction) => Some(non_negative(
                non_negative(reference) * non_negative(fraction),
            )),
        }
    }
}

impl PartialEq for Length {
    /// Compares the value two lengths resolve to.
    ///
    /// Layout resolves a length against its containing block and treats every
    /// invalid value as zero, so `Px(NaN)`, `Px(-4.0)`, and `Px(0.0)` all
    /// lay out identically. Comparing the resolved meaning instead of the raw
    /// bits keeps a style that carries a `NaN` length from invalidating a
    /// cached layout on every frame: `NaN != NaN` would report a change that
    /// never happened.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Auto, Self::Auto) => true,
            (Self::Px(left), Self::Px(right)) => non_negative(*left) == non_negative(*right),
            (Self::Percent(left), Self::Percent(right)) => {
                non_negative(*left) == non_negative(*right)
            }
            _ => false,
        }
    }
}

fn non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

impl From<f32> for Length {
    fn from(value: f32) -> Self {
        Self::px(value)
    }
}

/// Cross-axis alignment for children of a flex or grid container.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AlignItems {
    /// Stretch children to fill the cross axis.
    #[default]
    Stretch,
    /// Align children to the start of the cross axis.
    Start,
    /// Center children on the cross axis.
    Center,
    /// Align children to the end of the cross axis.
    End,
    /// Align children by their first baseline.
    Baseline,
}

/// Per-element override for a parent's [`AlignItems`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AlignSelf {
    /// Inherit the parent's alignment.
    #[default]
    Auto,
    /// Stretch to fill the cross axis.
    Stretch,
    /// Align to the start of the cross axis.
    Start,
    /// Center on the cross axis.
    Center,
    /// Align to the end of the cross axis.
    End,
    /// Align by the first baseline.
    Baseline,
}

/// Distribution of children along a flex container's main axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum JustifyContent {
    /// Pack children at the start.
    #[default]
    Start,
    /// Center the children.
    Center,
    /// Pack children at the end.
    End,
    /// Distribute free space between children.
    SpaceBetween,
    /// Distribute free space around each child.
    SpaceAround,
    /// Distribute free space evenly, including the edges.
    SpaceEvenly,
}

/// Distribution of flex lines or grid tracks on the cross axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AlignContent {
    /// Pack lines at the start.
    Start,
    /// Center the lines.
    Center,
    /// Pack lines at the end.
    End,
    /// Stretch lines to fill the cross axis.
    #[default]
    Stretch,
    /// Distribute free space between lines.
    SpaceBetween,
    /// Distribute free space around each line.
    SpaceAround,
    /// Distribute free space evenly, including the edges.
    SpaceEvenly,
}

/// Inline-axis alignment for grid items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum JustifyItems {
    /// Stretch items to fill their grid area.
    #[default]
    Stretch,
    /// Align items to the start of their grid area.
    Start,
    /// Center items in their grid area.
    Center,
    /// Align items to the end of their grid area.
    End,
}

/// Whether flex children stay on one line or wrap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FlexWrap {
    /// Keep children on one line, shrinking them to fit.
    #[default]
    NoWrap,
    /// Wrap children onto additional lines.
    Wrap,
    /// Wrap onto additional lines in reverse cross-axis order.
    WrapReverse,
}

/// A sizing function for one explicit or implicit grid track.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum GridTrack {
    /// Size the track to fit its content.
    #[default]
    Auto,
    /// A fixed size in logical pixels.
    Px(f32),
    /// A fraction of the grid container's content box.
    Percent(f32),
    /// A share of the remaining free space.
    Fr(f32),
    /// The smallest size that fits the track's content.
    MinContent,
    /// The largest size that fits the track's content.
    MaxContent,
}

impl GridTrack {
    /// A fixed track in logical pixels.
    pub const fn px(value: f32) -> Self {
        Self::Px(value)
    }

    /// A percentage track, expressed as a fraction of the container.
    pub const fn percent(fraction: f32) -> Self {
        Self::Percent(fraction)
    }

    /// A fractional track.
    pub const fn fr(fraction: f32) -> Self {
        Self::Fr(fraction)
    }
}

/// One end of a grid item's placement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GridPlacement {
    /// Let the auto-placement algorithm choose the position.
    #[default]
    Auto,
    /// Start at a one-based grid line. Negative values count from the end;
    /// zero is treated as [`GridPlacement::Auto`].
    Line(i16),
    /// Span this many tracks. Zero is treated as one.
    Span(u16),
}

impl GridPlacement {
    /// A one-based grid line.
    pub const fn line(index: i16) -> Self {
        Self::Line(index)
    }

    /// A span of `tracks` tracks.
    pub const fn span(tracks: u16) -> Self {
        Self::Span(tracks)
    }
}

/// Start and end placement for one grid axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GridLine {
    /// Start line or span.
    pub start: GridPlacement,
    /// End line or span.
    pub end: GridPlacement,
}

impl GridLine {
    /// Automatic placement on this axis.
    pub const AUTO: Self = Self {
        start: GridPlacement::Auto,
        end: GridPlacement::Auto,
    };

    /// Creates a placement from its two ends.
    pub const fn new(start: GridPlacement, end: GridPlacement) -> Self {
        Self { start, end }
    }

    /// Start at a one-based grid line and span one track.
    pub const fn at(index: i16) -> Self {
        Self::new(GridPlacement::Line(index), GridPlacement::Auto)
    }

    /// Start at the next automatic position and span `tracks` tracks.
    pub const fn span(tracks: u16) -> Self {
        Self::new(GridPlacement::Auto, GridPlacement::Span(tracks))
    }
}

impl From<i16> for GridLine {
    fn from(index: i16) -> Self {
        Self::at(index)
    }
}

impl From<GridPlacement> for GridLine {
    fn from(start: GridPlacement) -> Self {
        Self::new(start, GridPlacement::Auto)
    }
}

/// Direction in which auto-placement fills grid cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GridAutoFlow {
    /// Fill each row before moving to the next.
    #[default]
    Row,
    /// Fill each column before moving to the next.
    Column,
    /// Fill rows densely, backfilling gaps.
    RowDense,
    /// Fill columns densely, backfilling gaps.
    ColumnDense,
}

/// How an element participates in its parent's layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Position {
    /// Participates in normal flow.
    ///
    /// Insets shift the element without moving its siblings, matching CSS
    /// relative positioning.
    #[default]
    Relative,
    /// Removed from flow and positioned against its containing block.
    ///
    /// The containing block is the parent's padding box. Use [`Insets`] to
    /// anchor the element. An absolutely positioned element does not add to
    /// its parent's intrinsic size.
    Absolute,
}

/// A clockwise rotation in exact quarter-turn steps.
///
/// Quarter turns keep every transformed rectangle axis-aligned. Rectangles,
/// clips, hit regions, accessibility bounds, and damage therefore remain exact
/// without a general polygon or transformed-clip path. The type deliberately
/// does not accept arbitrary angles; those would require rotated clipping and
/// transformed glyph geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[must_use]
pub enum QuarterTurn {
    /// No rotation.
    #[default]
    None,
    /// 90 degrees clockwise.
    Clockwise90,
    /// 180 degrees clockwise.
    Clockwise180,
    /// 270 degrees clockwise, equivalently 90 degrees counter-clockwise.
    Clockwise270,
}

impl QuarterTurn {
    /// Returns the number of clockwise quarter turns as `0..=3`.
    pub const fn turns(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Clockwise90 => 1,
            Self::Clockwise180 => 2,
            Self::Clockwise270 => 3,
        }
    }

    /// Returns a rotation by `clockwise_turns` additional quarter turns.
    ///
    /// Values are taken modulo four.
    pub const fn rotated(self, clockwise_turns: u8) -> Self {
        Self::from_turns(self.turns().wrapping_add(clockwise_turns) % 4)
    }

    /// Returns `true` for 90- and 270-degree rotations, which swap the axes.
    pub const fn swaps_axes(self) -> bool {
        self.turns() % 2 == 1
    }

    /// Rotates a point clockwise around the origin.
    ///
    /// Coordinates use Meneau's y-down screen space, so positive quarter turns
    /// rotate clockwise as seen by the user.
    pub const fn apply(self, point: Point) -> Point {
        match self {
            Self::None => point,
            Self::Clockwise90 => Point::new(-point.y, point.x),
            Self::Clockwise180 => Point::new(-point.x, -point.y),
            Self::Clockwise270 => Point::new(point.y, -point.x),
        }
    }

    const fn from_turns(turns: u8) -> Self {
        match turns % 4 {
            0 => Self::None,
            1 => Self::Clockwise90,
            2 => Self::Clockwise180,
            _ => Self::Clockwise270,
        }
    }
}

/// The point a post-layout transform scales and rotates around.
///
/// Coordinates are fractions of the element's border box: `(0, 0)` is the
/// top-left corner, `(0.5, 0.5)` is the center, and `(1, 1)` is the
/// bottom-right corner. Values outside `[0, 1]` are allowed and place the
/// origin outside the element. Non-finite components behave as zero.
///
/// The origin affects [`Style::scale`] and [`Style::rotation`]. Translation is
/// independent of the origin.
#[derive(Clone, Copy, Debug)]
pub struct TransformOrigin {
    /// Horizontal fraction of the border box.
    pub x: f32,
    /// Vertical fraction of the border box.
    pub y: f32,
}

impl PartialEq for TransformOrigin {
    /// Compares the origin the style actually applies.
    ///
    /// A non-finite component behaves as zero when the transform is applied
    /// (non-finite components are sanitized to zero during layout), so two origins that
    /// apply the same transform compare equal. Comparing the raw bits would
    /// report a change on every frame for an origin that holds a `NaN`.
    fn eq(&self, other: &Self) -> bool {
        finite_or_zero(self.x) == finite_or_zero(other.x)
            && finite_or_zero(self.y) == finite_or_zero(other.y)
    }
}

impl TransformOrigin {
    /// The top-left corner, which preserves the pre-origin scale behavior.
    pub const TOP_LEFT: Self = Self { x: 0.0, y: 0.0 };

    /// The center of the border box.
    pub const CENTER: Self = Self { x: 0.5, y: 0.5 };

    /// Creates an origin from border-box fractions.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

impl Default for TransformOrigin {
    fn default() -> Self {
        Self::TOP_LEFT
    }
}

/// One color stop in a [`LinearGradient`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// Position along the gradient axis, clamped to `0.0..=1.0`.
    pub offset: f32,
    /// Color at this position, including alpha.
    pub color: Color,
}

/// A multi-stop linear gradient in element-local border-box fractions.
///
/// As an element style, `start` and `end` are fractions of the border box, not
/// pixels: `(0.0, 0.0)` is the top-left corner and `(1.0, 1.0)` the
/// bottom-right. Values outside `0.0..=1.0` extend the axis.
/// [`Scene::push_gradient`](crate::Scene::push_gradient) maps those fractions
/// into its rectangle and interns the result, so
/// [`Scene::gradient`](crate::Scene::gradient) returns scene-pixel endpoints.
/// Stops are sorted by offset at paint time; the first and last colors extend
/// to the ends of the axis. Duplicate offsets produce hard transitions.
/// Transparent stops are allowed.
///
/// The gradient follows the element's border radius, negative scale mirroring,
/// and quarter-turn rotation. Arbitrary rotation and radial/conic gradients are
/// not supported. This is a paint-only style: changing it does not invalidate
/// retained layout.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct LinearGradient {
    start: Point,
    end: Point,
    stops: Vec<GradientStop>,
}

impl LinearGradient {
    /// Creates a gradient axis from `start` to `end` with no stops.
    ///
    /// In an element style both points are border-box fractions. Add stops
    /// with [`LinearGradient::with_stop`] or
    /// [`LinearGradient::with_stops`]. A gradient with no visible stop paints
    /// nothing.
    pub fn new(start: Point, end: Point) -> Self {
        Self {
            start,
            end,
            stops: Vec::new(),
        }
    }

    /// Returns the axis start point.
    ///
    /// In an element style this is a border-box fraction; a gradient resolved
    /// by [`Scene::gradient`](crate::Scene::gradient) stores scene pixels.
    pub const fn start(&self) -> Point {
        self.start
    }

    /// Returns the axis end point.
    ///
    /// In an element style this is a border-box fraction; a gradient resolved
    /// by [`Scene::gradient`](crate::Scene::gradient) stores scene pixels.
    pub const fn end(&self) -> Point {
        self.end
    }

    /// Returns the configured stops in insertion order.
    ///
    /// Painting sorts and clamps them without modifying this value.
    pub fn stops(&self) -> &[GradientStop] {
        &self.stops
    }

    /// Appends one stop.
    pub fn with_stop(mut self, offset: f32, color: Color) -> Self {
        self.stops.push(GradientStop { offset, color });
        self
    }

    /// Appends several stops.
    pub fn with_stops(mut self, stops: impl IntoIterator<Item = GradientStop>) -> Self {
        self.stops.extend(stops);
        self
    }

    /// Returns whether any finite stop has non-zero alpha.
    pub fn is_visible(&self) -> bool {
        self.stops
            .iter()
            .any(|stop| stop.offset.is_finite() && stop.color.a != 0)
    }

    /// Returns a copy with resolved scene-space endpoints.
    pub(crate) fn with_endpoints(&self, start: Point, end: Point) -> Self {
        Self {
            start,
            end,
            stops: self.stops.clone(),
        }
    }

    /// Sorts, clamps, and extends stops into a renderer-ready gradient.
    pub(crate) fn normalized(&self) -> Self {
        Self {
            start: finite_point(self.start),
            end: finite_point(self.end),
            stops: normalized_stops(&self.stops),
        }
    }
}

/// A multi-stop radial gradient in element-local border-box fractions.
///
/// The center is a border-box fraction and the radius is a fraction of the
/// border box on each axis, so a center of `(0.5, 0.5)` with a radius of
/// `(0.5, 0.5)` reaches the middle of every side. The gradient starts at
/// the center and reaches its last stop at the radius; everything beyond the
/// radius keeps that last color.
///
/// In an element style the center and the radius are fractions, not pixels.
/// A gradient resolved by [`Scene::gradient`](crate::Scene::gradient)
/// stores scene pixels for both.
///
/// The gradient follows the element's border radius, negative scale
/// mirroring, and quarter-turn rotation. This is a paint-only style:
/// changing it does not invalidate retained layout.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct RadialGradient {
    center: Point,
    radius: Point,
    stops: Vec<GradientStop>,
}

impl RadialGradient {
    /// Creates a radial gradient around `center` with the given radius.
    ///
    /// In an element style both are border-box fractions. Add stops with
    /// [`RadialGradient::with_stop`] or
    /// [`RadialGradient::with_stops`]. A gradient with no visible stop
    /// paints nothing.
    pub fn new(center: Point, radius: Point) -> Self {
        Self {
            center,
            radius,
            stops: Vec::new(),
        }
    }

    /// Returns the gradient center.
    ///
    /// In an element style this is a border-box fraction; a gradient resolved
    /// by [`Scene::gradient`](crate::Scene::gradient) stores scene pixels.
    pub const fn center(&self) -> Point {
        self.center
    }

    /// Returns the gradient radius on each axis.
    ///
    /// In an element style these are border-box fractions; a gradient resolved
    /// by [`Scene::gradient`](crate::Scene::gradient) stores scene pixels.
    pub const fn radius(&self) -> Point {
        self.radius
    }

    /// Returns the configured stops in insertion order.
    ///
    /// Painting sorts and clamps them without modifying this value.
    pub fn stops(&self) -> &[GradientStop] {
        &self.stops
    }

    /// Appends one stop.
    pub fn with_stop(mut self, offset: f32, color: Color) -> Self {
        self.stops.push(GradientStop { offset, color });
        self
    }

    /// Appends several stops.
    pub fn with_stops(mut self, stops: impl IntoIterator<Item = GradientStop>) -> Self {
        self.stops.extend(stops);
        self
    }

    /// Returns whether any finite stop has non-zero alpha.
    pub fn is_visible(&self) -> bool {
        self.stops
            .iter()
            .any(|stop| stop.offset.is_finite() && stop.color.a != 0)
    }

    /// Returns a copy with a resolved scene-space center and radius.
    pub(crate) fn with_center_and_radius(&self, center: Point, radius: Point) -> Self {
        Self {
            center,
            radius,
            stops: self.stops.clone(),
        }
    }

    /// Sorts, clamps, and extends stops into a renderer-ready gradient.
    pub(crate) fn normalized(&self) -> Self {
        Self {
            center: finite_point(self.center),
            radius: finite_radius(self.radius),
            stops: normalized_stops(&self.stops),
        }
    }
}

/// A multi-stop conic gradient in element-local border-box fractions.
///
/// The gradient sweeps clockwise around `center`, starting at
/// `start_angle`. The angle is measured in degrees clockwise from the top
/// of the element, so `0.0` starts at twelve o'clock and `90.0` at three
/// o'clock. The last stop ends where the sweep comes back to its start.
///
/// In an element style the center is a border-box fraction. A gradient
/// resolved by [`Scene::gradient`](crate::Scene::gradient) stores scene
/// pixels for the center.
///
/// The gradient follows the element's border radius, negative scale
/// mirroring, and quarter-turn rotation. This is a paint-only style:
/// changing it does not invalidate retained layout.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct ConicGradient {
    center: Point,
    start_angle: f32,
    stops: Vec<GradientStop>,
}

impl ConicGradient {
    /// Creates a conic gradient around `center` that starts at
    /// `start_angle`.
    ///
    /// The angle is measured in degrees clockwise from the top of the
    /// element. In an element style the center is a border-box fraction. Add
    /// stops with [`ConicGradient::with_stop`] or
    /// [`ConicGradient::with_stops`]. A gradient with no visible stop
    /// paints nothing.
    pub fn new(center: Point, start_angle: f32) -> Self {
        Self {
            center,
            start_angle,
            stops: Vec::new(),
        }
    }

    /// Returns the gradient center.
    ///
    /// In an element style this is a border-box fraction; a gradient resolved
    /// by [`Scene::gradient`](crate::Scene::gradient) stores scene pixels.
    pub const fn center(&self) -> Point {
        self.center
    }

    /// Returns the angle the sweep starts at, in degrees clockwise from the
    /// top of the element.
    pub const fn start_angle(&self) -> f32 {
        self.start_angle
    }

    /// Returns the configured stops in insertion order.
    ///
    /// Painting sorts and clamps them without modifying this value.
    pub fn stops(&self) -> &[GradientStop] {
        &self.stops
    }

    /// Appends one stop.
    pub fn with_stop(mut self, offset: f32, color: Color) -> Self {
        self.stops.push(GradientStop { offset, color });
        self
    }

    /// Appends several stops.
    pub fn with_stops(mut self, stops: impl IntoIterator<Item = GradientStop>) -> Self {
        self.stops.extend(stops);
        self
    }

    /// Returns whether any finite stop has non-zero alpha.
    pub fn is_visible(&self) -> bool {
        self.stops
            .iter()
            .any(|stop| stop.offset.is_finite() && stop.color.a != 0)
    }

    /// Returns a copy with a resolved scene-space center and start angle.
    pub(crate) fn with_center_and_angle(&self, center: Point, start_angle: f32) -> Self {
        Self {
            center,
            start_angle,
            stops: self.stops.clone(),
        }
    }

    /// Sorts, clamps, and extends stops into a renderer-ready gradient.
    pub(crate) fn normalized(&self) -> Self {
        Self {
            center: finite_point(self.center),
            start_angle: if self.start_angle.is_finite() {
                self.start_angle
            } else {
                0.0
            },
            stops: normalized_stops(&self.stops),
        }
    }
}

/// A gradient painted into an element's box.
///
/// The variants differ in how the gradient is laid out and share one stop
/// model. A gradient is a paint-only style: changing it does not invalidate
/// retained layout.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Gradient {
    /// A gradient along a straight axis.
    Linear(LinearGradient),
    /// A gradient that spreads out from a center.
    Radial(RadialGradient),
    /// A gradient that sweeps around a center.
    Conic(ConicGradient),
}

impl Gradient {
    /// Returns the configured stops in insertion order.
    ///
    /// Painting sorts and clamps them without modifying this value.
    pub fn stops(&self) -> &[GradientStop] {
        match self {
            Self::Linear(gradient) => gradient.stops(),
            Self::Radial(gradient) => gradient.stops(),
            Self::Conic(gradient) => gradient.stops(),
        }
    }

    /// Returns whether any finite stop has non-zero alpha.
    pub fn is_visible(&self) -> bool {
        match self {
            Self::Linear(gradient) => gradient.is_visible(),
            Self::Radial(gradient) => gradient.is_visible(),
            Self::Conic(gradient) => gradient.is_visible(),
        }
    }

    /// Sorts, clamps, and extends stops into a renderer-ready gradient.
    pub(crate) fn normalized(&self) -> Self {
        match self {
            Self::Linear(gradient) => Self::Linear(gradient.normalized()),
            Self::Radial(gradient) => Self::Radial(gradient.normalized()),
            Self::Conic(gradient) => Self::Conic(gradient.normalized()),
        }
    }
}

/// A value that can be used as the gradient of an element.
///
impl From<LinearGradient> for Gradient {
    fn from(gradient: LinearGradient) -> Self {
        Self::Linear(gradient)
    }
}

impl From<RadialGradient> for Gradient {
    fn from(gradient: RadialGradient) -> Self {
        Self::Radial(gradient)
    }
}

impl From<ConicGradient> for Gradient {
    fn from(gradient: ConicGradient) -> Self {
        Self::Conic(gradient)
    }
}

/// How an element's own box combines with the content painted below it.
///
/// The mode applies to the element's background fill, its gradient, its image,
/// and the text runs it paints through the scene. The border and the shadow
/// are painted outside the blend.
///
/// Multiply, darken and lighten composite the isolated scope against its
/// backdrop with W3C source-over. Transparent backdrops preserve the source.
/// Normal, screen and additive blending operate directly on each fill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlendMode {
    /// Paints the element over the content below it.
    #[default]
    Normal,
    /// Multiplies the element with the content below it.
    Multiply,
    /// Brightens the content below it where the element is bright.
    Screen,
    /// Keeps the darker of the element and the content below it.
    Darken,
    /// Keeps the lighter of the element and the content below it.
    Lighten,
    /// Adds the element to the content below it.
    PlusLighter,
}

fn finite_point(point: Point) -> Point {
    Point::new(
        if point.x.is_finite() { point.x } else { 0.0 },
        if point.y.is_finite() { point.y } else { 0.0 },
    )
}

fn finite_radius(radius: Point) -> Point {
    Point::new(
        if radius.x.is_finite() {
            radius.x.max(0.0)
        } else {
            0.0
        },
        if radius.y.is_finite() {
            radius.y.max(0.0)
        } else {
            0.0
        },
    )
}

/// Sorts, clamps, and extends stops into a renderer-ready stop list.
///
/// Stops with a non-finite offset are dropped, the rest are clamped to
/// `0.0..=1.0` and sorted. The first and last colors extend to the ends of
/// the gradient, and duplicate offsets produce hard transitions.
fn normalized_stops(stops: &[GradientStop]) -> Vec<GradientStop> {
    let mut stops: Vec<GradientStop> = stops
        .iter()
        .filter(|stop| stop.offset.is_finite())
        .map(|stop| GradientStop {
            offset: stop.offset.clamp(0.0, 1.0),
            color: stop.color,
        })
        .collect();
    stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    if let Some(first) = stops.first().copied()
        && first.offset > 0.0
    {
        stops.insert(
            0,
            GradientStop {
                offset: 0.0,
                ..first
            },
        );
    }
    if let Some(last) = stops.last().copied()
        && last.offset < 1.0
    {
        stops.push(GradientStop {
            offset: 1.0,
            ..last
        });
    }
    stops
}

/// Layout and transform style for an [`Element`](crate::Element).
///
/// `width` and `height` use border-box sizing: padding is included in the
/// specified size. When either field is [`Length::Auto`], the size is derived
/// from the element's content.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct Style {
    /// Border-box width, or [`Length::Auto`] to derive it from content.
    pub width: Length,
    /// Border-box height, or [`Length::Auto`] to derive it from content.
    pub height: Length,
    /// Lower bound for the border-box width.
    pub min_width: Length,
    /// Lower bound for the border-box height.
    pub min_height: Length,
    /// Upper bound for the border-box width.
    pub max_width: Length,
    /// Upper bound for the border-box height.
    pub max_height: Length,
    /// Preferred width divided by height.
    ///
    /// The ratio participates only when one axis is definite and the other is
    /// [`Length::Auto`]. Non-positive or non-finite values are ignored.
    pub aspect_ratio: Option<f32>,
    /// Flow or absolute positioning.
    pub position: Position,
    /// Offsets used by positioned elements.
    pub inset: Insets,
    /// The direction inline content advances in.
    pub direction: Option<TextDirection>,
    /// Whether the element mirrors its own content in a right-to-left context.
    pub mirror_in_rtl: bool,
    /// Post-layout translation applied to this element and its descendants.
    pub translate: Point,
    /// Post-layout anchored placement for a popup.
    pub popup: Option<PopupSpec>,
    /// Post-layout scale applied around [`Style::transform_origin`].
    pub scale: Point,
    /// Post-layout clockwise rotation in exact quarter-turn steps.
    pub rotation: QuarterTurn,
    /// The point [`Style::scale`] and [`Style::rotation`] are anchored at, as
    /// border-box fractions.
    pub transform_origin: TransformOrigin,
    /// Stacking order hint for sibling sorting in the UI runtime.
    pub z_index: i32,
    /// Space between the border and the content.
    pub padding: Edges,
    /// Space between children in a row or column.
    pub gap: f32,
    /// Cross-axis alignment for children.
    pub align_items: AlignItems,
    /// Overrides the parent's cross-axis alignment for this element.
    pub align_self: AlignSelf,
    /// Inline-axis alignment for grid children.
    pub justify_items: JustifyItems,
    /// Overrides the parent's inline-axis grid alignment for this element.
    pub justify_self: AlignSelf,
    /// Distribution of flex lines or grid tracks on the cross axis.
    pub align_content: AlignContent,
    /// Distribution of flex children along the main axis.
    pub justify_content: JustifyContent,
    /// Whether flex children stay on one line or wrap.
    pub flex_wrap: FlexWrap,
    /// Explicit grid column tracks.
    pub grid_template_columns: Vec<GridTrack>,
    /// Explicit grid row tracks.
    pub grid_template_rows: Vec<GridTrack>,
    /// Sizing for implicitly created grid columns.
    pub grid_auto_columns: Vec<GridTrack>,
    /// Sizing for implicitly created grid rows.
    pub grid_auto_rows: Vec<GridTrack>,
    /// Direction in which auto-placement fills grid cells.
    pub grid_auto_flow: GridAutoFlow,
    /// Column placement for this element as a grid item.
    pub grid_column: GridLine,
    /// Row placement for this element as a grid item.
    pub grid_row: GridLine,
    /// Share of extra main-axis space this element receives.
    pub flex_grow: f32,
    /// Rate at which this element shrinks when the flex line overflows the
    /// main axis.
    pub flex_shrink: f32,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            width: Length::Auto,
            height: Length::Auto,
            min_width: Length::Auto,
            min_height: Length::Auto,
            max_width: Length::Auto,
            max_height: Length::Auto,
            aspect_ratio: None,
            position: Position::Relative,
            inset: Insets::AUTO,
            direction: None,
            mirror_in_rtl: false,
            translate: Point::ZERO,
            popup: None,
            scale: Point::splat(1.0),
            rotation: QuarterTurn::None,
            transform_origin: TransformOrigin::TOP_LEFT,
            z_index: 0,
            padding: Edges::ZERO,
            gap: 0.0,
            align_items: AlignItems::Stretch,
            align_self: AlignSelf::Auto,
            justify_items: JustifyItems::Stretch,
            justify_self: AlignSelf::Auto,
            align_content: AlignContent::Stretch,
            justify_content: JustifyContent::Start,
            flex_wrap: FlexWrap::NoWrap,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_auto_columns: Vec::new(),
            grid_auto_rows: Vec::new(),
            grid_auto_flow: GridAutoFlow::Row,
            grid_column: GridLine::AUTO,
            grid_row: GridLine::AUTO,
            flex_grow: 0.0,
            flex_shrink: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarter_turns_compose_and_rotate_clockwise_in_screen_space() {
        assert_eq!(QuarterTurn::default(), QuarterTurn::None);
        assert_eq!(
            QuarterTurn::Clockwise270.rotated(2),
            QuarterTurn::Clockwise90
        );
        assert_eq!(
            QuarterTurn::Clockwise90.apply(Point::new(1.0, 0.0)),
            Point::new(0.0, 1.0)
        );
        assert_eq!(
            QuarterTurn::Clockwise180.apply(Point::new(2.0, 3.0)),
            Point::new(-2.0, -3.0)
        );
        assert_eq!(
            QuarterTurn::Clockwise270.apply(Point::new(0.0, 1.0)),
            Point::new(1.0, 0.0)
        );
        assert!(QuarterTurn::Clockwise90.swaps_axes());
        assert!(!QuarterTurn::Clockwise180.swaps_axes());
    }
}
