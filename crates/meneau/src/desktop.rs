//! Native host with one kernel per window and a shared application event loop.
mod controlled;
pub use controlled::EditorResponse;
mod effects;
#[cfg(feature = "render")]
mod graphics;
#[cfg(all(feature = "devtools", any(windows, unix)))]
pub mod ipc;
mod lifecycle;
pub use lifecycle::{CloseDecision, CloseRequest, CloseResponse, TrayOptions};
mod single;
mod text;
use crate::{
    kernel::*,
    render::{CpuRenderer, Image},
    text::CosmicTextEngine,
    window::{
        self, accesskit_winit as a11y,
        protocol::*,
        winit::{
            application::ApplicationHandler,
            dpi::PhysicalSize,
            event::WindowEvent as Native,
            event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
            window::{Window, WindowId},
        },
    },
};
pub use effects::{Effects, Refresh};
#[cfg(feature = "render")]
pub use graphics::{Graphics, PresentTimings};
pub use single::SingleWindow;
use std::{cell::RefCell, collections::BTreeMap, num::NonZeroU32, rc::Rc, sync::Arc};
pub use text::TextInput;

/// A host event that can wake the application with zero windows.
#[derive(Debug)]
#[non_exhaustive]
pub enum Wake {
    /// A worker completed. The originating window consumes the result.
    Effects,
    /// Accessibility callback.
    Access(a11y::Event),
    /// A deferred close callback. The host verifies its window lifetime.
    CloseResolved(CloseResponse),
    /// Notification icon.
    Tray(window::TrayEvent),
    /// Route a title-bar close request through the guard of a live native window.
    RequestClose(WindowId, bool),
    /// Application-defined background message.
    User(u64),
    /// Device invalidation, qualified by lifetime.
    #[cfg(feature = "render")]
    DeviceLost(crate::render::DeviceGeneration),
}
impl From<a11y::Event> for Wake {
    fn from(e: a11y::Event) -> Self {
        Self::Access(e)
    }
}

/// Application interface. Only the host consumes platform events and presents frames.
pub trait DesktopProgram {
    /// Optionally share a text engine with application-side layout. The host
    /// installs fonts once and borrows the engine for measurement and paint.
    /// Release application borrows before committing a frame or invoking layout.
    fn shared_fonts(&self) -> Option<Rc<RefCell<CosmicTextEngine>>> {
        None
    }
    /// Install application fonts once, before measuring or painting any window.
    fn install_fonts(&self, _fonts: &mut CosmicTextEngine) {}
    /// Configure a new hidden native window. Keep a weak reference if needed.
    fn attached(&mut self, _key: WindowKey, _window: &Arc<Window>) {}
    /// Long-lived window intent.
    fn windows(&self) -> WindowSet;
    /// Observe a confirmed native transition.
    fn observe(&mut self, event: WindowEvent);
    /// Reconcile application-owned regions whose inputs changed.
    fn project(&mut self, k: &mut Kernel) -> Result<(), ProjectionError>;
    /// Route a native event with any activation produced by the kernel.
    fn input(&mut self, _k: &mut Kernel, _event: &Native, _delivery: Option<Delivery>) {}
    /// Replace kernel semantics for a custom-drawn window. Supply a complete
    /// tree and the scale from surface units to physical pixels. Keep the
    /// provider fixed for the lifetime of the window.
    fn surface_accessibility(&self, _key: WindowKey) -> Option<(&crate::core::A11yTree, f64)> {
        None
    }
    /// Receive actions for live nodes of the custom surface, including modal filtering.
    fn surface_action(&mut self, _key: WindowKey, _action: crate::core::A11yAction) {}
    /// Assistive technology action, validated against a live mount.
    fn accessible(
        &mut self,
        _k: &mut Kernel,
        _request: &accesskit::ActionRequest,
        _delivery: Delivery,
    ) {
    }
    /// Report the initial refresh rate and observed changes after moving or resizing.
    fn monitor(&mut self, _key: WindowKey, _millihertz: Option<u32>) {}
    /// Guard a native close before it reaches observe or input. A deferred
    /// request must be resolved with CloseRequest::resolve.
    fn close_requested(&mut self, _request: CloseRequest) -> CloseDecision {
        CloseDecision::Allow
    }
    /// Optional icon owned and cleaned up by the event loop.
    fn tray(&self) -> Option<TrayOptions> {
        None
    }
    /// Report unsupported platforms and icon creation errors before the first frame.
    fn tray_error(&mut self, _error: window::TrayError) {}
    /// Startup hook for background or notification services.
    fn start(&mut self, _proxy: EventLoopProxy<Wake>) {}
    /// Whether a background service is available to reopen windows.
    fn keep_alive(&self) -> bool {
        true
    }
    /// Handle application-level wakeups. Return true to exit.
    fn wake(&mut self, _event: Wake) -> bool {
        false
    }
    /// Declare active subscriptions and drain this window's queued commands.
    fn effects(&mut self, _k: &Kernel, _effects: &mut Effects<'_, Self>)
    where
        Self: Sized,
    {
    }
    /// Request projection for a drag that changed application state.
    /// Hover and direct paint patches need no projection.
    fn project_after_motion(&self, _k: &Kernel) -> bool {
        false
    }
    /// Paint custom overlays on pointer motion even when neither the kernel
    /// nor the application requested an update. Defaults to true for custom canvases.
    fn redraw_after_motion(&self, _k: &Kernel) -> bool {
        true
    }
    /// Whether a change originating elsewhere affects this window.
    fn needs_update(&self, _k: &Kernel) -> bool {
        true
    }
    /// Drain one-shot platform commands.
    fn commands(&mut self) -> Vec<WindowCommand> {
        vec![]
    }
    /// Inspect the acknowledged frame and its tree without changing the next frame.
    fn inspect(&mut self, _kernel: &Kernel, _trace: &FrameTraceRecord) {}
    /// Allow the host to terminate once an automated run has completed.
    fn presented(&mut self, _trace: &FrameTraceRecord) -> bool {
        false
    }
    /// Request a paint-only redraw after a confirmed frame.
    fn animate(&mut self, _k: &mut Kernel) -> bool {
        false
    }
    /// Optional device shared by all application windows. A program can
    /// install a new generation in `wake` after initializing it off-thread.
    /// Returning None uses the software presenter.
    #[cfg(feature = "render")]
    fn graphics(&self) -> Option<&Graphics> {
        None
    }
    /// True during a temporary software presentation while a device opens.
    /// Avoid retaining full-size CPU render targets between these frames.
    #[cfg(feature = "render")]
    fn graphics_pending(&self) -> bool {
        false
    }
    /// Recreate a lost shared device after all surfaces have been discarded.
    #[cfg(feature = "render")]
    fn recover(&mut self) -> Result<(), String> {
        Err("device lost".into())
    }
    /// Encode plugin targets and append application overlays in logical coordinates.
    #[cfg(feature = "render")]
    fn compose(
        &mut self,
        _k: &Kernel,
        _gpu: &mut crate::render::GpuRenderer,
        _scene: &mut crate::core::Scene,
        _scale: f32,
    ) -> Result<(), String> {
        Ok(())
    }
    /// Compose the committed frame, optionally interleaving retained primitives
    /// with a custom canvas using `Kernel::compose`. Called before `overlay`.
    fn compose_scene(&self, k: &Kernel) -> crate::core::Scene {
        k.scene()
    }
    /// Append application artwork in logical coordinates before DPI scaling.
    /// This hook runs on both standard presenters.
    fn overlay(&self, _k: &Kernel, _scene: &mut crate::core::Scene) {}
    /// Optional custom renderer. A returned image must match the physical client dimensions.
    fn render(
        &mut self,
        _k: &Kernel,
        _size: (u32, u32),
        _scale: f32,
    ) -> Option<Result<Image, String>> {
        None
    }
}
struct Surface {
    #[cfg(feature = "render")]
    gpu: Option<graphics::Target>,
    #[cfg(feature = "render")]
    present_start: Option<std::time::Instant>,
    #[cfg(feature = "render")]
    retry_at: Option<std::time::Instant>,
    adapter: a11y::Adapter,
    hidden: bool,
    pending_close: lifecycle::PendingClose,
    accessibility_active: bool,
    buffer: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    window: Arc<Window>,
    kernel: Kernel,
    pointer: window::pointer::PointerAdapter,
    renderer: Option<(u32, u32, CpuRenderer)>,
    project: bool,
    next_transition: Option<std::time::Duration>,
    animate: bool,
    shift: bool,
    refresh_millihertz: Option<u32>,
}
impl Surface {
    fn report_monitor(&mut self, app: &mut impl DesktopProgram, key: WindowKey, initial: bool) {
        let current = self
            .window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz());
        if initial || current != self.refresh_millihertz {
            self.refresh_millihertz = current;
            app.monitor(key, current);
        }
    }

    fn create(
        el: &ActiveEventLoop,
        proxy: EventLoopProxy<Wake>,
        key: WindowKey,
        d: WindowDesc,
        fonts: Rc<RefCell<CosmicTextEngine>>,
    ) -> Result<Self, String> {
        let w = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title(d.title)
                    .with_visible(false)
                    .with_resizable(d.resizable)
                    .with_inner_size(PhysicalSize::new(d.initial_size.0, d.initial_size.1)),
            )
            .map_err(|e| e.to_string())?,
        );
        #[cfg(windows)]
        window::set_erase_background(&w, [28, 32, 42]).map_err(|e| e.to_string())?;
        let adapter = a11y::Adapter::with_event_loop_proxy(el, &w, proxy);
        let size = w.inner_size().to_logical::<f32>(w.scale_factor());
        let kernel =
            Kernel::with_text_measure(key, Size::new(size.width, size.height), move |run| {
                measure_text(&mut fonts.borrow_mut(), run)
            });
        w.set_ime_allowed(true);
        Ok(Self {
            #[cfg(feature = "render")]
            gpu: None,
            #[cfg(feature = "render")]
            present_start: None,
            #[cfg(feature = "render")]
            retry_at: None,
            window: w,
            adapter,
            hidden: false,
            pending_close: Default::default(),
            accessibility_active: false,
            buffer: None,
            kernel,
            pointer: Default::default(),
            renderer: None,
            project: true,
            next_transition: None,
            animate: false,
            shift: false,
            refresh_millihertz: None,
        })
    }
    fn present(
        &mut self,
        app: &mut impl DesktopProgram,
        fonts: &RefCell<CosmicTextEngine>,
        _clock: effects::Clock,
    ) -> Result<bool, String> {
        #[cfg(feature = "render")]
        {
            if self
                .retry_at
                .is_some_and(|due| std::time::Instant::now() < due)
            {
                return Ok(false);
            }
            self.retry_at = None;
            self.present_start = app.graphics().and_then(Graphics::timing_start);
        }
        let (w, h) = self.window.inner_size().into();
        let (Some(width), Some(height)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else {
            return Ok(false);
        };
        #[cfg(all(windows, feature = "render"))]
        if let Some(t) = &mut self.gpu {
            // More input while waiting only updates the model. Keep project
            // set until the latest state can be displayed.
            if !t.ready() {
                return Ok(false);
            }
            t.begin_acquire(&self.window, (w, h));
        }
        let scale = self.window.scale_factor() as f32;
        self.kernel
            .resize(Size::new(w as f32 / scale, h as f32 / scale));
        if self.project {
            app.project(&mut self.kernel)
                .map_err(|e| format!("{e:?}"))?;
            self.project = false;
        }
        if self.kernel.take_ime_reset() {
            window::cancel_ime(&self.window);
        }
        // Yield before a frame token or an accessibility delta is consumed.
        // The worker requests a redraw when DXGI releases the back buffer.
        #[cfg(all(windows, feature = "render"))]
        if self.gpu.as_ref().is_some_and(|t| !t.ready()) {
            return Ok(false);
        }
        let Some(frame) = self.kernel.prepare_frame() else {
            return Ok(false);
        };
        #[cfg(feature = "render")]
        let mut frame = frame;
        if let Some(c) = self
            .kernel
            .focus()
            .and_then(|id| self.kernel.caret_rect(id))
        {
            use crate::window::winit::dpi::{LogicalPosition, LogicalSize};
            self.window.set_ime_cursor_area(
                LogicalPosition::new(c.x, c.y),
                LogicalSize::new(c.width, c.height),
            );
        }
        // Activation is dispatched asynchronously. Never initialize an adapter with a delta.
        if self.accessibility_active {
            self.adapter.update_if_active(|| {
                let Some((tree, scale)) = app.surface_accessibility(self.kernel.window()) else {
                    return frame.accessibility;
                };
                window::accessibility::surface_update(tree, scale)
            });
        }
        let result = (|| {
            #[cfg(feature = "render")]
            if app.graphics().is_some() {
                // A program may start in software while a device opens. Release
                // the CPU backing store before allocating the swapchain.
                self.buffer = None;
                self.renderer = None;
                return graphics::Target::present(
                    self,
                    &mut frame.trace,
                    _clock,
                    app,
                    &mut fonts.borrow_mut(),
                    (w, h),
                    scale,
                );
            }
            let image = if let Some(custom) = app.render(&self.kernel, (w, h), scale) {
                custom?
            } else {
                let mut scene = app.compose_scene(&self.kernel);
                app.overlay(&self.kernel, &mut scene);
                let scene = scene.into_scaled(scale);
                let vello =
                    u16::try_from(w)
                        .ok()
                        .zip(u16::try_from(h).ok())
                        .map(|(width, height)| {
                            crate::render::retained_image(
                                &scene,
                                width,
                                height,
                                &mut fonts.borrow_mut(),
                            )
                        });
                match vello {
                    Some(Ok(image)) => image,
                    Some(Err(crate::render::ReferenceError::Scene)) => {
                        return Err("malformed scene".into());
                    }
                    _ => {
                        if self
                            .renderer
                            .as_ref()
                            .is_none_or(|(x, y, _)| (*x, *y) != (w, h))
                        {
                            self.renderer =
                                Some((w, h, CpuRenderer::new(w, h).map_err(|e| e.to_string())?))
                        }
                        let renderer = &mut self.renderer.as_mut().ok_or("no CPU renderer")?.2;
                        renderer
                            .render(&scene, &mut *fonts.borrow_mut())
                            .map_err(|e| e.to_string())?
                    }
                }
            };
            #[cfg(feature = "render")]
            if app.graphics_pending() {
                self.renderer = None;
            }
            if (image.width(), image.height()) != (w, h) {
                return Err("surface size mismatch".to_owned());
            }
            if self.buffer.is_none() {
                let context =
                    softbuffer::Context::new(self.window.clone()).map_err(|e| e.to_string())?;
                self.buffer = Some(
                    softbuffer::Surface::new(&context, self.window.clone())
                        .map_err(|e| e.to_string())?,
                );
            }
            let surface = self.buffer.as_mut().expect("initialized software surface");
            surface.resize(width, height).map_err(|e| e.to_string())?;
            let mut buffer = surface.buffer_mut().map_err(|e| e.to_string())?;
            for (dst, [r, g, b, _]) in buffer.iter_mut().zip(image.pixels().as_chunks::<4>().0) {
                *dst = u32::from_be_bytes([0, *r, *g, *b]);
            }
            self.window.pre_present_notify();
            buffer.present().map(|_| true).map_err(|e| e.to_string())
        })();
        if matches!(result, Ok(false)) {
            self.kernel.retry_frame(frame.token);
            #[cfg(feature = "render")]
            if self.retry_at.is_some() {
                return Ok(false);
            }
            self.window.request_redraw();
            return Ok(false);
        }
        if let Err(error) = result {
            self.kernel.retry_frame(frame.token);
            return Err(error);
        }
        self.kernel.acknowledge_frame(frame.token);
        if !self.hidden && self.window.is_visible() != Some(true) {
            self.window.set_visible(true);
        }
        app.inspect(&self.kernel, &frame.trace);
        let exit = app.presented(&frame.trace);
        self.animate = !self.hidden && !exit && app.animate(&mut self.kernel);
        Ok(exit)
    }
}
struct Host<P> {
    #[cfg(feature = "render")]
    generation: Option<crate::render::DeviceGeneration>,
    tray: Option<lifecycle::ManagedTray>,
    quitting: bool,
    app: P,
    proxy: EventLoopProxy<Wake>,
    clock: effects::Clock,
    effects: BTreeMap<WindowKey, effects::State<P>>,
    registry: WindowRegistry,
    surfaces: BTreeMap<WindowKey, Surface>,
    fonts: Rc<RefCell<CosmicTextEngine>>,
    error: Option<String>,
}
impl<P: DesktopProgram> Host<P> {
    fn reconcile(&mut self, el: &ActiveEventLoop) {
        // AppKit synchronously destroys windows while the event loop exits.
        // Their final notifications must not recreate the application windows.
        if el.exiting() {
            return;
        }
        #[cfg(feature = "render")]
        {
            let graphics = self.app.graphics();
            let generation = graphics.map(|g| g.generation);
            if self.generation != generation {
                self.generation = generation;
                if let Some(g) = graphics {
                    g.listen(self.proxy.clone());
                }
                for s in self.surfaces.values_mut() {
                    s.gpu = None;
                    s.retry_at = None;
                    s.project = true;
                }
            }
        }
        for change in self.registry.changes(&self.app.windows()) {
            let event = match change {
                WindowChange::Create(key, d) => {
                    match Surface::create(el, self.proxy.clone(), key, d, self.fonts.clone()) {
                        Ok(mut s) => {
                            self.app.attached(key, &s.window);
                            s.kernel.set_clock(self.clock);
                            let e = WindowEvent::Created(
                                key,
                                s.window.inner_size().into(),
                                s.window.scale_factor(),
                            );
                            s.report_monitor(&mut self.app, key, true);
                            self.surfaces.insert(key, s);
                            e
                        }
                        Err(e) => {
                            if self.surfaces.is_empty() {
                                self.error = Some(e.clone());
                                el.exit()
                            }
                            WindowEvent::CreationFailed(key, e)
                        }
                    }
                }
                WindowChange::Update(key, d) => {
                    if let Some(s) = self.surfaces.get(&key) {
                        s.window.set_title(&d.title);
                        s.window.set_resizable(d.resizable)
                    }
                    continue;
                }
                WindowChange::Destroy(key) => {
                    self.effects.remove(&key);
                    self.surfaces.remove(&key);
                    WindowEvent::Destroyed(key)
                }
                _ => continue,
            };
            if self.registry.observe(&event) {
                self.app.observe(event)
            }
        }
        for cmd in self.app.commands() {
            let receipt = cmd.execute(self.surfaces.get(&cmd.1).map(|s| s.window.as_ref()));
            self.app.observe(receipt);
        }
        if self.registry.should_exit()
            || (self.surfaces.is_empty() && (self.quitting || !self.app.keep_alive()))
        {
            el.exit()
        }
        for s in self.surfaces.values_mut() {
            if s.kernel.root().is_some() && !s.project && !self.app.needs_update(&s.kernel) {
                continue;
            }
            s.project = true;
            // A hidden native surface may never receive an initial expose event.
            if s.kernel.root().is_none() {
                match s.present(&mut self.app, &self.fonts, self.clock) {
                    Ok(true) => el.exit(),
                    Ok(false) => {}
                    Err(error) => {
                        self.error = Some(error);
                        el.exit();
                        return;
                    }
                }
            } else {
                s.window.request_redraw();
            }
        }
    }
}
impl<P: DesktopProgram> ApplicationHandler<Wake> for Host<P> {
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        use window::winit::event_loop::ControlFlow;
        // WM_PAINT can repeatedly select the same topmost window. Give all
        // animated surfaces one submission opportunity before polling again.
        if el.exiting() {
            return;
        }
        let mut active = false;
        let mut deadline = None;
        let mut reconcile = false;
        for (&key, s) in &mut self.surfaces {
            if s.kernel.has_transitions() && !s.animate {
                let now = self.clock.elapsed();
                let tick = s
                    .next_transition
                    .get_or_insert(now + std::time::Duration::from_millis(8));
                if now >= *tick {
                    s.window.request_redraw();
                    s.next_transition = None;
                } else {
                    deadline = deadline.into_iter().chain(self.clock.deadline(*tick)).min();
                }
            } else {
                s.next_transition = None;
            }
            let state = self.effects.entry(key).or_default();
            self.app.effects(
                &s.kernel,
                &mut Effects {
                    clock: &self.clock,
                    state,
                    window: &s.window,
                    proxy: &self.proxy,
                    kernel: &s.kernel,
                },
            );
            let (update, due, check_again) = state.poll(&self.clock, &mut self.app, &mut s.kernel);
            // An idle callback can enqueue more work without requesting a redraw.
            active |= check_again;
            deadline = deadline.into_iter().chain(due).min();
            if update != Refresh::Idle {
                reconcile |= update == Refresh::Windows;
                s.project |= update >= Refresh::Project;
                s.window.request_redraw();
            }
            if std::mem::take(&mut s.animate) {
                match s.present(&mut self.app, &self.fonts, self.clock) {
                    Ok(true) => {
                        el.exit();
                        return;
                    }
                    Ok(false) => active |= s.animate,
                    Err(e) => {
                        self.error = Some(e);
                        el.exit();
                        return;
                    }
                }
            }
            #[cfg(feature = "render")]
            if let Some(due) = s.retry_at {
                if std::time::Instant::now() >= due {
                    s.retry_at = None;
                    s.window.request_redraw();
                } else {
                    deadline = deadline.into_iter().chain(Some(due)).min();
                }
            }
        }
        if reconcile {
            self.reconcile(el);
        }
        el.set_control_flow(if active {
            ControlFlow::Poll
        } else if let Some(due) = deadline {
            ControlFlow::WaitUntil(due)
        } else {
            ControlFlow::Wait
        });
    }
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.reconcile(el)
    }
    fn user_event(&mut self, el: &ActiveEventLoop, event: Wake) {
        match event {
            Wake::Effects => return,
            Wake::RequestClose(id, quit) => {
                if let Some((&key, _)) = self.surfaces.iter().find(|(_, s)| s.window.id() == id) {
                    self.propose_close(key, quit);
                }
            }
            Wake::CloseResolved(response) => self.resolved(response),
            Wake::Tray(event) if self.tray.is_some() => {
                let managed = self.tray.as_ref().is_some_and(|t| t.handles(event));
                self.tray_event(event);
                if !managed && self.app.wake(Wake::Tray(event)) {
                    el.exit();
                    return;
                }
            }
            #[cfg(feature = "render")]
            Wake::DeviceLost(generation) => {
                if self
                    .app
                    .graphics()
                    .is_none_or(|g| g.generation != generation)
                {
                    return;
                }
                for s in self.surfaces.values_mut() {
                    s.gpu = None;
                    s.retry_at = None;
                    s.project = true;
                }
                if let Err(error) = self.app.recover() {
                    self.error = Some(error);
                    el.exit();
                    return;
                }
                self.generation = None;
            }
            Wake::Access(e) => {
                let Some(s) = self
                    .surfaces
                    .values_mut()
                    .find(|s| s.window.id() == e.window_id)
                else {
                    return;
                };
                match e.window_event {
                    a11y::WindowEvent::InitialTreeRequested => {
                        s.accessibility_active = true;
                        s.kernel.request_accessibility_snapshot();
                        s.window.request_redraw();
                        return;
                    }
                    a11y::WindowEvent::ActionRequested(r) => {
                        let key = s.kernel.window();
                        if let Some((tree, _)) = self.app.surface_accessibility(key) {
                            if let Some(a) = window::accessibility::convert_accessibility_action(&r)
                                && tree.find(a.target).is_some_and(|n| !n.disabled)
                            {
                                s.project = true;
                                self.app.surface_action(key, a);
                            }
                        } else if let Some(d) = s.kernel.accessibility_action(&r) {
                            s.project = true;
                            self.app.accessible(&mut s.kernel, &r, d)
                        }
                    }
                    a11y::WindowEvent::AccessibilityDeactivated => {
                        s.accessibility_active = false;
                        return;
                    }
                }
            }
            e => {
                if self.app.wake(e) {
                    el.exit();
                    return;
                }
            }
        }
        self.reconcile(el)
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: Native) {
        let Some((&key, s)) = self.surfaces.iter_mut().find(|(_, s)| s.window.id() == id) else {
            return;
        };
        s.adapter.process_event(&s.window, &event);
        if matches!(event, Native::CloseRequested) {
            if self.propose_close(key, false)
                && let Some(s) = self.surfaces.get_mut(&key)
            {
                self.app.input(&mut s.kernel, &event, None);
            }
            self.reconcile(el);
            return;
        }
        if matches!(event, Native::Destroyed) {
            self.effects.remove(&key);
            self.surfaces.remove(&key);
            let destroyed = WindowEvent::Destroyed(key);
            if self.registry.observe(&destroyed) {
                self.app.observe(destroyed);
            }
            self.reconcile(el);
            return;
        }
        if matches!(
            event,
            Native::Moved(_) | Native::Resized(_) | Native::ScaleFactorChanged { .. }
        ) {
            s.report_monitor(&mut self.app, key, false);
        }
        let mut delivery = s
            .pointer
            .convert(&event, s.window.scale_factor())
            .and_then(|e| s.kernel.pointer(&e));
        if let Native::ModifiersChanged(m) = &event {
            s.shift = m.state().shift_key();
        }
        if let Native::KeyboardInput { event: key, .. } = &event
            && key.state.is_pressed()
        {
            use crate::core::InputKey;
            use window::winit::keyboard::{Key, NamedKey};
            let mapped = match key.logical_key {
                Key::Named(NamedKey::ArrowUp) => Some(InputKey::ArrowUp),
                Key::Named(NamedKey::ArrowDown) => Some(InputKey::ArrowDown),
                Key::Named(NamedKey::ArrowLeft) => Some(InputKey::ArrowLeft),
                Key::Named(NamedKey::ArrowRight) => Some(InputKey::ArrowRight),
                Key::Named(NamedKey::Home) => Some(InputKey::Home),
                Key::Named(NamedKey::End) => Some(InputKey::End),
                Key::Named(NamedKey::PageUp) => Some(InputKey::PageUp),
                Key::Named(NamedKey::PageDown) => Some(InputKey::PageDown),
                Key::Named(NamedKey::Tab) => Some(InputKey::Tab),
                Key::Named(NamedKey::Enter) => Some(InputKey::Enter),
                Key::Named(NamedKey::Space) => Some(InputKey::Space),
                Key::Named(NamedKey::Escape) => Some(InputKey::Escape),
                Key::Named(NamedKey::F10) if s.shift => Some(InputKey::Function(10)),
                Key::Named(NamedKey::ContextMenu) => {
                    delivery = s.kernel.context_key();
                    None
                }
                _ => None,
            };
            if let Some(input) = mapped {
                delivery = s.kernel.key(&input, s.shift);
            }
        }
        match &event {
            Native::RedrawRequested if s.animate => return,
            Native::RedrawRequested => {
                match s.present(&mut self.app, &self.fonts, self.clock) {
                    Ok(true) => el.exit(),
                    Ok(false) => {}
                    Err(e) => {
                        self.error = Some(e);
                        el.exit()
                    }
                }
                return;
            }
            Native::Focused(f) => {
                if !f {
                    delivery = s.kernel.dismiss_popup();
                    s.kernel.blur()
                }
                self.app.observe(WindowEvent::FocusChanged(key, *f))
            }
            Native::Resized(size) => self.app.observe(WindowEvent::Resized(key, (*size).into())),
            Native::ScaleFactorChanged { scale_factor, .. } => self
                .app
                .observe(WindowEvent::ScaleFactorChanged(key, *scale_factor)),
            Native::Moved(_)
            | Native::HoveredFile(_)
            | Native::HoveredFileCancelled
            | Native::Touch(_)
            | Native::CursorMoved { .. }
            | Native::CursorLeft { .. }
            | Native::MouseInput { .. }
            | Native::MouseWheel { .. }
            | Native::KeyboardInput { .. }
            | Native::DroppedFile(_)
            | Native::Ime(_)
            | Native::ModifiersChanged(_) => {}
            _ => return,
        }
        let range_change = delivery.as_ref().is_some_and(|d| d.value.is_some());
        self.app.input(&mut s.kernel, &event, delivery);
        if matches!(
            event,
            Native::CursorMoved { .. } | Native::CursorLeft { .. }
        ) {
            s.project |= range_change || self.app.project_after_motion(&s.kernel);
            if s.project
                || s.kernel.has_pending_changes()
                || self.app.redraw_after_motion(&s.kernel)
            {
                s.window.request_redraw()
            }
        } else {
            s.project = true;
            self.reconcile(el)
        }
    }
}
/// Run until the application lifecycle policy or program requests shutdown.
pub fn run(mut app: impl DesktopProgram, policy: AppExitPolicy) -> Result<(), String> {
    let event_loop = EventLoop::<Wake>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let proxy = event_loop.create_proxy();
    app.start(proxy.clone());
    let fonts = app
        .shared_fonts()
        .unwrap_or_else(|| Rc::new(RefCell::new(CosmicTextEngine::new())));
    app.install_fonts(&mut fonts.borrow_mut());
    let mut host = Host {
        #[cfg(feature = "render")]
        generation: None,
        quitting: false,
        tray: lifecycle::ManagedTray::start(&mut app, proxy.clone()),
        app,
        proxy,
        clock: effects::Clock::new(std::time::Instant::now),
        effects: BTreeMap::new(),
        registry: WindowRegistry::new(policy),
        surfaces: BTreeMap::new(),
        fonts,
        error: None,
    };
    event_loop.run_app(&mut host).map_err(|e| e.to_string())?;
    host.error.map_or(Ok(()), Err)
}
