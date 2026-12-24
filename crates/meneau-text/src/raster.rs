use std::sync::Arc;

use crate::{FontWeight, ShapedGlyph, ShapedLine, TextError, TextStyle, WrappedLine};

/// The storage format of a rasterized glyph.
///
/// This enum is `#[non_exhaustive]` so future pixel formats can be added
/// without breaking downstream crates. Renderers validate the variant before
/// uploading and return an error for any format they do not support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GlyphContent {
    /// One byte of coverage per pixel, row-major.
    Mask,
    /// Four bytes of straight RGBA per pixel, row-major.
    Color,
}

/// A rasterized glyph ready for upload to a texture atlas.
///
/// The bitmap is positioned relative to the glyph's pen origin. `top` is
/// measured upward from the baseline (positive values sit above the baseline),
/// so renderers place the bitmap's top edge at `baseline + glyph.y - top`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlyphImage {
    width: u32,
    height: u32,
    left: i32,
    top: i32,
    content: GlyphContent,
    data: Vec<u8>,
}

impl GlyphImage {
    /// Creates a glyph image and checks its storage size.
    ///
    /// `Mask` images contain `width * height` bytes and `Color` images contain
    /// `width * height * 4` bytes. Empty glyphs, such as spaces, have zero
    /// dimensions and no data.
    pub fn new(
        width: u32,
        height: u32,
        left: i32,
        top: i32,
        content: GlyphContent,
        data: Vec<u8>,
    ) -> Result<Self, TextError> {
        let pixels = usize::try_from(width)
            .ok()
            .and_then(|width| {
                usize::try_from(height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .ok_or(TextError::InvalidGlyphImage("glyph dimensions overflow"))?;
        let expected = match content {
            GlyphContent::Mask => pixels,
            GlyphContent::Color => pixels
                .checked_mul(4)
                .ok_or(TextError::InvalidGlyphImage("glyph dimensions overflow"))?,
        };
        if data.len() != expected {
            return Err(TextError::InvalidGlyphImage(
                "glyph data length does not match its dimensions",
            ));
        }
        Ok(Self {
            width,
            height,
            left,
            top,
            content,
            data,
        })
    }

    /// Bitmap width in physical pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Bitmap height in physical pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Horizontal bitmap offset from the pen origin, in physical pixels.
    pub const fn left(&self) -> i32 {
        self.left
    }

    /// Vertical bitmap offset from the baseline, in physical pixels. Positive
    /// values are above the baseline.
    pub const fn top(&self) -> i32 {
        self.top
    }

    /// The storage format of [`data`](Self::data).
    pub const fn content(&self) -> GlyphContent {
        self.content
    }

    /// The pixels in the format described by [`content`](Self::content).
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Returns `true` for glyphs with no visible bitmap, such as spaces.
    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// Rasterizes shaped glyphs for a renderer.
///
/// Shaping and rasterization are separate boundaries. A renderer needs
/// rasterized coverage to build an atlas, but shaping must remain usable by
/// tests and headless code that never creates a GPU device. Keeping this trait
/// separate from [`TextEngine`](crate::TextEngine) avoids putting a fake
/// rasterization method on every shaping backend.
pub trait GlyphRasterizer {
    /// Rasterizes one glyph at its shaped size.
    ///
    /// `weight` is the line's requested weight. It selects a variation for
    /// variable fonts; static faces already carry their weight in
    /// [`ShapedGlyph::font`](crate::ShapedGlyph::font).
    fn rasterize(
        &mut self,
        glyph: &ShapedGlyph,
        weight: FontWeight,
    ) -> Result<GlyphImage, TextError>;

    /// Rasterizes one glyph at an additional horizontal subpixel offset.
    ///
    /// `subpixel_x` is in `[0, 1)` physical pixels. The renderer requests one
    /// image for each quantized phase and places it on an integer pixel, so a
    /// backend that supports subpixel positioning can keep text sharp without
    /// bilinear filtering. The default ignores the offset and calls
    /// [`Self::rasterize`] for simple or test rasterizers.
    fn rasterize_subpixel(
        &mut self,
        glyph: &ShapedGlyph,
        weight: FontWeight,
        subpixel_x: f32,
    ) -> Result<GlyphImage, TextError> {
        let _ = subpixel_x;
        self.rasterize(glyph, weight)
    }

    /// Shape a paragraph using byte ranges relative to the entire scene run.
    /// Custom engines can override this to select per-span font faces.
    fn shape_scene_styled_line(
        &mut self,
        text: &str,
        style: &TextStyle,
        _spans: &[meneau_core::TextStyleSpan],
        _offset: usize,
    ) -> Result<Option<Arc<ShapedLine>>, TextError> {
        self.shape_scene_line(text, style)
    }

    /// Shape a paragraph using byte ranges relative to the entire scene run.
    /// Custom engines can override this to select per-span font faces.
    fn shape_scene_styled_wrapped(
        &mut self,
        text: &str,
        style: &TextStyle,
        width: f32,
        _spans: &[meneau_core::TextStyleSpan],
        _offset: usize,
    ) -> Result<Option<Arc<WrappedLine>>, TextError> {
        self.shape_scene_wrapped(text, style, width)
    }

    /// Optional hook allowing a combined text engine/rasterizer (such as
    /// [`CosmicTextEngine`](crate::CosmicTextEngine)) to shape an in-scene
    /// single-line text run directly during rendering.
    fn shape_scene_line(
        &mut self,
        _text: &str,
        _style: &TextStyle,
    ) -> Result<Option<Arc<ShapedLine>>, TextError> {
        Ok(None)
    }

    /// Optional hook allowing a combined text engine/rasterizer to shape an
    /// in-scene wrapped text run directly during rendering.
    fn shape_scene_wrapped(
        &mut self,
        _text: &str,
        _style: &TextStyle,
        _max_width: f32,
    ) -> Result<Option<Arc<WrappedLine>>, TextError> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_image_checks_mask_storage() {
        assert!(GlyphImage::new(2, 2, 0, 0, GlyphContent::Mask, vec![0; 4]).is_ok());
        assert!(matches!(
            GlyphImage::new(2, 2, 0, 0, GlyphContent::Mask, vec![0; 3]),
            Err(TextError::InvalidGlyphImage(_))
        ));
    }

    #[test]
    fn glyph_image_checks_color_storage() {
        assert!(GlyphImage::new(1, 1, 0, 0, GlyphContent::Color, vec![0; 4]).is_ok());
        assert!(matches!(
            GlyphImage::new(1, 1, 0, 0, GlyphContent::Color, vec![0; 3]),
            Err(TextError::InvalidGlyphImage(_))
        ));
    }

    #[test]
    fn empty_glyph_has_no_data() {
        let image = GlyphImage::new(0, 0, 0, 0, GlyphContent::Mask, Vec::new()).unwrap();
        assert!(image.is_empty());
        assert!(image.data().is_empty());
    }
}
