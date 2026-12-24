//! Coverage rasterization via `zeno` into straight-alpha sRGB [`ImageData`].

use std::f32::consts::SQRT_2;

use meneau_core::{Color, ImageData, Point, Rect};
use zeno::{Cap, Command, Fill, Format, Join, Mask, Origin, PathData, Scratch, Stroke, Style};

use super::{FillRule, LineCap, LineJoin, Path, PathVerb, StrokeStyle, canonical_f32};

/// Per-window weighted cache budget (16 MiB).
pub(crate) const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum number of entries stored in [`PathRasterCache`](super::PathRasterCache).
pub(crate) const MAX_CACHE_ENTRIES: usize = 512;
/// Maximum total retained byte weight of a single cached entry (2 MiB).
pub(crate) const MAX_SINGLE_CACHE_ENTRY_BYTES: usize = 2 * 1024 * 1024;
/// Maximum physical pixel count for a single vector draw rasterization (4,194,304 px).
pub(crate) const MAX_SINGLE_RASTER_PIXELS: u64 = 4_194_304;
/// Per-frame uncached pixel budget to guard against pathological uncached draw loops.
pub(crate) const MAX_FRAME_UNCACHED_PIXELS: u64 = 16_777_216;

/// Subpixel origin phase quantization (1/16th of a physical pixel).
pub(crate) const SUBPIXEL_QUANT: i64 = 16;
/// Normalized command vertex quantization in device space (1/256th of a physical pixel,
/// matching `zeno`'s 24.8 fixed-point precision).
pub(crate) const COMMAND_QUANT: f64 = 256.0;
/// Anti-aliasing physical pixel padding around unclipped styled bounds.
const AA_PAD_PX: i64 = 2;
/// Tile band size in physical pixels (`512` matches `zeno`'s internal stack scanline band).
const TILE_DIM_PX: u32 = 512;
/// Safe device-space coordinate magnitude for `zeno`'s 24.8 fixed-point rasterizer.
const SAFE_ZENO_COORD_LIMIT: f64 = 2048.0;
/// Rasterizer version tag included in every cache key.
pub(crate) const RASTERIZER_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SanitizedStroke {
    pub(crate) width_bits: u32,
    pub(crate) cap: LineCap,
    pub(crate) join: LineJoin,
    pub(crate) miter_limit_bits: u32,
}

impl SanitizedStroke {
    pub(crate) fn from_style(style: StrokeStyle) -> Option<Self> {
        if !style.width.is_finite() || style.width <= 0.0 {
            return None;
        }
        let width = canonical_f32(style.width);
        let miter = if style.miter_limit.is_finite() && style.miter_limit >= 1.0 {
            canonical_f32(style.miter_limit)
        } else {
            1.0
        };
        Some(Self {
            width_bits: width.to_bits(),
            cap: style.cap,
            join: style.join,
            miter_limit_bits: miter.to_bits(),
        })
    }

    #[inline]
    pub(crate) fn width(self) -> f32 {
        f32::from_bits(self.width_bits)
    }

    #[inline]
    pub(crate) fn miter_limit(self) -> f32 {
        f32::from_bits(self.miter_limit_bits)
    }

    #[inline]
    fn logical_padding(self, has_joins: bool) -> Option<f32> {
        let half = self.width() * 0.5;
        let cap_factor = match self.cap {
            LineCap::Butt | LineCap::Round => 1.0,
            LineCap::Square => SQRT_2,
        };
        let factor = if has_joins {
            let join_factor = match self.join {
                LineJoin::Round | LineJoin::Bevel => 1.0,
                LineJoin::Miter => self.miter_limit().max(SQRT_2),
            };
            cap_factor.max(join_factor)
        } else {
            cap_factor
        };
        let pad = half * factor;
        if pad.is_finite() && pad >= 0.0 {
            Some(pad)
        } else {
            None
        }
    }

    /// Logical-pixel conservative expansion margin for caps and miter joins.
    pub(crate) fn logical_padding_for_commands(self, commands: &[PathVerb]) -> Option<f32> {
        self.logical_padding(commands_have_joins(commands))
    }
}

fn commands_have_joins(commands: &[PathVerb]) -> bool {
    let mut segs_in_subpath = 0usize;
    for &cmd in commands {
        match cmd {
            PathVerb::MoveTo(_) => segs_in_subpath = 0,
            PathVerb::LineTo(_) | PathVerb::QuadTo(_, _) | PathVerb::CubicTo(_, _, _) => {
                segs_in_subpath += 1;
                if segs_in_subpath >= 2 {
                    return true;
                }
            }
            PathVerb::Close => {
                if segs_in_subpath >= 1 {
                    return true;
                }
            }
        }
    }
    false
}

fn quant_commands_have_joins(commands: &[QuantVerb]) -> bool {
    let mut segs_in_subpath = 0usize;
    for &cmd in commands {
        match cmd {
            QuantVerb::MoveTo(_, _) => segs_in_subpath = 0,
            QuantVerb::LineTo(_, _)
            | QuantVerb::QuadTo(_, _, _, _)
            | QuantVerb::CubicTo(_, _, _, _, _, _) => {
                segs_in_subpath += 1;
                if segs_in_subpath >= 2 {
                    return true;
                }
            }
            QuantVerb::Close => {
                if segs_in_subpath >= 1 {
                    return true;
                }
            }
        }
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum VectorOp {
    Fill(FillRule),
    Stroke(SanitizedStroke),
}

pub(crate) struct RasterRequest<'a> {
    pub(crate) path: &'a Path,
    pub(crate) op: VectorOp,
    pub(crate) color: Color,
    pub(crate) clip: Rect,
    pub(crate) scale_factor: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct RasterOutput {
    pub(crate) dest_rect: Rect,
    pub(crate) image: ImageData,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum QuantVerb {
    MoveTo(i32, i32),
    LineTo(i32, i32),
    QuadTo(i32, i32, i32, i32),
    CubicTo(i32, i32, i32, i32, i32, i32),
    Close,
}

/// Prepared physical placement and cache key parameters for a visible vector draw.
pub(crate) struct PreparedRaster {
    pub(crate) dest_rect: Rect,
    pub(crate) phys_width: u32,
    pub(crate) phys_height: u32,
    pub(crate) total_pixels: u64,
    pub(crate) byte_len: usize,
    pub(crate) origin_in_buffer_x_q: i64,
    pub(crate) origin_in_buffer_y_q: i64,
    pub(crate) scale: f32,
    pub(crate) quant_commands: Option<Box<[QuantVerb]>>,
}

/// Expands raw logical path `bounds` for `op` plus a conservative anti-aliasing margin.
pub(crate) fn expand_bounds_for_op(
    raw: Rect,
    commands: &[PathVerb],
    op: VectorOp,
    scale_factor: f32,
) -> Option<(Rect, f32)> {
    if !raw.x.is_finite() || !raw.y.is_finite() || !raw.width.is_finite() || !raw.height.is_finite()
    {
        return None;
    }
    let stroke_pad = match op {
        VectorOp::Fill(_) => {
            if raw.width <= 0.0 || raw.height <= 0.0 {
                return None;
            }
            0.0
        }
        VectorOp::Stroke(stroke) => stroke.logical_padding_for_commands(commands)?,
    };
    let eff_scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        return None;
    };
    let aa_logical = (AA_PAD_PX as f32 + 1.0) / eff_scale;
    if !aa_logical.is_finite() {
        return None;
    }
    let total_pad = stroke_pad + aa_logical;
    if !total_pad.is_finite() {
        return None;
    }
    let x = raw.x - total_pad;
    let y = raw.y - total_pad;
    let w = raw.width + total_pad * 2.0;
    let h = raw.height + total_pad * 2.0;
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0
    {
        return None;
    }
    Some((Rect::new(x, y, w, h), stroke_pad))
}

#[inline]
fn f64_to_i64_checked(v: f64) -> Option<i64> {
    // Keep plenty of headroom away from i64::MIN/MAX so checked arithmetic cannot overflow.
    const LIMIT: f64 = 1.0e15;
    if v.is_finite() && (-LIMIT..=LIMIT).contains(&v) {
        Some(v.round() as i64)
    } else {
        None
    }
}

#[inline]
fn f64_floor_i64(v: f64) -> Option<i64> {
    const LIMIT: f64 = 1.0e15;
    if v.is_finite() && (-LIMIT..=LIMIT).contains(&v) {
        Some(v.floor() as i64)
    } else {
        None
    }
}

#[inline]
fn f64_ceil_i64(v: f64) -> Option<i64> {
    const LIMIT: f64 = 1.0e15;
    if v.is_finite() && (-LIMIT..=LIMIT).contains(&v) {
        Some(v.ceil() as i64)
    } else {
        None
    }
}

pub(crate) fn prepare_raster(req: &RasterRequest<'_>) -> Option<PreparedRaster> {
    if req.color.a == 0 || req.path.is_empty() || req.clip.is_empty() {
        return None;
    }
    if !req.scale_factor.is_finite() || req.scale_factor <= 0.0 {
        return None;
    }
    let scale = canonical_f32(req.scale_factor);
    let scale_f64 = f64::from(scale);

    let raw_bounds = req.path.bounds()?;
    let (expanded_logical, stroke_pad) =
        expand_bounds_for_op(raw_bounds, req.path.commands(), req.op, scale)?;

    // Clip in logical space FIRST so huge offscreen coordinates never overflow device conversion.
    let visible_logical = expanded_logical.intersect(req.clip);
    if visible_logical.is_empty() {
        return None;
    }

    // Physical clip bounds (derived from `req.clip`, which is bounded for visible windows).
    let clip_left_px = f64_floor_i64(f64::from(req.clip.x) * scale_f64)?;
    let clip_top_px = f64_floor_i64(f64::from(req.clip.y) * scale_f64)?;
    let clip_right_px = f64_ceil_i64(f64::from(req.clip.right()) * scale_f64)?;
    let clip_bottom_px = f64_ceil_i64(f64::from(req.clip.bottom()) * scale_f64)?;
    if clip_right_px <= clip_left_px || clip_bottom_px <= clip_top_px {
        return None;
    }

    // Compute translation-invariant physical bounds when the styled path coordinates fit in i64,
    // falling back cleanly to the clipped visible window when path coordinates are astronomical.
    let quant_f64 = SUBPIXEL_QUANT as f64;
    let raw_min_x_q = f64_to_i64_checked(f64::from(raw_bounds.x) * scale_f64 * quant_f64);
    let raw_min_y_q = f64_to_i64_checked(f64::from(raw_bounds.y) * scale_f64 * quant_f64);
    let pad_q = f64_to_i64_checked(f64::from(stroke_pad) * scale_f64 * quant_f64);
    let span_w_q = f64_to_i64_checked(
        (f64::from(raw_bounds.width) + f64::from(stroke_pad) * 2.0) * scale_f64 * quant_f64,
    );
    let span_h_q = f64_to_i64_checked(
        (f64::from(raw_bounds.height) + f64::from(stroke_pad) * 2.0) * scale_f64 * quant_f64,
    );

    let (phys_left, phys_top, phys_right, phys_bottom, origin_x_q, origin_y_q, can_quant_cmds) =
        if let (Some(bx_q), Some(by_q), Some(p_q), Some(sw_q), Some(sh_q)) =
            (raw_min_x_q, raw_min_y_q, pad_q, span_w_q, span_h_q)
            && let Some(styled_min_x_q) = bx_q.checked_sub(p_q)
            && let Some(styled_min_y_q) = by_q.checked_sub(p_q)
            && let Some(styled_max_x_q) = styled_min_x_q.checked_add(sw_q)
            && let Some(styled_max_y_q) = styled_min_y_q.checked_add(sh_q)
            && let Some(u_left) = styled_min_x_q
                .div_euclid(SUBPIXEL_QUANT)
                .checked_sub(AA_PAD_PX)
            && let Some(u_top) = styled_min_y_q
                .div_euclid(SUBPIXEL_QUANT)
                .checked_sub(AA_PAD_PX)
            && let Some(u_right) = styled_max_x_q
                .checked_add(SUBPIXEL_QUANT - 1)
                .map(|v| v.div_euclid(SUBPIXEL_QUANT))
                .and_then(|v| v.checked_add(AA_PAD_PX))
            && let Some(u_bottom) = styled_max_y_q
                .checked_add(SUBPIXEL_QUANT - 1)
                .map(|v| v.div_euclid(SUBPIXEL_QUANT))
                .and_then(|v| v.checked_add(AA_PAD_PX))
        {
            let left = u_left.max(clip_left_px);
            let top = u_top.max(clip_top_px);
            let right = u_right.min(clip_right_px);
            let bottom = u_bottom.min(clip_bottom_px);
            let ox_q = bx_q.checked_sub(left.checked_mul(SUBPIXEL_QUANT)?)?;
            let oy_q = by_q.checked_sub(top.checked_mul(SUBPIXEL_QUANT)?)?;
            (left, top, right, bottom, ox_q, oy_q, true)
        } else {
            // Astronomical path coordinates (e.g. -1e20..1e20) clipped by a finite viewport clip.
            let left = f64_floor_i64(f64::from(visible_logical.x) * scale_f64)?.max(clip_left_px);
            let top = f64_floor_i64(f64::from(visible_logical.y) * scale_f64)?.max(clip_top_px);
            let right =
                f64_ceil_i64(f64::from(visible_logical.right()) * scale_f64)?.min(clip_right_px);
            let bottom =
                f64_ceil_i64(f64::from(visible_logical.bottom()) * scale_f64)?.min(clip_bottom_px);
            (left, top, right, bottom, 0, 0, false)
        };

    let width_i64 = phys_right.checked_sub(phys_left)?;
    let height_i64 = phys_bottom.checked_sub(phys_top)?;
    if width_i64 <= 0 || height_i64 <= 0 {
        return None;
    }
    let phys_width = u32::try_from(width_i64).ok()?;
    let phys_height = u32::try_from(height_i64).ok()?;

    let total_pixels = u64::from(phys_width).checked_mul(u64::from(phys_height))?;
    if total_pixels == 0 || total_pixels > MAX_SINGLE_RASTER_PIXELS {
        return None;
    }
    let byte_len_u64 = total_pixels.checked_mul(4)?;
    let byte_len = usize::try_from(byte_len_u64).ok()?;

    let inv_scale = 1.0 / scale_f64;
    let dest_x = (phys_left as f64 * inv_scale) as f32;
    let dest_y = (phys_top as f64 * inv_scale) as f32;
    let dest_w = (f64::from(phys_width) * inv_scale) as f32;
    let dest_h = (f64::from(phys_height) * inv_scale) as f32;
    if !dest_x.is_finite()
        || !dest_y.is_finite()
        || !dest_w.is_finite()
        || !dest_h.is_finite()
        || dest_w <= 0.0
        || dest_h <= 0.0
    {
        return None;
    }
    let dest_rect = Rect::new(dest_x, dest_y, dest_w, dest_h);

    let path_origin = Point::new(raw_bounds.x, raw_bounds.y);
    let quant_commands = if can_quant_cmds && byte_len <= MAX_SINGLE_CACHE_ENTRY_BYTES {
        quantize_commands(req.path.commands(), path_origin, scale_f64)
    } else {
        None
    };

    Some(PreparedRaster {
        dest_rect,
        phys_width,
        phys_height,
        total_pixels,
        byte_len,
        origin_in_buffer_x_q: origin_x_q,
        origin_in_buffer_y_q: origin_y_q,
        scale,
        quant_commands,
    })
}

fn quantize_commands(commands: &[PathVerb], origin: Point, scale: f64) -> Option<Box<[QuantVerb]>> {
    let ox = f64::from(origin.x);
    let oy = f64::from(origin.y);
    let factor = scale * COMMAND_QUANT;
    let quant_pt = |p: Point| -> Option<(i32, i32)> {
        let qx = ((f64::from(p.x) - ox) * factor).round();
        let qy = ((f64::from(p.y) - oy) * factor).round();
        if !qx.is_finite()
            || !qy.is_finite()
            || qx < f64::from(i32::MIN + 1024)
            || qx > f64::from(i32::MAX - 1024)
            || qy < f64::from(i32::MIN + 1024)
            || qy > f64::from(i32::MAX - 1024)
        {
            return None;
        }
        Some((qx as i32, qy as i32))
    };

    let mut out = Vec::with_capacity(commands.len());
    for &cmd in commands {
        let q = match cmd {
            PathVerb::MoveTo(p) => {
                let (x, y) = quant_pt(p)?;
                QuantVerb::MoveTo(x, y)
            }
            PathVerb::LineTo(p) => {
                let (x, y) = quant_pt(p)?;
                QuantVerb::LineTo(x, y)
            }
            PathVerb::QuadTo(c, e) => {
                let (cx, cy) = quant_pt(c)?;
                let (ex, ey) = quant_pt(e)?;
                QuantVerb::QuadTo(cx, cy, ex, ey)
            }
            PathVerb::CubicTo(c1, c2, e) => {
                let (c1x, c1y) = quant_pt(c1)?;
                let (c2x, c2y) = quant_pt(c2)?;
                let (ex, ey) = quant_pt(e)?;
                QuantVerb::CubicTo(c1x, c1y, c2x, c2y, ex, ey)
            }
            PathVerb::Close => QuantVerb::Close,
        };
        out.push(q);
    }
    Some(out.into_boxed_slice())
}

#[derive(Clone, Copy)]
enum TileVerb {
    MoveTo(Pt64),
    LineTo(Pt64),
    QuadTo(Pt64, Pt64),
    CubicTo(Pt64, Pt64, Pt64),
    Close,
}

#[derive(Clone, Copy)]
enum RasterSource<'a> {
    Quantized {
        commands: &'a [QuantVerb],
        base_origin_x: f64,
        base_origin_y: f64,
    },
    Raw {
        commands: &'a [PathVerb],
        scale: f64,
        base_origin_x: f64,
        base_origin_y: f64,
    },
}

impl<'a> RasterSource<'a> {
    #[inline]
    fn len(self) -> usize {
        match self {
            Self::Quantized { commands, .. } => commands.len(),
            Self::Raw { commands, .. } => commands.len(),
        }
    }

    #[inline]
    fn has_joins(self) -> bool {
        match self {
            Self::Quantized { commands, .. } => quant_commands_have_joins(commands),
            Self::Raw { commands, .. } => commands_have_joins(commands),
        }
    }

    #[inline]
    fn iter_tile_verbs(self, tile_x: f64, tile_y: f64) -> TileVerbIter<'a> {
        match self {
            Self::Quantized {
                commands,
                base_origin_x,
                base_origin_y,
            } => TileVerbIter::Quantized {
                iter: commands.iter(),
                base_origin_x,
                base_origin_y,
                tile_x,
                tile_y,
            },
            Self::Raw {
                commands,
                scale,
                base_origin_x,
                base_origin_y,
            } => TileVerbIter::Raw {
                iter: commands.iter(),
                scale,
                base_origin_x,
                base_origin_y,
                tile_x,
                tile_y,
            },
        }
    }
}

enum TileVerbIter<'a> {
    Quantized {
        iter: std::slice::Iter<'a, QuantVerb>,
        base_origin_x: f64,
        base_origin_y: f64,
        tile_x: f64,
        tile_y: f64,
    },
    Raw {
        iter: std::slice::Iter<'a, PathVerb>,
        scale: f64,
        base_origin_x: f64,
        base_origin_y: f64,
        tile_x: f64,
        tile_y: f64,
    },
}

impl Iterator for TileVerbIter<'_> {
    type Item = TileVerb;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Quantized {
                iter,
                base_origin_x,
                base_origin_y,
                tile_x,
                tile_y,
            } => {
                let map_q = |qx: i32, qy: i32| Pt64 {
                    x: f64::from(qx) / COMMAND_QUANT + *base_origin_x - *tile_x,
                    y: f64::from(qy) / COMMAND_QUANT + *base_origin_y - *tile_y,
                };
                Some(match *iter.next()? {
                    QuantVerb::MoveTo(x, y) => TileVerb::MoveTo(map_q(x, y)),
                    QuantVerb::LineTo(x, y) => TileVerb::LineTo(map_q(x, y)),
                    QuantVerb::QuadTo(cx, cy, ex, ey) => {
                        TileVerb::QuadTo(map_q(cx, cy), map_q(ex, ey))
                    }
                    QuantVerb::CubicTo(c1x, c1y, c2x, c2y, ex, ey) => {
                        TileVerb::CubicTo(map_q(c1x, c1y), map_q(c2x, c2y), map_q(ex, ey))
                    }
                    QuantVerb::Close => TileVerb::Close,
                })
            }
            Self::Raw {
                iter,
                scale,
                base_origin_x,
                base_origin_y,
                tile_x,
                tile_y,
            } => {
                let map_p = |p: Point| Pt64 {
                    x: f64::from(p.x) * *scale - *base_origin_x - *tile_x,
                    y: f64::from(p.y) * *scale - *base_origin_y - *tile_y,
                };
                Some(match *iter.next()? {
                    PathVerb::MoveTo(p) => TileVerb::MoveTo(map_p(p)),
                    PathVerb::LineTo(p) => TileVerb::LineTo(map_p(p)),
                    PathVerb::QuadTo(c, e) => TileVerb::QuadTo(map_p(c), map_p(e)),
                    PathVerb::CubicTo(c1, c2, e) => {
                        TileVerb::CubicTo(map_p(c1), map_p(c2), map_p(e))
                    }
                    PathVerb::Close => TileVerb::Close,
                })
            }
        }
    }
}

/// Rasterizes a prepared vector draw into straight-alpha RGBA8 [`ImageData`], returning `None`
/// if all covered pixels are completely transparent or if safety limits are exceeded.
pub(crate) fn execute_raster(
    req: &RasterRequest<'_>,
    prep: &PreparedRaster,
    scratch: &mut Scratch,
    tile_mask: &mut Vec<u8>,
) -> Option<ImageData> {
    let mut rgba = vec![0u8; prep.byte_len];
    let mut any_visible = false;

    let scale_f64 = f64::from(prep.scale);
    // Reconstruct canonical device coordinates directly from `QuantVerb` whenever available
    // so cached rasterization is a pure function of `PathCacheKey` and independent of draw order.
    let source = if let Some(ref qcmds) = prep.quant_commands {
        RasterSource::Quantized {
            commands: qcmds,
            base_origin_x: (prep.origin_in_buffer_x_q as f64) / (SUBPIXEL_QUANT as f64),
            base_origin_y: (prep.origin_in_buffer_y_q as f64) / (SUBPIXEL_QUANT as f64),
        }
    } else {
        let phys_left_f64 = f64::from(prep.dest_rect.x) * scale_f64;
        let phys_top_f64 = f64::from(prep.dest_rect.y) * scale_f64;
        RasterSource::Raw {
            commands: req.path.commands(),
            scale: scale_f64,
            base_origin_x: phys_left_f64.round(),
            base_origin_y: phys_top_f64.round(),
        }
    };
    let has_joins = source.has_joins();

    let mut tile_y = 0u32;
    while tile_y < prep.phys_height {
        let th = (prep.phys_height - tile_y).min(TILE_DIM_PX);
        let mut tile_x = 0u32;
        while tile_x < prep.phys_width {
            let tw = (prep.phys_width - tile_x).min(TILE_DIM_PX);
            let mask_len = (tw as usize).checked_mul(th as usize)?;
            tile_mask.clear();
            tile_mask.resize(mask_len, 0);

            let rendered = rasterize_tile(
                source,
                has_joins,
                req.op,
                scale_f64,
                f64::from(tile_x),
                f64::from(tile_y),
                tw,
                th,
                scratch,
                tile_mask,
            );

            if rendered
                && write_tile_straight_rgba8(
                    tile_mask,
                    tw,
                    th,
                    tile_x,
                    tile_y,
                    prep.phys_width,
                    req.color,
                    &mut rgba,
                )
            {
                any_visible = true;
            }

            tile_x += tw;
        }
        tile_y += th;
    }

    if !any_visible {
        return None;
    }
    ImageData::from_rgba8(prep.phys_width, prep.phys_height, rgba).ok()
}

/// Converts A8 coverage into straight-alpha sRGB RGBA8 (`R = color.r, G = color.g, B = color.b,
/// A = round(color.a * coverage / 255)`, normalized to `[0, 0, 0, 0]` when `A == 0`).
#[allow(clippy::too_many_arguments)]
fn write_tile_straight_rgba8(
    mask: &[u8],
    tw: u32,
    th: u32,
    tile_x: u32,
    tile_y: u32,
    dst_width: u32,
    color: Color,
    dst_rgba: &mut [u8],
) -> bool {
    let mut wrote_nonzero = false;
    let color_a = u32::from(color.a);
    let tw_usize = tw as usize;
    let dst_stride = (dst_width as usize) * 4;

    for row in 0..(th as usize) {
        let mask_row_start = row * tw_usize;
        let Some(mask_row) = mask.get(mask_row_start..mask_row_start + tw_usize) else {
            break;
        };
        let dst_row_offset = ((tile_y as usize) + row) * dst_stride + (tile_x as usize) * 4;
        let Some(dst_row) = dst_rgba.get_mut(dst_row_offset..dst_row_offset + tw_usize * 4) else {
            break;
        };
        for (col, &cov) in mask_row.iter().enumerate() {
            if cov == 0 {
                continue;
            }
            let alpha = ((color_a * u32::from(cov) + 127) / 255) as u8;
            if alpha == 0 {
                continue;
            }
            let px = col * 4;
            if let Some(pixel) = dst_row.get_mut(px..px + 4) {
                pixel[0] = color.r;
                pixel[1] = color.g;
                pixel[2] = color.b;
                pixel[3] = alpha;
                wrote_nonzero = true;
            }
        }
    }
    wrote_nonzero
}

struct ZenoCommandSlice<'a>(&'a [Command]);

impl<'a> PathData for ZenoCommandSlice<'a> {
    type Commands = std::iter::Copied<std::slice::Iter<'a, Command>>;

    fn commands(&self) -> Self::Commands {
        self.0.iter().copied()
    }
}

#[inline]
fn map_fill_rule(rule: FillRule) -> Fill {
    match rule {
        FillRule::NonZero => Fill::NonZero,
        FillRule::EvenOdd => Fill::EvenOdd,
    }
}

#[inline]
fn map_cap(cap: LineCap) -> Cap {
    match cap {
        LineCap::Butt => Cap::Butt,
        LineCap::Round => Cap::Round,
        LineCap::Square => Cap::Square,
    }
}

#[inline]
fn map_join(join: LineJoin) -> Join {
    match join {
        LineJoin::Miter => Join::Miter,
        LineJoin::Round => Join::Round,
        LineJoin::Bevel => Join::Bevel,
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_tile(
    source: RasterSource<'_>,
    has_joins: bool,
    op: VectorOp,
    scale: f64,
    tile_x: f64,
    tile_y: f64,
    tw: u32,
    th: u32,
    scratch: &mut Scratch,
    mask_out: &mut [u8],
) -> bool {
    let stroke_dev_opt = match op {
        VectorOp::Fill(_) => None,
        VectorOp::Stroke(s) => {
            let w_dev = f64::from(s.width()) * scale;
            let pad_dev = f64::from(s.logical_padding(has_joins).unwrap_or(0.0)) * scale;
            if !w_dev.is_finite() || w_dev <= 0.0 || !pad_dev.is_finite() {
                return false;
            }
            Some((s, w_dev, pad_dev))
        }
    };

    // Fast path check: if every transformed vertex fits comfortably inside zeno's safe
    // fixed-point range [-2048, 2048] and stroke excursion fits as well, feed directly to zeno.
    let stroke_fits_fast = stroke_dev_opt.is_none_or(|(_, _, pad)| pad <= 1024.0);
    let all_coords_safe = stroke_fits_fast
        && source.iter_tile_verbs(tile_x, tile_y).all(|cmd| {
            let ok = |p: Pt64| {
                p.x.is_finite()
                    && p.y.is_finite()
                    && (-SAFE_ZENO_COORD_LIMIT..=SAFE_ZENO_COORD_LIMIT).contains(&p.x)
                    && (-SAFE_ZENO_COORD_LIMIT..=SAFE_ZENO_COORD_LIMIT).contains(&p.y)
            };
            match cmd {
                TileVerb::MoveTo(p) | TileVerb::LineTo(p) => ok(p),
                TileVerb::QuadTo(c, e) => ok(c) && ok(e),
                TileVerb::CubicTo(c1, c2, e) => ok(c1) && ok(c2) && ok(e),
                TileVerb::Close => true,
            }
        });

    if all_coords_safe {
        let mut zeno_cmds = Vec::with_capacity(source.len());
        for cmd in source.iter_tile_verbs(tile_x, tile_y) {
            let zc = match cmd {
                TileVerb::MoveTo(p) => Command::MoveTo(zeno::Point::new(p.x as f32, p.y as f32)),
                TileVerb::LineTo(p) => Command::LineTo(zeno::Point::new(p.x as f32, p.y as f32)),
                TileVerb::QuadTo(c, e) => Command::QuadTo(
                    zeno::Point::new(c.x as f32, c.y as f32),
                    zeno::Point::new(e.x as f32, e.y as f32),
                ),
                TileVerb::CubicTo(c1, c2, e) => Command::CurveTo(
                    zeno::Point::new(c1.x as f32, c1.y as f32),
                    zeno::Point::new(c2.x as f32, c2.y as f32),
                    zeno::Point::new(e.x as f32, e.y as f32),
                ),
                TileVerb::Close => Command::Close,
            };
            zeno_cmds.push(zc);
        }
        return render_zeno_commands(&zeno_cmds, op, scale, tw, th, scratch, mask_out);
    }

    // Large-coordinate / large-stroke fallback: flatten curves in f64 (only refining sub-curves
    // near the tile!) and clip in f64 to a bounded tile margin before calling `zeno::Mask`.
    let tw_f64 = f64::from(tw);
    let th_f64 = f64::from(th);

    match op {
        VectorOp::Fill(rule) => {
            let clip_box = ClipBox {
                min_x: -16.0,
                min_y: -16.0,
                max_x: tw_f64 + 16.0,
                max_y: th_f64 + 16.0,
            };
            let zeno_cmds = flatten_and_clip_fill(source.iter_tile_verbs(tile_x, tile_y), clip_box);
            if zeno_cmds.is_empty() {
                return false;
            }
            render_zeno_commands(
                &zeno_cmds,
                VectorOp::Fill(rule),
                scale,
                tw,
                th,
                scratch,
                mask_out,
            )
        }
        VectorOp::Stroke(_) => {
            let Some((s, w_dev, pad_dev)) = stroke_dev_opt else {
                return false;
            };
            if pad_dev <= 1400.0 {
                let margin = pad_dev + 16.0;
                let clip_box = ClipBox {
                    min_x: -margin,
                    min_y: -margin,
                    max_x: tw_f64 + margin,
                    max_y: th_f64 + margin,
                };
                let zeno_cmds =
                    flatten_and_clip_stroke(source.iter_tile_verbs(tile_x, tile_y), clip_box);
                if zeno_cmds.is_empty() {
                    return false;
                }
                render_zeno_commands(&zeno_cmds, op, scale, tw, th, scratch, mask_out)
            } else if w_dev <= 1.0e7 {
                // Giant stroke width on moderate coordinates: clip centerline to `pad_dev + 16`,
                // expand stroke in f32 via `zeno::apply`, then polygon-clip the filled outline
                // to `[-16, tw + 16] x [-16, th + 16]` so zeno's fixed-point rasterizer stays safe.
                let margin = pad_dev + 16.0;
                let wide_box = ClipBox {
                    min_x: -margin,
                    min_y: -margin,
                    max_x: tw_f64 + margin,
                    max_y: th_f64 + margin,
                };
                let centerline =
                    flatten_and_clip_stroke(source.iter_tile_verbs(tile_x, tile_y), wide_box);
                if centerline.is_empty() {
                    return false;
                }
                let mut stroke = Stroke::new(w_dev as f32);
                stroke
                    .cap(map_cap(s.cap))
                    .join(map_join(s.join))
                    .miter_limit(s.miter_limit());
                let mut outline = Vec::new();
                scratch.apply(ZenoCommandSlice(&centerline), stroke, None, &mut outline);
                let tight_box = ClipBox {
                    min_x: -16.0,
                    min_y: -16.0,
                    max_x: tw_f64 + 16.0,
                    max_y: th_f64 + 16.0,
                };
                let clipped_outline = clip_zeno_fill_commands(&outline, tight_box);
                if clipped_outline.is_empty() {
                    return false;
                }
                render_zeno_commands(
                    &clipped_outline,
                    VectorOp::Fill(FillRule::NonZero),
                    scale,
                    tw,
                    th,
                    scratch,
                    mask_out,
                )
            } else {
                false
            }
        }
    }
}

fn render_zeno_commands(
    zeno_cmds: &[Command],
    op: VectorOp,
    scale: f64,
    tw: u32,
    th: u32,
    scratch: &mut Scratch,
    mask_out: &mut [u8],
) -> bool {
    // Final invariant guard before entering `zeno` (which internally uses 24.8 fixed-point).
    let safe = zeno_cmds.iter().all(|cmd| {
        let pt_ok = |p: zeno::Point| {
            p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 3500.0 && p.y.abs() <= 3500.0
        };
        match *cmd {
            Command::MoveTo(p) | Command::LineTo(p) => pt_ok(p),
            Command::QuadTo(c, e) => pt_ok(c) && pt_ok(e),
            Command::CurveTo(c1, c2, e) => pt_ok(c1) && pt_ok(c2) && pt_ok(e),
            Command::Close => true,
        }
    });
    if !safe {
        return false;
    }

    let mut mask = Mask::with_scratch(ZenoCommandSlice(zeno_cmds), scratch);
    mask.format(Format::Alpha)
        .origin(Origin::TopLeft)
        .size(tw, th);
    match op {
        VectorOp::Fill(rule) => {
            mask.style(Style::Fill(map_fill_rule(rule)));
        }
        VectorOp::Stroke(s) => {
            let width_dev = (f64::from(s.width()) * scale) as f32;
            if !width_dev.is_finite() || width_dev <= 0.0 || width_dev > 3000.0 {
                return false;
            }
            let mut stroke = Stroke::new(width_dev);
            stroke
                .cap(map_cap(s.cap))
                .join(map_join(s.join))
                .miter_limit(s.miter_limit());
            mask.style(Style::Stroke(stroke));
        }
    }
    mask.render_into(mask_out, None);
    true
}

#[derive(Clone, Copy)]
struct Pt64 {
    x: f64,
    y: f64,
}

#[derive(Clone, Copy)]
struct ClipBox {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl ClipBox {
    #[inline]
    fn contains(self, p: Pt64) -> bool {
        p.x >= self.min_x && p.x <= self.max_x && p.y >= self.min_y && p.y <= self.max_y
    }

    /// Returns `true` when the convex hull of `pts` lies strictly inside a single exterior
    /// half-plane of `self`, so replacing the curve by its chord cannot touch `self` or
    /// alter winding numbers inside `self`.
    fn hull_strictly_outside_one_side(self, pts: &[Pt64]) -> bool {
        pts.iter().all(|p| p.x < self.min_x)
            || pts.iter().all(|p| p.x > self.max_x)
            || pts.iter().all(|p| p.y < self.min_y)
            || pts.iter().all(|p| p.y > self.max_y)
    }
}

const MAX_FLATTEN_DEPTH: u8 = 40;
const FLATTEN_TOL_SQ: f64 = 0.15 * 0.15;

fn flatten_quad_near_box(
    p0: Pt64,
    p1: Pt64,
    p2: Pt64,
    clip: ClipBox,
    depth: u8,
    out: &mut Vec<Pt64>,
) {
    if !p0.x.is_finite()
        || !p0.y.is_finite()
        || !p1.x.is_finite()
        || !p1.y.is_finite()
        || !p2.x.is_finite()
        || !p2.y.is_finite()
    {
        return;
    }
    if depth >= MAX_FLATTEN_DEPTH || clip.hull_strictly_outside_one_side(&[p0, p1, p2]) {
        out.push(p2);
        return;
    }
    let mx = 0.25 * (p0.x + 2.0 * p1.x + p2.x);
    let my = 0.25 * (p0.y + 2.0 * p1.y + p2.y);
    let chord_mx = 0.5 * (p0.x + p2.x);
    let chord_my = 0.5 * (p0.y + p2.y);
    let dx = mx - chord_mx;
    let dy = my - chord_my;
    if dx * dx + dy * dy <= FLATTEN_TOL_SQ {
        out.push(p2);
        return;
    }
    let p01 = Pt64 {
        x: 0.5 * (p0.x + p1.x),
        y: 0.5 * (p0.y + p1.y),
    };
    let p12 = Pt64 {
        x: 0.5 * (p1.x + p2.x),
        y: 0.5 * (p1.y + p2.y),
    };
    let mid = Pt64 { x: mx, y: my };
    flatten_quad_near_box(p0, p01, mid, clip, depth + 1, out);
    flatten_quad_near_box(mid, p12, p2, clip, depth + 1, out);
}

fn flatten_cubic_near_box(
    p0: Pt64,
    p1: Pt64,
    p2: Pt64,
    p3: Pt64,
    clip: ClipBox,
    depth: u8,
    out: &mut Vec<Pt64>,
) {
    if !p0.x.is_finite()
        || !p0.y.is_finite()
        || !p1.x.is_finite()
        || !p1.y.is_finite()
        || !p2.x.is_finite()
        || !p2.y.is_finite()
        || !p3.x.is_finite()
        || !p3.y.is_finite()
    {
        return;
    }
    if depth >= MAX_FLATTEN_DEPTH || clip.hull_strictly_outside_one_side(&[p0, p1, p2, p3]) {
        out.push(p3);
        return;
    }
    let ux = 3.0 * p1.x - 2.0 * p0.x - p3.x;
    let uy = 3.0 * p1.y - 2.0 * p0.y - p3.y;
    let vx = 3.0 * p2.x - 2.0 * p3.x - p0.x;
    let vy = 3.0 * p2.y - 2.0 * p3.y - p0.y;
    let err_sq = ux.mul_add(ux, uy * uy).max(vx.mul_add(vx, vy * vy));
    if err_sq <= 16.0 * FLATTEN_TOL_SQ {
        out.push(p3);
        return;
    }
    let p01 = Pt64 {
        x: 0.5 * (p0.x + p1.x),
        y: 0.5 * (p0.y + p1.y),
    };
    let p12 = Pt64 {
        x: 0.5 * (p1.x + p2.x),
        y: 0.5 * (p1.y + p2.y),
    };
    let p23 = Pt64 {
        x: 0.5 * (p2.x + p3.x),
        y: 0.5 * (p2.y + p3.y),
    };
    let p012 = Pt64 {
        x: 0.5 * (p01.x + p12.x),
        y: 0.5 * (p01.y + p12.y),
    };
    let p123 = Pt64 {
        x: 0.5 * (p12.x + p23.x),
        y: 0.5 * (p12.y + p23.y),
    };
    let mid = Pt64 {
        x: 0.5 * (p012.x + p123.x),
        y: 0.5 * (p012.y + p123.y),
    };
    flatten_cubic_near_box(p0, p01, p012, mid, clip, depth + 1, out);
    flatten_cubic_near_box(mid, p123, p23, p3, clip, depth + 1, out);
}

fn flatten_subpaths(
    verbs: impl IntoIterator<Item = TileVerb>,
    clip: ClipBox,
) -> Vec<(Vec<Pt64>, bool)> {
    let mut subpaths = Vec::new();
    let mut current_pts: Vec<Pt64> = Vec::new();
    let mut closed = false;

    for cmd in verbs {
        match cmd {
            TileVerb::MoveTo(p) => {
                if current_pts.len() >= 2 {
                    subpaths.push((std::mem::take(&mut current_pts), closed));
                } else {
                    current_pts.clear();
                }
                closed = false;
                current_pts.push(p);
            }
            TileVerb::LineTo(p) => {
                current_pts.push(p);
            }
            TileVerb::QuadTo(c, e) => {
                if let Some(&p0) = current_pts.last() {
                    flatten_quad_near_box(p0, c, e, clip, 0, &mut current_pts);
                }
            }
            TileVerb::CubicTo(c1, c2, e) => {
                if let Some(&p0) = current_pts.last() {
                    flatten_cubic_near_box(p0, c1, c2, e, clip, 0, &mut current_pts);
                }
            }
            TileVerb::Close => {
                closed = true;
                if current_pts.len() >= 2 {
                    subpaths.push((std::mem::take(&mut current_pts), true));
                } else {
                    current_pts.clear();
                }
            }
        }
    }
    if current_pts.len() >= 2 {
        subpaths.push((current_pts, closed));
    }
    subpaths
}

fn sutherland_hodgman_clip(poly: &[Pt64], clip: ClipBox) -> Vec<Pt64> {
    fn clip_edge(
        pts: &[Pt64],
        inside: impl Fn(Pt64) -> bool,
        intersect: impl Fn(Pt64, Pt64) -> Pt64,
    ) -> Vec<Pt64> {
        let mut out = Vec::with_capacity(pts.len());
        let Some(&prev_init) = pts.last() else {
            return out;
        };
        let mut s = prev_init;
        let mut s_in = inside(s);
        for &e in pts {
            let e_in = inside(e);
            if e_in {
                if !s_in {
                    out.push(intersect(s, e));
                }
                out.push(e);
            } else if s_in {
                out.push(intersect(s, e));
            }
            s = e;
            s_in = e_in;
        }
        out
    }

    let pts = clip_edge(
        poly,
        |p| p.x >= clip.min_x,
        |a, b| {
            let dx = b.x - a.x;
            let t = if dx.abs() > 1e-18 {
                ((clip.min_x - a.x) / dx).clamp(0.0, 1.0)
            } else {
                0.0
            };
            Pt64 {
                x: clip.min_x,
                y: a.y + (b.y - a.y) * t,
            }
        },
    );
    let pts = clip_edge(
        &pts,
        |p| p.x <= clip.max_x,
        |a, b| {
            let dx = b.x - a.x;
            let t = if dx.abs() > 1e-18 {
                ((clip.max_x - a.x) / dx).clamp(0.0, 1.0)
            } else {
                0.0
            };
            Pt64 {
                x: clip.max_x,
                y: a.y + (b.y - a.y) * t,
            }
        },
    );
    let pts = clip_edge(
        &pts,
        |p| p.y >= clip.min_y,
        |a, b| {
            let dy = b.y - a.y;
            let t = if dy.abs() > 1e-18 {
                ((clip.min_y - a.y) / dy).clamp(0.0, 1.0)
            } else {
                0.0
            };
            Pt64 {
                x: a.x + (b.x - a.x) * t,
                y: clip.min_y,
            }
        },
    );
    clip_edge(
        &pts,
        |p| p.y <= clip.max_y,
        |a, b| {
            let dy = b.y - a.y;
            let t = if dy.abs() > 1e-18 {
                ((clip.max_y - a.y) / dy).clamp(0.0, 1.0)
            } else {
                0.0
            };
            Pt64 {
                x: a.x + (b.x - a.x) * t,
                y: clip.max_y,
            }
        },
    )
}

fn flatten_and_clip_fill(verbs: impl IntoIterator<Item = TileVerb>, clip: ClipBox) -> Vec<Command> {
    let subpaths = flatten_subpaths(verbs, clip);
    let mut out = Vec::new();
    for (pts, _) in subpaths {
        if pts.len() < 3 {
            continue;
        }
        let clipped = sutherland_hodgman_clip(&pts, clip);
        if let Some((&first, rest)) = clipped.split_first()
            && rest.len() >= 2
        {
            out.push(Command::MoveTo(zeno::Point::new(
                first.x as f32,
                first.y as f32,
            )));
            for &p in rest {
                out.push(Command::LineTo(zeno::Point::new(p.x as f32, p.y as f32)));
            }
            out.push(Command::Close);
        }
    }
    out
}

fn clip_zeno_fill_commands(commands: &[Command], clip: ClipBox) -> Vec<Command> {
    let to_pt = |p: zeno::Point| Pt64 {
        x: f64::from(p.x),
        y: f64::from(p.y),
    };
    let verbs = commands.iter().copied().map(|cmd| match cmd {
        Command::MoveTo(p) => TileVerb::MoveTo(to_pt(p)),
        Command::LineTo(p) => TileVerb::LineTo(to_pt(p)),
        Command::QuadTo(c, e) => TileVerb::QuadTo(to_pt(c), to_pt(e)),
        Command::CurveTo(c1, c2, e) => TileVerb::CubicTo(to_pt(c1), to_pt(c2), to_pt(e)),
        Command::Close => TileVerb::Close,
    });
    flatten_and_clip_fill(verbs, clip)
}

/// Liang-Barsky parametric segment clipper against `clip`.
fn clip_segment(a: Pt64, b: Pt64, clip: ClipBox) -> Option<(Pt64, Pt64, bool, bool)> {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    if dx == 0.0 && dy == 0.0 {
        return clip.contains(a).then_some((a, b, false, false));
    }
    let mut t0 = 0.0f64;
    let mut t1 = 1.0f64;
    for (p, q) in [
        (-dx, a.x - clip.min_x),
        (dx, clip.max_x - a.x),
        (-dy, a.y - clip.min_y),
        (dy, clip.max_y - a.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    let c0 = if t0 > 0.0 {
        Pt64 {
            x: (a.x + dx * t0).clamp(clip.min_x, clip.max_x),
            y: (a.y + dy * t0).clamp(clip.min_y, clip.max_y),
        }
    } else {
        a
    };
    let c1 = if t1 < 1.0 {
        Pt64 {
            x: (a.x + dx * t1).clamp(clip.min_x, clip.max_x),
            y: (a.y + dy * t1).clamp(clip.min_y, clip.max_y),
        }
    } else {
        b
    };
    Some((c0, c1, t0 > 0.0, t1 < 1.0))
}

fn flatten_and_clip_stroke(
    verbs: impl IntoIterator<Item = TileVerb>,
    clip: ClipBox,
) -> Vec<Command> {
    let subpaths = flatten_subpaths(verbs, clip);
    let mut out = Vec::new();

    for (mut pts, is_closed) in subpaths {
        let all_inside = pts.iter().all(|&p| clip.contains(p));
        if all_inside {
            if let Some((&first, rest)) = pts.split_first() {
                out.push(Command::MoveTo(zeno::Point::new(
                    first.x as f32,
                    first.y as f32,
                )));
                for &p in rest {
                    out.push(Command::LineTo(zeno::Point::new(p.x as f32, p.y as f32)));
                }
                if is_closed {
                    out.push(Command::Close);
                }
            }
            continue;
        }

        if is_closed {
            if pts.len() > 2
                && let (Some(first), Some(last)) = (pts.first(), pts.last())
                && first.x == last.x
                && first.y == last.y
            {
                pts.pop();
            }
            if let Some(outside_idx) = pts.iter().position(|&p| !clip.contains(p)) {
                pts.rotate_left(outside_idx);
            }
            if let Some(&first) = pts.first() {
                pts.push(first);
            }
        }

        let mut active = false;
        for pair in pts.windows(2) {
            let a = pair[0];
            let b = pair[1];
            match clip_segment(a, b, clip) {
                Some((c0, c1, clipped_start, clipped_end)) => {
                    if !active || clipped_start {
                        out.push(Command::MoveTo(zeno::Point::new(c0.x as f32, c0.y as f32)));
                    }
                    out.push(Command::LineTo(zeno::Point::new(c1.x as f32, c1.y as f32)));
                    active = !clipped_end;
                }
                None => {
                    active = false;
                }
            }
        }
    }

    out
}
