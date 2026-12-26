//! Static viewport plugins draw only into compositor-owned textures.
use super::{GpuRenderer, TARGET_FORMAT};
use crate::RenderError;
use meneau_core::Rect;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// One lifetime of the shared graphics device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeviceGeneration(pub u64);
/// A single latest-frame notification. Multiple producers never grow a frame queue.
#[derive(Clone, Default)]
pub struct ViewportHandle(Arc<AtomicBool>);
impl ViewportHandle {
    /// Request a frame. Only the first request needs to wake the event loop.
    pub fn request_frame(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }
    /// Drain a coalesced request on the host thread.
    pub fn take_frame(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }
}
/// Information available when a plugin's resources need updating.
pub struct ViewportPrepareContext<'a> {
    /// Shared device.
    pub device: &'a wgpu::Device,
    /// Shared command queue.
    pub queue: &'a wgpu::Queue,
    /// Lifetime of all GPU objects.
    pub generation: DeviceGeneration,
    /// Texture dimensions in pixels.
    pub physical_size: (u32, u32),
    /// Physical pixels per logical pixel.
    pub scale_factor: f32,
    /// Layout bounds of this element.
    pub logical_bounds: Rect,
}
/// A borrowed offscreen attachment, valid only while encoding the plugin pass.
pub struct ViewportTarget<'a> {
    /// Color attachment, premultiplied output.
    pub texture_view: &'a wgpu::TextureView,
    /// Render target format.
    pub format: wgpu::TextureFormat,
    /// Texture dimensions.
    pub physical_size: (u32, u32),
    /// Display scale.
    pub scale_factor: f32,
    /// Color encoding of the sampled texture.
    pub color_space: meneau_core::palette_color::Srgb,
    /// Device lifetime.
    pub generation: DeviceGeneration,
}
/// Trusted, statically linked GPU extension.
pub trait GpuViewport: 'static {
    /// Rebuild size- or state-dependent resources.
    fn prepare(&mut self, cx: &ViewportPrepareContext<'_>);
    /// Append commands to the framework encoder.
    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: ViewportTarget<'_>,
    );
    /// Discard GPU resources while preserving application state.
    fn device_lost(&mut self);
    /// Recreate resources after device replacement.
    fn device_restored(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        generation: DeviceGeneration,
    );
}
pub(super) struct Surface {
    view: wgpu::TextureView,
    pub(super) binding: wgpu::BindGroup,
    pub(super) generation: DeviceGeneration,
    size: (u32, u32),
    bounds: Rect,
    scale: f32,
    version: u64,
}
impl GpuRenderer {
    /// Remove the target associated with an unmounted plugin.
    pub fn remove_viewport(&mut self, id: u64) {
        self.viewports.remove(&id);
    }
    /// Encode the latest plugin frame before sampling it in the regular painter's order.
    pub fn draw_viewport(
        &mut self,
        id: u64,
        generation: DeviceGeneration,
        bounds: Rect,
        scale: f32,
        version: u64,
        plugin: &mut dyn GpuViewport,
    ) -> Result<(), RenderError> {
        let (w, h) = (
            (bounds.width * scale).ceil() as u32,
            (bounds.height * scale).ceil() as u32,
        );
        if !scale.is_finite() || scale <= 0. || w == 0 || h == 0 {
            return Err(RenderError::InvalidSize);
        }
        let limit = self.device.limits().max_texture_dimension_2d;
        if w.max(h) > limit {
            return Err(RenderError::UnsupportedSize {
                limit,
                requested: w.max(h),
            });
        }
        let old = self.viewports.get(&id);
        if old.is_some_and(|s| s.generation > generation) {
            return Err(RenderError::Device("stale viewport generation".into()));
        }
        let allocate = old.is_none_or(|s| s.size != (w, h) || s.generation != generation);
        if allocate
            || old.is_some_and(|s| s.scale != scale || s.bounds != bounds || s.version != version)
        {
            plugin.prepare(&ViewportPrepareContext {
                device: &self.device,
                queue: &self.queue,
                generation,
                physical_size: (w, h),
                scale_factor: scale,
                logical_bounds: bounds,
            });
        }
        if allocate {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("viewport"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TARGET_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = texture.create_view(&Default::default());
            let binding = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("viewport sampling"),
                layout: &self.image_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.viewport_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.image_sampler),
                    },
                ],
            });
            self.viewports.insert(
                id,
                Surface {
                    view,
                    binding,
                    generation,
                    size: (w, h),
                    scale,
                    bounds,
                    version,
                },
            );
        }
        let s = self.viewports.get_mut(&id).expect("allocated viewport");
        s.bounds = bounds;
        s.scale = scale;
        s.version = version;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let trace = self
            .profile
            .as_mut()
            .map(|p| p.start(&self.device, &mut encoder));
        plugin.encode(
            &self.device,
            &self.queue,
            &mut encoder,
            ViewportTarget {
                texture_view: &s.view,
                format: TARGET_FORMAT,
                physical_size: s.size,
                scale_factor: scale,
                color_space: meneau_core::palette_color::Srgb,
                generation,
            },
        );
        if let (Some(profiler), Some(start)) = (&mut self.profile, trace) {
            profiler.end(&mut encoder, id, generation.0, start);
        }
        self.queue.submit([encoder.finish()]);
        Ok(())
    }
}
