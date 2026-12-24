//! Bounded Vello rasterization shared by software and the GPU texture cache.
use meneau_core::{
    ImageData, Rect, Scene, SceneCommand,
    kurbo::{Affine, Shape, Stroke},
};
use vello_cpu::{Pixmap, RenderContext, RenderSettings, Resources, color::AlphaColor};
pub(crate) fn rasterize(
    scene: &Scene,
    command: SceneCommand,
    clip: Rect,
) -> Option<(Rect, ImageData)> {
    let (id, c, stroke) = match command {
        SceneCommand::FillPath { path, color } => (path, color, None),
        SceneCommand::StrokePath { path, color, width } if width.is_finite() && width > 0. => {
            (path, color, Some(width))
        }
        _ => return None,
    };
    let path = scene.path(id)?;
    if !path.is_finite() {
        return None;
    }
    let bounds = path
        .bounding_box()
        .inset(1. + stroke.unwrap_or(0.) as f64 * 2.);
    let x = bounds.x0.max(clip.x as f64).floor();
    let y = bounds.y0.max(clip.y as f64).floor();
    let w = (bounds.x1.min(clip.right() as f64).ceil() - x) as u32;
    let h = (bounds.y1.min(clip.bottom() as f64).ceil() - y) as u32;
    if w == 0 || h == 0 || w.saturating_mul(h) > 16_777_216 {
        return None;
    }
    let size = (u16::try_from(w).ok()?, u16::try_from(h).ok()?);
    let mut ctx = RenderContext::new_with(
        size.0,
        size.1,
        RenderSettings {
            num_threads: 0,
            ..Default::default()
        },
    );
    ctx.set_paint(AlphaColor::from_rgba8(c.r, c.g, c.b, c.a));
    let local = Affine::translate((-x, -y)) * path;
    if let Some(s) = stroke {
        ctx.set_stroke(Stroke::new(s as f64));
        ctx.stroke_path(&local)
    } else {
        ctx.fill_path(&local)
    }
    let mut pix = Pixmap::new(size.0, size.1);
    ctx.flush();
    ctx.render(&mut pix, &mut Resources::new());
    let mut bytes = pix.data_as_u8_slice().to_vec();
    for p in bytes.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for v in &mut p[..3] {
                *v = (((*v as u32) * 255 + a / 2) / a).min(255) as u8
            }
        }
    }
    Some((
        Rect::new(x as f32, y as f32, w as f32, h as f32),
        ImageData::from_rgba8(w, h, bytes).ok()?,
    ))
}
