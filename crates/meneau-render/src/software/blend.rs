//! Premultiplied alpha blending and opacity-group compositing for the CPU backend.

use meneau_core::BlendMode;

use super::OpacityGroup;
use super::geometry::{finite_rect, inside_clip};

pub(super) fn composite_group(
    parent: &mut [[f32; 4]],
    group: &OpacityGroup,
    width: u32,
    height: u32,
) {
    if group.alpha <= 0.0 {
        return;
    }
    let clip = group.clip;
    if !finite_rect(clip) {
        return;
    }
    let start_x = (clip.x.max(0.0).floor() as i64).max(0);
    let end_x = ((clip.right().min(width as f32).ceil() as i64).min(i64::from(width))).max(0);
    let start_y = (clip.y.max(0.0).floor() as i64).max(0);
    let end_y = ((clip.bottom().min(height as f32).ceil() as i64).min(i64::from(height))).max(0);
    for y in start_y..end_y {
        for x in start_x..end_x {
            let center_x = x as f32 + 0.5;
            let center_y = y as f32 + 0.5;
            if !inside_clip(center_x, center_y, clip) {
                continue;
            }
            let offset = y as usize * width as usize + x as usize;
            let source = group.pixels[offset];
            let alpha = group.alpha;
            let source_alpha = source[3] * alpha;
            if source_alpha <= 0.0 {
                continue;
            }
            let destination = &mut parent[offset];
            blend_premultiplied(
                destination,
                [source[0] * alpha, source[1] * alpha, source[2] * alpha],
                source_alpha,
                group.mode,
            );
        }
    }
}

/// Combines a source color with the destination.
///
/// The destination holds premultiplied colors and the source is straight with
/// the coverage folded into its alpha. The blend modes combine premultiplied
/// colors, which is what a GPU does with fixed-function blending, so both
/// backends draw the same pixels.
pub(super) fn blend(destination: &mut [f32; 4], source: [f32; 3], alpha: f32, mode: BlendMode) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    blend_premultiplied(
        destination,
        [source[0] * alpha, source[1] * alpha, source[2] * alpha],
        alpha,
        mode,
    );
}

/// Combines a premultiplied source color and alpha with the destination.
pub(super) fn blend_premultiplied(
    destination: &mut [f32; 4],
    source: [f32; 3],
    alpha: f32,
    mode: BlendMode,
) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    match mode {
        BlendMode::Normal => {
            for channel in 0..3 {
                destination[channel] = destination[channel] * (1.0 - alpha) + source[channel];
            }
            destination[3] = alpha + destination[3] * (1.0 - alpha);
        }
        BlendMode::Multiply | BlendMode::Darken | BlendMode::Lighten => {
            let ab = destination[3];
            for channel in 0..3 {
                let b = destination[channel];
                let s = source[channel];
                // As * Ab * B(Cb,Cs), evaluated without dividing by zero.
                let overlap = match mode {
                    BlendMode::Multiply => b * s,
                    BlendMode::Darken => (b * alpha).min(s * ab),
                    _ => (b * alpha).max(s * ab),
                };
                destination[channel] = s * (1.0 - ab) + overlap + b * (1.0 - alpha);
            }
            destination[3] = alpha + ab * (1.0 - alpha);
        }
        BlendMode::Screen => {
            for channel in 0..3 {
                destination[channel] =
                    source[channel] + destination[channel] - source[channel] * destination[channel];
            }
            destination[3] = alpha + destination[3] - alpha * destination[3];
        }
        BlendMode::PlusLighter => {
            for channel in 0..3 {
                destination[channel] = (destination[channel] + source[channel]).min(1.0);
            }
            destination[3] = (destination[3] + alpha).min(1.0);
        }
        _ => {
            for channel in 0..3 {
                destination[channel] = destination[channel] * (1.0 - alpha) + source[channel];
            }
            destination[3] = alpha + destination[3] * (1.0 - alpha);
        }
    }
}
