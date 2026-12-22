//! Application-implemented [`WindowView`] lifecycle and frame callbacks.

use std::time::Instant;

use meneau_core::{
    A11yAction, A11yTree, CursorIcon, DesktopPoint, DeviceRect, InputBatchId, InputEvent,
    SystemColorScheme, WindowInput,
};
#[cfg(doc)]
use meneau_core::{ElementId, InputKey};
use meneau_text::{CosmicTextEngine, TextError};

use crate::app::DeviceGeneration;
use crate::damage::Frame;
use crate::handles::{RedrawHandle, WindowHandle};
use crate::input::{DeviceEvent, ImeEvent};
use crate::options::{DeviceLostReason, FrameStats, Viewport};
use crate::presentation::PresentationOutcome;
#[cfg(doc)]
use crate::run_multi;

/// Content displayed in a Meneau window.
pub trait WindowView {
    /// Called exactly once for a prepared frame after the presentation attempt.
    /// The default implementation leaves default view scheduling unchanged.
    fn presentation_outcome(&mut self, _outcome: PresentationOutcome) {}

    /// Work performed after preparation, delivered before the presentation receipt.
    #[doc(hidden)]
    fn presentation_work(&mut self, _work: meneau_core::FrameReport) {}

    /// Runs foreground work independently of drawing and returns its next deadline.
    fn update(&mut self, _now: Instant) -> Option<Instant> {
        None
    }
    /// Whether this update dirtied the display list.
    fn needs_redraw(&self) -> bool {
        false
    }
    /// Build work already done during prepare (layout, prepaint and paint).
    fn prepared_build_time(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
    /// Initializes the shared engine before the window is first resized.
    fn init_fonts(&mut self, _fonts: &mut CosmicTextEngine) {}

    /// Receives a handle for requesting redraws.
    ///
    /// Called once after the window is created and before the first
    /// [`WindowView::resize`]. Keep a clone if background work or animation
    /// needs to schedule frames.
    fn opened(&mut self, _redraw: RedrawHandle) {}

    /// Receives a handle for opening and closing windows.
    ///
    /// Called once after [`WindowView::opened`]. The default does nothing, so
    /// single-window views can ignore it.
    fn window_opened(&mut self, _handle: WindowHandle) {}

    /// Reports platform focus changes for this window.
    ///
    /// Called after the window gains or loses keyboard focus, with the handle
    /// created by the [`run_multi`] factory. Focus loss runs before IME is
    /// disabled and before active touches are cancelled, so applications can
    /// update cross-window focus memory before those cleanup paths. The default
    /// ignores the event.
    fn window_focus_changed(&mut self, _handle: WindowHandle, _focused: bool) {}

    /// Reports the window's outer position in logical screen coordinates after a move.
    ///
    /// Called whenever the platform delivers a window move event. The default
    /// ignores the event.
    fn moved(&mut self, _position: DesktopPoint) {}

    /// Rebuilds geometry after a resize or scale-factor change.
    ///
    /// Text shaping belongs here, not in [`WindowView::frame`], so a redraw
    /// does not re-shape unchanged lines.
    fn resize(&mut self, viewport: Viewport, fonts: &mut CosmicTextEngine)
    -> Result<(), TextError>;

    /// Prepares frame-dependent work before the surface is acquired.
    ///
    /// Use this for work caused by input or other frame state, such as shaping
    /// newly visible lines. It runs once per presented frame and is measured
    /// as [`FrameStats::prepare`]. Keep resize-only work in
    /// [`WindowView::resize`] and display-list assembly in
    /// [`WindowView::frame`].
    fn prepare(&mut self, _fonts: &mut CosmicTextEngine) -> Result<(), TextError> {
        Ok(())
    }

    /// Handles a scroll, pointer, or key event.
    ///
    /// The window requests a redraw after this returns, including for pointer
    /// movement so hover state can repaint. Pointer positions are physical
    /// window pixels. Key events only carry the small backend-neutral
    /// [`InputKey`] set; text composition arrives through
    /// [`WindowView::ime_event`].
    ///
    /// A character key carries the character the keyboard layout produced, so
    /// Shift+A arrives as `InputKey::Character('A')` and Ctrl+A arrives as
    /// `InputKey::Character('a')`. The modifier state travels with the key,
    /// so a shortcut that must not fire on a shifted key compares the
    /// modifiers, and a shortcut that wants the exact character compares the
    /// character. Text insertion is unaffected: it arrives through
    /// [`InputEvent::Text`].
    ///
    /// A mouse press that arrives before the first cursor move has no
    /// position, so the window layer cancels the pointer instead of
    /// delivering a press it cannot place.
    fn input(
        &mut self,
        _event: WindowInput,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        Ok(())
    }

    /// Delivers part of one native keyboard transaction, key first, then direct text.
    fn input_batch(
        &mut self,
        _batch: InputBatchId,
        event: InputEvent,
        fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        self.input(WindowInput::from_platform(event), fonts)
    }

    /// Returns the cursor shape for the current hover or drag state.
    ///
    /// The window updates the platform cursor after input, resize, and focus
    /// changes. Return [`CursorIcon::Default`] when no special shape applies.
    /// Cursor state is presentation-only and must not affect hit testing.
    fn cursor_icon(&self) -> CursorIcon {
        CursorIcon::Default
    }

    /// Reports the operating system's preferred color scheme.
    ///
    /// The window calls this once after opening when the platform exposes a
    /// preference, then again whenever the user changes the system theme.
    /// Applications that follow the system can rebuild their palette and
    /// request a redraw. Meneau does not install a global theme; this is only
    /// a hint. The default ignores it.
    fn system_color_scheme_changed(&mut self, _scheme: SystemColorScheme) {}

    /// Returns the frame to paint.
    fn frame(&mut self) -> Frame<'_>;

    /// Receives statistics after a frame has been submitted to the surface.
    ///
    /// This runs after presentation. Use it for diagnostics such as a frame
    /// overlay. Rebuild shaped lines here if the overlay text changes, then
    /// request another redraw through a [`RedrawHandle`] saved in
    /// [`WindowView::opened`]. Avoid blocking work: this callback is on the
    /// event-loop thread.
    fn frame_stats(
        &mut self,
        _stats: FrameStats,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        Ok(())
    }

    /// Reports that the graphics device was lost.
    ///
    /// This callback runs before rebuilding any graphics resources.
    fn device_lost(&mut self, _reason: DeviceLostReason, _message: &str) {}

    /// Publishes the current custom-shader device on open and recovery.
    /// A loss first revokes the old device, including any work in flight.
    #[cfg(feature = "asset-reload")]
    fn shader_device(&mut self, _device: Option<meneau_render::ShaderDevice>) {}

    /// Reports the outcome once all windows are ready or retries are exhausted.
    fn device_recovery(&mut self, _generation: DeviceGeneration, _result: Result<(), &str>) {}

    /// Receives a change in the devices or the power state of the system.
    ///
    /// The window layer calls this for the events the operating system
    /// raises about the machine rather than about the content of a window:
    /// a device was connected or disconnected, the set of attached displays
    /// changed, or the system suspended and resumed the application. The
    /// event is delivered to every window, because it is a property of the
    /// system and not of one window.
    ///
    /// Not every platform reports every variant of [`DeviceEvent`]. A
    /// variant a platform never raises is simply never delivered. The
    /// default ignores the event.
    fn device_event(&mut self, _event: DeviceEvent) {}

    /// Returns `true` when the view wants to close the window.
    ///
    /// The default keeps the window open. This is also useful for short-lived
    /// demos and smoke tests. The window checks this after presented frames and
    /// after no-damage frames that skip presentation, so a view can close
    /// without requesting a repaint.
    fn should_close(&mut self) -> bool {
        false
    }

    /// Handles a user or operating-system request to close the window (for
    /// example, clicking the close button or pressing Alt+F4).
    ///
    /// Return `true` (the default) to close and destroy the window. Return
    /// `false` to cancel closing and keep the window alive (for instance,
    /// after hiding it to the system tray via [`RedrawHandle::set_visible`]).
    fn on_close_requested(&mut self) -> bool {
        true
    }

    /// Handles an application-wide quit request (for example, macOS `Cmd+Q` or
    /// the application menu's `Quit` item).
    ///
    /// Return `true` to allow closing this window immediately, or `false` to
    /// cancel or defer closing (for example, to coordinate unsaved-document
    /// prompts across open windows). The default delegates to
    /// [`WindowView::on_close_requested`].
    fn on_quit_requested(&mut self) -> bool {
        self.on_close_requested()
    }

    /// Returns whether the view currently accepts IME text input.
    ///
    /// When this becomes `true`, the window enables platform IME events. The
    /// default keeps IME disabled.
    fn wants_ime(&self) -> bool {
        false
    }

    /// Handles one IME event and updates any shaped preedit geometry.
    ///
    /// The window requests a redraw after this returns. A
    /// [`ImeEvent::Disabled`] event also arrives when the window loses focus,
    /// so the view should drop its preedit state there. Rebuild shaped lines
    /// here or in [`WindowView::resize`], never in [`WindowView::frame`].
    fn ime_event(
        &mut self,
        _event: ImeEvent,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        Ok(())
    }

    /// Returns the IME cursor area in physical window pixels.
    ///
    /// The area anchors the candidate window and should follow the caret.
    /// Returning `None` leaves the last area unchanged.
    fn ime_cursor_area(&self) -> Option<DeviceRect> {
        None
    }

    /// Receives the platform window handle after the window exists.
    ///
    /// Views that embed native child controls (a WebView2 canvas, say) need
    /// the parent HWND to create them; the window layer calls this once on
    /// Windows right after opening the window. The default ignores it.
    ///
    /// The method is part of `WindowView` only in the Windows build of this
    /// crate: an HWND does not exist on the other platforms, so the trait
    /// shape differs and an implementation has to be gated with
    /// `#[cfg(windows)]` to build everywhere.
    #[cfg(windows)]
    fn host_hwnd(&mut self, _hwnd: isize) {}

    /// Returns the current semantic accessibility tree.
    ///
    /// The default exposes no accessibility tree. Views that implement this
    /// should build and retain an [`A11yTree`] during or after layout, then
    /// return it here. The window adapter sends updates after presented frames
    /// and in response to platform activation requests.
    fn accessibility(&self) -> Option<&A11yTree> {
        None
    }

    /// Logical-to-physical scale of the semantic tree. Physical trees use 1.
    fn accessibility_scale(&self) -> f64 {
        1.0
    }

    /// Handles an accessibility action routed from the platform.
    ///
    /// Actions carry positional [`ElementId`]s from the last tree returned by
    /// [`WindowView::accessibility`]. Update application focus or selection,
    /// then let the window redraw; the next frame publishes the new tree.
    fn accessibility_action(&mut self, _action: A11yAction) {}
}
