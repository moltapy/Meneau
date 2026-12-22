//! CPU glyph rasterization, subpixel placement, rotation, and in-scene text layout.

use meneau_core::{BlendMode, Color, Point, QuarterTurn, Rect};
use meneau_text::{GlyphContent, GlyphImage, GlyphRasterizer};

use crate::{
    EffectiveClip, RenderError, SUBPIXEL_PHASES, rotate_rect_about, scene_text_has_visible_color,
    subpixel_origin,
};

use super::blend::blend;
use super::geometry::{clip_coverage, finite_rect, inside_bounds};
use super::shapes::fill_rect;
use super::{BlendSpace, CpuGlyphKey, GlyphCache};

/// Builds the shaping style of an in-scene text run.
///
/// The GPU backend builds the same style for the same run, so a run shapes the
/// same way on both backends, including the fallbacks for a font size and a
/// line height that are not usable.
/// Returns the color of one glyph of a run.
///
/// The last span that contains the glyph's byte wins, exactly as the GPU
/// backend resolves it, so a run that styles the same byte twice paints the
/// same color on both backends.
fn span_color(
    run: &meneau_core::SceneTextRun,
    row_byte_offset: usize,
    glyph: &meneau_text::ShapedGlyph,
) -> Color {
    let absolute = row_byte_offset.saturating_add(glyph.start);
    run.spans
        .iter()
        .rev()
        .find(|span| span.range.contains(&absolute))
        .and_then(|span| span.color)
        .unwrap_or(run.color)
}

/// Paints one in-scene text run, honouring spans, wrapping and direction.
///
/// This mirrors `GpuRenderer::emit_scene_text` line for line: the text is split
/// on newlines and every paragraph is shaped on its own, a wrapped paragraph
/// shapes every row against the run's width and places it at the row's top, an
/// unwrapped paragraph starts a right-to-left line at the right edge, and every
/// glyph takes the color of the span that contains its byte in the whole run.
/// A single-paragraph run keeps its line vertically centred in `bounds`, while
/// a multi-paragraph run stacks its paragraphs from the top of `bounds`.
/// A shaping failure is returned instead of leaving the run silently
/// unpainted.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_scene_text(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    run: &meneau_core::SceneTextRun,
    style: &meneau_text::TextStyle,
    clip: EffectiveClip<'_>,
    rasterizer: &mut dyn GlyphRasterizer,
    cache: &mut GlyphCache,
) -> Result<(), RenderError> {
    if run.text.is_empty()
        || !scene_text_has_visible_color(run)
        || !finite_rect(run.bounds)
        || clip.rect.is_empty()
        || !finite_rect(clip.rect)
    {
        return Ok(());
    }
    let line_height = style.line_height;
    let has_span_bg = run.decoration == meneau_core::TextDecoration::Wavy
        || run.rotation == QuarterTurn::None
            && run
                .spans
                .iter()
                .any(|span| span.background.is_some_and(|c| c.a > 0));
    let raw_text: &str = run.text.as_ref();
    let has_newlines = raw_text.contains('\n');
    let mut cursor_y = run.bounds.y;
    let mut para_offset = 0usize;
    for para in raw_text.split('\n') {
        let para_clean = para.strip_suffix('\r').unwrap_or(para);
        if para_clean.is_empty() {
            cursor_y += line_height;
            para_offset += para.len() + 1;
            continue;
        }
        if run.wrap && run.bounds.width > 0.0 {
            if let Some(wrapped) = match meneau_text::LineLayout::scene_rows(run) {
                Some(retained) => Some(retained),
                None => rasterizer.shape_scene_wrapped(para_clean, style, run.bounds.width)?,
            } {
                for row in &wrapped.rows {
                    let origin = Point::new(run.bounds.x, cursor_y + row.top);
                    let pivot = run.pivot.unwrap_or(origin);
                    if has_span_bg {
                        for (bg_rect, bg_color) in crate::span_background_rects(
                            run,
                            &row.line,
                            origin,
                            para_offset + row.range.start,
                            line_height,
                            clip.rect,
                        ) {
                            fill_rect(
                                pixels,
                                space,
                                width,
                                height,
                                bg_rect,
                                bg_color,
                                [3.0, 3.0],
                                clip,
                                BlendMode::Normal,
                            );
                        }
                    }
                    paint_shaped_line(
                        pixels,
                        space,
                        width,
                        height,
                        &row.line,
                        origin,
                        clip,
                        |glyph| span_color(run, para_offset + row.range.start, glyph),
                        run.rotation,
                        pivot,
                        rasterizer,
                        cache,
                    )?;
                }
                cursor_y += wrapped.height.max(line_height);
            } else {
                cursor_y += line_height;
            }
        } else if let Some(shaped) = match meneau_text::LineLayout::scene_line(run) {
            Some(retained) => Some(retained),
            None => rasterizer.shape_scene_line(para_clean, style)?,
        } {
            let x = if run.direction.is_rtl() {
                (run.bounds.right() - shaped.width).max(run.bounds.x)
            } else {
                run.bounds.x
            };
            let y = if has_newlines {
                cursor_y
            } else {
                run.bounds.y + ((run.bounds.height - shaped.line_height) * 0.5).max(0.0)
            };
            let origin = Point::new(x, y);
            let pivot = run.pivot.unwrap_or(origin);
            if has_span_bg {
                for (bg_rect, bg_color) in crate::span_background_rects(
                    run,
                    &shaped,
                    origin,
                    para_offset,
                    line_height,
                    clip.rect,
                ) {
                    fill_rect(
                        pixels,
                        space,
                        width,
                        height,
                        bg_rect,
                        bg_color,
                        [3.0, 3.0],
                        clip,
                        BlendMode::Normal,
                    );
                }
            }
            paint_shaped_line(
                pixels,
                space,
                width,
                height,
                &shaped,
                origin,
                clip,
                |glyph| span_color(run, para_offset, glyph),
                run.rotation,
                pivot,
                rasterizer,
                cache,
            )?;
            cursor_y += shaped.line_height.max(line_height);
        } else {
            cursor_y += line_height;
        }
        para_offset += para.len() + 1;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_shaped_line(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    line: &meneau_text::ShapedLine,
    origin: Point,
    clip: EffectiveClip<'_>,
    color_of: impl Fn(&meneau_text::ShapedGlyph) -> Color,
    rotation: QuarterTurn,
    pivot: Point,
    rasterizer: &mut dyn GlyphRasterizer,
    cache: &mut GlyphCache,
) -> Result<(), RenderError> {
    if clip.rect.is_empty() {
        return Ok(());
    }
    let baseline = (origin.y + line.ascent).round();
    for glyph in &line.glyphs {
        let color = color_of(glyph);
        if color.a == 0 {
            continue;
        }
        let (base_x, phase) = if rotation == QuarterTurn::None {
            subpixel_origin(origin.x + glyph.x)
        } else {
            ((origin.x + glyph.x).round(), 0)
        };
        let key = CpuGlyphKey {
            font: glyph.font,
            glyph_id: glyph.glyph_id,
            font_size_bits: glyph.font_size.to_bits(),
            weight: line.style.weight,
            phase,
            fake_italic: glyph.fake_italic,
        };
        let subpixel_x = f32::from(phase) / f32::from(SUBPIXEL_PHASES);
        let image = cache.get_or_insert_with(key, || {
            rasterizer
                .rasterize_subpixel(glyph, line.style.weight, subpixel_x)
                .map_err(RenderError::from)
        })?;
        if image.is_empty() {
            continue;
        }
        let x = (base_x + image.left() as f32).round() as i64;
        let y = (baseline + glyph.y - image.top() as f32).round() as i64;
        let glyph_rect = Rect::new(
            x as f32,
            y as f32,
            image.width() as f32,
            image.height() as f32,
        );
        if !finite_rect(glyph_rect) {
            continue;
        }
        let rotated_bounds = rotate_rect_about(glyph_rect, rotation, pivot);
        if !finite_rect(rotated_bounds) || rotated_bounds.intersect(clip.rect).is_empty() {
            continue;
        }
        if rotation == QuarterTurn::None {
            paint_glyph_pixels(
                pixels,
                space,
                width,
                height,
                clip,
                image,
                color,
                |column, row| (x + column as i64, y + row as i64),
            )?;
        } else {
            paint_rotated_glyph_pixels(
                pixels, space, width, height, clip, image, color, glyph_rect, rotation, pivot,
            )?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_glyph_pixels(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    clip: EffectiveClip<'_>,
    image: &GlyphImage,
    color: Color,
    destination: impl Fn(usize, usize) -> (i64, i64),
) -> Result<(), RenderError> {
    validate_glyph_image(image)?;
    for row in 0..image.height() {
        for column in 0..image.width() {
            let (destination_x, destination_y) = destination(column as usize, row as usize);
            if destination_x < 0
                || destination_y < 0
                || destination_x >= i64::from(width)
                || destination_y >= i64::from(height)
            {
                continue;
            }
            let center_x = destination_x as f32 + 0.5;
            let center_y = destination_y as f32 + 0.5;
            let clip_cov = clip_coverage(clip, center_x, center_y);
            if clip_cov <= 0.0 {
                continue;
            }
            let Some((source, alpha)) =
                glyph_texel(image, space, color, column as usize, row as usize)
            else {
                continue;
            };
            let offset = destination_y as usize * width as usize + destination_x as usize;
            blend(
                &mut pixels[offset],
                source,
                alpha * clip_cov,
                BlendMode::Normal,
            );
        }
    }
    Ok(())
}

/// Checks that the data of a glyph image matches its dimensions.
fn validate_glyph_image(image: &GlyphImage) -> Result<(), RenderError> {
    let pixels = image.width() as usize * image.height() as usize;
    let (expected, message) = match image.content() {
        GlyphContent::Mask => (pixels, "mask length does not match dimensions"),
        GlyphContent::Color => (pixels * 4, "color length does not match dimensions"),
        _ => return Err(RenderError::InvalidGlyphImage("unsupported glyph content")),
    };
    if image.data().len() != expected {
        return Err(RenderError::InvalidGlyphImage(message));
    }
    Ok(())
}

/// Returns the color and the coverage of one glyph texel.
///
/// A mask glyph carries the coverage and takes its color from the run. A
/// color glyph carries straight RGBA, so its own color is the source and
/// its own alpha is the coverage. The atlas carries the sRGB
/// representation, so the color channels are decoded before they are
/// blended. The alpha channel is the coverage and stays as it is.
fn glyph_texel(
    image: &GlyphImage,
    space: BlendSpace,
    color: Color,
    column: usize,
    row: usize,
) -> Option<([f32; 3], f32)> {
    let width = image.width() as usize;
    match image.content() {
        GlyphContent::Mask => {
            let coverage = f32::from(image.data()[row * width + column]) / 255.0;
            if coverage <= 0.0 {
                return None;
            }
            let alpha = f32::from(color.a) / 255.0;
            Some((space.rgb(color), alpha * coverage))
        }
        GlyphContent::Color => {
            let index = (row * width + column) * 4;
            let data = &image.data()[index..index + 4];
            let source = [
                space.decode(f32::from(data[0]) / 255.0),
                space.decode(f32::from(data[1]) / 255.0),
                space.decode(f32::from(data[2]) / 255.0),
            ];
            let run_alpha = f32::from(color.a) / 255.0;
            let alpha = (f32::from(data[3]) / 255.0) * run_alpha;
            if alpha <= 0.0 {
                return None;
            }
            Some((source, alpha))
        }
        _ => None,
    }
}

/// Paints one rotated glyph by gathering the texels it covers.
///
/// The GPU backend rotates the glyph quad and samples the atlas once per
/// destination pixel, so every covered pixel reads the texel the rotation
/// maps it to. The CPU backend scattered the source texels onto their
/// rotated positions instead: two texels could land on the same pixel and
/// others landed between pixels, which dropped coverage and left holes.
/// Gathering reads the texel the GPU reads, so both backends draw the same
/// image.
#[allow(clippy::too_many_arguments)]
fn paint_rotated_glyph_pixels(
    pixels: &mut [[f32; 4]],
    space: BlendSpace,
    width: u32,
    height: u32,
    clip: EffectiveClip<'_>,
    image: &GlyphImage,
    color: Color,
    glyph_rect: Rect,
    rotation: QuarterTurn,
    pivot: Point,
) -> Result<(), RenderError> {
    let bounds = rotate_rect_about(glyph_rect, rotation, pivot);
    if !finite_rect(bounds) || bounds.is_empty() {
        return Ok(());
    }
    let start_x = (bounds.x.max(0.0).floor() as i64).max(0);
    let end_x = ((bounds.right().min(width as f32).ceil() as i64).min(i64::from(width))).max(0);
    let start_y = (bounds.y.max(0.0).floor() as i64).max(0);
    let end_y = ((bounds.bottom().min(height as f32).ceil() as i64).min(i64::from(height))).max(0);
    validate_glyph_image(image)?;
    for y in start_y..end_y {
        for x in start_x..end_x {
            let center_x = x as f32 + 0.5;
            let center_y = y as f32 + 0.5;
            if !inside_bounds(center_x, center_y, bounds) {
                continue;
            }
            let clip_cov = clip_coverage(clip, center_x, center_y);
            if clip_cov <= 0.0 {
                continue;
            }
            let Some((column, row)) = rotated_texel(
                center_x,
                center_y,
                glyph_rect,
                rotation,
                pivot,
                image.width(),
                image.height(),
            ) else {
                continue;
            };
            let Some((source, alpha)) = glyph_texel(image, space, color, column, row) else {
                continue;
            };
            let offset = (y as usize * width as usize) + x as usize;
            blend(
                &mut pixels[offset],
                source,
                alpha * clip_cov,
                BlendMode::Normal,
            );
        }
    }
    Ok(())
}

/// Returns the glyph texel a destination pixel reads after the rotation.
///
/// The pixel center is unrotated around the pivot, which is the point the
/// GPU shader interpolates the atlas coordinates from. The result is the
/// texel the nearest sampler of the GPU backend picks.
fn rotated_texel(
    center_x: f32,
    center_y: f32,
    glyph_rect: Rect,
    rotation: QuarterTurn,
    pivot: Point,
    width: u32,
    height: u32,
) -> Option<(usize, usize)> {
    let relative = Point::new(center_x - pivot.x, center_y - pivot.y);
    let unrotated = inverse_rotation(relative, rotation);
    let column = unrotated.x + pivot.x - glyph_rect.x;
    let row = unrotated.y + pivot.y - glyph_rect.y;
    if !column.is_finite() || !row.is_finite() {
        return None;
    }
    let column = column.floor();
    let row = row.floor();
    // A texel outside the glyph is the transparent padding around the
    // atlas cell. The GPU samples that padding at the edges of a rotated
    // quad, so the CPU has to leave those pixels empty as well.
    if column < 0.0 || row < 0.0 || column > width as f32 - 1.0 || row > height as f32 - 1.0 {
        return None;
    }
    Some((column as usize, row as usize))
}

/// Rotates a point counter-clockwise around the origin.
///
/// This undoes the clockwise quarter turn of the rotation: the GPU shader
/// rotates the glyph corners forward and samples the atlas at the
/// interpolated coordinates, so the CPU has to undo the rotation to find
/// the texel a destination pixel reads.
fn inverse_rotation(point: Point, rotation: QuarterTurn) -> Point {
    match rotation.turns() % 4 {
        0 => point,
        1 => Point::new(point.y, -point.x),
        2 => Point::new(-point.x, -point.y),
        _ => Point::new(-point.y, point.x),
    }
}
