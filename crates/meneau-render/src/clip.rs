//! Clip stacks, rounded clip intersection, and target-pixel scissor rectangles.

#[cfg(any(feature = "gpu", feature = "software"))]
use meneau_core::{Corners, Rect};

/// A scissor rectangle in target pixels.
///
/// The renderer restricts every pass to one such rectangle while it replays
/// a frame for a partial damage region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(feature = "gpu")]
pub(crate) struct Scissor {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[cfg(feature = "gpu")]
impl Scissor {
    /// Converts a target rectangle into a scissor rectangle.
    ///
    /// Returns `None` when the rectangle is empty or outside the target.
    pub(crate) fn new(rect: Rect, target_width: u32, target_height: u32) -> Option<Self> {
        let (x, y, width, height) = scissor(rect, target_width, target_height)?;
        Some(Self {
            x,
            y,
            width,
            height,
        })
    }

    /// Intersects two scissor rectangles.
    ///
    /// Returns `None` when the rectangles do not overlap.
    pub(crate) fn intersect(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        if right <= x || bottom <= y {
            return None;
        }
        Some(Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }

    /// Returns the rectangle as the tuple the wgpu scissor API expects.
    pub(crate) const fn rect(self) -> (u32, u32, u32, u32) {
        (self.x, self.y, self.width, self.height)
    }
}

#[cfg(feature = "gpu")]
pub(crate) fn scissor(
    rect: Rect,
    target_width: u32,
    target_height: u32,
) -> Option<(u32, u32, u32, u32)> {
    let left = rect.x.floor().max(0.0);
    let top = rect.y.floor().max(0.0);
    let right = rect.right().ceil().min(target_width as f32);
    let bottom = rect.bottom().ceil().min(target_height as f32);
    if right <= left || bottom <= top {
        return None;
    }
    Some((
        left as u32,
        top as u32,
        (right - left) as u32,
        (bottom - top) as u32,
    ))
}

/// One clip shape a scene pushed, before it is intersected with the shapes
/// below it.
#[cfg(any(feature = "gpu", feature = "software"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ClipShape {
    pub(crate) rect: Rect,
    pub(crate) radii: Corners,
}

/// Rectangular bounds are intersected eagerly. Rounded shapes must retain
/// their original coordinate systems, even for a one-pixel intersection.
#[cfg(feature = "software")]
#[derive(Clone, Copy)]
pub(crate) struct EffectiveClip<'a> {
    pub(crate) rect: Rect,
    pub(crate) shapes: &'a [ClipShape],
}

#[cfg(any(feature = "gpu", feature = "software"))]
#[derive(Clone, Debug)]
pub(crate) struct ClipStack {
    rect: Rect,
    previous: Vec<(Rect, bool)>,
    shapes: Vec<ClipShape>,
}

#[cfg(any(feature = "gpu", feature = "software"))]
impl ClipStack {
    pub(crate) fn new(base: Rect, capacity: usize) -> Self {
        Self {
            rect: base,
            previous: Vec::with_capacity(capacity),
            shapes: Vec::with_capacity(capacity),
        }
    }
    pub(crate) fn reset(&mut self, base: Rect) {
        self.rect = base;
        self.previous.clear();
        self.shapes.clear();
    }
    pub(crate) fn push(&mut self, mut shape: ClipShape) -> Option<ClipShape> {
        let [a, b, c, d] = shape
            .radii
            .to_array()
            .map(|r| if r.is_finite() { r.max(0.) } else { 0. });
        shape.radii = Corners::new(a, b, c, d);
        let rounded = !shape.radii.is_zero();
        self.previous.push((self.rect, rounded));
        self.rect = self.rect.intersect(shape.rect);
        if rounded {
            self.shapes.push(shape);
            Some(shape)
        } else {
            None
        }
    }
    pub(crate) fn pop(&mut self) {
        if let Some((rect, rounded)) = self.previous.pop() {
            self.rect = rect;
            if rounded {
                self.shapes.pop();
            }
        }
    }
    #[cfg(feature = "software")]
    pub(crate) fn effective(&self) -> EffectiveClip<'_> {
        EffectiveClip {
            rect: self.rect,
            shapes: &self.shapes,
        }
    }
    #[cfg(feature = "gpu")]
    pub(crate) fn bounds(&self) -> Rect {
        self.rect
    }
}

#[cfg(feature = "gpu")]
pub(crate) fn clip_bounds(rect: Rect) -> [f32; 4] {
    [rect.x, rect.y, rect.right(), rect.bottom()]
}

/// Reports whether every component of `rect` is finite.
///
/// The CPU backend drops a rectangle with a non-finite edge instead of
/// painting it. Such an edge would reach the vertex shader and produce a
/// non-finite clip coordinate, which no rasterizer can interpret.
#[cfg(feature = "gpu")]
pub(crate) fn finite_rect(rect: Rect) -> bool {
    rect.x.is_finite() && rect.y.is_finite() && rect.width.is_finite() && rect.height.is_finite()
}

/// The corner radii of a command, with a non-finite radius dropped.
///
/// The CPU backend treats a non-finite radius as no radius at all, so the
/// GPU backend does the same instead of handing an infinite radius to the
/// vertex shader.
#[cfg(feature = "gpu")]
pub(crate) fn finite_radius(radius: [f32; 2]) -> [f32; 2] {
    [
        if radius[0].is_finite() {
            radius[0].max(0.0)
        } else {
            0.0
        },
        if radius[1].is_finite() {
            radius[1].max(0.0)
        } else {
            0.0
        },
    ]
}

#[cfg(all(test, any(feature = "gpu", feature = "software")))]
mod clip_tests {
    use super::*;
    #[test]
    fn nested_clips_preserve_geometry_and_restore_bounds() {
        let base = Rect::new(0., 0., 64., 64.);
        let parent = ClipShape {
            rect: base,
            radii: Corners::all(20.),
        };
        for child in [
            Rect::new(4., 4., 56., 3.),
            Rect::new(20., 20., 24., 24.),
            base,
            Rect::new(-8., 3., 80., 60.),
        ] {
            for radius in [0., 8., 20., 9999.] {
                let mut stack = ClipStack::new(base, 4);
                stack.push(parent);
                let inner = ClipShape {
                    rect: child,
                    radii: Corners::all(radius),
                };
                stack.push(inner);
                assert_eq!(stack.rect, base.intersect(child));
                if radius == 0. {
                    assert_eq!(stack.shapes, [parent]);
                } else {
                    assert_eq!(stack.shapes, [parent, inner]);
                }
                stack.pop();
                assert_eq!(stack.shapes, [parent]);
                assert_eq!(stack.rect, base);
                stack.pop();
                assert!(stack.shapes.is_empty());
            }
        }
    }
}
