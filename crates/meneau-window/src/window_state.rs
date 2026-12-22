//! Per-window surface, retained offscreen target, IME/accessibility sync, and frame rendering.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use meneau_core::{
    A11yTree, A11yTreeUpdate, ClickTracker, CursorIcon, Modifiers, Point, PointerButton,
};
use meneau_render::GpuRenderer;
use meneau_text::CosmicTextEngine;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{Window, WindowLevel};

use crate::PresentationOutcome;
use crate::accessibility::to_tree_update;
use crate::damage::DamageTracker;
use crate::gpu::{
    GpuContext, check_surface_size, clear_color, create_gpu_context, create_retained_target,
    select_format, select_present_mode,
};
#[cfg(windows)]
use crate::input::resize_cursor_for;
use crate::input::{TouchPointers, convert_cursor_icon};
use crate::{
    FrameStats, RedrawHandle, Viewport, WindowError, WindowHandle, WindowOptions, WindowUserEvent,
    WindowView, snap,
};
#[cfg(windows)]
use crate::{custom_resize, erase_background, system_events};
/// Frame spacing from the monitor refresh: 90% of one period, 60 Hz when
/// the monitor does not report a rate.
pub(crate) fn frame_pacing_for(window: &winit::window::Window) -> Duration {
    frame_pacing_for_rate(
        window
            .current_monitor()
            .and_then(|monitor| monitor.refresh_rate_millihertz()),
    )
}

/// The frame spacing for a refresh rate reported in millihertz.
///
/// A monitor that reports no rate falls back to 60 Hz.
pub(crate) fn frame_pacing_for_rate(rate: Option<u32>) -> Duration {
    match rate {
        Some(milli) if milli > 0 => Duration::from_nanos(900_000_000_000 / u64::from(milli)),
        _ => Duration::from_millis(15),
    }
}

pub(crate) struct Graphics {
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    surface_size: (u32, u32),
    gpu: GpuRenderer,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    #[cfg(windows)]
    composition_surface: bool,
}
impl Graphics {
    fn create(
        window: &Arc<Window>,
        options: &WindowOptions,
        proxy: &EventLoopProxy<WindowUserEvent>,
        gpu: &mut Option<GpuContext>,
        generation: crate::DeviceGeneration,
        size: PhysicalSize<u32>,
    ) -> Result<Self, WindowError> {
        // The first window creates the graphics device and every later window
        // shares it, so an application with several windows still holds one
        // device instead of one per window.
        let (instance, surface, adapter, device, queue) = match gpu.as_ref() {
            Some(context) => {
                let surface = context
                    .instance
                    .create_surface(window.clone())
                    .map_err(|error| WindowError::Surface(error.to_string()))?;
                (
                    context.instance.clone(),
                    surface,
                    context.adapter.clone(),
                    context.device.clone(),
                    context.queue.clone(),
                )
            }
            None => {
                let (context, surface) = create_gpu_context(window, proxy.clone(), generation)?;
                let instance = context.instance.clone();
                let adapter = context.adapter.clone();
                let device = context.device.clone();
                let queue = context.queue.clone();
                *gpu = Some(context);
                (instance, surface, adapter, device, queue)
            }
        };
        // A composition swapchain belongs to a visual instead of the window,
        // so resizing the window neither invalidates nor rescales it.
        #[cfg(windows)]
        let composition_surface = adapter.get_info().backend == wgpu::Backend::Dx12;

        let capabilities = surface.get_capabilities(&adapter);
        let format =
            select_format(&capabilities, options.srgb).ok_or(WindowError::UnsupportedSurface)?;
        // The renderer composites premultiplied and the retained target is
        // copied to the surface as it is, so a premultiplied surface is the
        // one that reproduces the painted pixels. A surface that offers only
        // `PostMultiplied` (Metal) multiplies the color channels by alpha
        // again, which darkens semi-transparent pixels; the option documents
        // that limit.
        let alpha_mode = if options.transparent {
            [
                wgpu::CompositeAlphaMode::PreMultiplied,
                wgpu::CompositeAlphaMode::PostMultiplied,
                wgpu::CompositeAlphaMode::Auto,
            ]
            .into_iter()
            .find(|mode| capabilities.alpha_modes.contains(mode))
            .or_else(|| capabilities.alpha_modes.first().copied())
            .unwrap_or(wgpu::CompositeAlphaMode::Auto)
        } else if capabilities
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::Opaque)
        {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            capabilities
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto)
        };
        let adapter_limits = adapter.limits();
        check_surface_size(
            size.width,
            size.height,
            adapter_limits.max_texture_dimension_2d,
        )?;
        let mut config = surface
            .get_default_config(&adapter, size.width, size.height)
            .ok_or(WindowError::UnsupportedSurface)?;
        config.format = format;
        config.present_mode = select_present_mode(&capabilities, options.present_mode);
        config.alpha_mode = alpha_mode;
        config.desired_maximum_frame_latency = 1;
        let max_dimension = adapter_limits.max_texture_dimension_2d;
        #[cfg(windows)]
        let (surface_width, surface_height) = if composition_surface {
            let monitor_size = window
                .current_monitor()
                .map(|monitor| monitor.size())
                .unwrap_or(size);
            (
                size.width.max(monitor_size.width).min(max_dimension),
                size.height.max(monitor_size.height).min(max_dimension),
            )
        } else {
            (
                size.width.min(max_dimension),
                size.height.min(max_dimension),
            )
        };
        #[cfg(not(windows))]
        let (surface_width, surface_height) = (
            size.width.min(max_dimension),
            size.height.min(max_dimension),
        );
        config.width = surface_width;
        config.height = surface_height;

        surface.configure(&device, &config);
        config.width = size.width;
        config.height = size.height;
        let gpu = GpuRenderer::new_with_device_and_samples(
            device,
            queue,
            format,
            size.width,
            size.height,
            options.sample_count,
        )?;
        let (target, target_view) =
            create_retained_target(gpu.device(), format, size.width, size.height);

        Ok(Self {
            instance,
            surface,
            config,
            surface_size: (surface_width, surface_height),
            gpu,
            target,
            target_view,
            #[cfg(windows)]
            composition_surface,
        })
    }
}
pub(crate) struct WindowState {
    options: WindowOptions,
    pub(crate) accessibility: accesskit_winit::Adapter,
    pub(crate) window: Arc<Window>,
    surface: Option<wgpu::Surface<'static>>,
    pub(crate) config: wgpu::SurfaceConfiguration,
    pub(crate) surface_size: (u32, u32),
    pub(crate) gpu: GpuRenderer,
    pub(crate) target: wgpu::Texture,
    pub(crate) target_view: wgpu::TextureView,
    pub(crate) target_size: (u32, u32),
    pub(crate) target_ready: bool,
    pub(crate) surface_dirty: bool,
    pub(crate) damage_tracker: DamageTracker,
    pub(crate) scale_factor: f64,
    pub(crate) occluded: bool,
    pub(crate) ime_allowed: bool,
    pub(crate) ime_composing: bool,
    pub(crate) modifiers: Modifiers,
    /// The last known cursor position in physical window pixels.
    ///
    /// The position is unknown until the first cursor move reaches the
    /// window. It is never cleared afterwards, so a press that arrives
    /// after the pointer has been seen is always delivered at the place
    /// the pointer was last seen.
    pub(crate) cursor: Option<Point>,
    pub(crate) pointer_inside: bool,
    #[cfg(windows)]
    pub(crate) resize_shared: Option<custom_resize::ResizeShared>,
    /// The swapchain belongs to a composition visual instead of the window.
    ///
    /// Resizing the window does not invalidate such a swapchain, so a resize
    /// step can present the frame for the new size before the window has it.
    #[cfg(windows)]
    pub(crate) composition_surface: bool,
    /// How long recent resize steps took to paint, used to time the next one.
    #[cfg(windows)]
    pub(crate) resize_paint_time: Duration,
    pub(crate) background: Option<[u8; 3]>,
    #[cfg(target_os = "macos")]
    pub(crate) unified_titlebar_height: Option<f32>,
    pub(crate) pressed_buttons: Vec<PointerButton>,
    pub(crate) touches: TouchPointers,
    pub(crate) clicks: ClickTracker,
    pub(crate) click_epoch: Instant,
    pub(crate) cursor_icon: CursorIcon,
    pub(crate) last_a11y_tree: Option<A11yTree>,
    last_a11y_scale: f64,
    pub(crate) frames_presented: u64,
    pub(crate) pending_input_at: Option<Instant>,
    pub(crate) last_present_at: Option<Instant>,
    /// Minimum spacing between produced frames: 90% of one display refresh.
    pub(crate) frame_pacing: Duration,
    /// Deadline of a frame deferred by pacing; `about_to_wait` wakes for it.
    pub(crate) pacing_until: Option<Instant>,
    /// Explicitly hidden by the application (even if occlusion was never reported).
    pub(crate) hidden: bool,
    pub(crate) wake_pending: Arc<crate::UpdateWake>,
    pub(crate) update_time: Duration,
    pub(crate) update_until: Option<Instant>,
    pub(crate) wake_until: Option<Instant>,
    pub(crate) proxy: EventLoopProxy<WindowUserEvent>,
    pub(crate) snap: Arc<snap::SnapLayout>,
    pub(crate) redraw_queued: Arc<AtomicBool>,
    pub(crate) fullscreen: Arc<AtomicBool>,
    pub(crate) index: usize,
    /// Whether the shared graphics device was lost. A lost device cannot
    /// paint, so the window stops asking for frames.
    pub(crate) device_lost: bool,
    pub(crate) _instance: wgpu::Instance,
}

impl WindowState {
    pub(crate) fn can_present(&self) -> bool {
        let size = self.window.inner_size();
        !self.device_lost
            && crate::can_present(
                self.hidden,
                self.occluded,
                self.window.is_minimized(),
                (size.width, size.height),
            )
    }

    /// True when the retained target already holds a frame for this client
    /// size.
    pub(crate) fn has_frame_for(&self, width: u32, height: u32) -> bool {
        self.target_ready
            && self.target_size == (width, height)
            && (self.config.width, self.config.height) == (width, height)
    }

    #[cfg(windows)]
    pub(crate) fn has_resize_pending(&self) -> bool {
        self.resize_shared
            .as_ref()
            .is_some_and(custom_resize::has_target)
    }

    #[cfg(not(windows))]
    pub(crate) fn has_resize_pending(&self) -> bool {
        false
    }

    /// Stops following the pointer. The rectangle it last asked for stays
    /// pending, so the window still settles on it.
    #[cfg(windows)]
    pub(crate) fn cancel_custom_resize(&self) {
        if self.resize_shared.is_some() {
            custom_resize::cancel();
        }
    }

    #[cfg(not(windows))]
    pub(crate) fn cancel_custom_resize(&self) {}

    /// Drops a pending resize step that can no longer be painted.
    #[cfg(windows)]
    pub(crate) fn discard_pending_resize(&self) {
        if let Some(shared) = self.resize_shared.as_ref() {
            custom_resize::discard_target(shared);
        }
    }

    #[cfg(not(windows))]
    pub(crate) fn discard_pending_resize(&self) {}

    #[cfg(windows)]
    pub(crate) fn resize_cursor(&self) -> Option<CursorIcon> {
        let shared = self.resize_shared.as_ref()?;
        if let Some(direction) = custom_resize::active_direction(shared) {
            return Some(resize_cursor_for(direction));
        }
        let direction = custom_resize::direction_at_cursor(&self.window)?;
        Some(resize_cursor_for(direction))
    }

    #[cfg(not(windows))]
    pub(crate) fn resize_cursor(&self) -> Option<CursorIcon> {
        None
    }

    pub(crate) fn suspend_graphics(&mut self) {
        self.device_lost = true;
        self.target_ready = false;
        self.surface = None;
    }
    pub(crate) fn rebuild(
        &self,
        gpu: &mut Option<GpuContext>,
        generation: crate::DeviceGeneration,
    ) -> Result<Graphics, WindowError> {
        Graphics::create(
            &self.window,
            &self.options,
            &self.proxy,
            gpu,
            generation,
            PhysicalSize::new(self.config.width.max(1), self.config.height.max(1)),
        )
    }
    pub(crate) fn resume_graphics(&mut self, g: Graphics) {
        self._instance = g.instance;
        self.surface = Some(g.surface);
        self.config = g.config;
        self.surface_size = g.surface_size;
        self.gpu = g.gpu;
        self.target = g.target;
        self.target_view = g.target_view;
        self.target_size = (self.config.width, self.config.height);
        self.surface_dirty = false;
        self.damage_tracker = DamageTracker::default();
        #[cfg(windows)]
        {
            self.composition_surface = g.composition_surface;
        }
        self.device_lost = false;
        self.window.request_redraw();
    }

    pub(crate) fn note_input(&mut self) {
        self.pending_input_at.get_or_insert_with(Instant::now);
    }

    pub(crate) fn new(
        event_loop: &ActiveEventLoop,
        options: &WindowOptions,
        proxy: EventLoopProxy<WindowUserEvent>,
        index: usize,
        gpu: &mut Option<GpuContext>,
        generation: crate::DeviceGeneration,
    ) -> Result<Self, WindowError> {
        let mut attributes = Window::default_attributes()
            .with_title(options.title.clone())
            .with_inner_size(LogicalSize::new(
                f64::from(options.width),
                f64::from(options.height),
            ))
            .with_decorations(options.decorations)
            .with_resizable(options.resizable)
            .with_transparent(options.transparent)
            .with_window_level(if options.always_on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            })
            .with_visible(false);
        if let Some(meneau_core::DesktopPoint(x, y)) = options.position {
            attributes = attributes.with_position(LogicalPosition::new(f64::from(x), f64::from(y)));
        }
        if let Some((min_w, min_h)) = options.min_size {
            attributes = attributes
                .with_min_inner_size(LogicalSize::new(f64::from(min_w), f64::from(min_h)));
        }
        if let Some((max_w, max_h)) = options.max_size {
            attributes = attributes
                .with_max_inner_size(LogicalSize::new(f64::from(max_w), f64::from(max_h)));
        }
        let parsed_icon = options.icon.as_ref().and_then(|(rgba, width, height)| {
            winit::window::Icon::from_rgba(rgba.clone(), *width, *height).ok()
        });
        if let Some(icon) = parsed_icon.clone() {
            attributes = attributes.with_window_icon(Some(icon));
        }
        #[cfg(target_os = "windows")]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes = attributes.with_undecorated_shadow(options.undecorated_shadow);
            if let Some(icon) = parsed_icon {
                attributes = attributes.with_taskbar_icon(Some(icon));
            }
        }
        #[cfg(target_os = "macos")]
        let unified_titlebar_height = if options.decorations {
            options.unified_titlebar_height.map(|h| h as f32)
        } else {
            None
        };
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attributes = attributes
                .with_accepts_first_mouse(true)
                .with_has_shadow(true);
            if unified_titlebar_height.is_some() {
                attributes = attributes
                    .with_titlebar_transparent(true)
                    .with_fullsize_content_view(true)
                    .with_title_hidden(true)
                    .with_movable_by_window_background(false);
            }
        }
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|error| WindowError::Window(error.to_string()))?,
        );
        #[cfg(target_os = "macos")]
        crate::macos_window::configure_window(
            &window,
            options.background,
            options.dark_appearance,
            unified_titlebar_height,
        );
        #[cfg(windows)]
        if let Some(color) = options.background {
            erase_background::install(&window, color)?;
        }
        // The display and power transitions of the machine are reported
        // through a window subclass, because the window framework forwards
        // neither of them. Every window observes them, so every window is
        // told about them exactly once.
        #[cfg(windows)]
        system_events::install(&window, window.id(), proxy.clone())?;
        // The resize path drives a window border, so a window the user cannot
        // resize installs nothing: its outer band stays an ordinary client
        // area instead of swallowing presses. The size bounds the drag clamps
        // to come from the options, so a window keeps the minimum and maximum
        // it was opened with.
        #[cfg(windows)]
        let resize_shared = if options.custom_resize && options.resizable {
            Some(custom_resize::install(&window, options)?)
        } else {
            None
        };
        // AccessKit requires the adapter to exist before the window is first
        // shown, so the window stays invisible until setup succeeds.
        let accessibility =
            accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, proxy.clone());
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Err(WindowError::Window(
                "window has a zero-sized framebuffer".into(),
            ));
        }

        let Graphics {
            instance,
            surface,
            config,
            surface_size,
            gpu,
            target,
            target_view,
            #[cfg(windows)]
            composition_surface,
        } = Graphics::create(&window, options, &proxy, gpu, generation, size)?;
        let scale_factor = window.scale_factor();
        let snap = Arc::new(snap::SnapLayout::new());
        if options.snap_layouts {
            snap::install(&window, &snap)?;
        }
        window.set_visible(true);
        #[cfg(target_os = "macos")]
        if let Some(height) = unified_titlebar_height {
            crate::macos_window::layout_traffic_lights(&window, height);
        }
        #[cfg(windows)]
        if options.custom_resize {
            custom_resize::strip_native_frame(&window)?;
            window.request_redraw();
        }
        let frame_pacing = frame_pacing_for(&window);
        Ok(Self {
            accessibility,
            window,
            surface: Some(surface),
            options: options.clone(),
            config,
            surface_size,
            gpu,
            target,
            target_view,
            target_size: (size.width, size.height),
            target_ready: false,
            surface_dirty: false,
            damage_tracker: DamageTracker::default(),
            scale_factor,
            occluded: false,
            ime_allowed: false,
            ime_composing: false,
            modifiers: Modifiers::NONE,
            cursor: None,
            pointer_inside: false,
            #[cfg(windows)]
            resize_shared,
            #[cfg(windows)]
            composition_surface,
            #[cfg(windows)]
            resize_paint_time: Duration::ZERO,
            background: options.background,
            #[cfg(target_os = "macos")]
            unified_titlebar_height,
            pressed_buttons: Vec::new(),
            touches: TouchPointers::default(),
            clicks: ClickTracker::with_settings(
                ClickTracker::DEFAULT_INTERVAL,
                ClickTracker::DEFAULT_DISTANCE * scale_factor as f32,
            ),
            click_epoch: Instant::now(),
            cursor_icon: CursorIcon::Default,
            last_a11y_tree: None,
            last_a11y_scale: 1.,
            frames_presented: 0,
            pending_input_at: None,
            last_present_at: None,
            frame_pacing,
            pacing_until: None,
            hidden: false,
            wake_pending: Default::default(),
            update_time: Duration::ZERO,
            update_until: None,
            wake_until: None,
            proxy,
            snap,
            redraw_queued: Arc::new(AtomicBool::new(false)),
            fullscreen: Arc::new(AtomicBool::new(false)),
            index,
            device_lost: false,
            _instance: instance,
        })
    }

    pub(crate) fn handle(&self) -> WindowHandle {
        WindowHandle {
            id: self.window.id(),
            index: self.index,
            proxy: self.proxy.clone(),
        }
    }

    pub(crate) fn pointer_time(&self) -> Duration {
        self.click_epoch.elapsed()
    }

    pub(crate) fn reset_click_tracking(&mut self) {
        self.clicks = ClickTracker::with_settings(
            ClickTracker::DEFAULT_INTERVAL,
            ClickTracker::DEFAULT_DISTANCE * self.scale_factor as f32,
        );
    }

    pub(crate) fn pointer_pressed(&mut self, button: PointerButton) {
        if !self.pressed_buttons.contains(&button) {
            self.pressed_buttons.push(button);
        }
    }

    pub(crate) fn pointer_released(&mut self, button: PointerButton) {
        self.pressed_buttons.retain(|pressed| *pressed != button);
    }

    pub(crate) fn redraw_handle(&self) -> RedrawHandle {
        RedrawHandle {
            id: self.window.id(),
            window: Arc::downgrade(&self.window),
            proxy: self.proxy.clone(),
            snap: Arc::clone(&self.snap),
            wake_pending: self.wake_pending.clone(),
            redraw_queued: Arc::clone(&self.redraw_queued),
            fullscreen: Arc::clone(&self.fullscreen),
        }
    }

    pub(crate) fn sync_fullscreen_flag(&self) {
        #[cfg(target_os = "macos")]
        let fs = crate::macos_window::is_fullscreen(&self.window);
        #[cfg(not(target_os = "macos"))]
        let fs = self.window.fullscreen().is_some();
        self.fullscreen.store(fs, Ordering::Release);
    }

    pub(crate) fn sync_cursor(&mut self, icon: CursorIcon) {
        if icon != self.cursor_icon {
            self.window.set_cursor(convert_cursor_icon(icon));
            self.cursor_icon = icon;
        }
    }

    pub(crate) fn update_accessibility(&mut self, view: &dyn WindowView, force_full: bool) {
        let Some(tree) = view.accessibility() else {
            return;
        };
        let scale = view.accessibility_scale();
        let update = if force_full || self.last_a11y_scale != scale {
            Some(A11yTreeUpdate::full(tree))
        } else if let Some(previous) = self.last_a11y_tree.as_ref() {
            tree.diff(previous)
        } else {
            Some(A11yTreeUpdate::full(tree))
        };
        let Some(update) = update else {
            return;
        };
        let mut published = false;
        self.accessibility.update_if_active(|| {
            published = true;
            let mut native = to_tree_update(&update);
            if scale != 1.
                && let Some((_, root)) = native
                    .nodes
                    .iter_mut()
                    .find(|(id, _)| id.0 == update.root().get())
            {
                root.set_transform(accesskit::Affine::scale(scale));
            }
            native
        });
        if published {
            self.last_a11y_scale = scale;
            self.last_a11y_tree = Some(tree.clone());
        }
    }

    pub(crate) fn sync_ime(&mut self, view: &dyn WindowView) {
        let wants_ime = view.wants_ime() && self.window.has_focus();
        if self.ime_allowed != wants_ime {
            self.window.set_ime_allowed(wants_ime);
            self.ime_allowed = wants_ime;
        }
        if !wants_ime {
            return;
        }
        let Some(area) = view.ime_cursor_area() else {
            return;
        };
        let meneau_core::DevicePoint(x, y) = area.origin;
        let (x, y) = (x.get(), y.get());
        let width = area.width.get().max(1) as u32;
        let height = area.height.get().max(1) as u32;
        self.window.set_ime_cursor_area(
            PhysicalPosition::new(x, y),
            PhysicalSize::new(width, height),
        );
    }

    pub(crate) fn viewport(&self) -> Viewport {
        Viewport {
            width: self.config.width,
            height: self.config.height,
            scale_factor: self.scale_factor,
        }
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) -> Result<(), WindowError> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        if self.config.width == width && self.config.height == height {
            return Ok(());
        }
        check_surface_size(
            width,
            height,
            self.gpu.device().limits().max_texture_dimension_2d,
        )?;
        self.config.width = width;
        self.config.height = height;
        self.grow_surface_for(width, height);
        self.target_ready = false;
        self.damage_tracker.clear();
        Ok(())
    }

    /// Updates the swapchain size for a `width` x `height` frame.
    ///
    /// Windows DX12 composition surfaces only grow (to avoid visual reallocation
    /// during live resize); standard swapchains on Metal, Wayland, X11, and
    /// Vulkan always match the client window size exactly.
    pub(crate) fn grow_surface_for(&mut self, width: u32, height: u32) {
        #[cfg(windows)]
        let next = if self.composition_surface {
            (
                width.max(self.surface_size.0),
                height.max(self.surface_size.1),
            )
        } else {
            (width, height)
        };
        #[cfg(not(windows))]
        let next = (width, height);
        if next != self.surface_size {
            self.surface_size = next;
            self.surface_dirty = true;
        }
    }

    pub(crate) fn reconfigure(&self) {
        let mut config = self.config.clone();
        config.width = self.surface_size.0;
        config.height = self.surface_size.1;
        if let Some(surface) = &self.surface {
            surface.configure(self.gpu.device(), &config);
        }
    }

    /// Lays out and paints a full frame for `width` x `height` into the
    /// retained target, without touching the platform window.
    ///
    /// A resize step calls this for the size the window is about to get, so
    /// the frame exists before the window changes.
    #[cfg(windows)]
    pub(crate) fn render_resize_frame(
        &mut self,
        width: u32,
        height: u32,
        view: &mut dyn WindowView,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), WindowError> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        check_surface_size(
            width,
            height,
            self.gpu.device().limits().max_texture_dimension_2d,
        )?;
        if self.config.width != width
            || self.config.height != height
            || self.target_size != (width, height)
        {
            self.config.width = width;
            self.config.height = height;
            self.grow_surface_for(width, height);
            self.gpu.resize(width, height)?;
            let (target, target_view) =
                create_retained_target(self.gpu.device(), self.config.format, width, height);
            self.target = target;
            self.target_view = target_view;
            self.target_size = (width, height);
            self.target_ready = false;
        }
        self.damage_tracker.clear();
        view.resize(self.viewport(), fonts)?;
        let work = meneau_core::FrameWorkScope::begin();
        if let Err(err) = self.prepare_resize(view, fonts) {
            self.target_ready = false;
            view.presentation_outcome(PresentationOutcome::TargetInvalidated);
            return Err(err);
        }
        publish_work(view, work);
        Ok(())
    }

    #[cfg(windows)]
    fn prepare_resize(
        &mut self,
        view: &mut dyn WindowView,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), WindowError> {
        view.prepare(fonts)?;
        let frame = view.frame();
        self.gpu.render_layers_damage(
            &self.target_view,
            &frame.layers,
            &meneau_core::Damage::Full,
            fonts,
        )?;
        self.target_ready = true;
        if frame.automatic_damage {
            self.damage_tracker.update(&frame);
        } else {
            self.damage_tracker.clear();
        }
        drop(frame);
        self.update_accessibility(view, false);
        self.sync_ime(view);
        Ok(())
    }

    /// Grows the swapchain when the frame painted for a resize step no longer
    /// fits it, so presenting that frame is only a blit.
    #[cfg(windows)]
    pub(crate) fn configure_resize_surface(&mut self) {
        if self.surface_dirty {
            self.reconfigure();
            self.surface_dirty = false;
        }
    }

    /// Presents the retained target.
    ///
    /// Returns `false` when the surface cannot take a frame right now.
    #[cfg(windows)]
    pub(crate) fn present_retained(
        &mut self,
        view: &mut dyn WindowView,
    ) -> Result<bool, WindowError> {
        let result = self.blit_retained();
        let outcome = result
            .as_ref()
            .cloned()
            .unwrap_or(PresentationOutcome::TargetInvalidated);
        let presented = matches!(outcome, PresentationOutcome::Presented { .. });
        if !presented {
            self.target_ready = false;
            if !matches!(outcome, PresentationOutcome::Occluded) && result.is_ok() {
                self.window.request_redraw();
            }
        }
        view.presentation_outcome(outcome);
        result.map(|_| presented)
    }

    #[cfg(windows)]
    fn blit_retained(&mut self) -> Result<PresentationOutcome, WindowError> {
        if !self.target_ready {
            return Ok(PresentationOutcome::TargetInvalidated);
        }
        // A swapchain tied to the window is outdated by every resize. One
        // reconfigure and a second acquire is the normal path there, so a
        // resize step does not have to wait for another redraw.
        for _ in 0..2 {
            let (texture, suboptimal) = match self
                .surface
                .as_ref()
                .ok_or(WindowError::UnsupportedSurface)?
                .get_current_texture()
            {
                wgpu::CurrentSurfaceTexture::Success(texture) => (texture, false),
                wgpu::CurrentSurfaceTexture::Suboptimal(texture) => (texture, true),
                wgpu::CurrentSurfaceTexture::Timeout => return Ok(PresentationOutcome::Retry),
                wgpu::CurrentSurfaceTexture::Occluded => return Ok(PresentationOutcome::Occluded),
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                    self.reconfigure();
                    continue;
                }
                wgpu::CurrentSurfaceTexture::Validation => {
                    return Err(WindowError::Surface(
                        "surface validation failed while presenting a resize".into(),
                    ));
                }
            };
            let target = texture
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            self.gpu.blit_with_clear(
                &self.target_view,
                self.target_size,
                &target,
                self.blit_clear_color(),
            )?;
            self.window.pre_present_notify();
            self.gpu.queue().present(texture);
            if suboptimal {
                self.reconfigure();
            }
            self.frames_presented = self.frames_presented.saturating_add(1);
            return Ok(PresentationOutcome::Presented {
                damage: meneau_core::Damage::Full,
            });
        }
        Ok(PresentationOutcome::TargetInvalidated)
    }

    /// Color written outside the retained target.
    ///
    /// The swapchain is larger than the window. If the compositor ever shows
    /// a window rectangle and a frame that do not match, this is the color of
    /// the uncovered edge, so it must be the application background instead
    /// of black or transparent pixels.
    pub(crate) fn blit_clear_color(&self) -> wgpu::Color {
        let Some(color) = self.background else {
            return wgpu::Color::TRANSPARENT;
        };
        clear_color(self.config.format, color)
    }

    /// Runs the pending resize step.
    ///
    /// Paints the content for the rectangle the pointer asks for, then
    /// commits that frame and the window rectangle around a refresh, where
    /// the compositor picks up both for the same frame. Returns `true` when
    /// the step handled this redraw.
    #[cfg(windows)]
    pub(crate) fn apply_pending_resize(
        &mut self,
        view: &mut dyn WindowView,
        fonts: &mut CosmicTextEngine,
    ) -> Result<bool, WindowError> {
        if self.device_lost {
            return Ok(false);
        }
        // Clone the handle: the frame path below needs `&mut self`.
        let Some(shared) = self.resize_shared.clone() else {
            return Ok(false);
        };
        let Some(queued) = custom_resize::pending_target(&shared) else {
            return Ok(false);
        };
        let current = custom_resize::current_outer(&self.window);
        if current.is_none() || current == Some(queued.outer()) {
            // The window already has this rectangle. Let the regular frame
            // path decide whether anything needs painting.
            custom_resize::finish_target(&shared, queued);
            return Ok(false);
        }

        // Only a composition swapchain can be presented ahead of the resize,
        // so only it has a commit point worth timing.
        let clock = if self.composition_surface {
            let monitor_rate = self
                .window
                .current_monitor()
                .and_then(|monitor| monitor.refresh_rate_millihertz());
            custom_resize::FrameClock::read(monitor_rate)
        } else {
            None
        };
        // While the pointer is still moving, start as late as the frame
        // allows and read the pointer after the wait, so the frame shows the
        // newest position that can still be painted in time.
        if let Some(clock) = &clock
            && custom_resize::is_dragging(&shared)
            && !self.resize_paint_time.is_zero()
        {
            clock.wait_to_start(self.resize_paint_time);
        }
        let Some(target) = custom_resize::pending_target(&shared) else {
            return Ok(false);
        };
        if current == Some(target.outer()) {
            custom_resize::finish_target(&shared, target);
            return Ok(false);
        }

        let started = Instant::now();
        let before = self.window.inner_size();
        let (width, height) = target.inner();
        self.render_resize_frame(width, height, view, fonts)?;
        self.configure_resize_surface();
        self.resize_paint_time = next_paint_estimate(self.resize_paint_time, started.elapsed());

        // The compositor shows a new rectangle sooner than a new frame. A
        // frame that grows is therefore presented first and its rectangle
        // committed once the refresh has passed: a larger frame in the old
        // rectangle is only clipped, while the new rectangle with the old
        // frame exposes an unpainted edge. A frame that shrinks goes the
        // other way round for the same reason. A swapchain tied to the
        // window cannot be presented ahead of the resize.
        let grows = width > before.width || height > before.height;
        if self.composition_surface && grows {
            self.present_retained(view)?;
            if let Some(clock) = &clock {
                clock.wait_for_commit_window();
            }
            custom_resize::set_outer(&self.window, target);
        } else {
            if let Some(clock) = &clock {
                clock.wait_for_commit_window();
            }
            custom_resize::set_outer(&self.window, target);
            self.present_retained(view)?;
        }

        // The system may adjust a rectangle (tracking limits, a monitor with
        // another scale factor). Paint what the window really got.
        let actual = self.window.inner_size();
        if actual.width != 0
            && actual.height != 0
            && (actual.width, actual.height) != (width, height)
        {
            self.render_resize_frame(actual.width, actual.height, view, fonts)?;
            self.configure_resize_surface();
            self.present_retained(view)?;
        }

        // Drop the rectangle even when the window could not reach it; the
        // next pointer move publishes a new one.
        custom_resize::finish_target(&shared, target);
        Ok(true)
    }

    #[cfg(not(windows))]
    pub(crate) fn apply_pending_resize(
        &mut self,
        _view: &mut dyn WindowView,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<bool, WindowError> {
        Ok(false)
    }

    pub(crate) fn draw(
        &mut self,
        view: &mut dyn WindowView,
        fonts: &mut CosmicTextEngine,
    ) -> Result<DrawOutcome, WindowError> {
        let physical_size = self.window.inner_size();
        if physical_size.width != 0
            && physical_size.height != 0
            && (physical_size.width != self.config.width
                || physical_size.height != self.config.height)
        {
            self.resize(physical_size.width, physical_size.height)?;
            view.resize(self.viewport(), fonts)?;
        }
        // Frame pacing:
        // - In FIFO modes with `desired_maximum_frame_latency = 1`, hardware
        //   VSync already paces frames cleanly to exact monitor VBlanks
        //   (60/120/144/240Hz) without Windows `WaitUntil` 15.6ms timer jitter
        //   or 0/2-frame beat ghosting.
        // - In Mailbox (LowLatency), input-driven frames render immediately for
        //   minimum input-to-photon latency, while animation-only ticks (no
        //   pending input since the last present) pace to the monitor refresh
        //   rate so smooth scrolling / hover transitions don't spin at 1000+ FPS.
        // - Immediate explicitly requests unthrottled presentation.
        let use_software_pacing = match self.config.present_mode {
            wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed => false,
            wgpu::PresentMode::Mailbox => self.pending_input_at.is_none(),
            wgpu::PresentMode::Immediate => false,
            _ => false,
        };
        if use_software_pacing
            && !self.surface_dirty
            && self.target_ready
            && let Some(last) = self.last_present_at
        {
            let deadline = last + self.frame_pacing;
            if Instant::now() < deadline {
                self.pacing_until = Some(deadline);
                tracing::trace!(
                    name: "frame_paced",
                    target: "meneau::window",
                    frame = self.frames_presented.saturating_add(1),
                    "frame paced"
                );
                return Ok(DrawOutcome::Skipped);
            }
        }

        let total_start = Instant::now();
        let frame_index = self.frames_presented.saturating_add(1);
        let _span = tracing::trace_span!(
            target: "meneau::window",
            "meneau.window.frame",
            frame = frame_index,
            width = self.config.width,
            height = self.config.height,
        )
        .entered();
        if self.surface_dirty {
            self.reconfigure();
            self.surface_dirty = false;
        }
        if self.target_size != (self.config.width, self.config.height) {
            self.gpu.resize(self.config.width, self.config.height)?;
            let (target, target_view) = create_retained_target(
                self.gpu.device(),
                self.config.format,
                self.config.width,
                self.config.height,
            );
            self.target = target;
            self.target_view = target_view;
            self.target_size = (self.config.width, self.config.height);
        }
        let work = meneau_core::FrameWorkScope::begin();
        match self.draw_prepared(view, fonts, total_start, frame_index) {
            Ok((draw, receipt)) => {
                if matches!(
                    receipt,
                    PresentationOutcome::Presented { .. } | PresentationOutcome::Unchanged
                ) {
                    publish_work(view, work);
                } else {
                    drop(work);
                }
                view.presentation_outcome(receipt);
                Ok(draw)
            }
            Err(err) => {
                self.target_ready = false;
                self.damage_tracker.clear();
                drop(work);
                view.presentation_outcome(PresentationOutcome::TargetInvalidated);
                Err(err)
            }
        }
    }

    fn draw_prepared(
        &mut self,
        view: &mut dyn WindowView,
        fonts: &mut CosmicTextEngine,
        total_start: Instant,
        frame_index: u64,
    ) -> Result<(DrawOutcome, PresentationOutcome), WindowError> {
        let prepare_start = Instant::now();
        view.prepare(fonts)?;
        let elapsed = prepare_start.elapsed();
        let built = view.prepared_build_time().min(elapsed);
        let prepare = elapsed - built;

        let build_start = Instant::now();
        let frame = view.frame();
        let build = built + build_start.elapsed();
        let scene_commands = frame.layers.iter().map(|layer| layer.scene.len()).sum();
        let scene_text_runs = frame.scene_text_runs();

        let automatic = frame.automatic_damage;
        let damage = frame.target_damage(self.target_ready, &self.damage_tracker);
        if damage.is_none() {
            tracing::trace!(
                name: "frame_skipped",
                target: "meneau::window",
                frame = frame_index,
                reason = "empty damage",
                "skipped frame"
            );
            drop(frame);
            if !automatic {
                self.damage_tracker.clear();
            }
            self.update_accessibility(view, false);
            return Ok((DrawOutcome::Skipped, PresentationOutcome::Unchanged));
        }

        let acquire_start = Instant::now();
        let (texture, suboptimal) = match self
            .surface
            .as_ref()
            .ok_or(WindowError::UnsupportedSurface)?
            .get_current_texture()
        {
            wgpu::CurrentSurfaceTexture::Success(texture) => (texture, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(texture) => (texture, true),
            wgpu::CurrentSurfaceTexture::Timeout => {
                tracing::trace!(
                    name: "frame_skipped",
                    target: "meneau::window",
                    frame = frame_index,
                    reason = "surface timeout",
                    "skipped frame"
                );
                return Ok((DrawOutcome::Retry, PresentationOutcome::Retry));
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                tracing::trace!(
                    name: "frame_skipped",
                    target: "meneau::window",
                    frame = frame_index,
                    reason = "surface occluded",
                    "skipped frame"
                );
                return Ok((DrawOutcome::Skipped, PresentationOutcome::Occluded));
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                tracing::trace!(
                    name: "frame_retry",
                    target: "meneau::window",
                    frame = frame_index,
                    reason = "surface outdated",
                    "retrying frame"
                );
                self.target_ready = false;
                self.damage_tracker.clear();
                self.reconfigure();
                return Ok((DrawOutcome::Retry, PresentationOutcome::TargetInvalidated));
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                tracing::error!(
                    name: "surface_validation_failed",
                    target: "meneau::window",
                    frame = frame_index,
                    "surface validation failed"
                );
                return Err(WindowError::Surface("surface validation failed".into()));
            }
        };
        let acquire = acquire_start.elapsed();

        let encode_start = Instant::now();
        let target = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut render =
            self.gpu
                .render_layers_damage(&self.target_view, &frame.layers, &damage, fonts)?;
        if !self.target_ready {
            render.repaint_reason = Some(meneau_render::RepaintReason::TargetNotReady);
        }
        self.target_ready = true;
        let actual = if render.repaint_reason.is_some() {
            meneau_core::Damage::Full
        } else {
            damage.clone().normalized(meneau_core::Rect::new(
                0.,
                0.,
                self.target_size.0 as f32,
                self.target_size.1 as f32,
            ))
        };
        self.gpu.blit_with_clear(
            &self.target_view,
            self.target_size,
            &target,
            self.blit_clear_color(),
        )?;
        let encode = encode_start.elapsed();
        drop(target);
        let layout = frame.layout;
        let paint = frame.paint;
        if automatic {
            if !damage.is_none() {
                self.damage_tracker.update(&frame);
            }
        } else {
            self.damage_tracker.clear();
        }
        drop(frame);
        self.sync_ime(view);

        self.window.pre_present_notify();
        let present_start = Instant::now();
        self.gpu.queue().present(texture);
        let present = present_start.elapsed();
        let input_to_present = self.pending_input_at.take().map(|start| start.elapsed());
        let presented_at = Instant::now();
        self.pacing_until = None;
        let since_last_frame = self
            .last_present_at
            .replace(presented_at)
            .map(|previous| presented_at.duration_since(previous));
        // Publish accessibility tree updates after presenting the swapchain
        // image so AccessKit serialization never delays frame presentation.
        self.update_accessibility(view, false);
        let total = total_start.elapsed();

        if suboptimal {
            tracing::debug!(
                name: "surface_suboptimal",
                target: "meneau::window",
                frame = frame_index,
                "surface suboptimal; reconfiguring"
            );
            self.reconfigure();
        }
        self.frames_presented = self.frames_presented.saturating_add(1);
        let stats = FrameStats {
            frame: self.frames_presented,
            width: self.config.width,
            height: self.config.height,
            input_to_present,
            since_last_frame,
            prepare,
            acquire,
            build,
            layout,
            paint,
            encode,
            present,
            total,
            scene_commands,
            update: std::mem::take(&mut self.update_time),
            gpu_encode: encode,
            scene_text_runs,
            render,
        };
        tracing::debug!(
            name: "frame_presented",
            target: "meneau::window",
            frame = stats.frame,
            update_ms = stats.update.as_secs_f64()*1000.0,
            gpu_encode_ms=stats.gpu_encode.as_secs_f64()*1000.0,
            scene_text_runs=stats.scene_text_runs,
            prepare_ms = stats.prepare.as_secs_f64() * 1000.0,
            acquire_ms = stats.acquire.as_secs_f64() * 1000.0,
            build_ms = stats.build.as_secs_f64() * 1000.0,
            layout_ms = ?stats.layout.map(|duration| duration.as_secs_f64() * 1000.0),
            paint_ms = ?stats.paint.map(|duration| duration.as_secs_f64() * 1000.0),
            encode_ms = stats.encode.as_secs_f64() * 1000.0,
            present_ms = stats.present.as_secs_f64() * 1000.0,
            total_ms = stats.total.as_secs_f64() * 1000.0,
            rects = stats.render.rects,
            glyphs = stats.render.glyphs,
            draw_calls = stats.render.draw_calls,
            damage_rects = stats.render.damage_rects,
            damage_pixels = stats.render.damage_pixels,
            atlas_uploads = stats.render.atlas_uploads,
            "presented frame"
        );
        Ok((
            DrawOutcome::Presented(stats),
            PresentationOutcome::Presented { damage: actual },
        ))
    }
}

fn publish_work(view: &mut dyn WindowView, work: meneau_core::FrameWorkScope) {
    let mut report = meneau_core::FrameReport::default();
    work.finish(&mut report);
    view.presentation_work(report);
}

// Returned by value for one frame on the stack; not stored in a collection.
#[allow(clippy::large_enum_variant)]
pub(crate) enum DrawOutcome {
    Presented(FrameStats),
    Retry,
    Skipped,
}

/// Updates the estimate of how long a resize step takes to paint.
///
/// The estimate decides how late a step may start, so it follows a slower
/// frame at once and forgets it only gradually: starting too late misses the
/// refresh, starting too early costs a little latency.
#[cfg(windows)]
pub(crate) fn next_paint_estimate(previous: Duration, measured: Duration) -> Duration {
    measured.max(previous.mul_f64(0.9))
}
