//! Immutable 2D vector paths, stroke styles, and cached coverage rasterization.
//!
//! Coordinates are expressed in logical window pixels matching [`Painter`](super::Painter).
//! At paint playback time, vector draws are clipped in logical space, rasterized at
//! the target window's physical DPI scale into straight-alpha sRGB [`ImageData`](meneau_core::ImageData),
//! and cached in a bounded per-window LRU cache with integer-device-pixel translation reuse.

mod builder;
mod cache;
mod raster;

use std::sync::Arc;

use meneau_core::{Point, Rect};

pub use builder::PathBuilder;
pub(crate) use cache::PathRasterCache;
pub(crate) use raster::{RasterRequest, SanitizedStroke, VectorOp, expand_bounds_for_op};

/// Maximum number of normalized commands permitted in a single [`Path`].
pub(crate) const MAX_PATH_COMMANDS: usize = 65_536;

/// Winding rule used to determine the interior of a filled [`Path`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FillRule {
    /// Points with a non-zero signed winding count are inside the shape.
    #[default]
    NonZero,
    /// Points with an odd winding count are inside the shape.
    EvenOdd,
}

/// Cap shape drawn at the open endpoints of a stroked subpath.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LineCap {
    /// Terminates the stroke flush at the subpath endpoint.
    #[default]
    Butt,
    /// Extends a semicircular cap of radius `width / 2` past the endpoint.
    Round,
    /// Extends a rectangular cap of length `width / 2` past the endpoint.
    Square,
}

/// Join shape used to connect consecutive segments of a stroked subpath.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LineJoin {
    /// Extends outer stroke edges to a sharp corner up to [`StrokeStyle::miter_limit`],
    /// falling back to a bevel when exceeded.
    #[default]
    Miter,
    /// Connects outer stroke edges with a circular arc of radius `width / 2`.
    Round,
    /// Connects outer stroke edges with a flat bevel segment.
    Bevel,
}

/// Stroke geometry parameters for [`Painter::stroke_path`](super::Painter::stroke_path)
/// and related stroke helpers.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct StrokeStyle {
    /// Stroke thickness in logical pixels. Non-positive or non-finite widths draw nothing.
    pub width: f32,
    /// Cap shape drawn at open subpath endpoints.
    pub cap: LineCap,
    /// Join shape drawn between connected subpath segments.
    pub join: LineJoin,
    /// Ratio limit before a [`LineJoin::Miter`] corner falls back to a bevel.
    pub miter_limit: f32,
}

impl StrokeStyle {
    /// Creates a stroke style with `width` in logical pixels, [`LineCap::Butt`],
    /// [`LineJoin::Miter`], and a default miter limit of `4.0`.
    pub const fn new(width: f32) -> Self {
        Self {
            width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
        }
    }

    /// Sets the endpoint cap shape.
    pub const fn cap(mut self, cap: LineCap) -> Self {
        self.cap = cap;
        self
    }

    /// Sets the segment join shape.
    pub const fn join(mut self, join: LineJoin) -> Self {
        self.join = join;
        self
    }

    /// Sets the miter limit ratio (values below `1.0` or non-finite are clamped to `1.0` at paint time).
    pub const fn miter_limit(mut self, miter_limit: f32) -> Self {
        self.miter_limit = miter_limit;
        self
    }
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self::new(1.0)
    }
}

impl From<f32> for StrokeStyle {
    fn from(width: f32) -> Self {
        Self::new(width)
    }
}

/// Validation error returned by [`PathBuilder::try_build`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PathError {
    /// A coordinate, dimension, radius, or angle was `NaN` or infinite.
    #[error("path contains a non-finite coordinate or parameter")]
    NonFiniteValue,
    /// A circle or arc was given a negative radius.
    #[error("path arc or circle radius cannot be negative")]
    NegativeRadius,
    /// A contour command was issued without an active subpath or with negative rectangle dimensions.
    #[error("path contains an invalid contour")]
    InvalidContour,
    /// The normalized path exceeded the per-path command budget.
    #[error("path exceeded maximum command count of {limit}")]
    TooManyCommands {
        /// Maximum number of normalized commands permitted in a single [`Path`].
        limit: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PathVerb {
    MoveTo(Point),
    LineTo(Point),
    QuadTo(Point, Point),
    CubicTo(Point, Point, Point),
    Close,
}

#[derive(Debug)]
pub(crate) struct PathInner {
    pub(crate) commands: Box<[PathVerb]>,
    pub(crate) bounds: Option<Rect>,
}

/// An immutable, cheaply cloneable 2D vector path in logical window pixels.
///
/// Build instances with [`Path::builder`] or [`PathBuilder::new`]. Cloning a
/// [`Path`] shares its normalized command buffer through an [`Arc`].
#[derive(Clone, Debug)]
#[must_use]
pub struct Path {
    pub(crate) inner: Arc<PathInner>,
}

impl Path {
    pub(crate) fn from_parts(commands: Box<[PathVerb]>, bounds: Option<Rect>) -> Self {
        Self {
            inner: Arc::new(PathInner { commands, bounds }),
        }
    }

    /// Creates a new [`PathBuilder`].
    pub fn builder() -> PathBuilder {
        PathBuilder::new()
    }

    /// Returns `true` when the path contains no drawable contour commands.
    pub fn is_empty(&self) -> bool {
        self.inner.commands.is_empty()
    }

    /// Returns the tight axis-aligned logical bounding box of all segments and curves,
    /// or `None` when the path is empty.
    pub fn bounds(&self) -> Option<Rect> {
        self.inner.bounds
    }

    pub(crate) fn commands(&self) -> &[PathVerb] {
        &self.inner.commands
    }
}

impl Default for Path {
    fn default() -> Self {
        Self::from_parts(Box::new([]), None)
    }
}

impl PartialEq for Path {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || self.inner.commands == other.inner.commands
    }
}

#[inline]
pub(crate) fn canonical_f32(value: f32) -> f32 {
    if value == 0.0 { 0.0 } else { value }
}

#[inline]
pub(crate) fn canonical_point(point: Point) -> Point {
    Point::new(canonical_f32(point.x), canonical_f32(point.y))
}
