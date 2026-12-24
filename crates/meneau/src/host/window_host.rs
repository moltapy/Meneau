//! Unified [`crate::Application`] and [`WindowHost`] bridging `meneau-window` with
//! `meneau-ui::runtime`.
//!
//! [`WindowHost`] owns [`AppContext`], [`WindowContext`], and the root
//! [`AnyView`]. It converts physical platform coordinates into logical
//! [`Pixels`](meneau_core::Pixels) at the input boundary and scales the
//! resulting logical [`Scene`](meneau_core::Scene) into physical framebuffer pixels before handing
//! it to the renderer, keeping DPI scaling, hit testing, focus, and in-scene
//! text layout managed in one place.

use super::{
    BackgroundPolicy, DesktopSession, DeviceRecoveryEvent, FrameObservation, WindowGeometryEvent,
    WindowId, flush_desktop_commands,
};
use crate::frame_pipeline::FramePipeline;
use meneau_ui::runtime::WindowScope;
use meneau_window::{DeviceLostReason, FrameStats, PresentationOutcome};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use meneau_core::{CursorIcon, InputEvent, Rect, Size, SystemColorScheme};
use meneau_text::{CosmicTextEngine, TextError};
use meneau_theme::{Theme, ThemeMode};
use meneau_ui::runtime::{AnyView, AppContext, ImeUpdate, WindowContext};

use meneau_window::{Frame, ImeEvent, RedrawHandle, Viewport, WindowView};

/// Standard [`WindowView`] adapter hosting an [`AppContext`], [`WindowContext`],
/// and composable [`AnyView`] root.
pub struct WindowHost {
    session: Rc<RefCell<DesktopSession>>,
    id: WindowId,
    scope: WindowScope,
    position: Option<meneau_core::DesktopPoint>,
    window_cx: WindowContext,
    root: AnyView,
    follow_system_theme: bool,
    os_scale_factor: f32,
    ui_scale: f32,
    scale_factor: f32,
    physical_size: (u32, u32),
    pipeline: FramePipeline,
    #[cfg(feature = "automation")]
    automation: Option<crate::automation::DesktopAutomation>,
    #[cfg(feature = "devtools")]
    inspector: super::LiveInspector,
    redraw: Option<RedrawHandle>,
    build_time: Duration,
    local_redraw: bool,
}

impl WindowHost {
    /// Minimum supported user UI zoom factor.
    pub const MIN_UI_SCALE: f32 = 0.75;
    /// Maximum supported user UI zoom factor.
    pub const MAX_UI_SCALE: f32 = 2.5;

    /// Creates a host from an existing [`AppContext`], [`WindowContext`], and
    /// root [`AnyView`].
    pub fn new(
        app_cx: AppContext,
        window_cx: WindowContext,
        root: AnyView,
        follow_system_theme: bool,
    ) -> Self {
        let mut session = DesktopSession::new(app_cx, Default::default(), None);
        let id = WindowId {
            raw: super::next_id(),
            generation: 1,
        };
        let scope = session.core.open(id);
        Self::shared_with_policy(
            Rc::new(RefCell::new(session)),
            id,
            scope,
            window_cx,
            root,
            follow_system_theme,
            BackgroundPolicy::Fixed,
        )
    }

    #[cfg(any(test, feature = "ui-testing"))]
    pub(super) fn shared(
        session: Rc<RefCell<DesktopSession>>,
        id: WindowId,
        scope: WindowScope,
        window_cx: WindowContext,
        root: AnyView,
        follow_system_theme: bool,
    ) -> Self {
        Self::shared_with_policy(
            session,
            id,
            scope,
            window_cx,
            root,
            follow_system_theme,
            BackgroundPolicy::Fixed,
        )
    }

    pub(super) fn shared_with_policy(
        session: Rc<RefCell<DesktopSession>>,
        id: WindowId,
        scope: WindowScope,
        mut window_cx: WindowContext,
        root: AnyView,
        follow_system_theme: bool,
        background_policy: BackgroundPolicy,
    ) -> Self {
        window_cx.bind_scope(scope);
        {
            let mut guard = session.borrow_mut();
            guard.core.app.attach_desktop_window(scope);
            guard.windows.insert(
                id,
                super::HostedWindow {
                    scope,
                    redraw: None,
                    background_policy,
                },
            );
        }
        let os_scale_factor = window_cx.scale_factor().max(0.01);
        let ui_scale = 1.0;
        let scale_factor = os_scale_factor * ui_scale;
        #[cfg(feature = "devtools")]
        let inspector = super::LiveInspector::new(session.borrow().hooks.shortcut);
        #[cfg(feature = "automation")]
        let automation = session.borrow_mut().hooks.automation.take();
        Self {
            #[cfg(feature = "automation")]
            automation,
            session,
            id,
            scope,
            position: None,
            window_cx,
            root,
            follow_system_theme,
            os_scale_factor,
            ui_scale,
            scale_factor,
            physical_size: (0, 0),
            pipeline: FramePipeline::default(),
            #[cfg(feature = "devtools")]
            inspector,
            redraw: None,
            build_time: Duration::ZERO,
            local_redraw: true,
        }
    }

    /// Mount another desktop adapter sharing this test window's app and scheduler.
    #[cfg(feature = "ui-testing")]
    pub fn sibling(&self, window: WindowContext, root: AnyView) -> Self {
        let id = WindowId {
            raw: super::next_id(),
            generation: 1,
        };
        let scope = self.session.borrow_mut().core.open(id);
        Self::shared(self.session.clone(), id, scope, window, root, false)
    }
    /// Run a test update between desktop callbacks.
    #[cfg(feature = "ui-testing")]
    pub fn update_app<T>(&self, f: impl FnOnce(&mut AppContext) -> T) -> T {
        f(&mut self.session.borrow_mut().core.app)
    }

    /// Business work from the last preparation in physical pixels.
    pub fn last_frame_report(&self) -> Option<&meneau_core::FrameReport> {
        self.pipeline.prepared.then_some(&self.pipeline.report)
    }

    /// Recent frames from this window, independent of overlay visibility.
    #[cfg(feature = "devtools")]
    pub fn inspector_history(&self) -> &crate::InspectorHistory {
        self.window_cx.inspector_history()
    }

    /// Whether the live inspector layer is enabled.
    #[cfg(feature = "devtools")]
    pub fn inspector_visible(&self) -> bool {
        self.inspector.visible
    }

    /// Override the inspector shortcut for this window, or pass None for passthrough.
    #[cfg(feature = "devtools")]
    pub fn set_inspector_shortcut(&mut self, shortcut: Option<meneau_ui::KeyChord>) {
        self.inspector.shortcut = shortcut;
    }

    /// Returns the active user UI zoom multiplier (`1.0` = 100%, `1.5` = 150%).
    pub const fn ui_scale(&self) -> f32 {
        self.ui_scale
    }

    /// Updates the user UI zoom multiplier (`0.75..=2.5`) live without recreating the window.
    ///
    /// Effective rendering scale is `os_scale_factor * ui_scale`, keeping all vector shapes,
    /// fonts, hit-testing, and IME coordinates razor-sharp at native physical DPI.
    pub fn set_ui_scale(&mut self, ui_scale: f32) {
        let clamped = if ui_scale.is_finite() {
            ui_scale.clamp(Self::MIN_UI_SCALE, Self::MAX_UI_SCALE)
        } else {
            1.0
        };
        if (self.ui_scale - clamped).abs() <= 1e-4 {
            return;
        }
        self.ui_scale = clamped;
        self.scale_factor = self.os_scale_factor * self.ui_scale;
        let (pw, ph) = self.physical_size;
        if pw > 0 && ph > 0 {
            let logical = Size::new(pw as f32 / self.scale_factor, ph as f32 / self.scale_factor);
            self.window_cx.set_viewport(logical, self.scale_factor);
        }
        self.local_redraw = true;
        if let Some(handle) = self.redraw.as_ref() {
            handle.request_redraw();
        }
    }
}

#[cfg(test)]
pub(crate) fn scale_input_to_logical(event: InputEvent, scale: f32) -> InputEvent {
    meneau_core::WindowInput::from_platform(event).into_logical(scale, 1.)
}

impl Drop for WindowHost {
    fn drop(&mut self) {
        let mut session = self.session.borrow_mut();
        session.core.close(self.id, self.scope, &mut self.window_cx);
        session.windows.remove(&self.id);
        session.hidden.remove(&self.id);
        session.bind();
    }
}
impl WindowHost {
    fn geometry(&self, viewport: Viewport) {
        let session = &mut *self.session.borrow_mut();
        if let Some(f) = &mut session.hooks.geometry {
            f(
                WindowGeometryEvent {
                    window: self.id,
                    viewport,
                    position: self.position,
                },
                &mut session.core.app,
            );
        }
    }
}
/// Window-scoped controls for the foreground update hook.
pub struct WindowUpdate<'a>(&'a mut WindowHost);

impl WindowUpdate<'_> {
    /// Identifies the current window.
    pub fn id(&self) -> WindowId {
        self.0.id
    }
    /// Whether this window is displaying the live inspector.
    #[cfg(feature = "devtools")]
    pub fn inspector_visible(&self) -> bool {
        self.0.inspector_visible()
    }

    /// Native window controls, available once opened.
    pub fn handle(&self) -> Option<&RedrawHandle> {
        self.0.redraw.as_ref()
    }
    /// Changes logical zoom, including input and accessibility coordinates.
    pub fn set_ui_scale(&mut self, zoom: f32) {
        self.0.set_ui_scale(zoom);
    }
    /// Transfers keyboard focus before the next input batch and returns the
    /// previous owner. An existing modal scope still restricts the new target.
    pub fn focus(
        &mut self,
        id: meneau_ui::runtime::FocusId,
    ) -> Option<meneau_ui::runtime::FocusId> {
        let previous = self.0.window_cx.focused();
        self.0.window_cx.focus(id);
        if self.0.window_cx.focused() != previous {
            self.0.local_redraw = true;
        }
        previous
    }
    /// Routes physical synthetic input through the same logical conversion as native input.
    pub fn dispatch(&mut self, event: meneau_core::WindowInput) {
        if self.0.dispatch(event) {
            self.0.local_redraw = true;
        }
    }
}

impl WindowHost {
    #[cfg(feature = "devtools")]
    fn route_inspector(&mut self, event: &InputEvent) -> bool {
        let consumed = self
            .inspector
            .consume(event, self.window_cx.inspector_history());
        if consumed && self.inspector.dirty {
            self.window_cx.browsing_inspector();
            if let Some(handle) = &self.redraw {
                handle.request_redraw();
            }
        }
        consumed
    }

    fn dispatch(&mut self, event: meneau_core::WindowInput) -> bool {
        let logical = event.into_logical(self.os_scale_factor, self.ui_scale);
        #[cfg(feature = "devtools")]
        if self.route_inspector(&logical) {
            return false;
        }
        let changed = self
            .window_cx
            .dispatch_input(logical, &mut self.session.borrow_mut().core.app);
        flush_desktop_commands(&self.session);
        changed
    }
}

impl WindowView for WindowHost {
    #[cfg(feature = "asset-reload")]
    fn shader_device(&mut self, device: Option<meneau_render::ShaderDevice>) {
        let session = &mut *self.session.borrow_mut();
        if let Some(f) = &mut session.hooks.shader {
            f((self.id, device), &mut session.core.app);
        }
    }
    fn update(&mut self, now: Instant) -> Option<Instant> {
        let (deadline, hook) = {
            let mut session = self.session.borrow_mut();
            let deadline = if session.windows.keys().next() == Some(&self.id) {
                session.update(now)
            } else {
                None
            };
            (deadline, session.hooks.window_update.take())
        };
        if let Some(mut hook) = hook {
            hook(&mut WindowUpdate(self));
            self.session.borrow_mut().hooks.window_update = Some(hook);
        }
        flush_desktop_commands(&self.session);
        #[cfg(feature = "automation")]
        if let Some(bridge) = &mut self.automation {
            if self.pipeline.prepared
                && bridge.poll(
                    &mut self.window_cx,
                    &mut self.session.borrow_mut().core.app,
                    &self.pipeline.report,
                )
            {
                self.local_redraw = true;
            }
            return deadline
                .into_iter()
                .chain(now.checked_add(Duration::from_millis(16)))
                .min();
        }
        deadline
    }
    fn needs_redraw(&self) -> bool {
        #[cfg(feature = "devtools")]
        if self.inspector.dirty {
            return true;
        }
        self.local_redraw
            || self
                .session
                .borrow()
                .core
                .app
                .window_needs_redraw(self.scope)
    }
    fn init_fonts(&mut self, fonts: &mut CosmicTextEngine) {
        if let Some(f) = self.session.borrow_mut().hooks.fonts.take() {
            f(fonts);
        }
    }
    fn on_close_requested(&mut self) -> bool {
        self.session.borrow().core.handle.request_close(self.id);
        false
    }
    fn on_quit_requested(&mut self) -> bool {
        self.session.borrow().core.handle.quit();
        false
    }
    fn moved(&mut self, position: meneau_core::DesktopPoint) {
        self.position = Some(position);
        self.geometry(Viewport {
            width: self.physical_size.0,
            height: self.physical_size.1,
            scale_factor: self.os_scale_factor.into(),
        });
    }
    fn device_lost(&mut self, reason: DeviceLostReason, message: &str) {
        self.presentation_outcome(PresentationOutcome::TargetInvalidated);
        let session = &mut *self.session.borrow_mut();
        if let Some(f) = &mut session.hooks.device {
            f(
                DeviceRecoveryEvent::Lost {
                    window: self.id,
                    reason,
                    message: message.into(),
                },
                &mut session.core.app,
            );
        }
    }
    fn device_recovery(
        &mut self,
        generation: meneau_window::DeviceGeneration,
        result: Result<(), &str>,
    ) {
        let session = &mut *self.session.borrow_mut();
        if let Some(f) = &mut session.hooks.device {
            let window = self.id;
            f(
                match result {
                    Ok(()) => DeviceRecoveryEvent::Recovered { window, generation },
                    Err(message) => DeviceRecoveryEvent::Unrecoverable {
                        window,
                        generation,
                        message: message.into(),
                    },
                },
                &mut session.core.app,
            );
        }
    }
    fn presentation_work(&mut self, work: meneau_core::FrameReport) {
        let report = &mut self.pipeline.report;
        report.scene_bytes_copied += work.scene_bytes_copied;
        report.full_scene_clones += work.full_scene_clones;
        report.text_lines_shaped += work.text_lines_shaped;
        #[cfg(feature = "devtools")]
        self.window_cx.finish_inspector_frame(report);
    }

    fn presentation_outcome(&mut self, outcome: PresentationOutcome) {
        let success = matches!(
            outcome,
            PresentationOutcome::Presented { .. } | PresentationOutcome::Unchanged
        );
        if matches!(outcome, PresentationOutcome::Retry) {
            self.local_redraw = true;
        }
        if matches!(outcome, PresentationOutcome::TargetInvalidated) {
            self.pipeline.invalidate();
            self.local_redraw = true;
        }
        // Session::present consumes the token even for a retry.
        #[cfg(feature = "automation")]
        let token = self.pipeline.token;
        let presented = self.session.borrow_mut().core.present(
            &mut self.window_cx,
            &mut self.pipeline,
            success,
        );
        #[cfg(feature = "automation")]
        if let Some(bridge) = &mut self.automation {
            let presentation = match (presented, token, outcome) {
                (true, Some(token), PresentationOutcome::Presented { .. }) => {
                    crate::automation::AutomationPresentation::Presented(token)
                }
                (true, Some(token), PresentationOutcome::Unchanged) => {
                    crate::automation::AutomationPresentation::Unchanged(token)
                }
                _ => crate::automation::AutomationPresentation::Failed,
            };
            bridge.presentation_outcome(presentation);
        }
        if presented {
            #[cfg(feature = "devtools")]
            self.inspector.presented();
        }
    }

    fn frame_stats(
        &mut self,
        stats: FrameStats,
        _: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        if let Some(f) = &mut self.session.borrow_mut().hooks.frame {
            f(&FrameObservation {
                window: self.id,
                scene: self.pipeline.scene(),
                report: &self.pipeline.report,
                stats,
            });
        }
        Ok(())
    }
    fn prepared_build_time(&self) -> Duration {
        self.build_time
    }

    fn opened(&mut self, redraw: RedrawHandle) {
        #[cfg(feature = "automation")]
        if let Some(bridge) = &mut self.automation {
            bridge.presentation_outcome(crate::automation::AutomationPresentation::Failed);
        }
        {
            let mut session = self.session.borrow_mut();
            if let Some(window) = session.windows.get_mut(&self.id) {
                window.redraw = Some(redraw.clone());
            }
            session.bind();
        }
        self.redraw = Some(redraw);
        flush_desktop_commands(&self.session);
    }

    fn system_color_scheme_changed(&mut self, scheme: SystemColorScheme) {
        if self.follow_system_theme {
            let mode = ThemeMode::from_system(scheme);
            {
                let mut session = self.session.borrow_mut();
                let _ = session
                    .core
                    .app
                    .update_global::<Theme, _>(|t| t.set_mode(mode));
                session.sync_window_backgrounds();
            }
            if let Some(handle) = self.redraw.as_ref() {
                handle.request_redraw();
            }
        }
    }

    fn resize(
        &mut self,
        viewport: Viewport,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        #[cfg(feature = "automation")]
        if let Some(bridge) = &mut self.automation {
            bridge.presentation_outcome(crate::automation::AutomationPresentation::Failed);
        }
        let os_scale = if viewport.scale_factor.is_finite() && viewport.scale_factor > 0.0 {
            viewport.scale_factor as f32
        } else {
            1.0
        };
        self.os_scale_factor = os_scale;
        self.physical_size = (viewport.width, viewport.height);
        let effective = os_scale * self.ui_scale;
        self.scale_factor = effective;
        let logical = Size::new(
            viewport.width as f32 / effective,
            viewport.height as f32 / effective,
        );
        self.window_cx.set_viewport(logical, effective);
        self.geometry(viewport);
        self.local_redraw = true;
        Ok(())
    }

    fn input(
        &mut self,
        event: meneau_core::WindowInput,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        if self.dispatch(event)
            && let Some(handle) = &self.redraw
        {
            handle.request_redraw();
        }
        Ok(())
    }

    fn input_batch(
        &mut self,
        batch: meneau_core::InputBatchId,
        event: InputEvent,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        #[cfg(feature = "devtools")]
        if self.route_inspector(&event) {
            return Ok(());
        }
        let changed = self.window_cx.dispatch_input_batch(
            batch,
            event,
            &mut self.session.borrow_mut().core.app,
        );
        flush_desktop_commands(&self.session);
        if changed && let Some(handle) = self.redraw.as_ref() {
            handle.request_redraw();
        }
        Ok(())
    }

    fn window_focus_changed(&mut self, _: meneau_window::WindowHandle, focused: bool) {
        if !focused {
            self.window_cx
                .focus_lost(&mut self.session.borrow_mut().core.app);
        }
    }

    fn accessibility(&self) -> Option<&meneau_core::A11yTree> {
        self.window_cx.accessibility()
    }

    fn accessibility_scale(&self) -> f64 {
        f64::from(self.scale_factor)
    }

    fn accessibility_action(&mut self, action: meneau_core::A11yAction) {
        let changed = self
            .window_cx
            .accessibility_action(action, &mut self.session.borrow_mut().core.app);
        flush_desktop_commands(&self.session);
        if changed && let Some(handle) = &self.redraw {
            handle.request_redraw();
        }
    }

    fn ime_event(
        &mut self,
        event: ImeEvent,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        let update = match event {
            ImeEvent::Enabled => ImeUpdate::Enabled,
            ImeEvent::Preedit { text, cursor } => ImeUpdate::Preedit { text, cursor },
            ImeEvent::Commit(text) => ImeUpdate::Commit(text),
            ImeEvent::Disabled => ImeUpdate::Disabled,
            _ => return Ok(()),
        };
        let changed = self
            .window_cx
            .dispatch_ime(update, &mut self.session.borrow_mut().core.app);
        flush_desktop_commands(&self.session);
        if changed && let Some(handle) = self.redraw.as_ref() {
            handle.request_redraw();
        }
        Ok(())
    }

    fn prepare(&mut self, fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        let start = Instant::now();
        // Clear pre-frame dirty state before building the frame so any redraw
        // requested during render/prepaint/paint or by trailing effect flushes
        // is preserved and schedules the next frame.
        self.local_redraw = false;
        let size = self.window_cx.viewport();
        let (w, h) = self.physical_size;
        let viewport = if w == 0 || h == 0 {
            Rect::new(
                0.,
                0.,
                size.width * self.scale_factor,
                size.height * self.scale_factor,
            )
        } else {
            Rect::new(0., 0., w as f32, h as f32)
        };
        self.session.borrow_mut().core.prepare(
            &mut self.window_cx,
            &self.root,
            fonts,
            &mut self.pipeline,
            viewport,
        );
        #[cfg(feature = "devtools")]
        {
            // The window wraps the whole draw in its own measurement scope.
            // Keep diagnostic glyph preparation out of business shaping totals.
            let _overlay_work = meneau_core::FrameWorkScope::begin();
            self.inspector.compose(
                self.id,
                self.window_cx.inspector_history(),
                viewport,
                self.scale_factor,
                &mut self.pipeline.composite,
            );
            // Inspector glyphs are already in device pixels, outside business counters.
            self.inspector.scene.resolve_layouts(|run| {
                meneau_ui::runtime::TextMeasurer::scene_layout(fonts, run, 1.)
            });
        }
        #[cfg(feature = "automation")]
        if let Some(bridge) = &mut self.automation {
            bridge.capture(
                self.pipeline.token,
                self.pipeline.scene(),
                viewport.width as u32,
                viewport.height as u32,
                fonts,
            );
        }
        self.build_time = start.elapsed();
        if self.needs_redraw()
            && let Some(handle) = self.redraw.as_ref()
        {
            handle.request_redraw();
        }
        Ok(())
    }

    fn frame(&mut self) -> Frame<'_> {
        let (layout, paint) = self.window_cx.build_times();
        let business = meneau_render::RenderLayer::new(self.pipeline.scene());
        let layers = vec![business];
        #[cfg(feature = "devtools")]
        let mut layers = layers;
        #[cfg(feature = "devtools")]
        if self.inspector.visible {
            layers.push(meneau_render::RenderLayer::new(&self.inspector.scene));
        }
        Frame::layered(layers)
            .with_damage(self.pipeline.composite.clone())
            .with_layout_time(layout)
            .with_paint_time(paint)
    }

    fn cursor_icon(&self) -> CursorIcon {
        self.window_cx.cursor_icon()
    }

    fn wants_ime(&self) -> bool {
        self.window_cx.ime_allowed()
    }

    fn ime_cursor_area(&self) -> Option<meneau_core::DeviceRect> {
        self.window_cx
            .ime_cursor_rect()
            .map(|r| meneau_core::DeviceRect::from_logical(r, self.scale_factor))
    }
}
