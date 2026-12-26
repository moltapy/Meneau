//! wgpu GPU rendering backend split into pipelines, encoding, image cache, pass submission, and headless readback.

mod timing;
pub(crate) mod viewport;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextureSlot {
    Image(u32),
    Viewport(u64),
}
mod encode;
mod headless;
mod images;
pub(crate) mod instances;
mod pass;
mod pipelines;

use std::ops::Range;

use bytemuck::Pod;
use meneau_core::{BlendMode, Color, Rect, linear_to_srgb, srgb_to_linear};

use crate::atlas::GlyphAtlas;
use crate::clip::ClipStack;
use images::{CachedImage, ImageIndex};
#[cfg(test)]
pub(crate) use images::{ImageIndex as TestImageIndex, image_fingerprint};
use instances::{
    GlyphInstance, GradientInstance, GradientStopRaw, ImageInstance, RectInstance, ShadowInstance,
};
use pipelines::BlendPipelines;

pub use headless::Renderer;
#[cfg(feature = "asset-reload")]
pub(crate) use headless::read_back;

pub(crate) const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub(crate) const UNIFORM_SIZE: u64 = 16;
pub(crate) const INITIAL_INSTANCE_CAPACITY: usize = 64;

/// A wgpu renderer that draws into a caller-supplied texture view.
///
/// This is the shared GPU core used by the headless [`Renderer`] and by
/// windowing layers. The caller owns the target texture, its format, and
/// presentation. The renderer clears the target to transparent and paints the
/// scene and text with premultiplied alpha.
///
/// The offscreen textures that hold opacity groups are retained between
/// frames, so a frame does not allocate a full-size texture for every group.
/// A texture is created only when the scene nests more groups than the
/// renderer already holds, and when the target is resized.
pub struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    linear_colors: bool,
    width: u32,
    height: u32,
    /// Number of samples per pixel of the render target.
    ///
    /// A value above one draws into a multisampled attachment that the
    /// renderer owns and resolves into the target of the caller.
    sample_count: u32,
    /// The multisampled attachment, when the target is sampled more than
    /// once.
    sample_texture: Option<wgpu::Texture>,
    /// The view of the multisampled attachment.
    sample_view: Option<wgpu::TextureView>,
    viewport_buffer: wgpu::Buffer,
    rect_pipelines: BlendPipelines,
    gradient_pipelines: BlendPipelines,
    image_pipelines: BlendPipelines,
    image_layout: wgpu::BindGroupLayout,
    image_sampler: wgpu::Sampler,
    shadow_pipeline: wgpu::RenderPipeline,
    glyph_pipeline: wgpu::RenderPipeline,
    clear_pipeline: wgpu::RenderPipeline,
    blit_pipeline: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    blend_pipeline: wgpu::RenderPipeline,
    backdrop: Option<(wgpu::Texture, wgpu::BindGroup)>,
    composite_pipeline: wgpu::RenderPipeline,
    composite_layout: wgpu::BindGroupLayout,
    /// Uniform buffer that carries the opacity of every opacity group.
    ///
    /// Each group owns one slot, and the composite pass reads its slot with a
    /// dynamic offset, so a frame allocates neither a buffer nor a bind
    /// group for the composite.
    composite_uniform: wgpu::Buffer,
    /// Number of slots the composite uniform buffer holds.
    composite_uniform_slots: u32,
    /// Distance between two slots, in bytes.
    ///
    /// A dynamic offset must be a multiple of the device alignment, which
    /// [`wgpu::Limits::min_uniform_buffer_offset_alignment`] reports.
    composite_slot_size: u32,
    /// Bind groups that pair a layer texture with the composite uniform.
    ///
    /// One group per layer, created together with the layers and reused with
    /// them.
    composite_bind_groups: Vec<wgpu::BindGroup>,
    /// Number of composite uniform buffers created since construction.
    composite_uniform_allocations: u32,
    /// Number of composite bind groups created since construction.
    composite_bind_group_allocations: u32,
    clip_layout: wgpu::BindGroupLayout,
    clip_buffer: wgpu::Buffer,
    clip_bind_group: wgpu::BindGroup,
    rect_bind_group: wgpu::BindGroup,
    gradient_layout: wgpu::BindGroupLayout,
    gradient_bind_group: wgpu::BindGroup,
    atlas_layout: wgpu::BindGroupLayout,
    atlas_sampler: wgpu::Sampler,
    glyph_bind_group: wgpu::BindGroup,
    rect_buffer: wgpu::Buffer,
    rect_capacity: usize,
    gradient_buffer: wgpu::Buffer,
    gradient_capacity: usize,
    gradient_stop_buffer: wgpu::Buffer,
    gradient_stop_capacity: usize,
    image_buffer: wgpu::Buffer,
    image_capacity: usize,
    shadow_buffer: wgpu::Buffer,
    shadow_capacity: usize,
    glyph_buffer: wgpu::Buffer,
    glyph_capacity: usize,
    pub(crate) rect_instances: Vec<RectInstance>,
    gradient_instances: Vec<GradientInstance>,
    gradient_stops: Vec<GradientStopRaw>,
    image_instances: Vec<ImageInstance>,
    /// Texture-cache slot for each image instance, in instance order.
    image_slots: Vec<TextureSlot>,
    profile: Option<Box<timing::Profile>>,
    viewports: std::collections::HashMap<u64, viewport::Surface>,
    pub(crate) shadow_instances: Vec<ShadowInstance>,
    glyph_instances: Vec<GlyphInstance>,
    rect_cache: Vec<RectInstance>,
    gradient_cache: Vec<GradientInstance>,
    gradient_stop_cache: Vec<GradientStopRaw>,
    image_instance_cache: Vec<ImageInstance>,
    shadow_cache: Vec<ShadowInstance>,
    glyph_cache: Vec<GlyphInstance>,
    image_textures: Vec<CachedImage>,
    /// The slots of the cached images, indexed by their pixel fingerprint.
    image_index: ImageIndex,
    image_frame_sequence: u64,
    frame_instance_upload_bytes: u64,
    /// The clip shapes the current layer pushed.
    clip_stack: ClipStack,
    clip_cache: Vec<[[f32; 4]; 3]>,
    pub(crate) draw_ops: Vec<DrawOp>,
    /// Offscreen textures that hold the contents of opacity groups.
    ///
    /// The layers are retained between frames, so a group does not allocate a
    /// full-size texture every frame. A layer is recreated only when the
    /// target is resized or when the scene nests more groups than before.
    opacity_layers: Vec<OpacityLayer>,
    /// Number of opacity layer textures created since construction.
    ///
    /// The count only grows when a texture is actually created, so a count that
    /// stays the same across frames means the layers were reused.
    opacity_layer_allocations: u32,
    /// Number of GPU render passes submitted by the most recent frame.
    pub(crate) last_render_passes: u32,
    pub(crate) atlas: GlyphAtlas,
}

#[derive(Clone, Debug)]
pub(crate) enum DrawOp {
    Rects {
        range: Range<u32>,
        blend: BlendMode,
    },
    Gradients {
        range: Range<u32>,
        blend: BlendMode,
    },
    Images {
        range: Range<u32>,
        blend: BlendMode,
    },
    Shadows(Range<u32>),
    Glyphs(Range<u32>),
    BeginOpacity {
        mode: BlendMode,
        alpha: f32,
        clip: Rect,
        slot: u32,
    },
    EndOpacity,
}

pub(crate) struct OpacityLayer {
    /// The attachment the group is drawn into.
    ///
    /// A multisampled renderer draws into a multisampled attachment and
    /// resolves it into the texture the composite pass samples.
    pub(super) _texture: wgpu::Texture,
    /// The view of the attachment.
    pub(super) view: wgpu::TextureView,
    /// The texture the attachment is resolved into.
    pub(super) _resolve: Option<wgpu::Texture>,
    /// The view the composite pass samples.
    pub(super) composite_view: wgpu::TextureView,
}

impl Drop for GpuRenderer {
    fn drop(&mut self) {
        // Poll before the device is released. wgpu defers the backend
        // teardown until the next poll, so without this the last device
        // would be destroyed while the process is shutting down. A driver
        // that still has work in flight faults there, which shows up as an
        // abort at process exit rather than as a render error.
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }
}

pub(crate) fn create_target(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("meneau render target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

pub(crate) fn create_instance_buffer(
    device: &wgpu::Device,
    label: &str,
    capacity: usize,
    stride: usize,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (capacity.max(1) * stride) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(crate) fn unpremultiply(pixel: [u8; 4]) -> [u8; 4] {
    let alpha = u32::from(pixel[3]);
    if alpha == 0 {
        return [0, 0, 0, 0];
    }
    let convert =
        |channel: u8| -> u8 { ((u32::from(channel) * 255 + alpha / 2) / alpha).min(255) as u8 };
    [
        convert(pixel[0]),
        convert(pixel[1]),
        convert(pixel[2]),
        pixel[3],
    ]
}

pub(crate) fn to_rgba(color: Color, linear: bool) -> [f32; 4] {
    let convert = |channel: u8| {
        let value = f32::from(channel) / 255.0;
        if linear { srgb_to_linear(value) } else { value }
    };
    [
        convert(color.r),
        convert(color.g),
        convert(color.b),
        color.a as f32 / 255.0,
    ]
}

/// Premultiplies straight-alpha RGBA8 pixels prior to GPU texture upload.
///
/// Returns `None` when every pixel is opaque so callers can upload the source
/// slice directly without copying.
pub(crate) fn premultiply_image_rgba8(pixels: &[u8], linear: bool) -> Option<Vec<u8>> {
    if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
        return None;
    }
    let mut out = Vec::with_capacity(pixels.len());
    for pixel in pixels.as_chunks::<4>().0 {
        let [r, g, b, a] = *pixel;
        match a {
            0 => out.extend_from_slice(&[0, 0, 0, 0]),
            255 => out.extend_from_slice(&[r, g, b, 255]),
            _ if linear => {
                let alpha = f32::from(a) / 255.0;
                let premul = |c: u8| -> u8 {
                    let value = srgb_to_linear(f32::from(c) / 255.0) * alpha;
                    (linear_to_srgb(value) * 255.0 + 0.5).clamp(0.0, 255.0) as u8
                };
                out.extend_from_slice(&[premul(r), premul(g), premul(b), a]);
            }
            _ => {
                let alpha = u16::from(a);
                let premul = |c: u8| -> u8 { ((u16::from(c) * alpha + 127) / 255) as u8 };
                out.extend_from_slice(&[premul(r), premul(g), premul(b), a]);
            }
        }
    }
    Some(out)
}

pub(crate) fn upload_instance_span<T: Copy + PartialEq + Pod>(
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    previous: &mut Vec<T>,
    current: &[T],
) -> u64 {
    let span = changed_span(previous, current);
    let mut uploaded = 0u64;
    if !span.is_empty() {
        let bytes = &current[span.clone()];
        queue.write_buffer(
            buffer,
            (span.start * size_of::<T>()) as u64,
            bytemuck::cast_slice(bytes),
        );
        uploaded = size_of_val(bytes) as u64;
    }
    previous.clear();
    previous.extend_from_slice(current);
    uploaded
}

/// Returns the half-open instance range that must be uploaded.
///
/// The common prefix is safe to skip because those instances keep their
/// indices. The common suffix is only safe when the lengths match: insertion
/// or removal shifts the suffix to different indices, and skipping it would
/// leave the new positions with stale buffer contents.
pub(crate) fn changed_span<T: PartialEq>(previous: &[T], current: &[T]) -> std::ops::Range<usize> {
    let common = previous.len().min(current.len());
    let prefix = previous
        .iter()
        .zip(current)
        .take(common)
        .take_while(|(old, new)| old == new)
        .count();
    let suffix = if previous.len() == current.len() {
        previous
            .iter()
            .rev()
            .zip(current.iter().rev())
            .take(common - prefix)
            .take_while(|(old, new)| old == new)
            .count()
    } else {
        0
    };
    prefix..current.len() - suffix
}
