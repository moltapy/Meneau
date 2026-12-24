//! `winit::application::ApplicationHandler` event loop dispatch for [`WindowApp`].

use std::sync::atomic::Ordering;
use std::time::Instant;

use meneau_core::{
    DesktopPoint, FileDropEvent, InputEvent, Modifiers, PointerButton, PointerContact,
    PointerEvent, PointerId, WindowInput,
};
use winit::application::ApplicationHandler;
use winit::event::{
    DeviceEvent as WinitDeviceEvent, DeviceId, ElementState, TouchPhase, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::window::WindowId;

use crate::accessibility::convert_accessibility_action;
use crate::app::{WindowApp, WindowSlot};
#[cfg(windows)]
use crate::custom_resize;
use crate::handles::WindowUserEvent;
use crate::input::{
    DeviceEvent, ImeEvent, convert_device_event, convert_ime, convert_modifiers,
    convert_pointer_button, convert_scroll, convert_system_color_scheme, earliest_deadline,
    ime_allowed_after, keyboard_input, pointer_contact, pointer_inside_window, pointer_position,
    touch_pointer_id, unknown_position_event,
};
#[cfg(target_os = "macos")]
use crate::macos_window;
use crate::options::WindowError;
use crate::view::WindowView;
use crate::window_state::{DrawOutcome, frame_pacing_for};

impl ApplicationHandler<WindowUserEvent> for WindowApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.started {
            // A resume after a suspend. The first resume is the branch
            // below, and it starts the application rather than waking it
            // up, so it is not reported as a wake-up.
            self.notify_device_event(DeviceEvent::Resumed);
            return;
        }
        self.started = true;
        event_loop.set_control_flow(ControlFlow::Wait);
        #[cfg(target_os = "macos")]
        {
            let app_title = self
                .pending
                .first()
                .map(|o| o.title.as_str())
                .unwrap_or("Meneau");
            macos_window::install_app_menu(app_title, self.proxy.clone());
        }
        let pending = std::mem::take(&mut self.pending);
        for options in pending {
            if let Err(error) = self.open_window(event_loop, options) {
                self.fail(event_loop, error);
                return;
            }
        }
        if self.slots.is_empty() {
            event_loop.exit();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "macos")]
        macos_window::clear_quit_proxy();
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.notify_device_event(DeviceEvent::Suspending);
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: WinitDeviceEvent,
    ) {
        if let Some(event) = convert_device_event(event) {
            self.notify_device_event(event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let mut wake_at: Option<Instant> = None;
        for slot in &mut self.slots {
            let timer = slot.state.wake_until.is_some_and(|t| t <= now);
            if timer {
                slot.state.wake_until = None;
            }
            if timer || slot.state.update_until.is_some_and(|t| t <= now) {
                slot.update(now);
            }
            let state = &mut slot.state;
            for deadline in [state.wake_until, state.update_until].into_iter().flatten() {
                wake_at = earliest_deadline(wake_at, deadline);
            }
            if !state.can_present() {
                continue;
            }
            if let Some(deadline) = state.pacing_until {
                if now >= deadline {
                    state.pacing_until = None;
                    state.window.request_redraw();
                } else {
                    wake_at = earliest_deadline(wake_at, deadline);
                }
            }
            let size = state.window.inner_size();
            if state.has_resize_pending()
                || (size.width != 0
                    && size.height != 0
                    && (size.width != state.config.width || size.height != state.config.height))
            {
                state.window.request_redraw();
            }
        }
        if let Some(deadline) = wake_at {
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: WindowUserEvent) {
        match event {
            WindowUserEvent::OpenWindow(options) => {
                if let Err(error) = self.open_window(event_loop, options) {
                    if !self.slots.is_empty() && !matches!(error, WindowError::SingleWindow) {
                        tracing::error!(
                            target: "meneau::window",
                            %error,
                            "failed to open secondary window; keeping existing windows open"
                        );
                    } else {
                        self.fail(event_loop, error);
                    }
                }
            }
            WindowUserEvent::CloseWindow(id) => self.close_window(event_loop, id),
            WindowUserEvent::QuitRequested => {
                if self.slots.is_empty() {
                    event_loop.exit();
                    return;
                }
                let ids: Vec<WindowId> = self
                    .slots
                    .iter()
                    .map(|slot| slot.state.window.id())
                    .collect();
                for id in ids {
                    let allow_close = self
                        .slots
                        .iter_mut()
                        .find(|slot| slot.state.window.id() == id)
                        .map(|slot| slot.view.on_quit_requested())
                        .unwrap_or(false);
                    if allow_close {
                        self.close_window(event_loop, id);
                    }
                }
            }
            #[cfg(windows)]
            WindowUserEvent::Device { id, event } => {
                let Some(index) = self
                    .slots
                    .iter()
                    .position(|slot| slot.state.window.id() == id)
                else {
                    return;
                };
                self.slots[index].view.device_event(event);
            }
            WindowUserEvent::DeviceLost {
                generation,
                reason,
                message,
            } => {
                self.generation.recover(
                    &mut self.gpu,
                    &mut self.slots,
                    generation,
                    reason,
                    &message,
                );
            }
            WindowUserEvent::FocusWindow(id) => {
                if let Some(slot) = self.slots.iter().find(|slot| slot.state.window.id() == id) {
                    slot.state.window.focus_window();
                }
            }
            WindowUserEvent::MinimizeWindow(id) => {
                if let Some(slot) = self.slots.iter().find(|slot| slot.state.window.id() == id) {
                    slot.state.window.set_minimized(true);
                }
            }
            WindowUserEvent::WakeUpdate(id) => {
                if let Some(slot) = self.slots.iter_mut().find(|s| s.state.window.id() == id) {
                    slot.update(Instant::now());
                }
            }
            WindowUserEvent::WakeAt { id, deadline } => {
                if let Some(slot) = self
                    .slots
                    .iter_mut()
                    .find(|slot| slot.state.window.id() == id)
                {
                    // Replace (do not take `min`) so cancelling an earlier
                    // timer can advance the window's wake deadline to the next
                    // pending timer instead of firing early and stranding it.
                    slot.state.wake_until = Some(deadline);
                }
            }
            WindowUserEvent::SetVisible { id, visible } => {
                if let Some(slot) = self
                    .slots
                    .iter_mut()
                    .find(|slot| slot.state.window.id() == id)
                {
                    slot.state.hidden = !visible;
                    slot.state.window.set_visible(visible);
                    if visible {
                        slot.state.window.request_redraw();
                    }
                }
            }
            WindowUserEvent::ShowAndFocus(id) => {
                if let Some(slot) = self
                    .slots
                    .iter_mut()
                    .find(|slot| slot.state.window.id() == id)
                {
                    let window = &slot.state.window;
                    window.set_visible(true);
                    slot.state.hidden = false;
                    window.set_minimized(false);
                    #[cfg(windows)]
                    if let Ok(handle) =
                        winit::raw_window_handle::HasWindowHandle::window_handle(window.as_ref())
                        && let winit::raw_window_handle::RawWindowHandle::Win32(raw) =
                            handle.as_raw()
                    {
                        let hwnd = raw.hwnd.get() as windows_sys::Win32::Foundation::HWND;
                        // SAFETY: `hwnd` is a live top-level window owned by this thread.
                        unsafe {
                            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                                hwnd,
                                windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW,
                            );
                            windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
                        }
                    }
                    #[cfg(target_os = "macos")]
                    macos_window::show_and_focus(window);
                    window.focus_window();
                    window.request_redraw();
                }
            }
            WindowUserEvent::ToggleMaximizeWindow(id) => {
                if let Some(slot) = self.slots.iter().find(|slot| slot.state.window.id() == id) {
                    let window = &slot.state.window;
                    window.set_maximized(!window.is_maximized());
                }
            }
            WindowUserEvent::RequestRedraw(id) => {
                if let Some(slot) = self.slots.iter().find(|slot| slot.state.window.id() == id) {
                    slot.state.redraw_queued.store(false, Ordering::Release);
                    if slot.state.can_present() {
                        slot.state.window.request_redraw();
                    }
                }
            }
            WindowUserEvent::ToggleFullscreen(id) => {
                if let Some(slot) = self.slots.iter().find(|slot| slot.state.window.id() == id) {
                    #[cfg(target_os = "macos")]
                    macos_window::toggle_fullscreen(&slot.state.window);
                    #[cfg(not(target_os = "macos"))]
                    {
                        let window = &slot.state.window;
                        if window.fullscreen().is_some() {
                            window.set_fullscreen(None);
                        } else {
                            window
                                .set_fullscreen(Some(winit::window::Fullscreen::Borderless(None)));
                        }
                    }
                }
            }
            WindowUserEvent::TitlebarDoubleClick(id) => {
                if let Some(slot) = self.slots.iter().find(|slot| slot.state.window.id() == id) {
                    #[cfg(target_os = "macos")]
                    macos_window::perform_titlebar_double_click(&slot.state.window);
                    #[cfg(not(target_os = "macos"))]
                    {
                        let window = &slot.state.window;
                        window.set_maximized(!window.is_maximized());
                    }
                }
            }
            WindowUserEvent::SetAppearance { id, dark } => {
                if let Some(slot) = self.slots.iter().find(|slot| slot.state.window.id() == id) {
                    #[cfg(target_os = "macos")]
                    macos_window::set_appearance(&slot.state.window, dark);
                    #[cfg(not(target_os = "macos"))]
                    let _ = (slot, dark);
                }
            }
            WindowUserEvent::SetBackgroundColor { id, color } => {
                if let Some(slot) = self
                    .slots
                    .iter_mut()
                    .find(|slot| slot.state.window.id() == id)
                {
                    slot.state.background = Some(color);
                    #[cfg(target_os = "macos")]
                    macos_window::set_background_color(&slot.state.window, color);
                    #[cfg(windows)]
                    if let Err(error) =
                        crate::erase_background::install_or_update(&slot.state.window, color)
                    {
                        tracing::warn!(
                            target: "meneau::window",
                            %error,
                            "failed to update window background brush"
                        );
                    }
                }
            }
            WindowUserEvent::SetTitle { id, title } => {
                if let Some(slot) = self.slots.iter().find(|slot| slot.state.window.id() == id) {
                    slot.state.window.set_title(&title);
                }
            }
            WindowUserEvent::BeginDialog {
                id,
                request,
                complete,
            } => {
                let window = self
                    .slots
                    .iter()
                    .find(|slot| slot.state.window.id() == id)
                    .map(|slot| std::sync::Arc::clone(&slot.state.window));
                crate::dialog::begin_native_dialog(window, request, complete);
            }
            WindowUserEvent::SetUnifiedTitlebarHeight { id, height } => {
                if let Some(slot) = self
                    .slots
                    .iter_mut()
                    .find(|slot| slot.state.window.id() == id)
                {
                    #[cfg(target_os = "macos")]
                    {
                        slot.state.unified_titlebar_height = Some(height);
                        macos_window::layout_traffic_lights(&slot.state.window, height);
                        slot.state.window.request_redraw();
                    }
                    #[cfg(not(target_os = "macos"))]
                    let _ = (slot, height);
                }
            }
            WindowUserEvent::Accessibility(event) => {
                let Some(index) = self
                    .slots
                    .iter()
                    .position(|slot| slot.state.window.id() == event.window_id)
                else {
                    return;
                };
                let WindowSlot { state, view } = &mut self.slots[index];
                match event.window_event {
                    accesskit_winit::WindowEvent::InitialTreeRequested => {
                        state.update_accessibility(view.as_ref(), true);
                        state.window.request_redraw();
                    }
                    accesskit_winit::WindowEvent::ActionRequested(request) => {
                        if let Some(action) = convert_accessibility_action(&request) {
                            state.note_input();
                            view.accessibility_action(action);
                            state.sync_cursor(view.cursor_icon());
                            state.window.request_redraw();
                        }
                    }
                    accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                        // A deactivated adapter discards its tree. The next
                        // initialization request must therefore receive a full tree,
                        // even when the view's semantic tree has not changed.
                        state.last_a11y_tree = None;
                    }
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if matches!(event, WindowEvent::CloseRequested) {
            let allow_close = self
                .slots
                .iter_mut()
                .find(|slot| slot.state.window.id() == window_id)
                .map(|slot| slot.view.on_close_requested())
                .unwrap_or(true);
            if allow_close {
                self.close_window(event_loop, window_id);
            }
            return;
        }
        let Some(index) = self
            .slots
            .iter()
            .position(|slot| slot.state.window.id() == window_id)
        else {
            return;
        };
        let WindowSlot { state, view } = &mut self.slots[index];
        let view: &mut dyn WindowView = view.as_mut();

        macro_rules! fail {
            ($error:expr) => {{
                let error: WindowError = $error.into();
                tracing::error!(
                    name: "window_error",
                    target: "meneau::window",
                    error = %error,
                    "the window layer failed"
                );
                self.error = Some(error);
                event_loop.exit();
                return;
            }};
        }

        state.accessibility.process_event(&state.window, &event);
        match event {
            WindowEvent::CloseRequested => {}
            WindowEvent::ThemeChanged(theme) => {
                view.system_color_scheme_changed(convert_system_color_scheme(theme));
                state.window.request_redraw();
            }
            WindowEvent::Moved(pos) => {
                // The refresh rate belongs to the monitor, so a window that
                // moves to another display has to follow its new rate
                // instead of the one it was created with.
                let pacing = frame_pacing_for(&state.window);
                if pacing != state.frame_pacing {
                    state.frame_pacing = pacing;
                    state.pacing_until = None;
                }
                let scale = state.scale_factor.max(0.01);
                let logical_x = (f64::from(pos.x) / scale).round() as i32;
                let logical_y = (f64::from(pos.y) / scale).round() as i32;
                #[cfg(target_os = "macos")]
                if let Some(height) = state.unified_titlebar_height {
                    macos_window::layout_traffic_lights(&state.window, height);
                }
                view.moved(DesktopPoint(logical_x, logical_y));
            }
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    return;
                }
                state.sync_fullscreen_flag();
                #[cfg(target_os = "macos")]
                if let Some(height) = state.unified_titlebar_height {
                    macos_window::layout_traffic_lights(&state.window, height);
                }
                // A resize step paints the frame for the new size before it
                // resizes the window, so the event for that resize has
                // nothing left to lay out or draw.
                if state.has_frame_for(size.width, size.height) {
                    state.sync_cursor(state.resize_cursor().unwrap_or_else(|| view.cursor_icon()));
                    state.sync_ime(view);
                    return;
                }
                if let Err(error) = state.resize(size.width, size.height) {
                    fail!(error);
                }
                if let Err(error) = view.resize(state.viewport(), &mut self.fonts) {
                    fail!(error);
                }
                if state.can_present() {
                    match state.draw(view, &mut self.fonts) {
                        Ok(DrawOutcome::Presented(stats)) => {
                            if let Err(error) = view.frame_stats(stats, &mut self.fonts) {
                                fail!(error);
                            }
                        }
                        Ok(DrawOutcome::Retry) => state.window.request_redraw(),
                        Ok(DrawOutcome::Skipped) => {}
                        Err(error) => fail!(error),
                    }
                }
                state.sync_cursor(view.cursor_icon());
                state.sync_ime(view);
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                state.scale_factor = scale_factor;
                #[cfg(target_os = "macos")]
                if let Some(height) = state.unified_titlebar_height {
                    macos_window::layout_traffic_lights(&state.window, height);
                }
                #[cfg(windows)]
                if let Some(shared) = state.resize_shared.as_ref() {
                    custom_resize::set_scale_factor(shared, scale_factor);
                }
                state.reset_click_tracking();
                let size = state.window.inner_size();
                if size.width == 0 || size.height == 0 {
                    return;
                }
                if let Err(error) = state.resize(size.width, size.height) {
                    fail!(error);
                }
                if let Err(error) = view.resize(state.viewport(), &mut self.fonts) {
                    fail!(error);
                }
                // Defer drawing to the next RedrawRequested so an immediate
                // companion Resized event coalesces into one single frame
                // instead of rendering twice at the old and new DPI sizes.
                if state.can_present() {
                    state.window.request_redraw();
                }
                state.sync_cursor(view.cursor_icon());
                state.sync_ime(view);
            }
            WindowEvent::HoveredFile(path) => {
                let input = InputEvent::FileDrop(FileDropEvent::Entered { path });
                state.note_input();
                if let Err(error) = view.input(WindowInput::from_platform(input), &mut self.fonts) {
                    fail!(error);
                }
                state.sync_cursor(view.cursor_icon());
                state.window.request_redraw();
            }
            WindowEvent::HoveredFileCancelled => {
                let input = InputEvent::FileDrop(FileDropEvent::Cancelled);
                state.note_input();
                if let Err(error) = view.input(WindowInput::from_platform(input), &mut self.fonts) {
                    fail!(error);
                }
                state.sync_cursor(view.cursor_icon());
                state.window.request_redraw();
            }
            WindowEvent::DroppedFile(path) => {
                let input = InputEvent::FileDrop(FileDropEvent::Dropped { path });
                state.note_input();
                if let Err(error) = view.input(WindowInput::from_platform(input), &mut self.fonts) {
                    fail!(error);
                }
                state.sync_cursor(view.cursor_icon());
                state.window.request_redraw();
            }
            WindowEvent::Ime(ime) => {
                let event = convert_ime(ime);
                // A platform can disable IME without the window asking, so
                // the event decides whether IME is on. `sync_ime` below asks
                // for it again when the view still wants it.
                state.ime_allowed = ime_allowed_after(&event, state.ime_allowed);
                state.ime_composing = matches!(
                    &event,
                    ImeEvent::Preedit { text, .. } if !text.is_empty()
                );
                state.note_input();
                if let Err(error) = view.ime_event(event, &mut self.fonts) {
                    fail!(error);
                }
                state.sync_ime(view);
                state.window.request_redraw();
            }
            WindowEvent::Focused(true) => {
                state.sync_fullscreen_flag();
                #[cfg(target_os = "macos")]
                if let Some(height) = state.unified_titlebar_height {
                    macos_window::layout_traffic_lights(&state.window, height);
                }
                view.window_focus_changed(state.handle(), true);
                state.sync_ime(view);
                state.sync_cursor(view.cursor_icon());
            }
            WindowEvent::Focused(false) => {
                state.sync_fullscreen_flag();
                #[cfg(target_os = "macos")]
                if let Some(height) = state.unified_titlebar_height {
                    macos_window::layout_traffic_lights(&state.window, height);
                }
                state.cancel_custom_resize();
                view.window_focus_changed(state.handle(), false);
                let had_modifiers = state.modifiers != Modifiers::NONE;
                state.modifiers = Modifiers::NONE;
                if had_modifiers
                    && let Err(error) = view.input(
                        WindowInput::from_platform(InputEvent::ModifiersChanged(Modifiers::NONE)),
                        &mut self.fonts,
                    )
                {
                    fail!(error);
                }
                state.ime_composing = false;
                let had_ime = state.ime_allowed;
                if had_ime {
                    state.window.set_ime_allowed(false);
                    state.ime_allowed = false;
                }
                if had_ime {
                    state.note_input();
                    if let Err(error) = view.ime_event(ImeEvent::Disabled, &mut self.fonts) {
                        fail!(error);
                    }
                    state.window.request_redraw();
                }

                let touches = state.touches.cancel_all();
                for id in &touches {
                    state.clicks.cancel(touch_pointer_id(*id));
                }
                if !touches.is_empty() {
                    state.note_input();
                    for id in touches {
                        let cancelled = InputEvent::Pointer(PointerEvent::Cancelled {
                            pointer_id: touch_pointer_id(id),
                        });
                        if let Err(error) =
                            view.input(WindowInput::from_platform(cancelled), &mut self.fonts)
                        {
                            fail!(error);
                        }
                    }
                    state.window.request_redraw();
                }

                let had_pointer = !state.pressed_buttons.is_empty();
                state.pressed_buttons.clear();
                state.clicks.cancel(PointerId::MOUSE);
                if had_pointer {
                    state.note_input();
                    let cancelled = InputEvent::Pointer(PointerEvent::Cancelled {
                        pointer_id: PointerId::MOUSE,
                    });
                    if let Err(error) =
                        view.input(WindowInput::from_platform(cancelled), &mut self.fonts)
                    {
                        fail!(error);
                    }
                    if !state.pointer_inside {
                        let left = InputEvent::Pointer(PointerEvent::Left {
                            pointer_id: PointerId::MOUSE,
                        });
                        if let Err(error) =
                            view.input(WindowInput::from_platform(left), &mut self.fonts)
                        {
                            fail!(error);
                        }
                    }
                    state.sync_cursor(view.cursor_icon());
                    state.window.request_redraw();
                }
            }
            WindowEvent::Occluded(occluded) => {
                if occluded {
                    // Nothing can be painted while occluded, so a pending
                    // resize step would only keep asking for redraws.
                    state.cancel_custom_resize();
                    state.discard_pending_resize();
                }
                state.occluded = occluded;
                if !occluded {
                    state.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                #[cfg(target_os = "macos")]
                if let Some(height) = state.unified_titlebar_height {
                    macos_window::layout_traffic_lights(&state.window, height);
                }
                if !state.can_present() {
                    return;
                }
                // A lost device cannot paint, and every later frame would
                // fail. The view was told about the loss instead.
                if state.device_lost {
                    return;
                }
                // The custom resize path already pre-rendered and presented the
                // frame for this pointer move. A second full frame here doubles
                // work and makes the window visibly stutter.
                match state.apply_pending_resize(view, &mut self.fonts) {
                    Ok(true) => {
                        state.sync_cursor(
                            state.resize_cursor().unwrap_or_else(|| view.cursor_icon()),
                        );
                        state.sync_ime(view);
                        return;
                    }
                    Ok(false) => {}
                    Err(error) => fail!(error),
                }
                match state.draw(view, &mut self.fonts) {
                    Ok(DrawOutcome::Presented(stats)) => {
                        if let Err(error) = view.frame_stats(stats, &mut self.fonts) {
                            fail!(error);
                        }
                        if view.should_close() {
                            self.close_window(event_loop, window_id);
                        }
                    }
                    Ok(DrawOutcome::Retry) => state.window.request_redraw(),
                    Ok(DrawOutcome::Skipped) => {
                        if view.should_close() {
                            self.close_window(event_loop, window_id);
                        }
                    }
                    Err(error) => self.fail(event_loop, error),
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let next = convert_modifiers(modifiers.state());
                if next != state.modifiers {
                    state.modifiers = next;
                    if let Err(error) = view.input(
                        WindowInput::from_platform(InputEvent::ModifiersChanged(next)),
                        &mut self.fonts,
                    ) {
                        fail!(error);
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let position = pointer_position(position);
                let size = state.window.inner_size();
                state.cursor = Some(position);
                state.pointer_inside = pointer_inside_window(position, size);
                state.clicks.pointer_moved(PointerId::MOUSE, position);
                let input = InputEvent::Pointer(PointerEvent::Moved {
                    pointer_id: PointerId::MOUSE,
                    position,
                    contact: PointerContact::NONE,
                });
                state.note_input();
                if let Err(error) = view.input(WindowInput::from_platform(input), &mut self.fonts) {
                    fail!(error);
                }
                state.sync_cursor(state.resize_cursor().unwrap_or_else(|| view.cursor_icon()));
                state.window.request_redraw();
            }
            WindowEvent::CursorLeft { .. } => {
                if !state.pointer_inside {
                    return;
                }
                state.pointer_inside = false;
                state.clicks.cancel(PointerId::MOUSE);
                if state.pressed_buttons.is_empty() {
                    let input = InputEvent::Pointer(PointerEvent::Left {
                        pointer_id: PointerId::MOUSE,
                    });
                    state.note_input();
                    if let Err(error) =
                        view.input(WindowInput::from_platform(input), &mut self.fonts)
                    {
                        fail!(error);
                    }
                    state.sync_cursor(view.cursor_icon());
                    state.window.request_redraw();
                }
            }
            WindowEvent::MouseInput {
                state: button_state,
                button,
                ..
            } => {
                let button = convert_pointer_button(button);
                let pointer_id = PointerId::MOUSE;
                let Some(position) = state.cursor else {
                    // The cursor position is unknown until the first cursor
                    // move, so a press that arrives earlier has nowhere to
                    // land. Cancelling the pointer tells the application that
                    // the click never reached the view, instead of dropping it
                    // without a word.
                    state.clicks.cancel(pointer_id);
                    state.note_input();
                    let cancelled = InputEvent::Pointer(unknown_position_event(pointer_id));
                    if let Err(error) =
                        view.input(WindowInput::from_platform(cancelled), &mut self.fonts)
                    {
                        fail!(error);
                    }
                    state.sync_cursor(view.cursor_icon());
                    state.window.request_redraw();
                    return;
                };
                let (pointer, release_left) = match button_state {
                    ElementState::Pressed => {
                        let click_count =
                            state
                                .clicks
                                .press(pointer_id, button, position, state.pointer_time());
                        state.pointer_pressed(button);
                        (
                            PointerEvent::Pressed {
                                pointer_id,
                                position,
                                button,
                                click_count,
                                contact: PointerContact::NONE,
                            },
                            false,
                        )
                    }
                    ElementState::Released => {
                        let click_count = state.clicks.release(
                            pointer_id,
                            button,
                            position,
                            state.pointer_time(),
                        );
                        state.pointer_released(button);
                        (
                            PointerEvent::Released {
                                pointer_id,
                                position,
                                button,
                                click_count,
                                contact: PointerContact::NONE,
                            },
                            state.pressed_buttons.is_empty() && !state.pointer_inside,
                        )
                    }
                };
                let input = InputEvent::Pointer(pointer);
                state.note_input();
                if let Err(error) = view.input(WindowInput::from_platform(input), &mut self.fonts) {
                    fail!(error);
                }
                if release_left {
                    let left = InputEvent::Pointer(PointerEvent::Left { pointer_id });
                    if let Err(error) =
                        view.input(WindowInput::from_platform(left), &mut self.fonts)
                    {
                        fail!(error);
                    }
                }
                state.sync_cursor(view.cursor_icon());
                state.window.request_redraw();
            }
            WindowEvent::Touch(touch) => {
                let pointer_id = touch_pointer_id(touch.id);
                let position = pointer_position(touch.location);
                let phase = touch.phase;
                let contact = pointer_contact(&touch);
                let pointer = match phase {
                    TouchPhase::Started => {
                        if !state.touches.start(touch.id) {
                            return;
                        }
                        let click_count = state.clicks.press(
                            pointer_id,
                            PointerButton::Left,
                            position,
                            state.pointer_time(),
                        );
                        PointerEvent::Pressed {
                            pointer_id,
                            position,
                            button: PointerButton::Left,
                            click_count,
                            contact,
                        }
                    }
                    TouchPhase::Moved => {
                        if !state.touches.is_active(touch.id) {
                            return;
                        }
                        state.clicks.pointer_moved(pointer_id, position);
                        PointerEvent::Moved {
                            pointer_id,
                            position,
                            contact,
                        }
                    }
                    TouchPhase::Ended => {
                        if !state.touches.end(touch.id) {
                            return;
                        }
                        let click_count = state.clicks.release(
                            pointer_id,
                            PointerButton::Left,
                            position,
                            state.pointer_time(),
                        );
                        PointerEvent::Released {
                            pointer_id,
                            position,
                            button: PointerButton::Left,
                            click_count,
                            contact,
                        }
                    }
                    TouchPhase::Cancelled => {
                        if !state.touches.end(touch.id) {
                            return;
                        }
                        state.clicks.cancel(pointer_id);
                        PointerEvent::Cancelled { pointer_id }
                    }
                };
                state.note_input();
                if let Err(error) = view.input(
                    WindowInput::from_platform(InputEvent::Pointer(pointer)),
                    &mut self.fonts,
                ) {
                    fail!(error);
                }
                if phase == TouchPhase::Ended {
                    let left = InputEvent::Pointer(PointerEvent::Left { pointer_id });
                    if let Err(error) =
                        view.input(WindowInput::from_platform(left), &mut self.fonts)
                    {
                        fail!(error);
                    }
                }
                state.sync_cursor(view.cursor_icon());
                state.window.request_redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let event = InputEvent::Scroll(convert_scroll(delta, state.scale_factor));
                state.note_input();
                if let Err(error) = view.input(WindowInput::from_platform(event), &mut self.fonts) {
                    fail!(error);
                }
                state.sync_cursor(view.cursor_icon());
                state.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let input = keyboard_input(
                    &event.logical_key,
                    event.text.as_deref(),
                    event.state,
                    state.modifiers,
                    state.ime_composing,
                );
                state.note_input();
                // Deliver the key event before committed text so shortcuts and
                // modal handlers can intercept printable keys before text input.
                if let Some(key) = input.key {
                    let key = InputEvent::Key {
                        key,
                        state: input.state,
                        modifiers: state.modifiers,
                        repeat: event.repeat,
                    };
                    if let Err(error) = view.input_batch(input.batch, key, &mut self.fonts) {
                        fail!(error);
                    }
                }
                if let Some(text) = input.text
                    && let Err(error) =
                        view.input_batch(input.batch, InputEvent::Text(text), &mut self.fonts)
                {
                    fail!(error);
                }
                state.sync_cursor(view.cursor_icon());
                state.sync_ime(view);
                state.window.request_redraw();
            }
            _ => {}
        }
    }
}
