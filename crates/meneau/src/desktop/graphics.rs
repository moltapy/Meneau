//! Windows own swapchains, while the application shares one logical device.
#[cfg(windows)]
mod acquire;
use super::*;
use crate::render::{DeviceGeneration, GpuRenderer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Host times for one successful GPU presentation. The background
/// acquisition interval can overlap application work and event dispatch.
/// No GPU synchronization or timestamp queries are required.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct PresentTimings {
    /// Entry to the host frame, before native size checks or kernel preparation.
    pub host_start: Option<Instant>,
    /// From host entry to acquisition, including layout and accessibility.
    pub prepare: Duration,
    /// Time spent finishing the command encoder.
    pub finish: Duration,
    /// Wall time in a worker's swapchain call, if used. Do not add this to
    /// the foreground timings. It may overlap projection and event handling.
    pub background_acquire: Option<Duration>,
    /// Foreground swapchain acquisition or retrieval of a completed result.
    pub acquire: Duration,
    /// View setup, application composition, overlays and physical scaling.
    pub compose: Duration,
    /// Retained scene comparison.
    pub damage: Duration,
    /// Draw preparation, uploads and encoding, excluding queue submissions.
    pub draw: Duration,
    /// Retained texture copy preparation and encoding, excluding queue submission.
    pub blit: Duration,
    /// Draw and blit queue submission calls, excluding command encoding.
    pub submit: Duration,
    /// Window notification and queue presentation.
    pub present: Duration,
}

/// A graphics device and the adapter used to configure each of its surfaces.
pub struct Graphics {
    lost: Arc<AtomicBool>,
    timings: Option<std::sync::Mutex<Option<(WindowKey, u64, PresentTimings)>>>,
    profile: bool,
    incremental: bool,
    srgb: Option<bool>,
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
        Self::open(generation, false, false)
    }
    /// Open a device for desktop UIs without large plugin resource tables.
    /// On DX12, use growing memory blocks and 65,536 non-sampler bindings
    /// across all windows. Use [Self::new] for larger binding budgets.
    pub fn compact(generation: DeviceGeneration) -> Result<Self, String> {
        Self::open(generation, false, true)
    }
    /// Enable nonblocking viewport timestamp queries if the adapter supports them.
    /// Otherwise report host encode intervals only.
    pub fn profiled(generation: DeviceGeneration) -> Result<Self, String> {
        Self::open(generation, true, false)
    }
    fn open(generation: DeviceGeneration, profile: bool, compact: bool) -> Result<Self, String> {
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
        let compact = compact && cfg!(windows);
        let mut limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        if compact {
            limits.max_non_sampler_bindings = 65_536;
        }
        let (device, queue) = pollster::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor {
                memory_hints: if compact {
                    wgpu::MemoryHints::MemoryUsage
                } else {
                    wgpu::MemoryHints::Performance
                },
                required_features: if profile
                    && adapter
                        .features()
                        .contains(GpuRenderer::timestamp_features())
                {
                    GpuRenderer::timestamp_features()
                } else {
                    wgpu::Features::empty()
                },
                required_limits: limits,
                ..Default::default()
            }),
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            lost: Arc::new(AtomicBool::new(false)),
            profile,
            timings: None,
            incremental: false,
            srgb: None,
            instance,
            adapter,
            device,
            queue,
            generation,
        })
    }
    /// Retain a color target per window and compare physical scenes before
    /// rasterization. This trades one texture and a final blit for partial paints.
    /// Applications must keep their font resources stable between device resets.
    #[must_use]
    pub fn with_incremental_paint(mut self) -> Self {
        self.incremental = true;
        self
    }
    pub(super) fn timing_start(&self) -> Option<Instant> {
        self.timings.as_ref().map(|_| Instant::now())
    }
    /// Collect host-side stage timings without waiting for the GPU.
    #[must_use]
    pub fn with_present_timings(mut self) -> Self {
        self.timings = Some(Default::default());
        self
    }

    /// Select the surface transfer function before creating the first window.
    /// Passing false requests encoded-space blending, matching the default CPU
    /// renderer. True requests linear-light blending through an sRGB view.
    /// With no preference, or if the paired format is unavailable, the
    /// platform's preferred format is preserved.
    #[must_use]
    pub fn with_srgb(mut self, srgb: bool) -> Self {
        self.srgb = Some(srgb);
        self
    }

    /// Return timings only for the most recently presented window and frame.
    /// Read from the program's inspection or presentation callback.
    pub fn present_timings(&self, trace: &FrameTraceRecord) -> Option<PresentTimings> {
        let (key, id, value) = (*self.timings.as_ref()?.lock().ok()?)?;
        (key == trace.window && id == trace.frame_id).then_some(value)
    }
    /// Driver and adapter diagnostics.
    pub fn info(&self) -> wgpu::AdapterInfo {
        self.adapter.get_info()
    }
    pub(super) fn listen(&self, proxy: EventLoopProxy<Wake>) {
        let generation = self.generation;
        let lost = self.lost.clone();
        self.device.set_device_lost_callback(move |_, _| {
            lost.store(true, Ordering::Release);
            let _ = proxy.send_event(Wake::DeviceLost(generation));
        });
    }
}
pub(super) struct Target {
    #[cfg(windows)]
    acquisition: acquire::Acquisition,
    surface: Arc<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
    renderer: GpuRenderer,
    retained: Option<wgpu::TextureView>,
    previous: Option<crate::core::Scene>,
    generation: DeviceGeneration,
}
fn preferred_format(
    default: wgpu::TextureFormat,
    formats: &[wgpu::TextureFormat],
    srgb: bool,
) -> wgpu::TextureFormat {
    let paired = if srgb {
        default.add_srgb_suffix()
    } else {
        default.remove_srgb_suffix()
    };
    if formats.contains(&paired) {
        paired
    } else {
        default
    }
}

impl Target {
    fn color_target(
        gfx: &Graphics,
        config: &wgpu::SurfaceConfiguration,
    ) -> Option<wgpu::TextureView> {
        gfx.incremental.then(|| {
            gfx.device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("Meneau retained window"),
                    size: wgpu::Extent3d {
                        width: config.width,
                        height: config.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: config.format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    texture_binding_view_dimension: None,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        })
    }
    fn new(gfx: &Graphics, window: Arc<Window>, size: (u32, u32)) -> Result<Self, String> {
        let surface = gfx
            .instance
            .create_surface(window)
            .map_err(|e| e.to_string())?;
        let mut config = surface
            .get_default_config(&gfx.adapter, size.0, size.1)
            .ok_or("incompatible presentation adapter")?;
        if let Some(srgb) = gfx.srgb
            && (config.format.remove_srgb_suffix() != config.format) != srgb
        {
            let caps = surface.get_capabilities(&gfx.adapter);
            config.format = preferred_format(config.format, &caps.formats, srgb);
        }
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
            #[cfg(windows)]
            acquisition: Default::default(),
            surface: Arc::new(surface),
            retained: Self::color_target(gfx, &config),
            previous: None,
            config,
            renderer,
            generation: gfx.generation,
        })
    }
    #[cfg(windows)]
    pub(super) fn begin_acquire(&mut self, window: &Arc<Window>, size: (u32, u32)) {
        if size == (self.config.width, self.config.height) {
            self.acquisition.begin(&self.surface, window);
        }
    }
    #[cfg(windows)]
    pub(super) fn ready(&self) -> bool {
        self.acquisition.ready()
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
        // A different window (or the acquire worker) may have just detected
        // loss. Wait for the queued DeviceLost event before configuring again.
        if gfx.lost.load(Ordering::Acquire) {
            return Ok(false);
        }
        if slot.as_ref().is_none_or(|t| t.generation != gfx.generation) {
            *slot = None;
            *slot = Some(Self::new(gfx, window.clone(), size)?);
        }
        let t = slot.as_mut().ok_or("missing surface")?;
        #[cfg(windows)]
        let mut acquired = t.acquisition.take();
        #[cfg(not(windows))]
        let acquired: Option<(Acquired, Duration)> = None;
        if (t.config.width, t.config.height) != size {
            // A live SurfaceTexture prevents reconfiguration.
            #[cfg(windows)]
            drop(acquired.take());
            t.renderer
                .resize(size.0, size.1)
                .map_err(|e| e.to_string())?;
            (t.config.width, t.config.height) = size;
            t.previous = None;
            t.retained = Self::color_target(gfx, &t.config);
            t.surface.configure(&gfx.device, &t.config);
        }
        let timed = gfx.timings.is_some();
        let mut now = timed.then(Instant::now);
        let prepare = now
            .zip(surface.present_start)
            .map_or(Duration::ZERO, |(now, start)| now.duration_since(start));
        let mut lap = || {
            now.as_mut().map_or(Duration::ZERO, |start| {
                let end = Instant::now();
                let dt = end.duration_since(*start);
                *start = end;
                dt
            })
        };
        let background_acquire = acquired.as_ref().map(|(_, elapsed)| *elapsed);
        #[cfg(windows)]
        let start = Instant::now();
        let outcome = acquired.map_or_else(|| t.surface.get_current_texture(), |(frame, _)| frame);
        #[cfg(windows)]
        if t.retained.is_some() {
            t.acquisition
                .observe(background_acquire.unwrap_or_else(|| start.elapsed()));
        }
        let (frame, refresh) = match outcome {
            Acquired::Success(frame) => (frame, false),
            Acquired::Suboptimal(frame) => (frame, true),
            Acquired::Lost => {
                *slot = None;
                return Ok(false);
            }
            Acquired::Timeout | Acquired::Occluded => {
                // Immediate retries would keep WM_PAINT and the GPU busy even
                // while the compositor cannot display the window.
                let delay = if matches!(outcome, Acquired::Occluded) {
                    100
                } else {
                    16
                };
                surface.retry_at = Some(Instant::now() + Duration::from_millis(delay));
                return Ok(false);
            }
            Acquired::Outdated => {
                t.surface.configure(&gfx.device, &t.config);
                return Ok(false);
            }
            // wgpu can report Validation during removal before the event
            // loop delivers the loss callback to the application.
            Acquired::Validation if gfx.lost.load(Ordering::Acquire) => return Ok(false),
            Acquired::Validation => return Err("invalid presentation surface".into()),
        };
        let acquire = lap();
        let view = frame.texture.create_view(&Default::default());
        if gfx.profile {
            t.renderer
                .begin_viewport_trace(trace.frame_id, move || clock.elapsed());
        }
        let mut scene = app.compose_scene(k);
        app.overlay(k, &mut scene);
        app.compose(k, &mut t.renderer, &mut scene, scale)?;
        let scene = scene.into_scaled(scale);
        let compose = lap();
        let mut timing = PresentTimings {
            host_start: surface.present_start,
            prepare,
            background_acquire,
            acquire,
            compose,
            ..Default::default()
        };
        let damage = if t.retained.is_some() {
            t.previous
                .take()
                .map_or(crate::core::Damage::Full, |old| scene.damage_since(&old))
        } else {
            crate::core::Damage::Full
        };
        timing.damage = lap();
        let mut encoder =
            t.renderer
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Meneau desktop frame"),
                });
        if !damage.is_none() {
            t.renderer
                .encode_layers_damage(
                    &mut encoder,
                    t.retained.as_ref().unwrap_or(&view),
                    &[crate::render::RenderLayer::new(&scene)],
                    &damage,
                    fonts,
                )
                .map_err(|e| e.to_string())?;
        }
        timing.draw = lap();
        if let Some(target) = &t.retained {
            t.renderer
                .encode_blit(&mut encoder, target, &view)
                .map_err(|e| e.to_string())?;
            t.previous = Some(scene);
        }
        timing.blit = lap();
        let commands = encoder.finish();
        timing.finish = lap();
        t.renderer.queue().submit([commands]);
        timing.submit = lap();
        window.pre_present_notify();
        t.renderer.queue().present(frame);
        timing.present = lap();
        if timed && let Some(slot) = app.graphics().and_then(|g| g.timings.as_ref()) {
            *slot.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((trace.window, trace.frame_id, timing));
        }
        trace.diagnostics.viewports = t.renderer.take_viewport_timings();
        if refresh {
            t.surface.configure(t.renderer.device(), &t.config)
        }
        Ok(true)
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use wgpu::TextureFormat::*;
    #[test]
    fn paired_surface_formats_preserve_channel_order_and_fallback() {
        let formats = [Bgra8UnormSrgb, Rgba8Unorm, Bgra8Unorm];
        assert_eq!(
            preferred_format(Bgra8UnormSrgb, &formats, false),
            Bgra8Unorm
        );
        assert_eq!(preferred_format(Bgra8Unorm, &formats, true), Bgra8UnormSrgb);
        assert_eq!(
            preferred_format(Bgra8UnormSrgb, &formats[..2], false),
            Bgra8UnormSrgb
        );
        assert_eq!(
            preferred_format(Rgba16Float, &[Rgba16Float], true),
            Rgba16Float
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires an interactive Windows desktop and a GPU"]
    fn desktop_surface_format_live() {
        use crate::window::winit::platform::windows::EventLoopBuilderExtWindows;
        let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
        #[allow(deprecated)]
        let window = Arc::new(
            event_loop
                .create_window(Window::default_attributes().with_visible(false))
                .unwrap(),
        );
        let gfx = Graphics::compact(DeviceGeneration(1))
            .unwrap()
            .with_incremental_paint();
        let original = Target::new(&gfx, window.clone(), (320, 240)).unwrap();
        let before = original.config.format;
        drop(original);
        let target = Target::new(&gfx.with_srgb(false), window, (320, 240)).unwrap();
        eprintln!("desktop surface: {before:?} -> {:?}", target.config.format);
        assert_eq!(
            target.config.format,
            target.config.format.remove_srgb_suffix()
        );
    }
}
