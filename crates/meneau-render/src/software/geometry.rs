//! Analytical rounded-box distance fields, clip coverage, and finite-bounds helpers.

use meneau_core::{Point, Rect};

use crate::EffectiveClip;

/// Returns whether a pixel center lies inside an axis-aligned rectangle.
pub(super) fn inside_bounds(x: f32, y: f32, bounds: Rect) -> bool {
    x >= bounds.x && x < bounds.right() && y >= bounds.y && y < bounds.bottom()
}

/// The coverage a pixel centre receives from the active clip.
///
/// This mirrors `rounded_clip_coverage` in the shaders exactly: a pixel
/// outside the clip rectangle is rejected, a clip without radii is a plain
/// rectangle, and otherwise the value is the distance field of the rounded
/// box with the radii of the two corners that share the pixel's half. Every
/// primitive multiplies its coverage by this value, so a rounded clip cuts
/// the same pixels on both backends.
pub(super) fn box_coverage(dist: f32, normal: Point) -> f32 {
    let a = normal.x.abs();
    let b = normal.y.abs();
    let hi = a.max(b);
    let lo = a.min(b);
    let s = 0.5 * (hi + lo);
    if dist <= -s {
        return 1.0;
    }
    if dist >= s {
        return 0.0;
    }
    if lo <= 0.0001 {
        return (0.5 - dist / hi.max(0.0001)).clamp(0.0, 1.0);
    }
    let m = 0.5 * (hi - lo);
    if dist < -m {
        let t = dist + s;
        return 1.0 - 0.5 * t * t / (hi * lo);
    }
    if dist > m {
        let t = s - dist;
        return 0.5 * t * t / (hi * lo);
    }
    0.5 - dist / hi
}

pub(super) fn corners_coverage(point: Point, half: Point, radii: [f32; 4]) -> f32 {
    let top = if point.x < 0.0 { radii[0] } else { radii[1] };
    let bottom = if point.x < 0.0 { radii[3] } else { radii[2] };
    let radius = (if point.y < 0.0 { top } else { bottom }).clamp(0.0, half.x.min(half.y));
    let q = Point::new(
        point.x.abs() - (half.x - radius),
        point.y.abs() - (half.y - radius),
    );
    if radius <= 0.0001 {
        return (0.5 - q.x).clamp(0.0, 1.0) * (0.5 - q.y).clamp(0.0, 1.0);
    }
    let ox = q.x.max(0.0);
    let oy = q.y.max(0.0);
    let outside_len = ox.hypot(oy);
    let dist = outside_len + q.x.max(q.y).min(0.0) - radius;
    let normal = if outside_len > 0.0001 {
        Point::new(ox / outside_len, oy / outside_len)
    } else if q.x > q.y {
        Point::new(1.0, 0.0)
    } else {
        Point::new(0.0, 1.0)
    };
    box_coverage(dist, normal)
}

pub(super) fn clip_coverage(clip: EffectiveClip<'_>, x: f32, y: f32) -> f32 {
    let rect = clip.rect;
    if x < rect.x || y < rect.y || x >= rect.right() || y >= rect.bottom() {
        return 0.0;
    }
    let mut coverage = 1.0_f32;
    for shape in clip.shapes {
        if shape.radii.is_zero() {
            continue;
        }
        let rect = shape.rect;
        let half = Point::new(rect.width * 0.5, rect.height * 0.5);
        let point = Point::new(x - (rect.x + half.x), y - (rect.y + half.y));
        coverage = coverage.min(corners_coverage(point, half, shape.radii.to_array()));
    }
    coverage
}

pub(super) fn inside_clip(x: f32, y: f32, clip: Rect) -> bool {
    x >= clip.x && x < clip.right() && y >= clip.y && y < clip.bottom()
}

pub(super) fn finite_rect(rect: Rect) -> bool {
    rect.x.is_finite() && rect.y.is_finite() && rect.width.is_finite() && rect.height.is_finite()
}

/// A rounded rectangle distance field shared by fills, strokes, and shadows.
pub(super) struct RoundedBox {
    pub(super) half: Point,
    radius: [f32; 2],
    scalar_radius: f32,
    box_size: Point,
    ellipse_box: Point,
    elliptical: bool,
}

impl RoundedBox {
    pub(super) fn new(rect: Rect, radius: [f32; 2]) -> Self {
        let radius = [
            if radius[0].is_finite() {
                radius[0].max(0.0).min(rect.width * 0.5)
            } else {
                0.0
            },
            if radius[1].is_finite() {
                radius[1].max(0.0).min(rect.height * 0.5)
            } else {
                0.0
            },
        ];
        let half = Point::new(rect.width * 0.5, rect.height * 0.5);
        let scalar_radius = radius[0].min(radius[1]);
        Self {
            half,
            radius,
            scalar_radius,
            box_size: Point::new(half.x - scalar_radius, half.y - scalar_radius),
            ellipse_box: Point::new(half.x - radius[0], half.y - radius[1]),
            elliptical: radius[0] > 0.0 && radius[1] > 0.0 && (radius[0] - radius[1]).abs() >= 0.01,
        }
    }

    /// Returns `(signed_distance, unit_normal)` in pixels from `point` to the edge.
    pub(super) fn ellipse_dist_and_normal(&self, point: Point) -> (f32, Point) {
        let distance = ellipse_distance(point, self.ellipse_box, self.radius);
        let dx = ellipse_distance(
            Point::new(point.x + 0.5, point.y),
            self.ellipse_box,
            self.radius,
        ) - ellipse_distance(
            Point::new(point.x - 0.5, point.y),
            self.ellipse_box,
            self.radius,
        );
        let dy = ellipse_distance(
            Point::new(point.x, point.y + 0.5),
            self.ellipse_box,
            self.radius,
        ) - ellipse_distance(
            Point::new(point.x, point.y - 0.5),
            self.ellipse_box,
            self.radius,
        );
        let gradient = dx.hypot(dy).max(0.0001);
        (
            distance / gradient,
            Point::new(dx.abs() / gradient, dy.abs() / gradient),
        )
    }

    /// Returns the analytical 1x1 pixel coverage of the rounded box at `point`.
    pub(super) fn coverage(&self, point: Point) -> f32 {
        if self.elliptical {
            let (dist, normal) = self.ellipse_dist_and_normal(point);
            box_coverage(dist, normal)
        } else {
            corners_coverage(point, self.half, [self.scalar_radius; 4])
        }
    }

    /// Returns the analytical 1x1 pixel coverage of the inset box reduced by `stroke`.
    pub(super) fn inset_coverage(&self, point: Point, stroke: f32) -> f32 {
        if self.elliptical {
            let (dist, normal) = self.ellipse_dist_and_normal(point);
            box_coverage(dist + stroke, normal)
        } else {
            let inner_half = Point::new(
                (self.half.x - stroke).max(0.0),
                (self.half.y - stroke).max(0.0),
            );
            if inner_half.x <= 0.0 || inner_half.y <= 0.0 {
                return 0.0;
            }
            let inner_r = (self.scalar_radius - stroke).max(0.0);
            corners_coverage(point, inner_half, [inner_r; 4])
        }
    }

    /// Returns the signed distance in pixels from `point` to the edge.
    pub(super) fn pixel_distance(&self, point: Point) -> f32 {
        if self.elliptical {
            self.ellipse_dist_and_normal(point).0
        } else {
            let distance_box = Point::new(
                point.x.abs() - self.box_size.x,
                point.y.abs() - self.box_size.y,
            );
            (distance_box.x.max(0.0).powi(2) + distance_box.y.max(0.0).powi(2)).sqrt()
                + distance_box.x.max(distance_box.y).min(0.0)
                - self.scalar_radius
        }
    }
}

pub(super) fn ellipse_distance(point: Point, box_size: Point, radius: [f32; 2]) -> f32 {
    let q = Point::new(point.x.abs() - box_size.x, point.y.abs() - box_size.y);
    let normalized = Point::new(q.x / radius[0], q.y / radius[1]);
    (normalized.x.max(0.0).powi(2) + normalized.y.max(0.0).powi(2)).sqrt()
        + normalized.x.max(normalized.y).min(0.0)
        - 1.0
}

pub(super) fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
