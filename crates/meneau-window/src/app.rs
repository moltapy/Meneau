//! Multi-window application state, window slots, and GPU device-loss recovery.

use std::time::Instant;

use meneau_text::CosmicTextEngine;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::WindowId;

use crate::gpu::GpuContext;
use crate::handles::{WindowHandle, WindowUserEvent};
use crate::input::{DeviceEvent, convert_system_color_scheme, redraw_is_suppressed};
use crate::options::{DeviceLostReason, WindowError, WindowOptions};
use crate::view::WindowView;
use crate::window_state::{self, WindowState};

pub(crate) struct WindowSlot {
    pub(crate) state: WindowState,
    pub(crate) view: Box<dyn WindowView>,
}

/// Whether the native window can accept a frame. Updates bypass this gate.
pub fn can_present(
    hidden: bool,
    occluded: bool,
    minimized: Option<bool>,
    size: (u32, u32),
) -> bool {
    !hidden && size.0 != 0 && size.1 != 0 && !redraw_is_suppressed(occluded, minimized)
}

impl WindowSlot {
    pub(crate) fn update(&mut self, now: Instant) {
        let state = &mut self.state;
        state.wake_pending.begin();
        let start = Instant::now();
        state.update_until = self.view.update(now);
        state.update_time += start.elapsed();
        if self.view.needs_redraw() && state.can_present() {
            state.window.request_redraw();
        }
    }
}

pub(crate) type ViewFactory =
    dyn FnMut(usize, &WindowOptions) -> Result<Box<dyn WindowView>, WindowError>;

/// Monotonic identifier for a shared graphics device attempt.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub struct DeviceGeneration(pub u64);

// Stage a complete generation before installing anything. This interface
// also lets tests fail an individual window without a native event loop.
pub(crate) trait RecoveryWindow {
    type Device;
    type Resources;
    fn suspend(&mut self, reason: DeviceLostReason, message: &str);
    fn stage(
        &self,
        shared: &mut Option<Self::Device>,
        generation: DeviceGeneration,
    ) -> Result<Self::Resources, WindowError>;
    fn finish(&mut self, generation: DeviceGeneration, result: Result<Self::Resources, &str>);
}
impl RecoveryWindow for WindowSlot {
    type Device = GpuContext;
    type Resources = window_state::Graphics;
    fn suspend(&mut self, reason: DeviceLostReason, message: &str) {
        self.state.suspend_graphics();
        #[cfg(feature = "asset-reload")]
        self.view.shader_device(None);
        self.view.device_lost(reason, message);
    }
    fn stage(
        &self,
        shared: &mut Option<GpuContext>,
        generation: DeviceGeneration,
    ) -> Result<Self::Resources, WindowError> {
        self.state.rebuild(shared, generation)
    }
    fn finish(&mut self, generation: DeviceGeneration, result: Result<Self::Resources, &str>) {
        let status = result.map(|resources| self.state.resume_graphics(resources));
        #[cfg(feature = "asset-reload")]
        if status.is_ok() {
            self.view
                .shader_device(Some(self.state.gpu.shader_device(generation.0)));
        }
        self.view.device_recovery(generation, status);
    }
}
impl DeviceGeneration {
    pub(crate) fn recover<W: RecoveryWindow>(
        &mut self,
        shared: &mut Option<W::Device>,
        slots: &mut [W],
        lost: Self,
        reason: DeviceLostReason,
        message: &str,
    ) {
        if shared.is_none() || lost != *self {
            return;
        }
        *shared = None;
        for slot in slots.iter_mut() {
            slot.suspend(reason, message);
        }
        for attempt in 1..=3 {
            self.0 += 1;
            let mut next = None;
            let staged = slots
                .iter()
                .map(|slot| slot.stage(&mut next, *self))
                .collect::<Result<Vec<_>, _>>();
            match staged {
                Ok(graphics) => {
                    *shared = next;
                    for (slot, g) in slots.iter_mut().zip(graphics) {
                        slot.finish(*self, Ok(g));
                    }
                    return;
                }
                Err(error) => {
                    tracing::warn!(attempt,%error,"GPU recovery failed");
                    if attempt == 3 {
                        let message = error.to_string();
                        for slot in slots.iter_mut() {
                            slot.finish(*self, Err(&message));
                        }
                    }
                }
            }
        }
    }
}

pub(crate) struct WindowApp {
    pub(crate) generation: DeviceGeneration,
    pub(crate) factory: Box<ViewFactory>,
    pub(crate) pending: Vec<WindowOptions>,
    pub(crate) next_index: usize,
    pub(crate) fonts: CosmicTextEngine,
    pub(crate) proxy: EventLoopProxy<WindowUserEvent>,
    pub(crate) slots: Vec<WindowSlot>,
    /// The graphics device the windows share. The first window creates it.
    pub(crate) gpu: Option<GpuContext>,
    pub(crate) started: bool,
    pub(crate) error: Option<WindowError>,
}

impl WindowApp {
    pub(crate) fn fail(&mut self, event_loop: &ActiveEventLoop, error: WindowError) {
        tracing::error!(
            name: "window_error",
            target: "meneau::window",
            error = %error,
            "the window layer failed"
        );
        self.error = Some(error);
        event_loop.exit();
    }

    pub(crate) fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        options: WindowOptions,
    ) -> Result<(), WindowError> {
        let index = self.next_index;
        self.next_index += 1;
        let mut view = (self.factory)(index, &options)?;
        if self.gpu.is_none() {
            self.generation.0 += 1;
        }
        let mut state = WindowState::new(
            event_loop,
            &options,
            self.proxy.clone(),
            index,
            &mut self.gpu,
            self.generation,
        )?;
        let id = state.window.id();
        if let Some(theme) = state.window.theme() {
            view.system_color_scheme_changed(convert_system_color_scheme(theme));
        }
        view.init_fonts(&mut self.fonts);
        #[cfg(feature = "asset-reload")]
        view.shader_device(Some(state.gpu.shader_device(self.generation.0)));
        let handle = state.redraw_handle();
        view.opened(handle.clone());
        // Give even a timer-only view its first opportunity to publish a deadline.
        handle.wake_update();
        #[cfg(windows)]
        if let Ok(handle) =
            winit::raw_window_handle::HasWindowHandle::window_handle(state.window.as_ref())
            && let winit::raw_window_handle::RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            view.host_hwnd(handle.hwnd.get());
        }
        view.window_opened(WindowHandle {
            id,
            index,
            proxy: self.proxy.clone(),
        });
        view.resize(state.viewport(), &mut self.fonts)?;
        state.sync_cursor(view.cursor_icon());
        state.sync_ime(view.as_ref());
        state.window.request_redraw();
        self.slots.push(WindowSlot { state, view });
        Ok(())
    }

    /// Delivers a system event to every window.
    ///
    /// A device or power state change is a property of the machine rather
    /// than of one window, so every window is told about it.
    pub(crate) fn notify_device_event(&mut self, event: DeviceEvent) {
        for slot in &mut self.slots {
            slot.view.device_event(event);
        }
    }

    pub(crate) fn close_window(&mut self, event_loop: &ActiveEventLoop, id: WindowId) {
        let Some(index) = self
            .slots
            .iter()
            .position(|slot| slot.state.window.id() == id)
        else {
            return;
        };
        self.slots.remove(index);
        if self.slots.is_empty() {
            event_loop.exit();
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for WindowApp {
    fn drop(&mut self) {
        crate::macos_window::clear_quit_proxy();
    }
}
