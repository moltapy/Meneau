//! Deterministic reference rasterization for the retained primitives.
use crate::Image;
use meneau_core::{
    Color, Rect, Scene, SceneCommand as Cmd,
    kurbo::{self, Shape},
    peniko::{Blob, FontData},
};
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
    raw::TableProvider,
};
use std::sync::Arc;
use vello_cpu::{Glyph, Pixmap, RenderContext, RenderSettings, Resources};

/// Invalid input is reported instead of silently dropping scene commands.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReferenceError {
    /// Image is too large or empty.
    #[error("invalid reference surface")]
    Surface,
    /// The supplied test font cannot be read.
    #[error("invalid reference font")]
    Font,
    /// Text or layer resources were invalid.
    #[error("malformed scene")]
    Scene,
    /// The caller requested an unimplemented primitive.
    #[error("unsupported reference command")]
    Unsupported,
}
fn rect(r: Rect) -> kurbo::Rect {
    kurbo::Rect::new(r.x as f64, r.y as f64, r.right() as f64, r.bottom() as f64)
}
fn rgba(c: Color) -> vello_cpu::color::AlphaColor<vello_cpu::color::Srgb> {
    vello_cpu::color::AlphaColor::from_rgba8(c.r, c.g, c.b, c.a)
}
/// Rasterize retained primitives with a caller-supplied fixed font, without OS font discovery.
/// Text here is an unshaped single-line fixture. Complex runs require a shaping adapter.
pub fn reference_image(
    scene: &Scene,
    width: u16,
    height: u16,
    font: &'static [u8],
) -> Result<Image, ReferenceError> {
    let face = FontRef::from_index(font, 0).map_err(|_| ReferenceError::Font)?;
    // Missing tables otherwise yield default metrics, even for malformed input.
    let metrics = face.metrics(Size::unscaled(), LocationRef::default());
    if !(16..=16384).contains(&metrics.units_per_em) || face.hhea().is_err() || face.maxp().is_err()
    {
        return Err(ReferenceError::Font);
    }
    let charmap = face.charmap();
    let advances = face.glyph_metrics(Size::unscaled(), LocationRef::default());
    let data = FontData::new(Blob::new(Arc::new(font)), 0);
    raster(scene, width, height, |ctx, resources, run| {
        let size = run.font_size;
        let scale = size / f32::from(metrics.units_per_em);
        let mut x = run.bounds.x;
        let y = run.bounds.y + metrics.ascent * scale;
        let glyphs = run.text.chars().map(|c| {
            let id = charmap.map(c).unwrap_or(GlyphId::NOTDEF);
            let glyph = Glyph {
                id: id.to_u32(),
                x,
                y,
            };
            x += advances.advance_width(id).unwrap_or_default() * scale;
            glyph
        });
        ctx.set_paint(rgba(run.color));
        ctx.glyph_run(resources, &data)
            .font_size(size)
            .fill_glyphs(glyphs.collect::<Vec<_>>().into_iter())
            .map_err(|_| ReferenceError::Font)?;

        Ok(())
    })
}
/// Rasterize the retained desktop primitives with system shaping and fallback faces.
/// Unsupported rich runs return an explicit error for the compatibility renderer.
pub fn retained_image(
    scene: &Scene,
    width: u16,
    height: u16,
    engine: &mut meneau_text::CosmicTextEngine,
) -> Result<Image, ReferenceError> {
    let mut faces = std::collections::HashMap::new();
    raster(scene, width, height, |ctx, resources, run| {
        if run.rotation != meneau_core::QuarterTurn::None {
            return Err(ReferenceError::Unsupported);
        }
        let style = crate::scene_text_style(run);
        let spans = crate::text_layout::RunSpans::new(run);
        let decorations = crate::text_layout::has_decorations(run);
        let mut draw_row = |line: &meneau_text::ShapedLine,
                            origin: meneau_core::Point,
                            offset: usize,
                            engine: &mut meneau_text::CosmicTextEngine|
         -> Result<(), ReferenceError> {
            if decorations {
                for (bounds, color) in crate::span_background_rects(
                    run,
                    line,
                    origin,
                    offset,
                    style.line_height,
                    run.bounds,
                ) {
                    ctx.set_paint(rgba(color));
                    ctx.fill_rect(&rect(bounds));
                }
            }
            let baseline = (origin.y + line.ascent).round();
            for group in line.glyphs.chunk_by(|a, b| {
                a.font == b.font
                    && a.font_size == b.font_size
                    && a.fake_italic == b.fake_italic
                    && spans.ink(offset + a.start) == spans.ink(offset + b.start)
            }) {
                let first = &group[0];
                let (ink, weight) = spans.ink(offset + first.start);
                ctx.set_paint(rgba(ink));
                let (data, synthetic) = faces.entry((first.font, weight)).or_insert_with(|| {
                    let data = engine.font_data(first.font, weight);
                    let bold = data.as_ref().is_some_and(|f| {
                        weight.value() >= 600
                            && FontRef::from_index(f.data.as_ref(), f.index).is_ok_and(|face| {
                                face.axes().is_empty() && face.attributes().weight.value() < 600.
                            })
                    });
                    (data, bold)
                });
                let data = data.as_ref().ok_or(ReferenceError::Font)?;
                if first.fake_italic {
                    let skew = f64::from(14_f32.to_radians().tan());
                    ctx.set_transform(kurbo::Affine::new([
                        1.,
                        0.,
                        -skew,
                        1.,
                        skew * f64::from(baseline),
                        0.,
                    ]));
                }
                // The deterministic test font may only contain a regular face.
                for pass in 0..=u8::from(*synthetic) {
                    let glyphs = group.iter().map(|g| Glyph {
                        id: g.glyph_id.into(),
                        x: origin.x + g.x + f32::from(pass) * first.font_size * 0.035,
                        y: baseline + g.y,
                    });
                    ctx.glyph_run(resources, data)
                        .font_size(first.font_size)
                        .fill_glyphs(glyphs)
                        .map_err(|_| ReferenceError::Font)?;
                }
                if first.fake_italic {
                    ctx.reset_transform();
                }
            }
            Ok(())
        };
        let mut top = run.bounds.y;
        let mut offset = 0;
        for raw in run.text.split('\n') {
            let text = raw.strip_suffix('\r').unwrap_or(raw);
            if text.is_empty() {
                top += style.line_height;
            } else if run.wrap && run.bounds.width > 0. {
                let lines = engine
                    .shape_styled_wrapped_line_shared(
                        text,
                        &style,
                        run.bounds.width,
                        &run.spans,
                        offset,
                    )
                    .map_err(|_| ReferenceError::Font)?;
                for row in &lines.rows {
                    draw_row(
                        &row.line,
                        meneau_core::Point::new(run.bounds.x, top + row.top),
                        offset + row.range.start,
                        engine,
                    )?;
                }
                top += lines.height.max(style.line_height);
            } else {
                let line = engine
                    .shape_styled_line_shared(text, &style, &run.spans, offset)
                    .map_err(|_| ReferenceError::Font)?;
                let x = if run.direction.is_rtl() {
                    (run.bounds.right() - line.width).max(run.bounds.x)
                } else {
                    run.bounds.x
                };
                let y = if run.text.contains('\n') {
                    top
                } else {
                    top + ((run.bounds.height - line.line_height) * 0.5).max(0.)
                };
                draw_row(&line, meneau_core::Point::new(x, y), offset, engine)?;
                top += line.line_height.max(style.line_height);
            }
            offset += raw.len() + 1;
        }
        Ok(())
    })
}
fn raster(
    scene: &Scene,
    width: u16,
    height: u16,
    mut draw: impl FnMut(
        &mut RenderContext,
        &mut Resources,
        &meneau_core::SceneTextRun,
    ) -> Result<(), ReferenceError>,
) -> Result<Image, ReferenceError> {
    if width == 0 || height == 0 || u32::from(width) * u32::from(height) > 16_777_216 {
        return Err(ReferenceError::Surface);
    }
    let mut resources = Resources::new();
    let mut ctx = RenderContext::new_with(
        width,
        height,
        RenderSettings {
            num_threads: 0,
            ..Default::default()
        },
    );
    let mut stack = vec![];
    for cmd in scene.iter_commands() {
        match *cmd {
            Cmd::FillPath { path, color } => {
                ctx.set_paint(rgba(color));
                ctx.fill_path(scene.path(path).ok_or(ReferenceError::Scene)?);
            }
            Cmd::StrokePath { path, color, width } => {
                ctx.set_paint(rgba(color));
                ctx.set_stroke(kurbo::Stroke::new(width as f64));
                ctx.stroke_path(scene.path(path).ok_or(ReferenceError::Scene)?);
            }
            Cmd::FillRect {
                rect: r,
                color,
                radius,
            } => {
                if radius[0] != radius[1] {
                    return Err(ReferenceError::Unsupported);
                }
                ctx.set_paint(rgba(color));
                if radius[0] > 0. {
                    ctx.fill_path(&rect(r).to_rounded_rect(radius[0] as f64).to_path(0.1))
                } else {
                    ctx.fill_rect(&rect(r))
                }
            }
            Cmd::StrokeRect {
                rect: r,
                color,
                radius,
                width,
            } => {
                if radius[0] != radius[1] {
                    return Err(ReferenceError::Unsupported);
                }
                let w = width.min(r.width * 0.5).min(r.height * 0.5).max(0.) as f64;
                if w > 0. {
                    ctx.set_paint(rgba(color));
                    ctx.set_stroke(kurbo::Stroke::new(w));
                    ctx.stroke_path(
                        &rect(r)
                            .inset(-w * 0.5)
                            .to_rounded_rect((radius[0] as f64 - w * 0.5).max(0.))
                            .to_path(0.1),
                    );
                }
            }
            Cmd::GradientRect {
                rect: r,
                radius,
                gradient,
            } => {
                let Some(meneau_core::Gradient::Linear(g)) = scene.gradient(gradient) else {
                    return Err(ReferenceError::Unsupported);
                };
                if radius[0] != radius[1] {
                    return Err(ReferenceError::Unsupported);
                }
                let point = |p: meneau_core::Point| (p.x as f64, p.y as f64);
                let mut brush =
                    meneau_core::peniko::Gradient::new_linear(point(g.start()), point(g.end()));
                for s in g.stops() {
                    brush.stops.push((s.offset, rgba(s.color)).into())
                }
                if !brush.stops.is_empty() {
                    ctx.set_paint(brush);
                    ctx.fill_path(&rect(r).to_rounded_rect(radius[0] as f64).to_path(0.1));
                }
            }
            Cmd::ShadowRect {
                rect: r,
                color,
                radius,
                offset,
                blur,
                spread,
            } => {
                let b = rect(r).inset(spread as f64)
                    + kurbo::Vec2::new(offset.x as f64, offset.y as f64);
                ctx.set_paint(rgba(color));
                ctx.fill_blurred_rounded_rect(&b, (radius[0] + spread).max(0.), blur * 0.5);
            }
            Cmd::PushClip { rect: r } => {
                ctx.push_clip_rect(&rect(r));
                stack.push(false)
            }
            Cmd::PushRoundedClip { rect: r, radii: c } => {
                ctx.push_clip_path(
                    &rect(r)
                        .to_rounded_rect((
                            c.top_left as f64,
                            c.top_right as f64,
                            c.bottom_right as f64,
                            c.bottom_left as f64,
                        ))
                        .to_path(0.1),
                );
                stack.push(false)
            }
            Cmd::PopClip => {
                if stack.pop() != Some(false) {
                    return Err(ReferenceError::Scene);
                }
                ctx.pop_clip()
            }
            Cmd::PushOpacity { alpha } => {
                ctx.push_opacity_layer(alpha.clamp(0., 1.));
                stack.push(true)
            }
            Cmd::PopOpacity => {
                if stack.pop() != Some(true) {
                    return Err(ReferenceError::Scene);
                }
                ctx.pop_layer()
            }
            Cmd::Text { text } => {
                let run = scene.text(text).ok_or(ReferenceError::Scene)?;
                draw(&mut ctx, &mut resources, run)?;
            }
            _ => return Err(ReferenceError::Unsupported),
        }
    }
    if !stack.is_empty() {
        return Err(ReferenceError::Scene);
    }
    let mut target = Pixmap::new(width, height);
    ctx.flush();
    ctx.render(&mut target, &mut resources);
    let mut pixels = target.data_as_u8_slice().to_vec();
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Ok(Image {
        width: width.into(),
        height: height.into(),
        pixels,
    })
}
