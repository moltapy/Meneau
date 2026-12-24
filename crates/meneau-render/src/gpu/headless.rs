//! Headless offscreen [`Renderer`] wrapper and RGBA8 GPU readback.

use meneau_core::{Damage, Scene};
use meneau_text::GlyphRasterizer;

use crate::{Image, RenderError, RenderLayer, RenderStats, RepaintReason};

use super::{GpuRenderer, TARGET_FORMAT, create_target, unpremultiply};

/// A headless wgpu renderer that returns straight-alpha RGBA8 images.
pub struct Renderer {
    pub(crate) gpu: GpuRenderer,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    initialized: bool,
}

impl Renderer {
    /// Access the compositor to populate offscreen viewport textures before rendering.
    pub fn compositor_mut(&mut self) -> &mut GpuRenderer {
        &mut self.gpu
    }
    /// Creates a headless renderer and requests a GPU adapter.
    ///
    /// The renderer tries the default adapter first and falls back to a
    /// software adapter when necessary.
    pub fn new(width: u32, height: u32) -> Result<Self, RenderError> {
        Self::new_with_samples(width, height, 1)
    }

    /// Creates a headless renderer that samples every pixel `sample_count`
    /// times.
    ///
    /// A sample count of one draws without antialiasing, which is the
    /// default. A count of four draws into a multisampled attachment that
    /// the renderer resolves into the target, so the edges of the shapes in
    /// the scene are antialiased.
    pub fn new_with_samples(
        width: u32,
        height: u32,
        sample_count: u32,
    ) -> Result<Self, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize);
        }
        let gpu = GpuRenderer::new_with_samples(TARGET_FORMAT, width, height, sample_count)?;
        Ok(Self::from_gpu(gpu, width, height))
    }

    /// Creates a headless renderer from an existing device and queue.
    ///
    /// The target format is always `Rgba8Unorm`. The device must support that
    /// format as a render attachment. This is useful when the caller already
    /// owns a `wgpu` device and wants to share it with other renderers.
    pub fn new_with_device(
        device: wgpu::Device,
        queue: wgpu::Queue,
        width: u32,
        height: u32,
    ) -> Result<Self, RenderError> {
        Self::new_with_device_and_samples(device, queue, width, height, 1)
    }

    /// Creates a headless renderer from an existing device and queue that
    /// samples every pixel `sample_count` times.
    ///
    /// The target format is always `Rgba8Unorm`. The device must support
    /// that format as a render attachment.
    pub fn new_with_device_and_samples(
        device: wgpu::Device,
        queue: wgpu::Queue,
        width: u32,
        height: u32,
        sample_count: u32,
    ) -> Result<Self, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize);
        }
        let gpu = GpuRenderer::new_with_device_and_samples(
            device,
            queue,
            TARGET_FORMAT,
            width,
            height,
            sample_count,
        )?;
        Ok(Self::from_gpu(gpu, width, height))
    }

    fn from_gpu(gpu: GpuRenderer, width: u32, height: u32) -> Self {
        let (target, target_view) = create_target(gpu.device(), width, height);
        Self {
            gpu,
            target,
            target_view,
            initialized: false,
        }
    }

    /// The current target width in pixels.
    pub const fn width(&self) -> u32 {
        self.gpu.width()
    }

    /// The current target height in pixels.
    pub const fn height(&self) -> u32 {
        self.gpu.height()
    }

    /// Number of opacity layer textures created since construction.
    ///
    /// The count only grows when a texture is created, so a count that stays
    /// the same across frames means the layers were reused rather than
    /// rebuilt.
    pub const fn opacity_layer_allocations(&self) -> u32 {
        self.gpu.opacity_layer_allocations()
    }

    /// The number of glyphs and shelves the atlas evicted to make room.
    ///
    /// The count only grows, so a count that stays the same across frames
    /// means the atlas never ran out of room.
    pub const fn atlas_evictions(&self) -> u32 {
        self.gpu.atlas_evictions()
    }

    /// Number of composite uniform buffers created since construction.
    ///
    /// The count only grows when the buffer is replaced, which happens when
    /// a frame needs more group slots than the buffer holds.
    pub const fn composite_uniform_allocations(&self) -> u32 {
        self.gpu.composite_uniform_allocations()
    }

    /// Number of composite bind groups created since construction.
    ///
    /// The count only grows when a layer is created, because the groups live
    /// as long as the layers do.
    pub const fn composite_bind_group_allocations(&self) -> u32 {
        self.gpu.composite_bind_group_allocations()
    }

    /// Changes the render target size.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize);
        }
        if self.gpu.width() == width && self.gpu.height() == height {
            return Ok(());
        }
        // The renderer is resized first: it checks the size against the device
        // limit and returns an error, while allocating the target for a size
        // past that limit would fail as a wgpu validation error before the
        // check could run.
        self.gpu.resize(width, height)?;
        let (target, target_view) = create_target(self.gpu.device(), width, height);
        self.target = target;
        self.target_view = target_view;
        self.initialized = false;
        Ok(())
    }

    /// Renders a scene into an RGBA8 image.
    ///
    /// The clear color is transparent. Paint an opaque background through the
    /// scene when the image should start opaque.
    pub fn render(
        &mut self,
        scene: &Scene,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<Image, RenderError> {
        self.render_with_stats(scene, rasterizer)
            .map(|(image, _)| image)
    }

    /// Renders a scene and returns the submitted work.
    ///
    /// This is the same as [`Renderer::render`] but also returns per-frame
    /// counts from the GPU renderer.
    pub fn render_with_stats(
        &mut self,
        scene: &Scene,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<(Image, RenderStats), RenderError> {
        let stats = self.gpu.render(&self.target_view, scene, rasterizer)?;
        self.initialized = true;
        let image = read_back(
            self.gpu.device(),
            self.gpu.queue(),
            &self.target,
            self.gpu.width(),
            self.gpu.height(),
        )?;
        Ok((image, stats))
    }

    /// Renders ordered layers into an RGBA8 image.
    ///
    /// The clear color is transparent. Paint an opaque background through the
    /// first layer's scene when the image should start opaque.
    pub fn render_layers(
        &mut self,
        layers: &[RenderLayer<'_>],
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<Image, RenderError> {
        self.render_layers_with_stats(layers, rasterizer)
            .map(|(image, _)| image)
    }

    /// Renders ordered layers, repaints only `damage`, and returns the image.
    ///
    /// The headless target retains its previous contents between calls. The
    /// first call after construction or [`Renderer::resize`] forces a full
    /// repaint because new target contents are undefined. [`Damage::None`]
    /// submits no GPU work and returns the previous image.
    pub fn render_layers_damage(
        &mut self,
        layers: &[RenderLayer<'_>],
        damage: &Damage,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<(Image, RenderStats), RenderError> {
        let damage = if self.initialized {
            damage.clone()
        } else {
            Damage::Full
        };
        let mut stats =
            self.gpu
                .render_layers_damage(&self.target_view, layers, &damage, rasterizer)?;
        if !self.initialized {
            stats.repaint_reason = Some(RepaintReason::TargetNotReady);
        }
        if !damage.is_none() {
            self.initialized = true;
        }
        let image = read_back(
            self.gpu.device(),
            self.gpu.queue(),
            &self.target,
            self.gpu.width(),
            self.gpu.height(),
        )?;
        Ok((image, stats))
    }

    /// Renders ordered layers and returns the submitted work.
    pub fn render_layers_with_stats(
        &mut self,
        layers: &[RenderLayer<'_>],
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<(Image, RenderStats), RenderError> {
        let stats = self
            .gpu
            .render_layers(&self.target_view, layers, rasterizer)?;
        self.initialized = true;
        let image = read_back(
            self.gpu.device(),
            self.gpu.queue(),
            &self.target,
            self.gpu.width(),
            self.gpu.height(),
        )?;
        Ok((image, stats))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReadbackLayout {
    unpadded_row: usize,
    padded_row: u32,
    padded_row_usize: usize,
    buffer_size: u64,
    output_len: usize,
}

fn checked_readback_layout(
    width: u32,
    height: u32,
    max_buffer_size: u64,
) -> Result<ReadbackLayout, RenderError> {
    if width == 0 || height == 0 {
        return Err(RenderError::InvalidSize);
    }
    let width_u64 = u64::from(width);
    let height_u64 = u64::from(height);
    let align_u64 = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let unpadded_row_u64 = width_u64.checked_mul(4).ok_or(RenderError::InvalidSize)?;
    let padded_row_u64 = unpadded_row_u64
        .div_ceil(align_u64)
        .checked_mul(align_u64)
        .ok_or(RenderError::InvalidSize)?;
    let padded_row = u32::try_from(padded_row_u64).map_err(|_| RenderError::InvalidSize)?;
    let buffer_size = padded_row_u64
        .checked_mul(height_u64)
        .ok_or(RenderError::InvalidSize)?;
    if buffer_size > max_buffer_size {
        return Err(RenderError::InvalidSize);
    }
    let unpadded_total_u64 = unpadded_row_u64
        .checked_mul(height_u64)
        .ok_or(RenderError::InvalidSize)?;
    let output_len = usize::try_from(unpadded_total_u64).map_err(|_| RenderError::InvalidSize)?;
    if output_len > isize::MAX as usize {
        return Err(RenderError::InvalidSize);
    }
    let unpadded_row = usize::try_from(unpadded_row_u64).map_err(|_| RenderError::InvalidSize)?;
    let padded_row_usize = usize::try_from(padded_row_u64).map_err(|_| RenderError::InvalidSize)?;
    Ok(ReadbackLayout {
        unpadded_row,
        padded_row,
        padded_row_usize,
        buffer_size,
        output_len,
    })
}

pub(crate) fn read_back(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Result<Image, RenderError> {
    let layout = checked_readback_layout(width, height, device.limits().max_buffer_size)?;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("meneau readback"),
        size: layout.buffer_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("meneau readback encoder"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(layout.padded_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));

    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|error| RenderError::Readback(error.to_string()))?;
    receiver
        .recv()
        .map_err(|error| RenderError::Readback(error.to_string()))?
        .map_err(|error| RenderError::Readback(error.to_string()))?;

    let mapped = slice
        .get_mapped_range()
        .map_err(|error| RenderError::Readback(error.to_string()))?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(layout.output_len)
        .map_err(|_| RenderError::InvalidSize)?;
    pixels.resize(layout.output_len, 0u8);
    for (src_row, dst_row) in mapped
        .chunks_exact(layout.padded_row_usize)
        .zip(pixels.chunks_exact_mut(layout.unpadded_row))
    {
        if let Some(src_pixels) = src_row.get(..layout.unpadded_row) {
            dst_row.copy_from_slice(src_pixels);
        }
    }
    drop(mapped);
    buffer.unmap();
    let (pixel_chunks, remainder) = pixels.as_chunks_mut::<4>();
    debug_assert!(remainder.is_empty());
    for pixel in pixel_chunks {
        *pixel = unpremultiply(*pixel);
    }

    Ok(Image {
        width,
        height,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_readback_layout_rejects_overflow_and_max_buffer_limit() {
        assert!(matches!(
            checked_readback_layout(0, 16, u64::MAX),
            Err(RenderError::InvalidSize)
        ));
        assert!(matches!(
            checked_readback_layout(u32::MAX, 1, u64::MAX),
            Err(RenderError::InvalidSize)
        ));
        // 65 * 4 = 260 -> padded_row = 512; 512 * 10 = 5120 > 4096.
        assert!(matches!(
            checked_readback_layout(65, 10, 4096),
            Err(RenderError::InvalidSize)
        ));
        let ok = checked_readback_layout(65, 10, 5120).expect("within limit");
        assert_eq!(ok.unpadded_row, 260);
        assert_eq!(ok.padded_row, 512);
        assert_eq!(ok.buffer_size, 5120);
        assert_eq!(ok.output_len, 2600);
    }
}
