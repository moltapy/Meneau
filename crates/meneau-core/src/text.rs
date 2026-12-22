//! Text run descriptions for [`Scene`](crate::Scene) display lists.

use std::ops::Range;
use std::sync::Arc;

use crate::appearance::TextDirection;
use crate::color::Color;
use crate::geometry::{Point, Rect};
use crate::style::QuarterTurn;

/// A styled sub-range within a [`SceneTextRun`].
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyleSpan {
    /// UTF-8 byte range inside the run's text.
    pub range: Range<usize>,
    /// Optional color override for this span.
    pub color: Option<Color>,
    /// Optional OpenType font weight override.
    pub weight: Option<u16>,
    /// Optional italic override.
    pub italic: Option<bool>,
    /// Optional underline override.
    pub underline: Option<bool>,
    /// Optional strikethrough override.
    pub strikethrough: Option<bool>,
    /// Optional highlight background behind this span.
    pub background: Option<Color>,
}

/// Decorations are paint-only and never participate in line breaking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextDecoration {
    /// No additional decoration.
    #[default]
    None,
    /// A squiggly underline.
    Wavy,
}

/// Immutable backend geometry. Implemented by the text engine so core does
/// not depend on the shaper or its font identifiers.
pub trait LayoutGeometry: std::any::Any + Send + Sync + std::fmt::Debug {
    /// Equality for retained scene damage comparisons.
    fn same_layout(&self, other: &dyn LayoutGeometry) -> bool;
    /// Logical advance and line box extent.
    fn size(&self) -> crate::Size;
    /// Hit a point relative to the logical line.
    fn hit(&self, point: Point) -> Option<usize>;
    /// Position the IME caret at a byte boundary.
    fn caret(&self, byte: usize) -> Option<Rect>;
    /// Highlight rectangles in line-local coordinates.
    fn selection(&self, bytes: Range<usize>) -> Vec<Rect>;
}

/// Shared immutable logical line. Scene scaling keeps the logical geometry intact.
#[derive(Clone, Debug)]
pub struct LayoutHandle(Arc<dyn LayoutGeometry>);
impl LayoutHandle {
    /// Stores the geometry once for all consumers.
    pub fn new(layout: impl LayoutGeometry) -> Self {
        Self(Arc::new(layout))
    }
    /// Retrieves the engine's concrete geometry, including its shaped glyphs.
    pub fn geometry<T: LayoutGeometry>(&self) -> Option<&T> {
        (self.0.as_ref() as &dyn std::any::Any).downcast_ref()
    }
}
impl std::ops::Deref for LayoutHandle {
    type Target = dyn LayoutGeometry;
    fn deref(&self) -> &Self::Target {
        self.0.as_ref()
    }
}
impl PartialEq for LayoutHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.same_layout(other.0.as_ref())
    }
}

/// An owned, backend-neutral text run stored inside a [`Scene`](crate::Scene).
///
/// Storing text runs directly in the display list lets text participate in
/// `z_index` stacking order, rounded-corner clipping, opacity groups, and
/// blend modes alongside rectangles, gradients, images, and shadows.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SceneTextRun {
    /// Optional shaped geometry shared with measurement, selection and IME.
    pub layout: Option<LayoutHandle>,
    /// Additional decoration drawn at each visual row.
    pub decoration: TextDecoration,
    /// Content rectangle of the text run in scene coordinates, before
    /// [`SceneTextRun::rotation`] is applied.
    ///
    /// A renderer lays glyphs out inside this box and then rotates them about
    /// [`SceneTextRun::pivot`]. Callers store the box rotated
    /// back around its centre, so that rotating it forward lands exactly on
    /// the element's content rectangle in world space.
    pub bounds: Rect,
    /// UTF-8 text content.
    pub text: Arc<str>,
    /// Text foreground color (straight-alpha sRGB).
    pub color: Color,
    /// Optional font family name (`None` uses the host's UI default).
    pub font_family: Option<String>,
    /// Font size in scene coordinates (logical pixels before render scaling).
    pub font_size: f32,
    /// Line height in scene coordinates (`0.0` lets the host compute default line height).
    pub line_height: f32,
    /// OpenType font weight (e.g. `400` normal, `700` bold).
    pub weight: u16,
    /// Whether the base run is italic.
    pub italic: bool,
    /// Whether the base run is underlined.
    pub underline: bool,
    /// Whether the base run is struck through.
    pub strikethrough: bool,
    /// Additional tracking between glyphs.
    pub letter_spacing: f32,
    /// Whether the run wraps within `bounds.width`.
    pub wrap: bool,
    /// Optional rich-text style overrides for sub-ranges.
    pub spans: Vec<TextStyleSpan>,
    /// Writing direction of the run.
    pub direction: TextDirection,
    /// Quarter-turn rotation applied around `pivot` (or the `bounds` origin
    /// when there is none).
    pub rotation: QuarterTurn,
    /// Optional pivot for quarter-turn rotation, in scene coordinates.
    ///
    /// `None` rotates around the origin of `bounds`. A rotated run without a
    /// pivot therefore leaves its box; callers normally set
    /// the pivot of a rotated run to the centre of its content rectangle.
    pub pivot: Option<Point>,
}

impl SceneTextRun {
    /// Creates a plain, unrotated text run with default typography settings.
    #[must_use]
    pub fn new(bounds: Rect, text: impl Into<Arc<str>>, color: Color) -> Self {
        Self {
            layout: None,
            decoration: TextDecoration::default(),
            bounds,
            text: text.into(),
            color,
            font_family: None,
            font_size: 14.0,
            line_height: 0.0,
            weight: 400,
            italic: false,
            underline: false,
            strikethrough: false,
            letter_spacing: 0.0,
            wrap: false,
            spans: Vec::new(),
            direction: TextDirection::Ltr,
            rotation: QuarterTurn::None,
            pivot: None,
        }
    }

    /// Scales coordinates and font metrics uniformly by `factor`.
    pub fn scale(&self, factor: f32) -> Self {
        Self {
            layout: self.layout.clone(),
            decoration: self.decoration,
            bounds: self.bounds.scale(factor),
            text: Arc::clone(&self.text),
            color: self.color,
            font_family: self.font_family.clone(),
            font_size: self.font_size * factor,
            line_height: self.line_height * factor,
            weight: self.weight,
            italic: self.italic,
            underline: self.underline,
            strikethrough: self.strikethrough,
            letter_spacing: self.letter_spacing * factor,
            wrap: self.wrap,
            spans: self.spans.clone(),
            direction: self.direction,
            rotation: self.rotation,
            pivot: self.pivot.map(|p| p.scale(factor)),
        }
    }
}

/// Measurement attributes of a text layout leaf.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextAttributes {
    /// Optional OpenType font weight (e.g. `400`, `700`).
    pub weight: Option<u16>,
    /// Whether the text is italic.
    pub italic: bool,
    /// Optional font family name.
    pub font_family: Option<String>,
    /// Optional font size in logical pixels.
    pub font_size: Option<f32>,
    /// Optional line height in logical pixels.
    pub line_height: Option<f32>,
    /// Whether text wraps inside its laid-out width.
    pub wrap: bool,
    /// Whether overflowing single-line text truncates with an ellipsis (`…`).
    pub truncate: bool,
}
