//! Shared wgpu adapter/device creation, surface format selection, and retained targets.

use std::sync::Arc;

use meneau_core::srgb_to_linear;
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

use crate::{DeviceLostReason, WindowError, WindowPresentMode, WindowUserEvent};
/// One attempt at finding an adapter: which backends to load, and whether a
/// software adapter is acceptable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AdapterAttempt {
    pub(crate) backends: wgpu::Backends,
    pub(crate) allow_software: bool,
}

/// Orders the adapter attempts for this platform.
///
/// `requested` is an explicit backend choice (the `WGPU_BACKEND` environment
/// variable) and always wins. Otherwise Windows tries a hardware DirectX 12
/// adapter first: only that backend presents through a composition swapchain,
/// which stays valid while the window is resized. Other backends tie the
/// swapchain to the window and have to rebuild it on every resize step.
pub(crate) fn adapter_attempts(
    requested: Option<wgpu::Backends>,
    windows: bool,
) -> Vec<AdapterAttempt> {
    let everything = requested.unwrap_or_default();
    let mut attempts = Vec::new();
    if windows && requested.is_none() {
        attempts.push(AdapterAttempt {
            backends: wgpu::Backends::DX12,
            allow_software: false,
        });
    }
    attempts.push(AdapterAttempt {
        backends: everything,
        allow_software: false,
    });
    attempts.push(AdapterAttempt {
        backends: everything,
        allow_software: true,
    });
    attempts
}

/// The graphics device every window of an application shares.
///
/// One instance, one adapter, one device, and one queue serve every window. A
/// second window reuses them instead of asking the driver for another device,
/// so the number of devices an application holds does not grow with the
/// number of windows.
pub(crate) struct GpuContext {
    pub(crate) instance: wgpu::Instance,
    pub(crate) adapter: wgpu::Adapter,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
}

/// Creates the wgpu instance, the adapter, the device, and the surface of the
/// first window.
pub(crate) fn create_gpu_context(
    window: &Arc<Window>,
    proxy: EventLoopProxy<WindowUserEvent>,
    generation: crate::DeviceGeneration,
) -> Result<(GpuContext, wgpu::Surface<'static>), WindowError> {
    let mut failure = WindowError::UnsupportedSurface;
    for attempt in adapter_attempts(wgpu::Backends::from_env(), cfg!(windows)) {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = attempt.backends;
        #[cfg(windows)]
        {
            descriptor.backend_options.dx12.presentation_system =
                wgpu::Dx12SwapchainKind::DxgiFromVisual;
        }
        let instance = wgpu::Instance::new(descriptor);
        let surface = match instance.create_surface(window.clone()) {
            Ok(surface) => surface,
            Err(error) => {
                failure = WindowError::Surface(error.to_string());
                continue;
            }
        };
        let options = if attempt.allow_software {
            wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: Some(&surface),
                force_fallback_adapter: true,
                ..Default::default()
            }
        } else {
            wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::from_env()
                    .unwrap_or(wgpu::PowerPreference::None),
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                ..Default::default()
            }
        };
        match pollster::block_on(instance.request_adapter(&options)) {
            Ok(adapter) => {
                // Without `force_fallback_adapter`, wgpu still returns a
                // software adapter when it is the only match. Keep looking
                // for hardware on the remaining backends first.
                let software = adapter.get_info().device_type == wgpu::DeviceType::Cpu;
                if software && !attempt.allow_software {
                    failure = WindowError::NoAdapter(
                        "only a software adapter supports this surface".into(),
                    );
                    continue;
                }
                let adapter_limits = adapter.limits();
                let (device, queue) =
                    match pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                        label: Some("meneau window device"),
                        required_features: wgpu::Features::empty(),
                        // The swapchain can be as large as the display.
                        // `downlevel_defaults` caps 2D textures at 2048, so inherit
                        // the adapter's resolution limits while keeping the
                        // renderer's other requirements minimal.
                        required_limits:
                            wgpu::Limits::downlevel_defaults().using_resolution(adapter_limits),
                        ..Default::default()
                    })) {
                        Ok(pair) => pair,
                        Err(error) => {
                            failure = WindowError::Device(error.to_string());
                            continue;
                        }
                    };
                // The driver can lose the device at any time. The callback wakes
                // the event loop, which reports the loss to every window that
                // shares the device.
                device.set_device_lost_callback(move |reason, message| {
                    let reason = match reason {
                        wgpu::DeviceLostReason::Destroyed => DeviceLostReason::Destroyed,
                        _ => DeviceLostReason::Unknown,
                    };
                    let _ = proxy.send_event(WindowUserEvent::DeviceLost {
                        generation,
                        reason,
                        message,
                    });
                });
                return Ok((
                    GpuContext {
                        instance,
                        adapter,
                        device,
                        queue,
                    },
                    surface,
                ));
            }
            Err(error) => failure = WindowError::NoAdapter(error.to_string()),
        }
    }
    Err(failure)
}

/// Creates the offscreen target that retains pixels between partial repaints.
///
/// The swapchain image is not guaranteed to preserve previous contents, so
/// partial painting happens here and a full-screen blit presents the result.
pub(crate) fn create_retained_target(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("meneau retained target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

/// Converts a background color into the clear color of a target.
///
/// `wgpu::Color` clear values are linear; on an sRGB target the hardware
/// encodes them on write, so byte color values must be decoded first to keep
/// the cleared strip matching the UI background.
pub(crate) fn clear_color(format: wgpu::TextureFormat, color: [u8; 3]) -> wgpu::Color {
    let channel = |value: u8| {
        let value = f32::from(value) / 255.0;
        if format.is_srgb() {
            srgb_to_linear(value)
        } else {
            value
        }
    };
    wgpu::Color {
        r: f64::from(channel(color[0])),
        g: f64::from(channel(color[1])),
        b: f64::from(channel(color[2])),
        a: 1.0,
    }
}

/// Rejects framebuffer sizes the device cannot allocate before wgpu panics in
/// `Surface::configure`.
pub(crate) fn check_surface_size(
    width: u32,
    height: u32,
    max_texture_dimension: u32,
) -> Result<(), WindowError> {
    if width.max(height) > max_texture_dimension {
        return Err(WindowError::SurfaceTooLarge {
            width,
            height,
            max_texture_dimension,
        });
    }
    Ok(())
}

/// Picks a supported present mode for `preference`.
pub(crate) fn select_present_mode(
    capabilities: &wgpu::SurfaceCapabilities,
    preference: WindowPresentMode,
) -> wgpu::PresentMode {
    let preferred: &[wgpu::PresentMode] = match preference {
        WindowPresentMode::Vsync => &[
            wgpu::PresentMode::Fifo,
            wgpu::PresentMode::FifoRelaxed,
            wgpu::PresentMode::Mailbox,
        ],
        WindowPresentMode::LowLatency => &[
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::FifoRelaxed,
            wgpu::PresentMode::Fifo,
            wgpu::PresentMode::Immediate,
        ],
        WindowPresentMode::Immediate => &[
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Fifo,
        ],
    };
    preferred
        .iter()
        .copied()
        .find(|mode| capabilities.present_modes.contains(mode))
        .unwrap_or(wgpu::PresentMode::Fifo)
}

/// Picks a surface format matching the requested color space when available,
/// falling back gracefully to an 8-bit surface in the opposite color space
/// before HDR/wide formats.
///
/// Gamma-space output prefers non-sRGB 8-bit formats so blending matches
/// headless output; sRGB output prefers sRGB 8-bit formats and linearizes
/// scene colors. Because [`GpuRenderer`](meneau_render::GpuRenderer) adapts
/// its color space automatically from `format.is_srgb()`, falling back to an
/// 8-bit sRGB surface on sRGB-only Wayland/Vulkan/Metal surfaces avoids
/// failing startup with [`WindowError::UnsupportedSurface`] and avoids
/// picking HDR float formats over 8-bit sRGB.
pub(crate) fn select_format(
    capabilities: &wgpu::SurfaceCapabilities,
    srgb: bool,
) -> Option<wgpu::TextureFormat> {
    const GAMMA_PREFERRED: [wgpu::TextureFormat; 2] = [
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8Unorm,
    ];
    const SRGB_PREFERRED: [wgpu::TextureFormat; 2] = [
        wgpu::TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ];
    let (primary, secondary) = if srgb {
        (&SRGB_PREFERRED, &GAMMA_PREFERRED)
    } else {
        (&GAMMA_PREFERRED, &SRGB_PREFERRED)
    };
    primary
        .iter()
        .copied()
        .find(|format| capabilities.formats.contains(format))
        .or_else(|| {
            secondary
                .iter()
                .copied()
                .find(|format| capabilities.formats.contains(format))
        })
        .or_else(|| {
            capabilities
                .formats
                .iter()
                .copied()
                .find(|format| format.is_srgb() == srgb)
        })
        .or_else(|| capabilities.formats.first().copied())
}
