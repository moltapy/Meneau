//! One read-only CPU capture path for UI tests and automation.
use meneau_core::{FrameReport, Scene};
use meneau_render::CpuRenderer;
use meneau_text::{
    FontId, FontWeight, GlyphContent, GlyphImage, GlyphRasterizer, ShapedGlyph, ShapedLine,
    TextError, TextStyle, WrappedLine, WrappedRow,
};
use meneau_ui::runtime::{
    SemanticSnapshot,
    diagnostics::{FrameDiagnostics, SceneSummary},
};
use std::sync::Arc;

pub(crate) struct FrameSource<'a> {
    pub scene: &'a Scene,
    pub report: &'a FrameReport,
    pub semantics: &'a SemanticSnapshot,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
}

pub(crate) trait FrameCapture {
    fn capture(&mut self, source: FrameSource<'_>) -> Result<CapturedFrame, CaptureError>;
}
#[derive(Debug, Clone)]
pub(crate) struct CapturedFrame {
    pub rgba: Vec<u8>,
    pub png: Vec<u8>,
    pub diagnostics: FrameDiagnostics,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
}

/// Failures of the software-only capture path.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CaptureError {
    /// Software rendering failed.
    #[error(transparent)]
    Render(#[from] meneau_render::RenderError),
    /// PNG could not be encoded.
    #[error(transparent)]
    Encode(#[from] png::EncodingError),
}

impl FrameCapture for dyn GlyphRasterizer + '_ {
    fn capture(&mut self, s: FrameSource<'_>) -> Result<CapturedFrame, CaptureError> {
        let image = CpuRenderer::new(s.width, s.height)?.render(s.scene, self)?;
        Ok(CapturedFrame {
            width: s.width,
            height: s.height,
            scale_factor: s.scale_factor,
            png: png_bytes(image.pixels(), s.width, s.height)?,
            rgba: image.pixels().to_vec(),
            diagnostics: FrameDiagnostics {
                commands: SceneSummary::capture(s.scene),
                semantics: s.semantics.clone(),
                report: s.report.clone(),
            },
        })
    }
}

#[cfg(all(feature = "automation", feature = "window"))]
pub(crate) fn capture_png(
    scene: &Scene,
    width: u32,
    height: u32,
    fonts: &mut dyn GlyphRasterizer,
) -> Result<Vec<u8>, CaptureError> {
    let image = CpuRenderer::new(width, height)?.render(scene, fonts)?;
    png_bytes(image.pixels(), width, height)
}

pub(crate) fn png_bytes(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, CaptureError> {
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    Ok(output)
}

pub(crate) fn base64(input: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut result = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let word = u32::from_be_bytes([
            0,
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ]);
        for i in 0..4 {
            result.push(if i <= chunk.len() {
                DIGITS[((word >> (18 - 6 * i)) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    result
}

// Synthetic glyphs are visible, text-dependent masks. No installed system
// font, shaping engine cache or OS fallback is involved.
pub(crate) struct FixedRasterizer;
fn line(text: &str, style: &TextStyle) -> ShapedLine {
    let size = style.font_size.max(1.);
    let advance = size * 0.6;
    let mut width = 0.;
    let glyphs = text
        .char_indices()
        .filter_map(|(start, c)| {
            let x = width;
            width += advance;
            if c.is_whitespace() {
                return None;
            }
            let scalar = u32::from(c);
            Some(ShapedGlyph {
                font: FontId::synthetic(),
                glyph_id: (scalar ^ (scalar >> 16)) as u16,
                font_size: size,
                start,
                end: start + c.len_utf8(),
                x,
                y: 0.,
                width: advance,
                rtl: false,
                level: 0,
                fake_italic: false,
            })
        })
        .collect();
    ShapedLine {
        style: style.clone(),
        width,
        ascent: size * 0.8,
        descent: size * 0.2,
        line_height: style.line_height,
        rtl: false,
        glyphs,
    }
}

impl GlyphRasterizer for FixedRasterizer {
    fn rasterize(&mut self, glyph: &ShapedGlyph, _: FontWeight) -> Result<GlyphImage, TextError> {
        let w = (glyph.width * 0.8).clamp(1., 512.) as u32;
        let h = (glyph.font_size * 0.7).clamp(1., 512.) as u32;
        let mask = (0..w * h)
            .map(|i| {
                if (glyph.glyph_id >> (i % 16)) & 1 == 1 {
                    255
                } else {
                    72
                }
            })
            .collect();
        GlyphImage::new(w, h, 0, h as i32, GlyphContent::Mask, mask)
    }
    fn shape_scene_line(
        &mut self,
        text: &str,
        style: &TextStyle,
    ) -> Result<Option<Arc<ShapedLine>>, TextError> {
        Ok(Some(Arc::new(line(text, style))))
    }
    fn shape_scene_wrapped(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: f32,
    ) -> Result<Option<Arc<WrappedLine>>, TextError> {
        let columns = ((max_width / (style.font_size.max(1.) * 0.6)) as usize).max(1);
        let mut rows = Vec::new();
        let mut width = 0f32;
        let mut height = 0.;
        let mut start = 0;
        for end in text
            .char_indices()
            .skip(columns)
            .step_by(columns)
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
        {
            let line = line(&text[start..end], style);
            width = width.max(line.width);
            rows.push(WrappedRow {
                range: start..end,
                top: height,
                line,
            });
            height += style.line_height;
            start = end;
        }
        Ok(Some(Arc::new(WrappedLine {
            width,
            height,
            rows,
        })))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_rfc4648() {
        for (raw, encoded) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (&[0xff, 0, 0xff], "/wD/"),
        ] {
            assert_eq!(super::base64(raw), encoded);
        }
    }
}
