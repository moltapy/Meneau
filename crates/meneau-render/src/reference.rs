//! Deterministic reference rasterization for the retained primitives.
use crate::Image;
use meneau_core::{
    Color, Rect, Scene, SceneCommand as Cmd,
    kurbo::{self, Shape},
    peniko::{Blob, FontData},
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
    if width == 0 || height == 0 || u32::from(width) * u32::from(height) > 16_777_216 {
        return Err(ReferenceError::Surface);
    }
    let face = ttf_parser::Face::parse(font, 0).map_err(|_| ReferenceError::Font)?;
    let data = FontData::new(Blob::new(Arc::new(font)), 0);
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
                let size = run.font_size;
                let scale = size / face.units_per_em() as f32;
                let mut x = run.bounds.x;
                let y = run.bounds.y + face.ascender() as f32 * scale;
                let glyphs = run.text.chars().map(|c| {
                    let id = face.glyph_index(c).unwrap_or(ttf_parser::GlyphId(0));
                    let glyph = Glyph {
                        id: id.0 as u32,
                        x,
                        y,
                    };
                    x += face.glyph_hor_advance(id).unwrap_or_default() as f32 * scale;
                    glyph
                });
                ctx.set_paint(rgba(run.color));
                ctx.glyph_run(&mut resources, &data)
                    .font_size(size)
                    .fill_glyphs(glyphs.collect::<Vec<_>>().into_iter())
                    .map_err(|_| ReferenceError::Font)?;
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
