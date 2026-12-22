//! Geometry primitives.

/// A two-dimensional size in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[must_use]
pub struct Size {
    /// Width in logical pixels.
    pub width: f32,
    /// Height in logical pixels.
    pub height: f32,
}

impl Size {
    /// The zero size.
    pub const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
    };

    /// Creates a size from width and height.
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    /// Scales width and height uniformly by `factor`.
    pub fn scale(self, factor: f32) -> Self {
        Self {
            width: self.width * factor,
            height: self.height * factor,
        }
    }
}

/// A point in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[must_use]
pub struct Point {
    /// Horizontal coordinate.
    pub x: f32,
    /// Vertical coordinate.
    pub y: f32,
}

impl Point {
    /// The origin.
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    /// Creates a point from its coordinates.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Creates a point with the same value on both axes.
    pub const fn splat(value: f32) -> Self {
        Self { x: value, y: value }
    }

    /// Scales both coordinates uniformly by `factor`.
    pub fn scale(self, factor: f32) -> Self {
        Self {
            x: self.x * factor,
            y: self.y * factor,
        }
    }
}

/// Insets around a rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[must_use]
pub struct Edges {
    /// Top inset.
    pub top: f32,
    /// Right inset.
    pub right: f32,
    /// Bottom inset.
    pub bottom: f32,
    /// Left inset.
    pub left: f32,
}

impl Edges {
    /// No inset.
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    /// The same inset on all four sides.
    pub const fn all(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    /// Horizontal and vertical insets.
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }

    /// Creates insets from each side.
    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    /// Total horizontal inset.
    pub fn horizontal(self) -> f32 {
        self.left + self.right
    }

    /// Total vertical inset.
    pub fn vertical(self) -> f32 {
        self.top + self.bottom
    }

    /// Scales all four sides uniformly by `factor`.
    pub fn scale(self, factor: f32) -> Self {
        Self {
            top: self.top * factor,
            right: self.right * factor,
            bottom: self.bottom * factor,
            left: self.left * factor,
        }
    }

    /// Returns `true` when all four sides are zero or non-positive.
    pub fn is_zero(self) -> bool {
        let zero = |v: f32| !v.is_finite() || v <= 0.0;
        zero(self.top) && zero(self.right) && zero(self.bottom) && zero(self.left)
    }

    /// Returns `[top, right, bottom, left]` with negative/non-finite entries clamped to zero.
    pub fn sanitized_array(self) -> [f32; 4] {
        let clean = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        [
            clean(self.top),
            clean(self.right),
            clean(self.bottom),
            clean(self.left),
        ]
    }
}

impl From<f32> for Edges {
    fn from(value: f32) -> Self {
        Self::all(value)
    }
}

/// Per-side offsets for a positioned element.
///
/// Each side is a [`Length`](crate::Length): automatic, a pixel value, or a
/// percentage of the containing block's corresponding size. Automatic sides
/// place the element according to its fixed size and the sides that are set.
/// This mirrors CSS `top`/`right`/`bottom`/`left`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    /// Distance from the containing block's top edge.
    pub top: crate::Length,
    /// Distance from the containing block's right edge.
    pub right: crate::Length,
    /// Distance from the containing block's bottom edge.
    pub bottom: crate::Length,
    /// Distance from the containing block's left edge.
    pub left: crate::Length,
}

impl Insets {
    /// All sides automatic.
    pub const AUTO: Self = Self {
        top: crate::Length::Auto,
        right: crate::Length::Auto,
        bottom: crate::Length::Auto,
        left: crate::Length::Auto,
    };

    /// The same fixed inset on all four sides.
    pub const fn all(value: f32) -> Self {
        Self {
            top: crate::Length::Px(value),
            right: crate::Length::Px(value),
            bottom: crate::Length::Px(value),
            left: crate::Length::Px(value),
        }
    }

    /// Creates pixel or automatic insets from each side.
    ///
    /// `Some` values are pixel lengths; `None` is automatic. Use
    /// [`Insets::lengths`] for percentages.
    pub const fn new(
        top: Option<f32>,
        right: Option<f32>,
        bottom: Option<f32>,
        left: Option<f32>,
    ) -> Self {
        Self {
            top: match top {
                Some(value) => crate::Length::Px(value),
                None => crate::Length::Auto,
            },
            right: match right {
                Some(value) => crate::Length::Px(value),
                None => crate::Length::Auto,
            },
            bottom: match bottom {
                Some(value) => crate::Length::Px(value),
                None => crate::Length::Auto,
            },
            left: match left {
                Some(value) => crate::Length::Px(value),
                None => crate::Length::Auto,
            },
        }
    }

    /// Creates insets from arbitrary lengths.
    pub const fn lengths(
        top: crate::Length,
        right: crate::Length,
        bottom: crate::Length,
        left: crate::Length,
    ) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    /// Creates percentage insets, expressed as fractions of the containing
    /// block. For example, `Insets::percent(0.0, 0.0, 0.0, 0.5)` anchors the
    /// left edge at 50%.
    pub const fn percent(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top: crate::Length::Percent(top),
            right: crate::Length::Percent(right),
            bottom: crate::Length::Percent(bottom),
            left: crate::Length::Percent(left),
        }
    }
}

impl From<f32> for Insets {
    fn from(value: f32) -> Self {
        Self::all(value)
    }
}

impl From<Edges> for Insets {
    fn from(edges: Edges) -> Self {
        Self {
            top: crate::Length::Px(edges.top),
            right: crate::Length::Px(edges.right),
            bottom: crate::Length::Px(edges.bottom),
            left: crate::Length::Px(edges.left),
        }
    }
}

/// An axis-aligned rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[must_use]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

impl Rect {
    /// The zero rectangle.
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    /// Creates a rectangle from its origin and size.
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// The right edge.
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    /// Scales origin and size uniformly by `factor`.
    pub fn scale(self, factor: f32) -> Self {
        Self {
            x: self.x * factor,
            y: self.y * factor,
            width: self.width * factor,
            height: self.height * factor,
        }
    }

    /// The bottom edge.
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    /// Returns `true` when the rectangle has no area or non-finite bounds.
    pub fn is_empty(self) -> bool {
        !self.x.is_finite()
            || !self.y.is_finite()
            || !self.width.is_finite()
            || !self.height.is_finite()
            || self.width <= 0.0
            || self.height <= 0.0
    }

    /// Returns the overlapping area of two rectangles.
    ///
    /// The result is empty when the rectangles do not overlap. Edges are
    /// half-open, so rectangles that only touch have zero area.
    pub fn intersect(self, other: Self) -> Self {
        if self.is_empty() || other.is_empty() {
            return Self::ZERO;
        }
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        Self {
            x,
            y,
            width: (right - x).max(0.0),
            height: (bottom - y).max(0.0),
        }
    }

    /// Shrinks the rectangle by the given insets.
    ///
    /// The resulting width and height are clamped to zero.
    pub fn inset(self, edges: Edges) -> Self {
        let width = (self.width - edges.horizontal()).max(0.0);
        let height = (self.height - edges.vertical()).max(0.0);
        Self {
            x: self.x + edges.left,
            y: self.y + edges.top,
            width,
            height,
        }
    }

    /// Returns `true` when the point is inside the half-open rectangle.
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}
