//! CPU-only rasterization for deterministic snapshots and tools.
//!
//! [`CpuRenderer`] follows the same color and alpha contract as the GPU
//! backend: it receives straight-alpha sRGB content, composites with
//! premultiplied alpha, and reports a straight-alpha image.
//!
//! The blending space follows the target, exactly as the GPU backend does.
//! Rectangle, gradient, image, and text colors are blended in that space,
//! opacity groups are composited offscreen, and clips are half-open. Images
//! use bilinear sampling and the same rounded-box distance field as the GPU
//! pipeline.
//!
//! By default the renderer composites in the sRGB-encoded space, which is
//! what a non-sRGB render target does and what Meneau's window layer selects
//! for its surface. [`CpuRenderer::with_linear_colors`] switches it to
//! linear light, which is what an sRGB render target does: the scene colors
//! are decoded before they are blended, and the result is encoded again.
//!
//! It is intended for tests and diagnostic snapshots, not as a drop-in
//! replacement for the GPU renderer. Rounded-rectangle coverage uses the same
//! distance field as the rectangle shader, but a CPU rasterizer can differ in
//! the last bit from GPU sampling and UNORM conversion.
//!
//! This module never creates a `wgpu` device, adapter, or surface. It does not
//! support damage rectangles or retained targets: every call paints a complete
//! transparent frame.
//!
//! ```
//! use meneau_core::{Color, Rect, Scene, SceneCommand};
//! use meneau_render::CpuRenderer;
//! use meneau_text::CosmicTextEngine;
//!
//! let mut scene = Scene::new();
//! scene.push(SceneCommand::FillRect {
//!     rect: Rect::new(0.0, 0.0, 8.0, 8.0),
//!     color: Color::BLACK,
//!     radius: [0.0, 0.0],
//! });
//! let mut renderer = CpuRenderer::new(8, 8).expect("valid size");
//! let mut fonts = CosmicTextEngine::new();
//! let image = renderer.render(&scene, &mut fonts).expect("CPU frame");
//! assert_eq!(image.pixel(0, 0), Some([0, 0, 0, 255]));
//! ```

mod blend;
mod geometry;
mod shapes;
mod text;

#[cfg(test)]
pub(crate) mod snapshot_tests;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};

use meneau_core::{
    BlendMode, Color, Corners, Rect, Scene, SceneCommand, linear_to_srgb, srgb_to_linear,
};
use meneau_text::{FontId, FontWeight, GlyphImage, GlyphRasterizer};

use crate::{ClipShape, ClipStack, Image, RenderError, RenderLayer, scene_text_style};

use blend::composite_group;
use shapes::{
    fill_rect, paint_corners_rect, paint_gradient, paint_image, shadow_rect, stroke_rect,
};
use text::paint_scene_text;

/// The color space a frame is composited in.
///
/// The GPU backend picks this from the target format: an sRGB target
/// composites in linear light, and every other target composites in the
/// encoded space. The CPU renderer makes the same choice, so both backends
/// blend the same scene the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlendSpace {
    /// Composite in the sRGB-encoded space.
    Encoded,
    /// Composite in linear light.
    Linear,
}

impl BlendSpace {
    /// The color channels of `color` in this space.
    fn rgb(self, color: Color) -> [f32; 3] {
        let channel = |value: u8| {
            let value = f32::from(value) / 255.0;
            match self {
                Self::Encoded => value,
                Self::Linear => srgb_to_linear(value),
            }
        };
        [channel(color.r), channel(color.g), channel(color.b)]
    }

    /// Decodes an encoded channel into this space.
    fn decode(self, value: f32) -> f32 {
        match self {
            Self::Encoded => value,
            Self::Linear => srgb_to_linear(value),
        }
    }

    /// Encodes a channel of this space into its sRGB representation.
    fn encode(self, value: f32) -> f32 {
        match self {
            Self::Encoded => value,
            Self::Linear => linear_to_srgb(value),
        }
    }
}

/// A CPU rasterizer for scenes, shaped text, and opacity groups.
///
/// The renderer keeps a full RGBA target in premultiplied `f32` and converts
/// it to 8-bit RGBA8 in [`CpuRenderer::image`]. Text is rasterized through a
/// caller-supplied [`GlyphRasterizer`] and cached by font, glyph, size, weight,
/// and subpixel phase. The cache is bounded and evicts its oldest entry when
/// it is full, so a session that shows many fonts cannot grow it without
/// limit.
///
/// The target buffer and the buffers of the opacity groups are reused between
/// frames, so a frame allocates nothing once the renderer has painted one.
#[must_use]
pub struct CpuRenderer {
    width: u32,
    height: u32,
    pixels: Vec<[f32; 4]>,
    /// Reusable buffer for the next frame.
    ///
    /// The previous frame's target becomes the scratch buffer of the next
    /// frame, so a frame allocates nothing once the renderer has painted one.
    scratch: Vec<[f32; 4]>,
    /// Reusable buffers for opacity groups.
    ///
    /// A group takes a buffer from the pool when it opens and returns it when
    /// it closes, so the buffers survive between frames.
    group_pool: Vec<Vec<[f32; 4]>>,
    /// Number of full-size pixel buffers allocated since construction.
    ///
    /// The count only grows when a buffer is created, so a count that stays
    /// the same across frames means the buffers were reused.
    pixel_buffer_allocations: u32,
    glyphs: GlyphCache,
    /// The color space the frame is composited in.
    space: BlendSpace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CpuGlyphKey {
    font: FontId,
    glyph_id: u16,
    font_size_bits: u32,
    weight: FontWeight,
    phase: u8,
    fake_italic: bool,
}

/// The maximum number of full-frame opacity-group buffers retained in
/// [`CpuRenderer::group_pool`] between frames.
const MAX_POOLED_GROUP_BUFFERS: usize = 2;

/// The number of rasterized glyphs a cache keeps by default.
///
/// A glyph bitmap is small, but the cache is keyed by font, size, weight, and
/// subpixel phase, so a long session that shows many fonts would otherwise
/// grow it without bound.
pub const GLYPH_CACHE_CAPACITY: usize = 4096;

/// A bounded LRU cache of rasterized glyphs.
///
/// The cache evicts the least-recently-used entry when it is full, so the
/// memory it uses stays bounded without thrashing hot glyphs.
struct GlyphCache {
    entries: HashMap<CpuGlyphKey, (GlyphImage, u64)>,
    lru: BTreeMap<u64, CpuGlyphKey>,
    clock: u64,
    capacity: usize,
}

impl GlyphCache {
    /// Creates a cache that keeps at most `capacity` glyphs.
    fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            lru: BTreeMap::new(),
            clock: 0,
            capacity: capacity.max(1),
        }
    }

    /// The number of cached glyphs.
    fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns the image for `key`, rasterizing it when the cache misses.
    fn get_or_insert_with(
        &mut self,
        key: CpuGlyphKey,
        rasterize: impl FnOnce() -> Result<GlyphImage, RenderError>,
    ) -> Result<&GlyphImage, RenderError> {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        if !self.entries.contains_key(&key) {
            // The eviction happens before the entry is taken, so the map is
            // not borrowed twice at once.
            while self.entries.len() >= self.capacity {
                if let Some((_, oldest)) = self.lru.pop_first() {
                    self.entries.remove(&oldest);
                } else {
                    break;
                }
            }
        }
        match self.entries.entry(key) {
            Entry::Occupied(entry) => {
                let (image, old_stamp) = entry.into_mut();
                self.lru.remove(old_stamp);
                *old_stamp = stamp;
                self.lru.insert(stamp, key);
                Ok(image)
            }
            Entry::Vacant(entry) => {
                let image = rasterize()?;
                self.lru.insert(stamp, key);
                let (stored, _) = entry.insert((image, stamp));
                Ok(stored)
            }
        }
    }
}

/// One isolated opacity group.
struct OpacityGroup {
    mode: BlendMode,
    pixels: Vec<[f32; 4]>,
    clip: Rect,
    alpha: f32,
}

/// Default single-buffer byte budget for a CPU software target (`1 GiB`,
/// enough for 8K RGBA32F frames while rejecting multi-terabyte sizes before
/// OS virtual-memory overcommit can accept the reservation and later kill the
/// process with `SIGKILL` during zero-initialization).
const DEFAULT_MAX_TARGET_BUFFER_BYTES: usize = 1024 * 1024 * 1024;

fn checked_target_len(width: u32, height: u32, max_bytes: usize) -> Result<usize, RenderError> {
    if width == 0 || height == 0 {
        return Err(RenderError::InvalidSize);
    }
    let len = usize::try_from(width)
        .ok()
        .and_then(|width| {
            usize::try_from(height)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .ok_or(RenderError::InvalidSize)?;
    let byte_len = len
        .checked_mul(std::mem::size_of::<[f32; 4]>())
        .ok_or(RenderError::InvalidSize)?;
    if byte_len > isize::MAX as usize || byte_len > max_bytes {
        return Err(RenderError::InvalidSize);
    }
    Ok(len)
}

impl CpuRenderer {
    /// Creates a transparent CPU target.
    ///
    /// Returns [`RenderError::InvalidSize`] when either dimension is zero,
    /// when the buffer size overflows or exceeds the CPU target byte budget,
    /// or when memory allocation fails.
    pub fn new(width: u32, height: u32) -> Result<Self, RenderError> {
        Self::new_with_max_bytes(width, height, DEFAULT_MAX_TARGET_BUFFER_BYTES)
    }

    pub(crate) fn new_with_max_bytes(
        width: u32,
        height: u32,
        max_bytes: usize,
    ) -> Result<Self, RenderError> {
        let len = checked_target_len(width, height, max_bytes)?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(len)
            .map_err(|_| RenderError::InvalidSize)?;
        pixels.resize(len, [0.0; 4]);
        Ok(Self {
            width,
            height,
            pixels,
            scratch: Vec::new(),
            group_pool: Vec::new(),
            pixel_buffer_allocations: 1,
            glyphs: GlyphCache::new(GLYPH_CACHE_CAPACITY),
            space: BlendSpace::Encoded,
        })
    }

    /// Target width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Target height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Number of full-size pixel buffers allocated since construction.
    ///
    /// The count only grows when a buffer is created, so a count that stays
    /// the same across frames means the target and the opacity group buffers
    /// were reused rather than rebuilt.
    pub const fn pixel_buffer_allocations(&self) -> u32 {
        self.pixel_buffer_allocations
    }

    /// Sets the number of rasterized glyphs the cache keeps.
    ///
    /// The default is [`GLYPH_CACHE_CAPACITY`]. A smaller cache evicts glyphs
    /// sooner, which bounds memory at the cost of rasterizing them again.
    /// The capacity is at least one glyph.
    pub fn with_glyph_cache_capacity(mut self, capacity: usize) -> Self {
        self.glyphs.capacity = capacity.max(1);
        self
    }

    /// Sets the color space the renderer composites in.
    ///
    /// The renderer composites in the sRGB-encoded space by default, which is
    /// what a non-sRGB render target does and what Meneau's window layer
    /// selects for its surface. Pass `true` to composite in linear light,
    /// which is what an sRGB render target does: the scene colors are
    /// decoded before they are blended, and the result is encoded again.
    ///
    /// The GPU backend makes the same choice from its target format, so a
    /// CPU renderer with this set produces the same image as the GPU backend
    /// renders into an sRGB target, up to the last bit: the hardware rounds
    /// its sRGB conversion differently than the CPU does.
    pub fn with_linear_colors(mut self, linear: bool) -> Self {
        self.space = if linear {
            BlendSpace::Linear
        } else {
            BlendSpace::Encoded
        };
        self
    }

    /// Whether the renderer composites in linear light.
    ///
    /// The value is `false` for a renderer that composites in the sRGB
    /// encoded space.
    pub const fn linear_colors(&self) -> bool {
        matches!(self.space, BlendSpace::Linear)
    }

    /// Returns the number of rasterized glyphs the cache holds.
    ///
    /// The count never exceeds the capacity the renderer was built with.
    pub fn cached_glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    /// Returns a copy of the current target as RGBA8.
    ///
    /// The target is kept premultiplied, but the returned image uses the
    /// straight-alpha convention shared with the GPU renderer, so the color
    /// channels are divided by alpha before rounding to 8 bits. A pixel whose
    /// alpha rounds to zero reports zero color: the GPU renderer divides the
    /// stored bytes the same way, and its premultiplied color byte is zero
    /// there as well.
    ///
    /// A renderer that composites in linear light encodes the premultiplied
    /// color before it divides it, the same way the GPU backend encodes an
    /// sRGB target and then unpremultiplies the stored byte. The image is
    /// therefore the one the GPU backend reports for the same scene.
    pub fn image(&self) -> Image {
        let space = self.space;
        let pixels = self
            .pixels
            .iter()
            .flat_map(|pixel| {
                let alpha = pixel[3].clamp(0.0, 1.0);
                let alpha_byte = (alpha * 255.0).round() as u8;
                let channel = |value: f32| -> u8 {
                    match space {
                        // The encoded space stores the premultiplied color
                        // as it is, so the alpha divides the stored value.
                        BlendSpace::Encoded => {
                            if alpha_byte == 0 {
                                return 0;
                            }
                            ((value / alpha).clamp(0.0, 1.0) * 255.0).round() as u8
                        }
                        // Linear light stores the premultiplied color in an
                        // sRGB target, which encodes it, and the readback
                        // divides the stored byte by the alpha byte. The
                        // renderer follows the same two steps, so its image
                        // matches the one the GPU backend reports.
                        BlendSpace::Linear => {
                            if alpha_byte == 0 {
                                return 0;
                            }
                            let unpremultiplied = (value / alpha).clamp(0.0, 1.0);
                            (space.encode(unpremultiplied) * 255.0).round() as u8
                        }
                    }
                };
                [
                    channel(pixel[0]),
                    channel(pixel[1]),
                    channel(pixel[2]),
                    alpha_byte,
                ]
            })
            .collect();
        Image {
            width: self.width,
            height: self.height,
            pixels,
        }
    }

    /// Paints one scene, clearing the target first.
    ///
    /// This is a convenience for single-layer snapshots. Use
    /// [`CpuRenderer::render_layers`] when application layers must composite in
    /// order.
    pub fn render(
        &mut self,
        scene: &Scene,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<Image, RenderError> {
        self.render_layers(&[RenderLayer::new(scene)], rasterizer)?;
        Ok(self.image())
    }

    /// Paints ordered layers, clearing the target and compositing layers in
    /// slice order.
    ///
    /// A malformed scene with unbalanced `PushOpacity`/`PopOpacity` returns
    /// [`RenderError::UnbalancedOpacity`] without changing the previous image.
    pub fn render_layers(
        &mut self,
        layers: &[RenderLayer<'_>],
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<(), RenderError> {
        let len = self.pixels.len();
        // The previous frame's target becomes the scratch buffer of this
        // frame, so a frame allocates nothing once the renderer has painted
        // one.
        let mut next = std::mem::take(&mut self.scratch);
        if next.len() != len {
            let byte_len = len
                .checked_mul(std::mem::size_of::<[f32; 4]>())
                .ok_or(RenderError::InvalidSize)?;
            if byte_len > DEFAULT_MAX_TARGET_BUFFER_BYTES {
                return Err(RenderError::InvalidSize);
            }
            next.clear();
            next.try_reserve_exact(len)
                .map_err(|_| RenderError::InvalidSize)?;
            next.resize(len, [0.0; 4]);
            self.pixel_buffer_allocations += 1;
        } else {
            next.fill([0.0; 4]);
        }
        match self.paint_layers(layers, &mut next, rasterizer) {
            Ok(()) => {
                let previous = std::mem::replace(&mut self.pixels, next);
                self.scratch = previous;
                Ok(())
            }
            Err(error) => {
                // The previous image is untouched, and the partly painted
                // buffer becomes the scratch buffer of the next frame.
                self.scratch = next;
                Err(error)
            }
        }
    }

    /// Paints the layers into `next`.
    ///
    /// The caller owns the target buffer and the opacity group buffers, so
    /// this only paints into them.
    fn paint_layers(
        &mut self,
        layers: &[RenderLayer<'_>],
        next: &mut Vec<[f32; 4]>,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<(), RenderError> {
        let len = next.len();
        let target = Rect::new(0.0, 0.0, self.width as f32, self.height as f32);
        // The clip stack is shared by every layer and only reset per layer, so
        // a frame allocates it once.
        let mut clips = ClipStack::new(target, 8);
        for layer in layers {
            clips.reset(target);
            let mut clip = clips.effective();
            let mut groups: Vec<OpacityGroup> = Vec::new();
            // The blend scope applies to the fills painted inside it. Scopes
            // nest, so the previous mode is kept on a stack.
            let mut blend = BlendMode::Normal;
            let mut blends: Vec<(BlendMode, bool)> = Vec::new();
            for command in layer.scene.iter_commands() {
                let Some((command, composite)) =
                    crate::blend_scope(*command, &mut blends, &mut blend)?
                else {
                    continue;
                };
                match command {
                    SceneCommand::ShadowRect {
                        rect,
                        color,
                        radius,
                        offset,
                        blur,
                        spread,
                    } => {
                        let pixels = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        shadow_rect(
                            pixels,
                            self.space,
                            self.width,
                            self.height,
                            rect,
                            color,
                            radius,
                            clip,
                            offset,
                            blur,
                            spread,
                        );
                    }
                    SceneCommand::FillRect {
                        rect,
                        color,
                        radius,
                    } => {
                        let pixels = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        fill_rect(
                            pixels,
                            self.space,
                            self.width,
                            self.height,
                            rect,
                            color,
                            radius,
                            clip,
                            blend,
                        );
                    }
                    SceneCommand::FillCornersRect { rect, color, radii } => {
                        let pixels = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        paint_corners_rect(
                            pixels,
                            self.space,
                            self.width,
                            self.height,
                            rect,
                            color,
                            radii,
                            clip,
                            [0.0; 4],
                            blend,
                        );
                    }
                    SceneCommand::GradientRect {
                        rect,
                        radius,
                        gradient,
                    } => {
                        let Some(gradient) = layer.scene.gradient(gradient) else {
                            continue;
                        };
                        let pixels = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        paint_gradient(
                            pixels,
                            self.space,
                            self.width,
                            self.height,
                            rect,
                            gradient,
                            radius,
                            clip,
                            blend,
                        )?;
                    }
                    command @ (SceneCommand::FillPath { .. } | SceneCommand::StrokePath { .. }) => {
                        let Some((rect, image)) =
                            crate::vector::rasterize(layer.scene, command, clip.rect)
                        else {
                            continue;
                        };
                        let pixels = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        paint_image(
                            pixels,
                            self.space,
                            self.width,
                            self.height,
                            rect,
                            [0.; 2],
                            clip,
                            &image,
                            [0., 0.],
                            [1., 0.],
                            [0., 1.],
                            blend,
                        );
                    }
                    SceneCommand::ImageRect {
                        rect,
                        radius,
                        image,
                        uv_origin,
                        uv_x,
                        uv_y,
                    } => {
                        let Some(image) = layer.scene.image(image) else {
                            continue;
                        };
                        let pixels = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        paint_image(
                            pixels,
                            self.space,
                            self.width,
                            self.height,
                            rect,
                            radius,
                            clip,
                            image,
                            uv_origin,
                            uv_x,
                            uv_y,
                            blend,
                        );
                    }
                    SceneCommand::StrokeRect {
                        rect,
                        color,
                        radius,
                        width: stroke,
                    } => {
                        let pixels = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        stroke_rect(
                            pixels,
                            self.space,
                            self.width,
                            self.height,
                            rect,
                            color,
                            radius,
                            clip,
                            stroke,
                            blend,
                        );
                    }
                    SceneCommand::StrokeEdgesRect {
                        rect,
                        color,
                        widths,
                        radii,
                    } => {
                        let stroke = widths.sanitized_array();
                        if stroke[0] == 0.0
                            && stroke[1] == 0.0
                            && stroke[2] == 0.0
                            && stroke[3] == 0.0
                        {
                            continue;
                        }
                        let pixels = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        paint_corners_rect(
                            pixels,
                            self.space,
                            self.width,
                            self.height,
                            rect,
                            color,
                            radii,
                            clip,
                            stroke,
                            blend,
                        );
                    }
                    SceneCommand::PushBlend { .. } | SceneCommand::PopBlend => continue,
                    SceneCommand::PushClip { rect } => {
                        clips.push(ClipShape {
                            rect,
                            radii: Corners::ZERO,
                        });
                        clip = clips.effective();
                    }
                    SceneCommand::PushRoundedClip { rect, radii } => {
                        clips.push(ClipShape { rect, radii });
                        clip = clips.effective();
                    }
                    SceneCommand::PopClip => {
                        clips.pop();
                        clip = clips.effective();
                    }
                    SceneCommand::Text { text: text_id } => {
                        let Some(run) = layer.scene.text(text_id) else {
                            continue;
                        };
                        let style = scene_text_style(run);
                        let pixels = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        paint_scene_text(
                            pixels,
                            self.space,
                            self.width,
                            self.height,
                            run,
                            &style,
                            clip,
                            rasterizer,
                            &mut self.glyphs,
                        )?;
                    }
                    SceneCommand::PushOpacity { alpha } => {
                        let alpha = if alpha.is_finite() {
                            alpha.clamp(0.0, 1.0)
                        } else {
                            1.0
                        };
                        // The buffer comes from the pool, so it is cleared
                        // before the group is painted into it.
                        let mut pixels = self.group_pool.pop().unwrap_or_default();
                        if pixels.len() != len {
                            pixels.clear();
                            pixels
                                .try_reserve_exact(len)
                                .map_err(|_| RenderError::InvalidSize)?;
                            pixels.resize(len, [0.0; 4]);
                            self.pixel_buffer_allocations += 1;
                        } else {
                            pixels.fill([0.0; 4]);
                        }
                        groups.push(OpacityGroup {
                            mode: composite,
                            pixels,
                            // The group is composited with the rectangle of its
                            // clip only. The primitives inside the group already
                            // carry the rounded clip themselves, which is what
                            // the GPU backend's composite pass does as well.
                            clip: clip.rect,
                            alpha,
                        });
                    }
                    SceneCommand::PopOpacity => {
                        let group = groups.pop().ok_or(RenderError::UnbalancedOpacity)?;
                        let parent = groups
                            .last_mut()
                            .map_or(next.as_mut_slice(), |group| group.pixels.as_mut_slice());
                        composite_group(parent, &group, self.width, self.height);
                        // Return at most `MAX_POOLED_GROUP_BUFFERS` full-frame
                        // buffers to the pool so deep nesting spikes cannot
                        // hoard full-frame allocations forever.
                        if self.group_pool.len() < MAX_POOLED_GROUP_BUFFERS {
                            self.group_pool.push(group.pixels);
                        }
                    }
                    _ => return Err(RenderError::Unsupported("scene command")),
                }
            }
            if !groups.is_empty() {
                return Err(RenderError::UnbalancedOpacity);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod pool_cap_tests {
    use super::*;

    #[test]
    fn group_pool_caps_retained_buffers_after_deep_opacity_nesting() {
        let mut scene = Scene::new();
        let depth = 8;
        for _ in 0..depth {
            scene.push(SceneCommand::PushOpacity { alpha: 0.9 });
        }
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
            color: Color::WHITE,
            radius: [0.0, 0.0],
        });
        for _ in 0..depth {
            scene.push(SceneCommand::PopOpacity);
        }

        let mut renderer = CpuRenderer::new(4, 4).expect("valid size");
        let mut rasterizer = tests::MaskRasterizer;
        renderer.render(&scene, &mut rasterizer).expect("render");
        assert!(
            renderer.group_pool.len() <= MAX_POOLED_GROUP_BUFFERS,
            "expected group_pool <= {MAX_POOLED_GROUP_BUFFERS}, got {}",
            renderer.group_pool.len()
        );
        assert_eq!(renderer.group_pool.len(), MAX_POOLED_GROUP_BUFFERS);
    }
}
