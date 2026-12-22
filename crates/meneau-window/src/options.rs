//! Window configuration, viewport metrics, frame timing statistics, and error types.

use std::fmt;
use std::time::Duration;

#[cfg(doc)]
use crate::{RedrawHandle, WindowView};
use meneau_render::{RenderError, RenderStats};
use meneau_text::TextError;
/// How presentation waits for the display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowPresentMode {
    /// Wait for vertical blank; follows the display refresh rate.
    #[default]
    Vsync,
    /// Prefer low-latency presentation without a full FIFO queue.
    LowLatency,
    /// Present immediately, without waiting for vertical blank.
    Immediate,
}

/// Why the graphics device was lost.
///
/// A lost device cannot render any more. Every window that shares it stops
/// painting, and the application decides what to do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeviceLostReason {
    /// The device was destroyed.
    Destroyed,
    /// The platform or the driver reported a failure it did not describe.
    Unknown,
}

/// A window feature that only some platforms implement.
///
/// The Windows-only options are accepted on every platform so that
/// application code stays portable. A platform that does not implement one of
/// them ignores it, and [`WindowOptions::unsupported_options`] reports the
/// options that end up being dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PlatformFeature {
    /// Windows Snap Layouts for an application-drawn maximize button.
    SnapLayouts,
    /// A drawn drop shadow behind a borderless window.
    UndecoratedShadow,
    /// A background color for the client pixels no frame covers.
    BackgroundColor,
    /// Application-driven resizing instead of the native modal resize loop.
    CustomResize,
    /// macOS unified full-size-content-view transparent titlebar with
    /// vertically centered traffic-light buttons.
    UnifiedTitlebar,
}

impl PlatformFeature {
    /// Returns `true` when the current platform implements this feature.
    ///
    /// A feature the platform does not implement is ignored when it is
    /// requested. [`WindowOptions::unsupported_options`] reports the ignored
    /// options of a set of options.
    pub const fn is_supported(self) -> bool {
        match self {
            Self::SnapLayouts | Self::UndecoratedShadow | Self::CustomResize => cfg!(windows),
            Self::BackgroundColor => cfg!(any(windows, target_os = "macos")),
            Self::UnifiedTitlebar => cfg!(target_os = "macos"),
        }
    }
}

/// Options for the main window.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[must_use]
pub struct WindowOptions {
    /// Window title.
    pub title: String,
    /// Initial logical width.
    pub width: u32,
    /// Initial logical height.
    pub height: u32,
    /// Optional initial outer position in logical desktop pixels.
    ///
    /// The position is handed to the platform exactly as given: it is not
    /// checked against the attached monitors and it is not clamped to a work
    /// area. A position restored from a display that is no longer connected
    /// therefore opens the window off-screen, and the application has to
    /// correct it. `winit` 0.30 reports the size and position of each monitor
    /// but not its work area, so the window cannot place a restored window
    /// clear of a taskbar either. `None` lets the platform choose. Call
    /// [`RedrawHandle`] on the opened window to move it once the application
    /// knows which displays exist.
    pub position: Option<meneau_core::DesktopPoint>,
    /// Optional minimum inner client size in logical pixels.
    ///
    /// Defaults to `Some((320, 240))`. Set to `None` to allow arbitrarily
    /// small windows.
    pub min_size: Option<(u32, u32)>,
    /// Optional maximum inner client size in logical pixels.
    pub max_size: Option<(u32, u32)>,
    /// Whether the user can interactively resize the window.
    pub resizable: bool,
    /// Whether the window surface supports alpha transparency over the desktop.
    ///
    /// When enabled, the window layer selects a composited alpha mode when the
    /// platform surface supports one.
    ///
    /// The renderer composites premultiplied colors and the retained target is
    /// copied to the surface unchanged, so the window asks for a premultiplied
    /// surface first. Metal offers only `PostMultiplied` besides `Opaque`, and
    /// a post-multiplied compositor multiplies the color channels by alpha
    /// again: on that backend semi-transparent pixels are composited darker
    /// than the application painted them. Fully opaque pixels are unaffected,
    /// so the error only shows where content is translucent.
    pub transparent: bool,
    /// Whether the window floats above normal desktop windows.
    pub always_on_top: bool,
    /// Whether the operating system draws a title bar and border.
    ///
    /// Disable this for a custom title bar. Use [`RedrawHandle::drag_window`]
    /// and [`RedrawHandle::resize_window`] from the view's pointer handling to
    /// keep native dragging, resizing, and platform snap behavior.
    pub decorations: bool,
    /// Requests an sRGB surface and linear-space blending.
    ///
    /// The default is gamma-space blending with a non-sRGB surface.
    pub srgb: bool,
    /// Presentation pacing preference.
    ///
    /// The selected mode may differ when the surface does not support the
    /// preferred one.
    pub present_mode: WindowPresentMode,
    /// Draws a Windows drop shadow behind a borderless window.
    ///
    /// Windows only; ignored on other platforms and when [`Self::decorations`]
    /// is `true`, because the native frame already provides a shadow. This is
    /// intended for custom title bars built with `decorations = false`.
    ///
    /// [`WindowOptions::unsupported_options`] reports the option when the
    /// platform does not implement it and when the window keeps its native
    /// frame.
    pub undecorated_shadow: bool,
    /// Enables Windows Snap Layouts for an application-drawn maximize button.
    ///
    /// Windows only; ignored on other platforms. After the window opens, call
    /// [`RedrawHandle::set_snap_layout_button`] with the button rectangle in
    /// physical client pixels. While that rectangle is set, hovering it lets
    /// Windows show the Snap Layouts flyout, and a click maximizes or restores
    /// The view does not receive pointer events for that
    /// rectangle; paint the button without hover state.
    ///
    /// [`WindowOptions::unsupported_options`] reports the option on a platform
    /// that does not implement it.
    pub snap_layouts: bool,
    /// Color of client pixels that no frame covers.
    ///
    /// Windows only; ignored on other platforms. The swapchain is larger than
    /// the window, and a resize can show a window rectangle for one refresh
    /// before the frame painted for it. Those pixels use this color instead
    /// of black, so set it to the application background. It also erases
    /// newly exposed client area during native resizes. `None` leaves the
    /// platform default.
    pub background: Option<[u8; 3]>,
    /// Resizes the window from the application instead of the native modal
    /// resize loop.
    ///
    /// Windows only; ignored elsewhere, and ignored for a window that is not
    /// resizable, because there is no border to drag and the outer band stays
    /// an ordinary client area. [`WindowOptions::unsupported_options`] reports
    /// the option in both cases.
    ///
    /// The drag clamps to [`Self::min_size`] and [`Self::max_size`], scaled
    /// from logical pixels by the live window DPI, instead of a minimum of its
    /// own: `min_size: None` lets the drag shrink the window arbitrarily small.
    /// Every pointer move during a border
    /// drag lays out and paints the view for the new size, then commits the
    /// window rectangle together with that frame. The window never shows a
    /// size the view has not painted, so there is no uncovered strip that the
    /// content has to catch up with. The price is that the frame edge trails
    /// the pointer by the time it takes to paint one frame.
    ///
    /// Frame and content only share a compositor frame when the swapchain
    /// belongs to a composition visual, which requires the DirectX 12
    /// backend. That backend is tried first; set `WGPU_BACKEND` to choose
    /// another one. With a swapchain tied to the window, the frame is resized
    /// first and the content follows one refresh later.
    ///
    /// The native modal loop is not used: it blocks the event loop until the
    /// mouse is released. Snapping a window by dragging its border to a
    /// screen edge is lost with it.
    ///
    /// [`WindowOptions::unsupported_options`] reports the option on a platform
    /// that does not implement it.
    pub custom_resize: bool,
    /// Number of samples per pixel the scene is drawn with.
    ///
    /// The default of one draws without antialiasing. A count of four draws
    /// into a multisampled attachment that the renderer resolves into the
    /// retained target, so the edges of the shapes in the scene are
    /// antialiased. Only one and four are supported.
    ///
    /// A count other than one or four is refused when the window is created,
    /// and the window layer reports the refusal as
    /// [`WindowError::Render`]. The field is public, so the count cannot be
    /// checked while it is set: an application that wants to know before it
    /// opens a window compares the count against one and four itself.
    ///
    /// A multisampled window repaints the whole frame, because the resolve
    /// writes every pixel of the target.
    pub sample_count: u32,
    /// macOS unified full-size-content-view transparent titlebar height in
    /// logical points.
    ///
    /// macOS only; ignored on other platforms and when [`Self::decorations`] is
    /// `false`. When set, the window keeps its native rounded frame, drop
    /// shadow, resize borders, and traffic-light buttons, while extending the
    /// client view under a transparent titlebar and vertically centering the
    /// traffic lights inside this height.
    pub unified_titlebar_height: Option<u32>,
    /// Optional initial dark (`true`) or light (`false`) native window
    /// appearance hint (macOS `NSAppearance`).
    pub dark_appearance: Option<bool>,
    /// Optional window and taskbar icon as straight-alpha RGBA8 pixels
    /// `(rgba, width, height)`.
    pub icon: Option<(Vec<u8>, u32, u32)>,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "Meneau".to_string(),
            width: 1100,
            height: 720,
            position: None,
            min_size: Some((320, 240)),
            max_size: None,
            resizable: true,
            transparent: false,
            always_on_top: false,
            decorations: true,
            srgb: false,
            present_mode: WindowPresentMode::Vsync,
            undecorated_shadow: false,
            snap_layouts: false,
            background: None,
            custom_resize: false,
            sample_count: 1,
            unified_titlebar_height: None,
            dark_appearance: None,
            icon: None,
        }
    }
}

impl WindowOptions {
    /// Creates options with a title and the default size.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Sets the initial logical size.
    pub fn with_size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Sets the initial outer window position in logical desktop pixels.
    ///
    /// See [`WindowOptions::position`]: the position is not clamped to the
    /// monitors that are attached when the window opens.
    pub fn with_position(mut self, x: i32, y: i32) -> Self {
        self.position = Some(meneau_core::DesktopPoint(x, y));
        self
    }

    /// Places the window in desktop coordinates.
    pub fn with_desktop_position(mut self, point: meneau_core::DesktopPoint) -> Self {
        self.position = Some(point);
        self
    }
    /// Sets the minimum inner client size in logical pixels.
    pub fn with_min_size(mut self, width: u32, height: u32) -> Self {
        self.min_size = Some((width, height));
        self
    }

    /// Sets the maximum inner client size in logical pixels.
    pub fn with_max_size(mut self, width: u32, height: u32) -> Self {
        self.max_size = Some((width, height));
        self
    }

    /// Controls whether the user can resize the window.
    pub fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Enables or disables desktop alpha transparency for the window surface.
    pub fn with_transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }

    /// Keeps the window floating above regular desktop windows when `true`.
    pub fn with_always_on_top(mut self, always_on_top: bool) -> Self {
        self.always_on_top = always_on_top;
        self
    }

    /// Sets the window and taskbar icon from straight-alpha RGBA8 pixels.
    pub fn with_icon(mut self, rgba: Vec<u8>, width: u32, height: u32) -> Self {
        self.icon = Some((rgba, width, height));
        self
    }

    /// Sets the number of samples per pixel the scene is drawn with.
    ///
    /// The default of one draws without antialiasing. A count of four
    /// antialiases the edges of the shapes in the scene. Only one and four
    /// are supported.
    ///
    /// A count other than one or four is not refused here: the builder
    /// cannot fail, so the refusal happens when the window is created and
    /// the window layer reports it as [`WindowError::Render`].
    pub fn with_multisampling(mut self, sample_count: u32) -> Self {
        self.sample_count = sample_count;
        self
    }

    /// Shows or hides the operating-system title bar and border.
    pub fn with_decorations(mut self, decorations: bool) -> Self {
        self.decorations = decorations;
        self
    }

    /// Requests an sRGB surface and linear-space blending.
    ///
    /// The renderer then converts scene colors to linear space before it
    /// blends them, and the sRGB target encodes them again. The CPU renderer
    /// always composites in the encoded space, so it does not reproduce the
    /// pixels of an sRGB surface.
    pub fn with_srgb(mut self, srgb: bool) -> Self {
        self.srgb = srgb;
        self
    }

    /// Sets the presentation pacing preference.
    pub fn with_present_mode(mut self, present_mode: WindowPresentMode) -> Self {
        self.present_mode = present_mode;
        self
    }

    /// Draws a Windows drop shadow behind a borderless window.
    ///
    /// See [`WindowOptions::undecorated_shadow`]. This has no effect when
    /// decorations are enabled or on other platforms, and
    /// [`WindowOptions::unsupported_options`] reports the option in that
    /// case.
    pub fn with_undecorated_shadow(mut self, shadow: bool) -> Self {
        self.undecorated_shadow = shadow;
        self
    }

    /// Enables Windows Snap Layouts for an application-drawn maximize button.
    ///
    /// See [`WindowOptions::snap_layouts`]. This is a no-op on other platforms.
    ///
    /// [`WindowOptions::unsupported_options`] reports the option on a platform
    /// that does not implement it.
    pub fn with_snap_layouts(mut self, enabled: bool) -> Self {
        self.snap_layouts = enabled;
        self
    }

    /// Sets the color of client pixels that no frame covers.
    ///
    /// See [`WindowOptions::background`]. Windows only; ignored elsewhere.
    ///
    /// [`WindowOptions::unsupported_options`] reports the option on a platform
    /// that does not implement it.
    pub fn with_background(mut self, color: [u8; 3]) -> Self {
        self.background = Some(color);
        self
    }

    /// Resizes the window from the application instead of the native modal
    /// resize loop.
    ///
    /// See [`WindowOptions::custom_resize`]. Windows only; ignored elsewhere.
    ///
    /// [`WindowOptions::unsupported_options`] reports the option on a platform
    /// that does not implement it.
    pub fn with_custom_resize(mut self, enabled: bool) -> Self {
        self.custom_resize = enabled;
        self
    }

    /// Enables a native macOS unified full-size-content-view transparent
    /// titlebar with traffic lights vertically centered within `height`
    /// logical points.
    ///
    /// See [`WindowOptions::unified_titlebar_height`]. Ignored on non-macOS
    /// platforms and when decorations are disabled.
    pub fn with_unified_titlebar(mut self, height: u32) -> Self {
        self.unified_titlebar_height = Some(height);
        self
    }

    /// Configures an integrated custom titlebar of `height` logical pixels
    /// using the native strategy of each operating system:
    ///
    /// - **macOS**: keeps native rounded window corners, drop shadow, resize
    ///   borders, fullscreen/tiling, and vertically centered traffic-light
    ///   buttons over a transparent full-size-content-view titlebar.
    /// - **Windows**: removes the standard titlebar frame and enables the
    ///   borderless drop shadow and application-driven smooth resize when
    ///   resizable.
    /// - **Linux / other**: disables native decorations so the application
    ///   renders its own titlebar.
    ///
    /// Query [`RedrawHandle::titlebar_metrics`] at render time to reserve any
    /// OS-owned traffic-light inset and determine whether to render custom
    /// minimize/maximize/close buttons.
    pub fn with_integrated_titlebar(mut self, height: u32) -> Self {
        #[cfg(target_os = "macos")]
        {
            self.decorations = true;
            self.unified_titlebar_height = Some(height.max(32));
        }
        #[cfg(windows)]
        {
            let _ = height;
            self.decorations = false;
            self.undecorated_shadow = true;
            self.custom_resize = self.resizable;
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = height;
            self.decorations = false;
        }
        self
    }

    /// Sets the initial native dark (`true`) or light (`false`) window chrome
    /// appearance (macOS `NSAppearance`).
    pub fn with_dark_appearance(mut self, dark: bool) -> Self {
        self.dark_appearance = Some(dark);
        self
    }

    /// Returns the options this platform does not honor.
    ///
    /// The Windows-only options are accepted on every platform so that
    /// application code stays portable. A platform that does not implement one
    /// of them ignores it, and this method reports the ignored options instead
    /// of leaving the application to notice that the effect never appeared.
    ///
    /// An option that the window itself drops is reported as well: the drop
    /// shadow is drawn behind a borderless window, so a window that keeps its
    /// native frame never gets one, and the application-driven resize drives a
    /// window border, so a window that is not resizable never gets one either.
    ///
    /// ```
    /// use meneau_window::{PlatformFeature, WindowOptions};
    ///
    /// let mut options = WindowOptions::new("app");
    /// options.snap_layouts = true;
    /// assert_eq!(
    ///     options
    ///         .unsupported_options()
    ///         .contains(&PlatformFeature::SnapLayouts),
    ///     !PlatformFeature::SnapLayouts.is_supported(),
    /// );
    /// ```
    pub fn unsupported_options(&self) -> Vec<PlatformFeature> {
        let mut unsupported = Vec::new();
        for (feature, requested) in [
            (PlatformFeature::SnapLayouts, self.snap_layouts),
            (PlatformFeature::UndecoratedShadow, self.undecorated_shadow),
            (PlatformFeature::BackgroundColor, self.background.is_some()),
            (PlatformFeature::CustomResize, self.custom_resize),
            (
                PlatformFeature::UnifiedTitlebar,
                self.unified_titlebar_height.is_some(),
            ),
        ] {
            // The shadow is drawn behind a borderless window, so a window
            // that keeps its native frame drops it: the frame already casts
            // a shadow.
            //
            // A window the user cannot resize has no border to drag, so the
            // application-driven resize is not installed for it.
            //
            // A unified macOS titlebar keeps the native frame and traffic
            // lights, so a borderless window drops it.
            let dropped_by_the_window = (feature == PlatformFeature::UndecoratedShadow
                && self.decorations)
                || (feature == PlatformFeature::CustomResize && !self.resizable)
                || (feature == PlatformFeature::UnifiedTitlebar && !self.decorations);
            if requested && (!feature.is_supported() || dropped_by_the_window) {
                unsupported.push(feature);
            }
        }
        unsupported
    }
}

/// The inner client size bounds a custom resize drag clamps to, in physical
/// pixels, for `scale_factor`.
///
/// The custom resize path drives the window rectangle itself, so it cannot
/// rely on the platform to clamp the size: it applies these bounds instead,
/// and they come from [`WindowOptions::min_size`] and
/// [`WindowOptions::max_size`] rather than from a minimum of the window's
/// own. A `None` bound stays open: the minimum becomes a single physical
/// pixel, which is the smallest rectangle a window can commit, and the
/// maximum becomes unbounded. A logical bound is scaled when the drag
/// starts, so a live DPI change reaches the clamp.
///
/// Only the Windows resize path needs the bounds, so they are compiled there
/// and in tests; the test build keeps them checkable on every platform.
#[cfg(any(windows, test))]
pub(crate) fn resize_inner_bounds_px(
    min_size: Option<(u32, u32)>,
    max_size: Option<(u32, u32)>,
    scale_factor: f64,
) -> ((i32, i32), (i32, i32)) {
    fn scaled(size: (u32, u32), scale: f64) -> (i32, i32) {
        (
            (f64::from(size.0) * scale).round().max(1.0) as i32,
            (f64::from(size.1) * scale).round().max(1.0) as i32,
        )
    }
    // A scale factor the platform reports as zero, negative, or not finite
    // would turn every logical bound into a zero-length physical one.
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    (
        min_size.map_or((1, 1), |size| scaled(size, scale)),
        max_size.map_or((i32::MAX, i32::MAX), |size| scaled(size, scale)),
    )
}

/// Platform-resolved layout metrics and button ownership for an integrated
/// custom titlebar created with [`WindowOptions::with_integrated_titlebar`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TitlebarMetrics {
    /// Leading (left) horizontal logical-pixel inset reserved from the left
    /// window edge for OS-drawn window buttons (e.g. macOS traffic lights).
    /// Collapses to `0.0` in native fullscreen and on platforms without
    /// leading OS controls.
    pub leading_inset: f32,
    /// Trailing (right) horizontal logical-pixel inset reserved for OS-drawn
    /// window buttons.
    pub trailing_inset: f32,
    /// Whether the application should render its own minimize / maximize /
    /// close window buttons (`false` when the OS renders native controls such
    /// as macOS traffic lights; `true` on borderless Windows/Linux frames).
    pub draw_window_controls: bool,
}

impl TitlebarMetrics {
    /// Returns the integrated titlebar metrics for the current platform given
    /// `fullscreen` state and active `ui_scale`.
    pub fn for_current_platform(fullscreen: bool, ui_scale: f32) -> Self {
        #[cfg(target_os = "macos")]
        {
            let leading_inset = if fullscreen {
                0.0
            } else {
                (crate::macos_window::TRAFFIC_LIGHT_CONTAINER_WIDTH as f32) / ui_scale.max(0.5)
            };
            Self {
                leading_inset,
                trailing_inset: 0.0,
                draw_window_controls: false,
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (fullscreen, ui_scale);
            Self {
                leading_inset: 0.0,
                trailing_inset: 0.0,
                draw_window_controls: true,
            }
        }
    }
}

/// A physical viewport and its scale factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
    /// Physical pixels per logical pixel.
    pub scale_factor: f64,
}

impl Viewport {
    /// Returns the size in logical pixels.
    pub fn logical_size(self) -> (f32, f32) {
        let scale = self.scale_factor.max(f64::EPSILON) as f32;
        (self.width as f32 / scale, self.height as f32 / scale)
    }
}

/// Timing and work counts for one presented frame.
///
/// The timings cover CPU-side work only. GPU execution is asynchronous and is
/// not included in `encode`, `present`, or `total`.
#[derive(Clone, Copy, Debug)]
pub struct FrameStats {
    /// One-based number of frames presented by this window.
    pub frame: u64,
    /// Framebuffer width in physical pixels.
    pub width: u32,
    /// Framebuffer height in physical pixels.
    pub height: u32,
    /// Time from the earliest input event handled since the previous presented
    /// frame through return of [`wgpu::Queue::present`] for this frame.
    ///
    /// This is an in-process measurement: it starts when winit delivers the
    /// event, not when the OS queued it, and ends when `present` returns, not
    /// when the compositor displays the pixel. `None` means no input was
    /// handled before this frame.
    pub input_to_present: Option<Duration>,
    /// Time between completion of this frame's [`wgpu::Queue::present`] and
    /// completion of the previous presented frame's `present`.
    ///
    /// `None` for the first presented frame. This includes surface acquire and
    /// present throttling, so it is the useful interval for frame pacing. The
    /// return time jitters around the vblank phase; sustained cadence and the
    /// count of intervals above 1.5 refreshes are stronger drop-frame signals
    /// than a p99 of individual intervals.
    pub since_last_frame: Option<Duration>,
    /// Accumulated foreground CPU time since the previous presentation, outside total.
    pub update: Duration,
    /// Preparation time excluding scene construction.
    ///
    /// Views use this phase for work that depends on the frame, such as
    /// shaping newly visible lines. Work done in resize or input callbacks is
    /// not included here.
    pub prepare: Duration,
    /// Time spent waiting for a surface texture.
    pub acquire: Duration,
    /// Display list construction, including layout, prepaint and paint.
    pub build: Duration,
    /// Application-reported layout time within [`FrameStats::build`].
    ///
    /// The window cannot infer this phase because layout is owned by the view.
    /// `None` means the application did not report it.
    pub layout: Option<Duration>,
    /// Application-reported paint/scene-building time within
    /// [`FrameStats::build`].
    ///
    /// `None` means the application did not report it.
    pub paint: Option<Duration>,
    /// Time spent creating the target view, building GPU instances, and
    /// submitting commands.
    pub encode: Duration,
    /// Time spent submitting the presented texture to the surface.
    pub present: Duration,
    /// Wall-clock time from the start of drawing through presentation.
    pub total: Duration,
    /// Scene commands across all frame layers.
    pub scene_commands: usize,
    /// CPU time encoding and submitting rendering work (same as encode).
    pub gpu_encode: Duration,
    /// Native scene runs across all layers.
    pub scene_text_runs: usize,
    /// Renderer work counts and atlas activity.
    ///
    /// `atlas_entries`, `atlas_pixels`, and `atlas_capacity_pixels` describe
    /// resident cache state after preparing the frame; they are not upload
    /// counts. `atlas_pixels` excludes padding and unused shelf space.
    pub render: RenderStats,
}

impl FrameStats {
    /// Formats the frame statistics as a single JSON object.
    ///
    /// Duration fields are milliseconds. Optional durations are `null` when
    /// unavailable. Renderer counters are nested under `"render"`. The schema
    /// is stable for diagnostics consumers and uses only numbers, strings, and
    /// `null`; it can be written directly to a trace or log line.
    pub fn to_json(&self) -> String {
        let input = json_millis(self.input_to_present);
        let interval = json_millis(self.since_last_frame);
        format!(
            concat!(
                "{{\"frame\":{},\"width\":{},\"height\":{},",
                "\"input_to_present_ms\":{},\"since_last_frame_ms\":{},",
                "\"update_ms\":{:.3},\"gpu_encode_ms\":{:.3},",
                "\"scene_text_runs\":{},",
                "\"prepare_ms\":{:.3},\"acquire_ms\":{:.3},",
                "\"build_ms\":{:.3},\"layout_ms\":{},\"paint_ms\":{},",
                "\"encode_ms\":{:.3},",
                "\"present_ms\":{:.3},\"total_ms\":{:.3},",
                "\"scene_commands\":{},",
                "\"render\":{{\"rects\":{},\"glyphs\":{},",
                "\"draw_calls\":{},\"damage_rects\":{},",
                "\"damage_pixels\":{},\"atlas_uploads\":{},",
                "\"instance_upload_bytes\":{},\"atlas_upload_bytes\":{},",
                "\"glyph_cache_hits\":{},",
                "\"atlas_entries\":{},\"atlas_pixels\":{},",
                "\"atlas_capacity_pixels\":{}}}}}"
            ),
            self.frame,
            self.width,
            self.height,
            input,
            interval,
            millis(self.update).0,
            millis(self.gpu_encode).0,
            self.scene_text_runs,
            millis(self.prepare).0,
            millis(self.acquire).0,
            millis(self.build).0,
            json_millis(self.layout),
            json_millis(self.paint),
            millis(self.encode).0,
            millis(self.present).0,
            millis(self.total).0,
            self.scene_commands,
            self.render.rects,
            self.render.glyphs,
            self.render.draw_calls,
            self.render.damage_rects,
            self.render.damage_pixels,
            self.render.atlas_uploads,
            self.render.instance_upload_bytes,
            self.render.atlas_upload_bytes,
            self.render.glyph_cache_hits,
            self.render.atlas_entries,
            self.render.atlas_pixels,
            self.render.atlas_capacity_pixels,
        )
    }
}

fn json_millis(duration: Option<Duration>) -> String {
    match duration {
        Some(duration) => format!("{:.3}", millis(duration).0),
        None => "null".to_owned(),
    }
}

impl fmt::Display for FrameStats {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "frame {} {}x{} | {}ms total | update {} prepare {} acquire {} build {} (layout {} paint {}) gpu_encode {} present {} | {} scene runs | input {} interval {} | {} rects {} glyphs {} draws | damage {} rects {} px | atlas +{} ({} B) hits {}",
            self.frame,
            self.width,
            self.height,
            millis(self.total),
            millis(self.update),
            millis(self.prepare),
            millis(self.acquire),
            millis(self.build),
            OptionalMillis(self.layout),
            OptionalMillis(self.paint),
            millis(self.gpu_encode),
            millis(self.present),
            self.scene_text_runs,
            OptionalMillis(self.input_to_present),
            OptionalMillis(self.since_last_frame),
            self.render.rects,
            self.render.glyphs,
            self.render.draw_calls,
            self.render.damage_rects,
            self.render.damage_pixels,
            self.render.atlas_uploads,
            self.render.atlas_upload_bytes,
            self.render.glyph_cache_hits,
        )
    }
}

struct Millis(f64);

impl fmt::Display for Millis {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 < 0.01 {
            write!(formatter, "{:.3}", self.0)
        } else {
            write!(formatter, "{:.2}", self.0)
        }
    }
}

struct OptionalMillis(Option<Duration>);

impl fmt::Display for OptionalMillis {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(duration) => fmt::Display::fmt(&millis(duration), formatter),
            None => formatter.write_str("—"),
        }
    }
}

fn millis(duration: Duration) -> Millis {
    Millis(duration.as_secs_f64() * 1000.0)
}

/// A resize edge or corner for a custom window border.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowResizeDirection {
    /// Right edge.
    East,
    /// Top edge.
    North,
    /// Top-right corner.
    NorthEast,
    /// Top-left corner.
    NorthWest,
    /// Bottom edge.
    South,
    /// Bottom-right corner.
    SouthEast,
    /// Bottom-left corner.
    SouthWest,
    /// Left edge.
    West,
}

impl From<WindowResizeDirection> for winit::window::ResizeDirection {
    fn from(direction: WindowResizeDirection) -> Self {
        match direction {
            WindowResizeDirection::East => Self::East,
            WindowResizeDirection::North => Self::North,
            WindowResizeDirection::NorthEast => Self::NorthEast,
            WindowResizeDirection::NorthWest => Self::NorthWest,
            WindowResizeDirection::South => Self::South,
            WindowResizeDirection::SouthEast => Self::SouthEast,
            WindowResizeDirection::SouthWest => Self::SouthWest,
            WindowResizeDirection::West => Self::West,
        }
    }
}

/// An error from window or surface setup.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WindowError {
    /// The event loop could not be created or run.
    #[error("event loop failed: {0}")]
    EventLoop(String),
    /// The window could not be created.
    #[error("window creation failed: {0}")]
    Window(String),
    /// A single-window application asked for a second window.
    #[error(
        "the single-window API cannot open a second window; use run_multi() for multiple windows"
    )]
    SingleWindow,
    /// A surface could not be created.
    #[error("surface failed: {0}")]
    Surface(String),
    /// No adapter was compatible with the window surface.
    #[error("no compatible GPU adapter: {0}")]
    NoAdapter(String),
    /// The GPU device could not be created.
    #[error("GPU device creation failed: {0}")]
    Device(String),
    /// The surface offers no format the renderer can present, or no default
    /// configuration for its size.
    ///
    /// A surface that lacks the requested color space is not reported: the
    /// window falls back to an 8-bit format of the other color space first.
    #[error("surface has no usable format")]
    UnsupportedSurface,
    /// The requested framebuffer is larger than the GPU can allocate.
    #[error(
        "surface {width}x{height} exceeds the GPU's maximum texture dimension \
         {max_texture_dimension}; reduce the window size or use a GPU with a larger limit"
    )]
    SurfaceTooLarge {
        /// Requested width in physical pixels.
        width: u32,
        /// Requested height in physical pixels.
        height: u32,
        /// Maximum 2D texture dimension supported by the device.
        max_texture_dimension: u32,
    },
    /// A frame failed to render.
    #[error("{0}")]
    Render(#[from] RenderError),
    /// Text shaping failed while updating the view.
    #[error("{0}")]
    Text(#[from] TextError),
}
