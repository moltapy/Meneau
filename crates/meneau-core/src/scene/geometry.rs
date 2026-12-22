//! Image UV transforms, gradient fraction helpers, and gradient hashing.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::{Gradient, ImageData, ImageFit, Point, QuarterTurn, Rect};

/// Builds the destination-to-source affine matrix for an image.
///
/// `rect` is the destination AABB after transforms. The local box before
/// rotation has the opposite width and height when a quarter turn swaps the
/// axes. `uv_origin`, `uv_x`, and `uv_y` describe source coordinates at the
/// destination's origin and along its top and left edges.
pub(super) fn image_uv_transform(
    rect: Rect,
    image: &ImageData,
    fit: ImageFit,
    rotation: QuarterTurn,
    flip_x: bool,
    flip_y: bool,
) -> ([f32; 2], [f32; 2], [f32; 2]) {
    let finite = rect.x.is_finite()
        && rect.y.is_finite()
        && rect.width.is_finite()
        && rect.height.is_finite()
        && rect.width > 0.0
        && rect.height > 0.0;
    if !finite {
        return ([0.0, 0.0], [1.0, 0.0], [0.0, 1.0]);
    }
    let swapped = rotation.swaps_axes();
    let local_width = if swapped { rect.height } else { rect.width };
    let local_height = if swapped { rect.width } else { rect.height };
    let map = |destination: Point| {
        let local = inverse_image_orientation(destination, rotation, flip_x, flip_y);
        image_source_point(local, image, fit, local_width, local_height)
    };
    let origin = map(Point::ZERO);
    let top = map(Point::new(1.0, 0.0));
    let left = map(Point::new(0.0, 1.0));
    let origin = finite_point_or_zero(origin);
    let top = finite_point_or_zero(top);
    let left = finite_point_or_zero(left);
    (
        [origin.x, origin.y],
        [top.x - origin.x, top.y - origin.y],
        [left.x - origin.x, left.y - origin.y],
    )
}

/// Maps a destination fraction back to the unrotated local box fraction.
fn inverse_image_orientation(
    point: Point,
    rotation: QuarterTurn,
    flip_x: bool,
    flip_y: bool,
) -> Point {
    let mut x = point.x;
    let mut y = point.y;
    for _ in 0..rotation.turns() {
        let next_x = y;
        let next_y = 1.0 - x;
        x = next_x;
        y = next_y;
    }
    if flip_x {
        x = 1.0 - x;
    }
    if flip_y {
        y = 1.0 - y;
    }
    Point::new(x, y)
}

/// Maps an unrotated local fraction to normalized image coordinates.
fn image_source_point(
    local: Point,
    image: &ImageData,
    fit: ImageFit,
    local_width: f32,
    local_height: f32,
) -> Point {
    if local_width <= 0.0 || local_height <= 0.0 {
        return local;
    }
    let image_width = image.width().max(1) as f32;
    let image_height = image.height().max(1) as f32;
    match fit {
        ImageFit::Fill => local,
        ImageFit::Contain => {
            let scale = (local_width / image_width).min(local_height / image_height);
            if !scale.is_finite() || scale <= 0.0 {
                return local;
            }
            let content_width = (image_width * scale / local_width).clamp(0.0, 1.0);
            let content_height = (image_height * scale / local_height).clamp(0.0, 1.0);
            if content_width <= 0.0 || content_height <= 0.0 {
                return local;
            }
            Point::new(
                (local.x - (1.0 - content_width) * 0.5) / content_width,
                (local.y - (1.0 - content_height) * 0.5) / content_height,
            )
        }
        ImageFit::Cover => {
            let scale = (local_width / image_width).max(local_height / image_height);
            if !scale.is_finite() || scale <= 0.0 {
                return local;
            }
            let visible_width = (local_width / scale / image_width).clamp(0.0, 1.0);
            let visible_height = (local_height / scale / image_height).clamp(0.0, 1.0);
            Point::new(
                (1.0 - visible_width) * 0.5 + local.x * visible_width,
                (1.0 - visible_height) * 0.5 + local.y * visible_height,
            )
        }
    }
}

fn finite_point_or_zero(point: Point) -> Point {
    Point::new(
        if point.x.is_finite() { point.x } else { 0.0 },
        if point.y.is_finite() { point.y } else { 0.0 },
    )
}

/// Maps an untransformed border-box fraction into scene space.
pub(super) fn gradient_fraction_point(fraction: Point, rect: Rect) -> Point {
    let x = if fraction.x.is_finite() {
        fraction.x
    } else {
        0.0
    };
    let y = if fraction.y.is_finite() {
        fraction.y
    } else {
        0.0
    };
    Point::new(rect.x + x * rect.width, rect.y + y * rect.height)
}

fn canonical_f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0f32.to_bits()
    } else if value.is_nan() {
        f32::NAN.to_bits()
    } else {
        value.to_bits()
    }
}

fn hash_stops(stops: &[crate::GradientStop], hasher: &mut DefaultHasher) {
    stops.len().hash(hasher);
    for stop in stops {
        canonical_f32_bits(stop.offset).hash(hasher);
        stop.color.r.hash(hasher);
        stop.color.g.hash(hasher);
        stop.color.b.hash(hasher);
        stop.color.a.hash(hasher);
    }
}

pub(super) fn gradient_hash(gradient: &Gradient) -> u64 {
    let mut hasher = DefaultHasher::new();
    match gradient {
        Gradient::Linear(linear) => {
            0u8.hash(&mut hasher);
            canonical_f32_bits(linear.start().x).hash(&mut hasher);
            canonical_f32_bits(linear.start().y).hash(&mut hasher);
            canonical_f32_bits(linear.end().x).hash(&mut hasher);
            canonical_f32_bits(linear.end().y).hash(&mut hasher);
            hash_stops(linear.stops(), &mut hasher);
        }
        Gradient::Radial(radial) => {
            1u8.hash(&mut hasher);
            canonical_f32_bits(radial.center().x).hash(&mut hasher);
            canonical_f32_bits(radial.center().y).hash(&mut hasher);
            canonical_f32_bits(radial.radius().x).hash(&mut hasher);
            canonical_f32_bits(radial.radius().y).hash(&mut hasher);
            hash_stops(radial.stops(), &mut hasher);
        }
        Gradient::Conic(conic) => {
            2u8.hash(&mut hasher);
            canonical_f32_bits(conic.center().x).hash(&mut hasher);
            canonical_f32_bits(conic.center().y).hash(&mut hasher);
            canonical_f32_bits(conic.start_angle()).hash(&mut hasher);
            hash_stops(conic.stops(), &mut hasher);
        }
    }
    hasher.finish()
}
