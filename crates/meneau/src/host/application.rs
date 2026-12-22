use super::{
    CloseDecision, CloseRequest, DesktopSession, DeviceRecoveryEvent, FrameObservation, Hooks,
    TraySpec, UpdateContext, WindowGeometryEvent, WindowHost, WindowId, WindowSpec,
};
use meneau_core::Size;
use meneau_text::CosmicTextEngine;
use meneau_theme::Theme;
use meneau_ui::runtime::{AnyView, AppContext, Entity, View, WindowContext};
use meneau_window::{
    SystemClipboard, TrayError, WindowError, WindowOptions, WindowPresentMode, run_multi,
};
use std::{cell::RefCell, rc::Rc};
/// High-level entry point for launching a Meneau desktop application.
#[must_use]
pub struct Application {
    options: WindowOptions,
    previous: Vec<WindowOptions>,
    explicit: bool,
    hooks: Hooks,
    tray: Option<TraySpec>,
    theme: Theme,
    follow_system_theme: bool,
}

impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}

impl Application {
    /// Creates an application with sensible desktop defaults (`1024×680`, dark theme).
    pub fn new() -> Self {
        Self {
            options: WindowOptions::new("Meneau").with_size(1024, 680),
            previous: Vec::new(),
            explicit: false,
            hooks: Hooks::default(),
            tray: None,
            theme: Theme::dark(),
            follow_system_theme: false,
        }
    }

    /// Explicitly bind automation to the first window of this application.
    #[cfg(feature = "automation")]
    pub fn automation(
        mut self,
        options: crate::automation::AutomationOptions,
    ) -> Result<Self, crate::automation::AutomationError> {
        self.hooks.automation = Some(crate::automation::DesktopAutomation::bind(options)?);
        Ok(self)
    }

    /// Replaces the default F12 shortcut for every window. Pass None to disable it.
    #[cfg(feature = "devtools")]
    pub fn inspector_shortcut(mut self, shortcut: Option<meneau_ui::KeyChord>) -> Self {
        self.hooks.shortcut = Some(shortcut);
        self
    }

    /// Sets the window title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.options.title = title.into();
        self
    }

    /// Sets the initial logical window size.
    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.options = self.options.with_size(width, height);
        self
    }

    /// Sets the initial logical outer window position.
    pub fn position(mut self, x: i32, y: i32) -> Self {
        self.options = self.options.with_position(x, y);
        self
    }

    /// Sets the minimum logical inner client size.
    pub fn min_size(mut self, width: u32, height: u32) -> Self {
        self.options = self.options.with_min_size(width, height);
        self
    }

    /// Sets the maximum logical inner client size.
    pub fn max_size(mut self, width: u32, height: u32) -> Self {
        self.options = self.options.with_max_size(width, height);
        self
    }

    /// Controls whether the user can resize the window.
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.options = self.options.with_resizable(resizable);
        self
    }

    /// Enables or disables desktop alpha transparency.
    pub fn transparent(mut self, transparent: bool) -> Self {
        self.options = self.options.with_transparent(transparent);
        self
    }

    /// Keeps the window floating above regular desktop windows when `true`.
    pub fn always_on_top(mut self, always_on_top: bool) -> Self {
        self.options = self.options.with_always_on_top(always_on_top);
        self
    }

    /// Shows or hides native window decorations (title bar and border).
    pub fn decorations(mut self, decorations: bool) -> Self {
        self.options = self.options.with_decorations(decorations);
        self
    }

    /// Sets the initial global [`Theme`].
    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = theme;
        self
    }

    /// Follows the operating system's light/dark appearance automatically.
    pub fn follow_system_theme(mut self, follow: bool) -> Self {
        self.follow_system_theme = follow;
        self
    }

    /// Configures presentation mode (Vsync, LowLatency, Immediate).
    pub fn present_mode(mut self, mode: WindowPresentMode) -> Self {
        self.options = self.options.with_present_mode(mode);
        self
    }

    /// Enables or disables linear-light sRGB surface compositing.
    pub fn srgb(mut self, srgb: bool) -> Self {
        self.options = self.options.with_srgb(srgb);
        self
    }

    /// Adds a window. The first spec replaces the implicit default.
    pub fn window(mut self, spec: WindowSpec) -> Self {
        let old = std::mem::replace(&mut self.options, spec);
        if self.explicit {
            self.previous.push(old);
        }
        self.explicit = true;
        self
    }
    /// Installs the application tray when supported.
    pub fn tray(mut self, spec: TraySpec) -> Self {
        self.tray = Some(spec);
        self
    }
    /// Observes system tray initialization failures instead of ignoring them.
    pub fn on_tray_error(mut self, handler: impl FnMut(TrayError) + 'static) -> Self {
        self.hooks.tray_error = Some(Box::new(handler));
        self
    }
    /// Initializes shared fonts once, before first resize.
    pub fn fonts(mut self, f: impl FnOnce(&mut CosmicTextEngine) + 'static) -> Self {
        self.hooks.fonts = Some(Box::new(f));
        self
    }
    /// Processes foreground work even while all windows are hidden.
    pub fn on_update(
        mut self,
        f: impl FnMut(&mut AppContext, &mut UpdateContext) + 'static,
    ) -> Self {
        self.hooks.update = Some(Box::new(f));
        self
    }
    /// Runs after foreground updates for each window, including hidden windows.
    pub fn on_window_update(mut self, f: impl FnMut(&mut super::WindowUpdate) + 'static) -> Self {
        self.hooks.window_update = Some(Box::new(f));
        self
    }
    /// Installs the application close policy.
    pub fn on_close_requested(
        mut self,
        f: impl FnMut(CloseRequest, &mut AppContext) -> CloseDecision + 'static,
    ) -> Self {
        self.hooks.close = Some(Box::new(f));
        self
    }
    /// Observes movement, resizing and scale changes.
    pub fn on_window_geometry(
        mut self,
        f: impl FnMut(WindowGeometryEvent, &mut AppContext) + 'static,
    ) -> Self {
        self.hooks.geometry = Some(Box::new(f));
        self
    }
    /// Install and release custom shaders alongside the window device.
    #[cfg(feature = "asset-reload")]
    pub fn on_shader_device(
        mut self,
        mut f: impl FnMut(WindowId, Option<meneau_render::ShaderDevice>, &mut AppContext) + 'static,
    ) -> Self {
        self.hooks.shader = Some(Box::new(move |(id, device), app| f(id, device, app)));
        self
    }
    /// Observes GPU device loss.
    pub fn on_device_lost(
        mut self,
        f: impl FnMut(DeviceRecoveryEvent, &mut AppContext) + 'static,
    ) -> Self {
        self.hooks.device = Some(Box::new(f));
        self
    }
    /// Observes the final scene and statistics after presentation.
    pub fn on_frame_observed(mut self, f: impl FnMut(&FrameObservation) + 'static) -> Self {
        self.hooks.frame = Some(Box::new(f));
        self
    }
    /// Runs a read-only root in a single desktop window.
    pub fn run_view<V: View>(
        self,
        build: impl FnOnce(&mut WindowContext, &mut AppContext) -> Entity<V> + 'static,
    ) -> Result<(), WindowError> {
        self.run_root(move |w, app| AnyView::from_view(build(w, app)))
    }

    fn run_root(
        mut self,
        build: impl FnOnce(&mut WindowContext, &mut AppContext) -> AnyView,
    ) -> Result<(), WindowError> {
        if !self.previous.is_empty() {
            return Err(WindowError::SingleWindow);
        }
        let shared = self.session();
        let host = make_host(
            &shared,
            &self.options,
            self.follow_system_theme,
            move |_, window, app| build(window, app),
        );
        meneau_window::run(host, self.options)
    }
    fn session(&mut self) -> Rc<RefCell<DesktopSession>> {
        let mut app = AppContext::new();
        app.set_global(self.theme);
        Rc::new(RefCell::new(DesktopSession::new(
            app,
            std::mem::take(&mut self.hooks),
            self.tray.take(),
        )))
    }
    /// Creates one read-only root per window against the shared store.
    pub fn run_multi_view<V: View>(
        self,
        mut build: impl FnMut(WindowId, &mut WindowContext, &mut AppContext) -> Entity<V> + 'static,
    ) -> Result<(), WindowError> {
        self.run_roots(move |id, w, app| AnyView::from_view(build(id, w, app)))
    }

    fn run_roots(
        mut self,
        mut build: impl FnMut(WindowId, &mut WindowContext, &mut AppContext) -> AnyView + 'static,
    ) -> Result<(), WindowError> {
        let shared = self.session();
        self.previous.push(self.options);
        run_multi(self.previous, move |_, options| {
            Box::new(make_host(
                &shared,
                options,
                self.follow_system_theme,
                &mut build,
            ))
        })
    }
}

pub(super) fn make_host(
    shared: &Rc<RefCell<DesktopSession>>,
    options: &WindowSpec,
    follow: bool,
    build: impl FnOnce(WindowId, &mut WindowContext, &mut AppContext) -> AnyView,
) -> WindowHost {
    let size = Size::new(options.width as f32, options.height as f32);
    let mut window = WindowContext::new(size, 1.0);
    window.set_clipboard(Box::new(SystemClipboard::new()));
    let id = WindowId {
        raw: super::next_id(),
        generation: 1,
    };
    let mut session = shared.borrow_mut();
    let scope = session.core.open(id);
    window.bind_scope(scope);
    let root = build(id, &mut window, &mut session.core.app);
    drop(session);
    WindowHost::shared(shared.clone(), id, scope, window, root, follow)
}
