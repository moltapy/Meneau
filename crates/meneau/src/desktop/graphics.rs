//! Windows own swapchains, while the application shares one logical device.
use super::*;
use crate::render::{DeviceGeneration, GpuRenderer};
/// A graphics device and the adapter used to configure each of its surfaces.
pub struct Graphics {
    profile: bool,
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    /// Shared plugin device.
    pub device: wgpu::Device,
    /// Shared submission queue.
    pub queue: wgpu::Queue,
    /// Monotonically increasing lifetime.
    pub generation: DeviceGeneration,
}
impl Graphics {
    /// Open a high-performance hardware adapter.
    pub fn new(generation: DeviceGeneration) -> Result<Self, String> {
        Self::open(generation, false)
    }
    /// Enable nonblocking viewport timestamp queries if the adapter supports them.
    /// Otherwise report host encode intervals only.
    pub fn profiled(generation: DeviceGeneration) -> Result<Self, String> {
        Self::open(generation, true)
    }
    fn open(generation: DeviceGeneration, profile: bool) -> Result<Self, String> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        #[cfg(windows)]
        {
            desc.backends = wgpu::Backends::DX12;
        }
        #[cfg(not(windows))]
        {
            desc.backends = wgpu::Backends::PRIMARY;
        }
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let (device, queue) = pollster::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor {
                required_features: if profile
                    && adapter
                        .features()
                        .contains(GpuRenderer::timestamp_features())
                {
                    GpuRenderer::timestamp_features()
                } else {
                    wgpu::Features::empty()
                },
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits()),
                ..Default::default()
            }),
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            profile,
            instance,
            adapter,
            device,
            queue,
            generation,
        })
    }
    /// Driver and adapter diagnostics.
    pub fn info(&self) -> wgpu::AdapterInfo {
        self.adapter.get_info()
    }
    pub(super) fn listen(&self, proxy: EventLoopProxy<Wake>) {
        let generation = self.generation;
        self.device.set_device_lost_callback(move |_, _| {
            let _ = proxy.send_event(Wake::DeviceLost(generation));
        });
    }
}
pub(super) struct Target {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: GpuRenderer,
    generation: DeviceGeneration,
}
impl Target {
    fn new(gfx: &Graphics, window: Arc<Window>, size: (u32, u32)) -> Result<Self, String> {
        let surface = gfx
            .instance
            .create_surface(window)
            .map_err(|e| e.to_string())?;
        let config = surface
            .get_default_config(&gfx.adapter, size.0, size.1)
            .ok_or("incompatible presentation adapter")?;
        let renderer = GpuRenderer::new_with_device(
            gfx.device.clone(),
            gfx.queue.clone(),
            config.format,
            size.0,
            size.1,
        )
        .map_err(|e| e.to_string())?;
        surface.configure(&gfx.device, &config);
        Ok(Self {
            surface,
            config,
            renderer,
            generation: gfx.generation,
        })
    }
    pub(super) fn present(
        surface: &mut Surface,
        trace: &mut FrameTraceRecord,
        clock: effects::Clock,
        app: &mut impl DesktopProgram,
        fonts: &mut CosmicTextEngine,
        size: (u32, u32),
        scale: f32,
    ) -> Result<bool, String> {
        use wgpu::CurrentSurfaceTexture as Acquired;
        let slot = &mut surface.gpu;
        let window = &surface.window;
        let k = &surface.kernel;
        let gfx = app.graphics().ok_or("missing graphics device")?;
        if slot.as_ref().is_none_or(|t| t.generation != gfx.generation) {
            *slot = None;
            *slot = Some(Self::new(gfx, window.clone(), size)?);
        }
        let t = slot.as_mut().ok_or("missing surface")?;
        if (t.config.width, t.config.height) != size {
            t.renderer
                .resize(size.0, size.1)
                .map_err(|e| e.to_string())?;
            (t.config.width, t.config.height) = size;
            t.surface.configure(&gfx.device, &t.config);
        }
        let (frame, refresh) = match t.surface.get_current_texture() {
            Acquired::Success(frame) => (frame, false),
            Acquired::Suboptimal(frame) => (frame, true),
            Acquired::Lost => {
                *slot = None;
                return Ok(false);
            }
            Acquired::Timeout | Acquired::Occluded => return Ok(false),
            Acquired::Outdated => {
                t.surface.configure(&gfx.device, &t.config);
                return Ok(false);
            }
            Acquired::Validation => return Err("invalid presentation surface".into()),
        };
        let view = frame.texture.create_view(&Default::default());
        if gfx.profile {
            t.renderer
                .begin_viewport_trace(trace.frame_id, move || clock.elapsed());
        }
        let mut scene = k.scene();
        app.overlay(k, &mut scene);
        app.compose(k, &mut t.renderer, &mut scene, scale)?;
        t.renderer
            .render(&view, &scene.into_scaled(scale), fonts)
            .map_err(|e| e.to_string())?;
        window.pre_present_notify();
        t.renderer.queue().present(frame);
        trace.diagnostics.viewports = t.renderer.take_viewport_timings();
        if refresh {
            t.surface.configure(t.renderer.device(), &t.config)
        }
        Ok(true)
    }
}
