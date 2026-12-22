//! Shared public rendering types, stats, images, errors, and blend helpers.

use meneau_core::Scene;
#[cfg(any(feature = "gpu", feature = "software"))]
use meneau_core::{BlendMode, Point, QuarterTurn, Rect, SceneCommand};
use meneau_text::TextError;

/// A single compositing layer backed by a [`Scene`].
///
/// Layers paint in slice order, so later layers cover earlier ones.
#[must_use]
pub struct RenderLayer<'a> {
    /// The display list for this layer.
    pub scene: &'a Scene,
}

impl<'a> RenderLayer<'a> {
    /// Creates a layer from a scene.
    pub fn new(scene: &'a Scene) -> Self {
        Self { scene }
    }
}

/// Rotates a point clockwise around `pivot` by exact quarter turns.
#[cfg(any(feature = "gpu", feature = "software"))]
pub(crate) fn rotate_point_about(point: Point, rotation: QuarterTurn, pivot: Point) -> Point {
    let local = Point::new(point.x - pivot.x, point.y - pivot.y);
    let rotated = rotation.apply(local);
    Point::new(rotated.x + pivot.x, rotated.y + pivot.y)
}

/// Returns the exact axis-aligned bounds of a rotated rectangle.
#[cfg(any(feature = "gpu", feature = "software"))]
pub(crate) fn rotate_rect_about(rect: Rect, rotation: QuarterTurn, pivot: Point) -> Rect {
    if rotation == QuarterTurn::None {
        return rect;
    }
    let corners = [
        Point::new(rect.x, rect.y),
        Point::new(rect.right(), rect.y),
        Point::new(rect.x, rect.bottom()),
        Point::new(rect.right(), rect.bottom()),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for corner in corners {
        let rotated = rotate_point_about(corner, rotation, pivot);
        min_x = min_x.min(rotated.x);
        min_y = min_y.min(rotated.y);
        max_x = max_x.max(rotated.x);
        max_y = max_y.max(rotated.y);
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Why the renderer repainted a wider region than requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RepaintReason {
    /// New, resized or invalidated target.
    TargetNotReady,
    /// Too many or too large dirty regions.
    DamageThreshold,
    /// The full multisample attachment must be resolved.
    Multisampling,
    /// Non-finite bounds cannot be scissored safely.
    ConservativeBounds,
}

/// Work submitted for one rendered frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderStats {
    /// Reason for widening caller-supplied damage, if any.
    pub repaint_reason: Option<RepaintReason>,
    /// Rectangle, gradient, and shadow instances in the frame.
    ///
    /// Fills and inset strokes share the rectangle pipeline; gradients and
    /// drop shadows use separate pipelines but are counted here as box
    /// primitives so the stable frame-statistics schema does not change.
    pub rects: u32,
    /// Glyph instances in the frame.
    pub glyphs: u32,
    /// Draw calls submitted.
    ///
    /// One call is submitted for each non-empty rectangle, gradient, shadow,
    /// or glyph batch in each layer, plus one group composite for each opacity
    /// group. A partial repaint replays the whole draw sequence once per damage
    /// rectangle, so both the primitive batches and the group composites are
    /// counted once for every rectangle.
    pub draw_calls: u32,
    /// Number of damage rectangles repainted this frame.
    ///
    /// A full repaint reports one. [`meneau_core::Damage::None`] reports zero.
    pub damage_rects: u32,
    /// Target pixels covered by the damage regions.
    pub damage_pixels: u64,
    /// Glyphs uploaded to the atlas while preparing the frame.
    pub atlas_uploads: u32,
    /// Bytes uploaded to the rectangle and glyph instance buffers.
    ///
    /// Only changed instance spans are uploaded. An identical frame reports
    /// zero.
    pub instance_upload_bytes: u64,
    /// Bytes uploaded to the atlas while preparing the frame.
    pub atlas_upload_bytes: u64,
    /// Glyph lookups that reused an existing atlas entry.
    pub glyph_cache_hits: u32,
    /// Glyphs currently resident in the atlas.
    ///
    /// This is the cache size after preparing the frame, not the number of
    /// glyphs drawn. It includes entries from earlier frames that are still
    /// cached.
    pub atlas_entries: u32,
    /// Pixel area covered by resident glyph bitmaps.
    ///
    /// This is the sum of each entry's glyph width times height. It excludes
    /// padding and unused shelf rows, so it is a lower bound on texture
    /// occupancy.
    pub atlas_pixels: u64,
    /// Total pixel area of the glyph atlas texture.
    pub atlas_capacity_pixels: u64,
}

/// An RGBA8 image returned by the headless renderer.
///
/// Pixels are stored top-down with straight alpha and sRGB-encoded colors,
/// as described in the crate documentation. The red channel of pixel
/// `(x, y)` starts at `(y * width + x) * 4`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
}

impl Image {
    /// Image width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The RGBA8 pixel data.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Returns the RGBA value at `(x, y)`, or `None` when out of bounds.
    pub fn pixel_at(&self, point: meneau_core::DevicePoint) -> Option<[u8; 4]> {
        self.pixel(
            point.0.get().try_into().ok()?,
            point.1.get().try_into().ok()?,
        )
    }
    /// Reads a framebuffer pixel by unsigned device indices.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = ((y as usize * self.width as usize) + x as usize) * 4;
        Some([
            self.pixels[offset],
            self.pixels[offset + 1],
            self.pixels[offset + 2],
            self.pixels[offset + 3],
        ])
    }
}

/// An error from renderer setup or a frame.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RenderError {
    /// The requested image size was zero.
    #[error("render target size must be non-zero")]
    InvalidSize,
    /// The requested sample count is not one or four.
    #[error("sample count must be 1 or 4, got {0}")]
    InvalidSampleCount(u32),
    /// No wgpu adapter was available.
    #[error("no GPU adapter: {0}")]
    NoAdapter(String),
    /// The GPU device could not be created.
    #[error("GPU device creation failed: {0}")]
    Device(String),
    /// The glyph atlas ran out of space.
    #[error("glyph atlas is full")]
    AtlasFull,
    /// The device cannot hold a texture of the requested size.
    ///
    /// A render target or a glyph atlas larger than the device's
    /// `max_texture_dimension_2d` cannot be allocated: wgpu would reject the
    /// texture and fail the frame as a validation error instead of reporting
    /// the limit, so the renderer checks the limit first.
    #[error("the device's largest texture is {limit}px, which is smaller than {requested}px")]
    UnsupportedSize {
        /// The dimension the renderer was asked for.
        requested: u32,
        /// The device's `max_texture_dimension_2d`.
        limit: u32,
    },
    /// A glyph rasterizer returned a malformed image.
    #[error("invalid rasterized glyph: {0}")]
    InvalidGlyphImage(&'static str),
    /// A text operation failed.
    #[error("{0}")]
    Text(#[from] TextError),
    /// A scene ended with an unmatched opacity group.
    ///
    /// The frame is abandoned before anything is drawn, so the target keeps
    /// the image of the previous frame. Both backends behave the same way.
    #[error("scene has an unmatched opacity group")]
    UnbalancedOpacity,
    /// Reading the rendered texture back to the CPU failed.
    #[error("render readback failed: {0}")]
    Readback(String),
    /// A scene requested a command, gradient, or blend mode that this renderer
    /// does not support.
    #[error("unsupported render feature: {0}")]
    Unsupported(&'static str),
}

/// Lower exact blend scopes to the same isolated layers on both backends.
/// The inner source uses normal blending until the layer is complete.
#[cfg(any(feature = "gpu", feature = "software"))]
pub(crate) fn blend_scope(
    command: SceneCommand,
    stack: &mut Vec<(BlendMode, bool)>,
    blend: &mut BlendMode,
) -> Result<Option<(SceneCommand, BlendMode)>, RenderError> {
    match command {
        SceneCommand::PushBlend { mode } => {
            let isolated = match mode {
                BlendMode::Multiply | BlendMode::Darken | BlendMode::Lighten => true,
                BlendMode::Normal | BlendMode::Screen | BlendMode::PlusLighter => false,
                _ => return Err(RenderError::Unsupported("blend mode")),
            };
            stack.push((*blend, isolated));
            if isolated {
                *blend = BlendMode::Normal;
                Ok(Some((SceneCommand::PushOpacity { alpha: 1. }, mode)))
            } else {
                *blend = mode;
                Ok(None)
            }
        }
        SceneCommand::PopBlend => {
            let Some((previous, isolated)) = stack.pop() else {
                return Ok(None);
            };
            *blend = previous;
            Ok(isolated.then_some((SceneCommand::PopOpacity, BlendMode::Normal)))
        }
        _ => Ok(Some((command, BlendMode::Normal))),
    }
}
