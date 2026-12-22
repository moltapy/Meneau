//! CPU rasterizers for fills, strokes, per-corner boxes, shadows, gradients, and images.

use meneau_core::{BlendMode, Color, Corners, Gradient, GradientStop, ImageData, Point, Rect};

use crate::EffectiveClip;

use super::BlendSpace;
use super::blend::{blend, blend_premultiplied};
use super::geometry::{RoundedBox, clip_coverage, corners_coverage, finite_rect, smoothstep};

#[allow(clippy::too_many_arguments)]
pub(super) fn shadow_rect(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    rect: Rect,
    color: Color,
    radius: [f32; 2],
    clip: EffectiveClip<'_>,
    offset: Point,
    blur: f32,
    spread: f32,
) {
    let blur = if blur.is_finite() { blur.max(0.0) } else { 0.0 };
    let spread = if spread.is_finite() { spread } else { 0.0 };
    let offset = Point::new(
        if offset.x.is_finite() { offset.x } else { 0.0 },
        if offset.y.is_finite() { offset.y } else { 0.0 },
    );
    if color.a == 0
        || !finite_rect(rect)
        || !finite_rect(clip.rect)
        || clip.rect.width <= 0.0
        || clip.rect.height <= 0.0
    {
        return;
    }
    let shape = Rect::new(
        rect.x + offset.x - spread,
        rect.y + offset.y - spread,
        rect.width + spread * 2.0,
        rect.height + spread * 2.0,
    );
    if shape.is_empty() || !finite_rect(shape) {
        return;
    }
    let quad = Rect::new(
        shape.x - blur,
        shape.y - blur,
        shape.width + blur * 2.0,
        shape.height + blur * 2.0,
    );
    let bounds = quad.intersect(clip.rect);
    if bounds.is_empty() {
        return;
    }
    let rounded = RoundedBox::new(
        shape,
        [
            if radius[0] > 0.0 {
                (radius[0] + spread).max(0.0)
            } else {
                0.0
            },
            if radius[1] > 0.0 {
                (radius[1] + spread).max(0.0)
            } else {
                0.0
            },
        ],
    );
    let half = rounded.half;
    let alpha = f32::from(color.a) / 255.0;
    let source = space.rgb(color);
    let edge = blur.max(0.5);
    let start_x = (bounds.x.max(0.0).floor() as i64).max(0);
    let end_x = ((bounds.right().min(width as f32).ceil() as i64).min(i64::from(width))).max(0);
    let start_y = (bounds.y.max(0.0).floor() as i64).max(0);
    let end_y = ((bounds.bottom().min(height as f32).ceil() as i64).min(i64::from(height))).max(0);
    for y in start_y..end_y {
        for x in start_x..end_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if px < bounds.x || px >= bounds.right() || py < bounds.y || py >= bounds.bottom() {
                continue;
            }
            let clip_cov = clip_coverage(clip, px, py);
            if clip_cov <= 0.0 {
                continue;
            }
            let point = Point::new(px - shape.x - half.x, py - shape.y - half.y);
            let pixel_distance = rounded.pixel_distance(point);
            let coverage = (1.0 - smoothstep(-edge, edge, pixel_distance)) * clip_cov;
            if coverage <= 0.0 {
                continue;
            }
            let offset = (y as usize * width as usize) + x as usize;
            blend(
                &mut pixels[offset],
                source,
                alpha * coverage,
                BlendMode::Normal,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn fill_rect(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    rect: Rect,
    color: Color,
    radius: [f32; 2],
    clip: EffectiveClip<'_>,
    mode: BlendMode,
) {
    paint_rect(
        pixels, space, width, height, rect, color, radius, clip, 0.0, mode,
    );
}

/// The geometry a gradient is sampled with.
///
/// The gradient kinds differ in how a pixel is placed along the gradient,
/// not in how the stops are read.
enum GradientAxis {
    /// A straight axis from `start` to `end`.
    Linear {
        /// The start of the axis.
        start: Point,
        /// The end of the axis.
        end: Point,
    },
    /// An ellipse around `center` with one radius per axis.
    Radial {
        /// The center of the ellipse.
        center: Point,
        /// The radius on each axis.
        radius: Point,
    },
    /// A sweep around `center` that starts at `angle` degrees.
    Conic {
        /// The center of the sweep.
        center: Point,
        /// The start of the sweep, in degrees clockwise from the top.
        angle: f32,
    },
}

impl GradientAxis {
    /// Builds the sampling geometry of a gradient.
    fn try_new(gradient: &Gradient) -> Result<Self, crate::RenderError> {
        match gradient {
            Gradient::Linear(linear) => Ok(Self::Linear {
                start: linear.start(),
                end: linear.end(),
            }),
            Gradient::Radial(radial) => Ok(Self::Radial {
                center: radial.center(),
                radius: radial.radius(),
            }),
            Gradient::Conic(conic) => Ok(Self::Conic {
                center: conic.center(),
                angle: conic.start_angle(),
            }),
            _ => Err(crate::RenderError::Unsupported("gradient")),
        }
    }

    /// Returns where a pixel sits along the gradient, in `0.0..=1.0`.
    ///
    /// A degenerate axis has no direction to project onto, so it reports the
    /// end of the gradient.
    fn position(&self, x: f32, y: f32) -> f32 {
        match self {
            Self::Linear { start, end } => {
                let axis_x = end.x - start.x;
                let axis_y = end.y - start.y;
                let denominator = axis_x * axis_x + axis_y * axis_y;
                if denominator > 0.000001 {
                    (((x - start.x) * axis_x + (y - start.y) * axis_y) / denominator)
                        .clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }
            Self::Radial { center, radius } => {
                if radius.x <= 0.0 || radius.y <= 0.0 {
                    return 1.0;
                }
                let dx = (x - center.x) / radius.x;
                let dy = (y - center.y) / radius.y;
                (dx * dx + dy * dy).sqrt().clamp(0.0, 1.0)
            }
            Self::Conic { center, angle } => {
                // The angle is measured clockwise from the top of the box.
                let degrees = (x - center.x).atan2(-(y - center.y)).to_degrees();
                ((degrees - angle).rem_euclid(360.0) / 360.0).clamp(0.0, 1.0)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_gradient(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    rect: Rect,
    gradient: &Gradient,
    radius: [f32; 2],
    clip: EffectiveClip<'_>,
    mode: BlendMode,
) -> Result<(), crate::RenderError> {
    let axis = GradientAxis::try_new(gradient)?;
    let stops = gradient.stops();
    if stops.is_empty()
        || !finite_rect(rect)
        || rect.width <= 0.0
        || rect.height <= 0.0
        || !finite_rect(clip.rect)
        || clip.rect.width <= 0.0
        || clip.rect.height <= 0.0
    {
        return Ok(());
    }
    let pad = if radius[0] > 0.0 && radius[1] > 0.0 {
        1.0
    } else {
        0.0
    };
    let expanded = Rect::new(
        rect.x - pad,
        rect.y - pad,
        rect.width + 2.0 * pad,
        rect.height + 2.0 * pad,
    );
    let bounds = expanded.intersect(clip.rect);
    if bounds.is_empty() {
        return Ok(());
    }
    let start_x = (bounds.x.max(0.0).floor() as i64).max(0);
    let end_x = ((bounds.right().min(width as f32).ceil() as i64).min(i64::from(width))).max(0);
    let start_y = (bounds.y.max(0.0).floor() as i64).max(0);
    let end_y = ((bounds.bottom().min(height as f32).ceil() as i64).min(i64::from(height))).max(0);
    let rounded = RoundedBox::new(rect, radius);
    let half = rounded.half;
    for y in start_y..end_y {
        for x in start_x..end_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if px < bounds.x || px >= bounds.right() || py < bounds.y || py >= bounds.bottom() {
                continue;
            }
            let clip_cov = clip_coverage(clip, px, py);
            if clip_cov <= 0.0 {
                continue;
            }
            let point = Point::new(px - rect.x - half.x, py - rect.y - half.y);
            let coverage = rounded.coverage(point);
            if coverage <= 0.0 {
                continue;
            }
            let t = axis.position(px, py);
            let color = gradient_color(stops, t, space);
            let alpha = color[3] * coverage * clip_cov;
            if alpha <= 0.0 {
                continue;
            }
            let straight = [
                color[0] / color[3],
                color[1] / color[3],
                color[2] / color[3],
            ];
            let offset = (y as usize * width as usize) + x as usize;
            blend(&mut pixels[offset], straight, alpha, mode);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_image(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    rect: Rect,
    radius: [f32; 2],
    clip: EffectiveClip<'_>,
    image: &ImageData,
    uv_origin: [f32; 2],
    uv_x: [f32; 2],
    uv_y: [f32; 2],
    mode: BlendMode,
) {
    if !finite_rect(rect)
        || rect.width <= 0.0
        || rect.height <= 0.0
        || !finite_rect(clip.rect)
        || clip.rect.width <= 0.0
        || clip.rect.height <= 0.0
        || !uv_origin.iter().all(|value| value.is_finite())
        || !uv_x.iter().all(|value| value.is_finite())
        || !uv_y.iter().all(|value| value.is_finite())
    {
        return;
    }
    let pad = if radius[0] > 0.0 && radius[1] > 0.0 {
        1.0
    } else {
        0.0
    };
    let expanded = Rect::new(
        rect.x - pad,
        rect.y - pad,
        rect.width + 2.0 * pad,
        rect.height + 2.0 * pad,
    );
    let bounds = expanded.intersect(clip.rect);
    if bounds.is_empty() {
        return;
    }
    let start_x = (bounds.x.max(0.0).floor() as i64).max(0);
    let end_x = ((bounds.right().min(width as f32).ceil() as i64).min(i64::from(width))).max(0);
    let start_y = (bounds.y.max(0.0).floor() as i64).max(0);
    let end_y = ((bounds.bottom().min(height as f32).ceil() as i64).min(i64::from(height))).max(0);
    let rounded = RoundedBox::new(rect, radius);
    let half = rounded.half;
    for y in start_y..end_y {
        for x in start_x..end_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if px < bounds.x || px >= bounds.right() || py < bounds.y || py >= bounds.bottom() {
                continue;
            }
            let clip_cov = clip_coverage(clip, px, py);
            if clip_cov <= 0.0 {
                continue;
            }
            let fraction_x = ((px - rect.x) / rect.width).clamp(0.0, 1.0);
            let fraction_y = ((py - rect.y) / rect.height).clamp(0.0, 1.0);
            let u = uv_origin[0] + fraction_x * uv_x[0] + fraction_y * uv_y[0];
            let v = uv_origin[1] + fraction_x * uv_x[1] + fraction_y * uv_y[1];
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                continue;
            }
            let point = Point::new(px - rect.x - half.x, py - rect.y - half.y);
            let coverage = rounded.coverage(point) * clip_cov;
            if coverage <= 0.0 {
                continue;
            }
            let [red, green, blue, alpha] = sample_image(image, u, v, space);
            let alpha = alpha * coverage;
            if alpha <= 0.0 {
                continue;
            }
            let offset = (y as usize * width as usize) + x as usize;
            blend_premultiplied(
                &mut pixels[offset],
                [red * coverage, green * coverage, blue * coverage],
                alpha,
                mode,
            );
        }
    }
}

/// Premultiplied bilinear sample with clamp-to-edge addressing.
///
/// Each texel is premultiplied before bilinear interpolation so transparent
/// neighbours never bleed dark fringes into opaque edges, matching the GPU
/// image pipeline.
fn sample_image(image: &ImageData, u: f32, v: f32, space: BlendSpace) -> [f32; 4] {
    let texture_width = image.width() as f32;
    let texture_height = image.height() as f32;
    let max_x = image.width().saturating_sub(1) as f32;
    let max_y = image.height().saturating_sub(1) as f32;
    // Clamp to texel centers before taking the fractional part. Clamping the
    // floor index alone would still interpolate toward the neighboring texel
    // outside the image, unlike clamp-to-edge texture sampling.
    let x = (u * texture_width - 0.5).clamp(0.0, max_x);
    let y = (v * texture_height - 0.5).clamp(0.0, max_y);
    let x0 = x.floor();
    let y0 = y.floor();
    let tx = x - x0;
    let ty = y - y0;
    let x0 = x0 as u32;
    let y0 = y0 as u32;
    let x1 = (x0 + 1).min(max_x as u32);
    let y1 = (y0 + 1).min(max_y as u32);
    let sample = |sample_x: u32, sample_y: u32| {
        image
            .pixel(sample_x, sample_y)
            .map(|[red, green, blue, alpha]| {
                // The image texture carries the sRGB representation, so the
                // color channels are decoded and premultiplied before they
                // are filtered.
                let alpha = f32::from(alpha) / 255.0;
                [
                    space.decode(f32::from(red) / 255.0) * alpha,
                    space.decode(f32::from(green) / 255.0) * alpha,
                    space.decode(f32::from(blue) / 255.0) * alpha,
                    alpha,
                ]
            })
            .unwrap_or([0.0; 4])
    };
    let top_left = sample(x0, y0);
    let top_right = sample(x1, y0);
    let bottom_left = sample(x0, y1);
    let bottom_right = sample(x1, y1);
    let mut color = [0.0; 4];
    for channel in 0..4 {
        let top = top_left[channel] + (top_right[channel] - top_left[channel]) * tx;
        let bottom = bottom_left[channel] + (bottom_right[channel] - bottom_left[channel]) * tx;
        color[channel] = top + (bottom - top) * ty;
    }
    color
}

fn gradient_color(stops: &[GradientStop], t: f32, space: BlendSpace) -> [f32; 4] {
    let first = stops[0].color;
    let first_alpha = f32::from(first.a) / 255.0;
    let first_rgb = space.rgb(first);
    let mut current = [
        first_rgb[0] * first_alpha,
        first_rgb[1] * first_alpha,
        first_rgb[2] * first_alpha,
        first_alpha,
    ];
    let mut previous_offset = stops[0].offset;
    for stop in &stops[1..] {
        let alpha = f32::from(stop.color.a) / 255.0;
        let rgb = space.rgb(stop.color);
        let next = [rgb[0] * alpha, rgb[1] * alpha, rgb[2] * alpha, alpha];
        if t <= stop.offset {
            let span = stop.offset - previous_offset;
            let fraction = if span <= 0.000001 {
                1.0
            } else {
                ((t - previous_offset) / span).clamp(0.0, 1.0)
            };
            for channel in 0..4 {
                current[channel] += (next[channel] - current[channel]) * fraction;
            }
            break;
        }
        previous_offset = stop.offset;
        current = next;
    }
    current
}

#[allow(clippy::too_many_arguments)]
pub(super) fn stroke_rect(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    rect: Rect,
    color: Color,
    radius: [f32; 2],
    clip: EffectiveClip<'_>,
    stroke: f32,
    mode: BlendMode,
) {
    if !stroke.is_finite() || stroke <= 0.0 {
        return;
    }
    paint_rect(
        pixels, space, width, height, rect, color, radius, clip, stroke, mode,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_rect(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    rect: Rect,
    color: Color,
    radius: [f32; 2],
    clip: EffectiveClip<'_>,
    stroke: f32,
    mode: BlendMode,
) {
    if color.a == 0
        || !finite_rect(rect)
        || rect.width <= 0.0
        || rect.height <= 0.0
        || !finite_rect(clip.rect)
        || clip.rect.width <= 0.0
        || clip.rect.height <= 0.0
    {
        return;
    }
    let pad = if radius[0] > 0.0 && radius[1] > 0.0 {
        1.0
    } else {
        0.0
    };
    let expanded = Rect::new(
        rect.x - pad,
        rect.y - pad,
        rect.width + 2.0 * pad,
        rect.height + 2.0 * pad,
    );
    let bounds = expanded.intersect(clip.rect);
    if bounds.is_empty() {
        return;
    }
    let start_x = (bounds.x.max(0.0).floor() as i64).max(0);
    let end_x = ((bounds.right().min(width as f32).ceil() as i64).min(i64::from(width))).max(0);
    let start_y = (bounds.y.max(0.0).floor() as i64).max(0);
    let end_y = ((bounds.bottom().min(height as f32).ceil() as i64).min(i64::from(height))).max(0);
    let rounded = RoundedBox::new(rect, radius);
    let half = rounded.half;
    let alpha = f32::from(color.a) / 255.0;
    let source = space.rgb(color);
    let stroke = stroke.min(half.x.min(half.y)).max(0.0);
    for y in start_y..end_y {
        for x in start_x..end_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if px < bounds.x || px >= bounds.right() || py < bounds.y || py >= bounds.bottom() {
                continue;
            }
            let clip_cov = clip_coverage(clip, px, py);
            if clip_cov <= 0.0 {
                continue;
            }
            let point = Point::new(px - rect.x - half.x, py - rect.y - half.y);
            let mut coverage = rounded.coverage(point);
            if stroke > 0.0 {
                let inner = rounded.inset_coverage(point, stroke);
                coverage = (coverage - inner).max(0.0);
            }
            coverage *= clip_cov;
            if coverage <= 0.0 {
                continue;
            }
            let offset = (y as usize * width as usize) + x as usize;
            blend(&mut pixels[offset], source, alpha * coverage, mode);
        }
    }
}

/// Paints a box with one radius per corner and one inset stroke width per
/// side.
///
/// This is the CPU counterpart of the `flags.x < 0.5` branch of `rect.wgsl`:
/// the fill is a box whose corners have their own radii, and the stroke is the
/// difference between that box and an inner box inset by the per-side widths,
/// with the inner radii reduced by the width on each axis. A single non-zero
/// side therefore paints one edge instead of a full outline, and a single
/// rounded corner stays a fill with three square corners.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_corners_rect(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    rect: Rect,
    color: Color,
    radii: Corners,
    clip: EffectiveClip<'_>,
    stroke: [f32; 4],
    mode: BlendMode,
) {
    if color.a == 0
        || !finite_rect(rect)
        || rect.width <= 0.0
        || rect.height <= 0.0
        || !finite_rect(clip.rect)
        || clip.rect.width <= 0.0
        || clip.rect.height <= 0.0
    {
        return;
    }
    let pad = if radii.to_array().iter().any(|r| *r > 0.0) {
        1.0
    } else {
        0.0
    };
    let expanded = Rect::new(
        rect.x - pad,
        rect.y - pad,
        rect.width + 2.0 * pad,
        rect.height + 2.0 * pad,
    );
    let bounds = expanded.intersect(clip.rect);
    if bounds.is_empty() {
        return;
    }
    let start_x = (bounds.x.max(0.0).floor() as i64).max(0);
    let end_x = ((bounds.right().min(width as f32).ceil() as i64).min(i64::from(width))).max(0);
    let start_y = (bounds.y.max(0.0).floor() as i64).max(0);
    let end_y = ((bounds.bottom().min(height as f32).ceil() as i64).min(i64::from(height))).max(0);
    let radii = radii.to_array().map(|r| r.max(0.0));
    let stroke = stroke.map(|width| {
        if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        }
    });
    let half = Point::new(rect.width * 0.5, rect.height * 0.5);
    let alpha = f32::from(color.a) / 255.0;
    let source = space.rgb(color);
    for y in start_y..end_y {
        for x in start_x..end_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if px < bounds.x || px >= bounds.right() || py < bounds.y || py >= bounds.bottom() {
                continue;
            }
            let clip_cov = clip_coverage(clip, px, py);
            if clip_cov <= 0.0 {
                continue;
            }
            let point = Point::new(px - rect.x - half.x, py - rect.y - half.y);
            let mut coverage = corners_coverage(point, half, radii);
            if stroke.iter().any(|width| *width > 0.0) {
                let uniform = (stroke[0] - stroke[1]).abs() < 0.001
                    && (stroke[0] - stroke[2]).abs() < 0.001
                    && (stroke[0] - stroke[3]).abs() < 0.001;
                if uniform {
                    let width = stroke[0].clamp(0.0, half.x.min(half.y));
                    let inner_half =
                        Point::new((half.x - width).max(0.0), (half.y - width).max(0.0));
                    if inner_half.x > 0.0 && inner_half.y > 0.0 {
                        let inner_radii = radii.map(|r| (r - width).max(0.0));
                        let inner = corners_coverage(point, inner_half, inner_radii);
                        coverage = (coverage - inner).max(0.0);
                    }
                } else {
                    let inner_size = Point::new(
                        (rect.width - (stroke[3] + stroke[1])).max(0.0),
                        (rect.height - (stroke[0] + stroke[2])).max(0.0),
                    );
                    if inner_size.x > 0.0 && inner_size.y > 0.0 {
                        let inner_half = Point::new(inner_size.x * 0.5, inner_size.y * 0.5);
                        let inner_center =
                            Point::new(stroke[3] + inner_half.x, stroke[0] + inner_half.y);
                        let inner_point =
                            Point::new(px - rect.x - inner_center.x, py - rect.y - inner_center.y);
                        let inner_radii = [
                            (radii[0] - stroke[3].max(stroke[0])).max(0.0),
                            (radii[1] - stroke[1].max(stroke[0])).max(0.0),
                            (radii[2] - stroke[1].max(stroke[2])).max(0.0),
                            (radii[3] - stroke[3].max(stroke[2])).max(0.0),
                        ];
                        let inner = corners_coverage(inner_point, inner_half, inner_radii);
                        coverage = (coverage - inner).max(0.0);
                    }
                }
            }
            coverage *= clip_cov;
            if coverage <= 0.0 {
                continue;
            }
            let offset = (y as usize * width as usize) + x as usize;
            blend(&mut pixels[offset], source, alpha * coverage, mode);
        }
    }
}
