//! Native macOS (`AppKit`) window integration: unified full-size-content-view
//! titlebar, centered traffic-light buttons, dynamic `NSAppearance` and window
//! background sync, native titlebar double-click action, and top menu bar.

use std::cell::RefCell;
use std::sync::Mutex;

use objc2::mutability::MainThreadOnly;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSApplication, NSColor, NSEventModifierFlags, NSFullScreenWindowMask, NSMenu, NSMenuItem,
    NSTitlebarSeparatorStyle, NSView, NSWindow, NSWindowButton,
};
use objc2_foundation::{
    MainThreadMarker, NSObject, NSPoint, NSProcessInfo, NSRect, NSSize, NSString, NSUserDefaults,
    ns_string,
};
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::handles::WindowUserEvent;

/// Default horizontal inset (in logical points) from the left window edge to
/// the Close traffic-light button inside a unified titlebar.
const TRAFFIC_LIGHT_LEFT_INSET: f64 = 16.0;
/// Center-to-center spacing (in logical points) between adjacent 12pt
/// traffic-light buttons on macOS 15 and earlier.
const TRAFFIC_LIGHT_PITCH_COMPACT: f64 = 20.0;
/// Native center-to-center spacing (in logical points) between adjacent 14pt
/// traffic-light buttons on macOS 26+.
const TRAFFIC_LIGHT_PITCH_LARGE: f64 = 23.0;

static QUIT_PROXY: Mutex<Option<EventLoopProxy<WindowUserEvent>>> = Mutex::new(None);

thread_local! {
    /// Retains the singleton Objective-C target for the macOS Quit menu item
    /// (`NSMenuItem::setTarget` holds a weak reference).
    static MENU_TARGET: RefCell<Option<Retained<MeneauMenuTarget>>> = const { RefCell::new(None) };
}

declare_class!(
    struct MeneauMenuTarget;

    // SAFETY: `NSObject` is the standard root superclass with no extra ivar
    // requirements, and `MainThreadOnly` matches AppKit's main-thread menu
    // dispatch guarantee.
    unsafe impl ClassType for MeneauMenuTarget {
        type Super = NSObject;
        type Mutability = MainThreadOnly;
        const NAME: &'static str = "MeneauMenuTarget";
    }

    impl DeclaredClass for MeneauMenuTarget {}

    // SAFETY: Exposes `meneauRequestQuit:` as a standard Objective-C action
    // selector invoked on the main thread when the Quit menu item fires.
    unsafe impl MeneauMenuTarget {
        #[method(meneauRequestQuit:)]
        fn request_quit(&self, _sender: Option<&AnyObject>) {
            dispatch_quit_request();
        }
    }
);

fn menu_target(mtm: MainThreadMarker) -> Retained<MeneauMenuTarget> {
    MENU_TARGET.with(|slot| {
        let mut guard = slot.borrow_mut();
        if let Some(existing) = guard.as_ref() {
            return existing.clone();
        }
        // SAFETY: `mtm.alloc()` allocates an uninitialized `MeneauMenuTarget`
        // (`NSObject` subclass) on the main thread and `init` initializes it.
        let created: Retained<MeneauMenuTarget> = unsafe { msg_send_id![mtm.alloc(), init] };
        *guard = Some(created.clone());
        created
    })
}

fn dispatch_quit_request() {
    let proxy = QUIT_PROXY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some(proxy) = proxy {
        let _ = proxy.send_event(WindowUserEvent::QuitRequested);
    }
}

/// Clears the active macOS menu quit proxy when the event loop shuts down.
pub(crate) fn clear_quit_proxy() {
    *QUIT_PROXY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// Resolves the AppKit `NSWindow` backing `window`.
fn ns_window_for(window: &Window) -> Option<Retained<NSWindow>> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    let view_ptr = appkit.ns_view.as_ptr().cast::<NSView>();
    // SAFETY: `winit` guarantees `appkit.ns_view` is a live `NSView` owned by
    // `window` for the duration of this borrow, and all callers run on the
    // AppKit main thread inside the winit event loop.
    let view: &NSView = unsafe { view_ptr.as_ref()? };
    view.window()
}

/// Returns `true` when `window` is currently in native macOS fullscreen mode.
pub(crate) fn is_fullscreen(window: &Window) -> bool {
    let Some(ns_window) = ns_window_for(window) else {
        return window.fullscreen().is_some();
    };
    ns_window.styleMask().contains(NSFullScreenWindowMask)
}

/// Toggles native macOS fullscreen space transition (`NSWindow::toggleFullScreen`).
pub(crate) fn toggle_fullscreen(window: &Window) {
    if let Some(ns_window) = ns_window_for(window) {
        ns_window.toggleFullScreen(None);
    }
}

/// Performs the user's configured macOS titlebar double-click action
/// (`AppleActionOnDoubleClick` in `NSUserDefaults`: `"Minimize"`, `"None"`, or
/// `"Maximize"` / zoom).
pub(crate) fn perform_titlebar_double_click(window: &Window) {
    let Some(ns_window) = ns_window_for(window) else {
        return;
    };
    // SAFETY: `NSUserDefaults::standardUserDefaults` and `stringForKey` are
    // standard thread-safe Foundation calls taking a static `NSString`.
    let action = unsafe {
        let defaults = NSUserDefaults::standardUserDefaults();
        defaults
            .stringForKey(ns_string!("AppleActionOnDoubleClick"))
            .map(|value| value.to_string())
    };
    match action.as_deref() {
        Some("Minimize") => {
            // SAFETY: `ns_window` is a valid main-thread `NSWindow`.
            unsafe { ns_window.performMiniaturize(None) };
        }
        Some("None") => {}
        _ => {
            // SAFETY: `ns_window` is a valid main-thread `NSWindow`.
            unsafe { ns_window.performZoom(None) };
        }
    }
}

/// Sets the native AppKit window background color (`NSWindow.backgroundColor`)
/// so live resize reveals the application background instead of white/black.
pub(crate) fn set_background_color(window: &Window, rgb: [u8; 3]) {
    let Some(ns_window) = ns_window_for(window) else {
        return;
    };
    let r = f64::from(rgb[0]) / 255.0;
    let g = f64::from(rgb[1]) / 255.0;
    let b = f64::from(rgb[2]) / 255.0;
    // SAFETY: `colorWithSRGBRed_green_blue_alpha` takes plain `CGFloat` channels
    // and returns a newly retained `NSColor`.
    let color = unsafe { NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0) };
    ns_window.setBackgroundColor(Some(&color));
}

/// Switches the native AppKit `NSAppearance` of `window` between Dark Aqua and
/// Light Aqua so traffic lights, shadows, and native sheets match the app theme.
pub(crate) fn set_appearance(window: &Window, dark: bool) {
    let Some(ns_window) = ns_window_for(window) else {
        return;
    };
    // SAFETY: `NSAppearanceNameDarkAqua` and `NSAppearanceNameAqua` are static
    // AppKit appearance name constants, and `ns_window` lives on the main thread.
    unsafe {
        let name = if dark {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        };
        if let Some(appearance) = NSAppearance::appearanceNamed(name) {
            ns_window.setAppearance(Some(&appearance));
        }
    }
}

/// Unhides and activates the macOS application, deminiaturizes `window` if
/// needed, and brings it forward as the key window.
pub(crate) fn show_and_focus(window: &Window) {
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: `unhideWithoutActivation` and `activateIgnoringOtherApps`
        // are standard main-thread `NSApplication` activation calls.
        unsafe {
            app.unhideWithoutActivation();
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
        }
    }
    if let Some(ns_window) = ns_window_for(window) {
        // SAFETY: `ns_window` is a valid main-thread `NSWindow`.
        unsafe {
            ns_window.deminiaturize(None);
        }
        ns_window.makeKeyAndOrderFront(None);
    }
}

/// Safe leading inset (in logical points) reserved from the left window edge
/// for the three traffic-light buttons (accommodates both 12pt buttons at 20pt
/// pitch and macOS 26's 14pt buttons at 23pt pitch with right edge 76pt).
pub(crate) const TRAFFIC_LIGHT_CONTAINER_WIDTH: f64 = 82.0;

/// Repositions the three native macOS traffic-light buttons vertically centered
/// inside a unified full-size-content-view titlebar of `titlebar_height` points.
///
/// The `NSTitlebarContainerView` and `NSTitlebarView` remain full window width
/// while AppKit's decorative titlebar chrome subviews (`_NSTitlebarDecorationView`)
/// are hidden so no rounded corner cap or bottom rim leaks over dimmed overlays
/// or custom top-bar content.
///
/// While the window is in native fullscreen mode, AppKit owns the auto-hiding
/// fullscreen titlebar and this function leaves the buttons untouched.
pub(crate) fn layout_traffic_lights(window: &Window, titlebar_height: f32) {
    let height = f64::from(titlebar_height);
    if !height.is_finite() || height < 24.0 {
        return;
    }
    let Some(ns_window) = ns_window_for(window) else {
        return;
    };
    if ns_window.styleMask().contains(NSFullScreenWindowMask) {
        return;
    }

    let Some(close) = ns_window.standardWindowButton(NSWindowButton::NSWindowCloseButton) else {
        return;
    };
    let Some(miniaturize) =
        ns_window.standardWindowButton(NSWindowButton::NSWindowMiniaturizeButton)
    else {
        return;
    };
    let Some(zoom) = ns_window.standardWindowButton(NSWindowButton::NSWindowZoomButton) else {
        return;
    };

    // SAFETY: `superview` returns the retained parent `NSView` in the AppKit
    // window chrome hierarchy (`NSTitlebarView` -> `NSTitlebarContainerView` ->
    // `NSThemeFrame`) on the main thread.
    let Some(titlebar_view) = (unsafe { close.superview() }) else {
        return;
    };
    // SAFETY: Same main-thread AppKit view hierarchy traversal as above.
    let Some(titlebar_container) = (unsafe { titlebar_view.superview() }) else {
        return;
    };

    // Hide sibling titlebar decoration subviews (e.g. macOS 26's
    // `_NSTitlebarDecorationView`) so AppKit never draws a translucent top
    // border cap or bottom hairline over custom full-size content or modals.
    let mut hid_decoration = false;
    // SAFETY: `subviews`, `isHidden`, and `setHidden` are main-thread AppKit
    // `NSView` operations on child views owned by `titlebar_container`.
    unsafe {
        let container_subviews = titlebar_container.subviews();
        for subview in container_subviews {
            if !std::ptr::eq(Retained::as_ptr(&subview), Retained::as_ptr(&titlebar_view))
                && !subview.isHidden()
            {
                subview.setHidden(true);
                hid_decoration = true;
            }
        }
    }

    let window_frame = ns_window.frame();
    let container_width = window_frame.size.width.max(TRAFFIC_LIGHT_CONTAINER_WIDTH);
    let container_y = (window_frame.size.height - height).max(0.0);
    let button_size = close.frame().size;
    let pitch = if button_size.width >= 13.5 {
        TRAFFIC_LIGHT_PITCH_LARGE
    } else {
        TRAFFIC_LIGHT_PITCH_COMPACT
    };
    let backing_scale = window.scale_factor().max(1.0);
    let button_y = (((height - button_size.height) * 0.5) * backing_scale).round() / backing_scale;

    let close_x = TRAFFIC_LIGHT_LEFT_INSET;
    let mini_x = TRAFFIC_LIGHT_LEFT_INSET + pitch;
    let zoom_x = TRAFFIC_LIGHT_LEFT_INSET + pitch * 2.0;

    // Fast path: skip mutating AppKit view frames when already positioned
    // accurately (e.g., during steady-state RedrawRequested ticks).
    let cur_container = titlebar_container.frame();
    let cur_view = titlebar_view.frame();
    let cur_close = close.frame().origin;
    let cur_mini = miniaturize.frame().origin;
    let cur_zoom = zoom.frame().origin;
    if !hid_decoration
        && (cur_container.origin.y - container_y).abs() < 0.25
        && (cur_container.size.height - height).abs() < 0.25
        && (cur_container.size.width - container_width).abs() < 0.25
        && (cur_view.size.width - container_width).abs() < 0.25
        && (cur_view.size.height - height).abs() < 0.25
        && (cur_close.x - close_x).abs() < 0.25
        && (cur_close.y - button_y).abs() < 0.25
        && (cur_mini.x - mini_x).abs() < 0.25
        && (cur_mini.y - button_y).abs() < 0.25
        && (cur_zoom.x - zoom_x).abs() < 0.25
        && (cur_zoom.y - button_y).abs() < 0.25
    {
        return;
    }

    let container_frame = NSRect::new(
        NSPoint::new(0.0, container_y),
        NSSize::new(container_width, height),
    );
    let view_frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(container_width, height));

    // SAFETY: Updating view frames on the main thread inside AppKit's titlebar
    // container sizes the full-width transparent titlebar strip so the traffic
    // lights are never clipped below the default 32pt height while AppKit
    // continues forwarding clicks outside the buttons to `contentView`.
    unsafe {
        titlebar_container.setFrame(container_frame);
        titlebar_view.setFrame(view_frame);
    }

    for (x, button) in [(close_x, &close), (mini_x, &miniaturize), (zoom_x, &zoom)] {
        // SAFETY: Repositioning standard window buttons within their parent
        // `NSTitlebarView` on the main thread preserves native hover, tooltips,
        // and macOS window tiling menus on the green Zoom button.
        unsafe {
            button.setFrameOrigin(NSPoint::new(x, button_y));
        }
    }

    // SAFETY: Marks the resized AppKit titlebar views dirty on the main thread
    // so repositioned traffic lights repaint immediately.
    unsafe {
        titlebar_view.setNeedsDisplay(true);
        titlebar_container.setNeedsDisplay(true);
    }
}

/// Applies initial macOS window configuration after creation.
pub(crate) fn configure_window(
    window: &Window,
    background: Option<[u8; 3]>,
    dark_appearance: Option<bool>,
    unified_titlebar_height: Option<f32>,
) {
    if let Some(rgb) = background {
        set_background_color(window, rgb);
    }
    if let Some(dark) = dark_appearance {
        set_appearance(window, dark);
    }
    if let Some(height) = unified_titlebar_height {
        if let Some(ns_window) = ns_window_for(window) {
            ns_window.setTitlebarAppearsTransparent(true);
            ns_window.setMovableByWindowBackground(false);
            // SAFETY: Suppresses the native macOS hairline titlebar separator
            // so the application's own header divider renders cleanly.
            unsafe {
                ns_window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
            }
        }
        layout_traffic_lights(window, height);
    }
}

/// Installs a native macOS top menu bar with the application's display name and
/// a standard `Window` menu (`Minimize`, `Zoom`, `Toggle Full Screen`,
/// `Bring All to Front`).
///
/// Only macOS system-level shortcuts (`⌘H`, `⌥⌘H`, `⌘Q`, `⌘M`, `⌃⌘F`) are bound
/// as `NSMenuItem` key equivalents so editor and application shortcuts (`⌘C`,
/// `⌘V`, `⌘K`, `⌘P`, `⌘S`, `⌘,`, etc.) continue flowing straight into winit's
/// keyboard event handler.
pub(crate) fn install_app_menu(app_title: &str, proxy: EventLoopProxy<WindowUserEvent>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    *QUIT_PROXY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(proxy);
    let app = NSApplication::sharedApplication(mtm);
    let menubar = NSMenu::new(mtm);
    let target = menu_target(mtm);

    let display_name = if app_title.trim().is_empty() {
        NSProcessInfo::processInfo().processName()
    } else {
        NSString::from_str(app_title)
    };

    // Application menu (app display name, etc.)
    let app_menu_item = NSMenuItem::new(mtm);
    menubar.addItem(&app_menu_item);
    // SAFETY: `mtm.alloc()` allocates a fresh `NSMenu` on the main thread with a valid `NSString`.
    let app_menu = unsafe { NSMenu::initWithTitle(mtm.alloc(), &display_name) };

    let about_title = ns_string!("About ").stringByAppendingString(&display_name);
    let about_item = make_menu_item(
        mtm,
        &about_title,
        Some(sel!(orderFrontStandardAboutPanel:)),
        "",
        None,
    );

    // SAFETY: `mtm.alloc()` allocates a fresh `NSMenu` on the main thread with a static `NSString`.
    let services_menu = unsafe { NSMenu::initWithTitle(mtm.alloc(), ns_string!("Services")) };
    let services_item = make_menu_item(mtm, ns_string!("Services"), None, "", None);
    services_item.setSubmenu(Some(&services_menu));

    let hide_title = ns_string!("Hide ").stringByAppendingString(&display_name);
    let hide_item = make_menu_item(mtm, &hide_title, Some(sel!(hide:)), "h", None);
    let hide_others_item = make_menu_item(
        mtm,
        ns_string!("Hide Others"),
        Some(sel!(hideOtherApplications:)),
        "h",
        Some(
            NSEventModifierFlags::NSEventModifierFlagOption
                | NSEventModifierFlags::NSEventModifierFlagCommand,
        ),
    );
    let show_all_item = make_menu_item(
        mtm,
        ns_string!("Show All"),
        Some(sel!(unhideAllApplications:)),
        "",
        None,
    );

    let quit_title = ns_string!("Quit ").stringByAppendingString(&display_name);
    let quit_item = make_menu_item(mtm, &quit_title, Some(sel!(meneauRequestQuit:)), "q", None);
    // SAFETY: `target` is retained in `MENU_TARGET` for the process lifetime
    // and implements `meneauRequestQuit:` on the AppKit main thread.
    unsafe {
        quit_item.setTarget(Some(&target));
    }

    app_menu.addItem(&about_item);
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&services_item);
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&hide_item);
    app_menu.addItem(&hide_others_item);
    app_menu.addItem(&show_all_item);
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&quit_item);
    app_menu_item.setSubmenu(Some(&app_menu));

    // Standard macOS `Window` menu (also enables native macOS window tiling items).
    let window_menu_item = NSMenuItem::new(mtm);
    menubar.addItem(&window_menu_item);
    // SAFETY: `mtm.alloc()` allocates a fresh `NSMenu` on the main thread with a static `NSString`.
    let window_menu = unsafe { NSMenu::initWithTitle(mtm.alloc(), ns_string!("Window")) };

    let minimize_item = make_menu_item(
        mtm,
        ns_string!("Minimize"),
        Some(sel!(performMiniaturize:)),
        "m",
        None,
    );
    let zoom_item = make_menu_item(mtm, ns_string!("Zoom"), Some(sel!(performZoom:)), "", None);
    let fullscreen_item = make_menu_item(
        mtm,
        ns_string!("Enter Full Screen"),
        Some(sel!(toggleFullScreen:)),
        "f",
        Some(
            NSEventModifierFlags::NSEventModifierFlagControl
                | NSEventModifierFlags::NSEventModifierFlagCommand,
        ),
    );
    let bring_all_item = make_menu_item(
        mtm,
        ns_string!("Bring All to Front"),
        Some(sel!(arrangeInFront:)),
        "",
        None,
    );

    window_menu.addItem(&minimize_item);
    window_menu.addItem(&zoom_item);
    window_menu.addItem(&NSMenuItem::separatorItem(mtm));
    window_menu.addItem(&fullscreen_item);
    window_menu.addItem(&NSMenuItem::separatorItem(mtm));
    window_menu.addItem(&bring_all_item);
    window_menu_item.setSubmenu(Some(&window_menu));

    // SAFETY: Main-thread AppKit menu bar registration on `NSApplication`.
    unsafe {
        app.setServicesMenu(Some(&services_menu));
        app.setWindowsMenu(Some(&window_menu));
        app.setMainMenu(Some(&menubar));
    }
}

fn make_menu_item(
    mtm: MainThreadMarker,
    title: &NSString,
    action: Option<Sel>,
    key_equivalent: &str,
    modifiers: Option<NSEventModifierFlags>,
) -> Retained<NSMenuItem> {
    let key = NSString::from_str(key_equivalent);
    // SAFETY: `mtm.alloc()` allocates a fresh `NSMenuItem` on the main thread
    // and initializes it with valid `NSString` titles and an optional selector.
    let item =
        unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), title, action, &key) };
    if let Some(mask) = modifiers {
        item.setKeyEquivalentModifierMask(mask);
    }
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_quit_without_active_event_loop_is_noop() {
        clear_quit_proxy();
        dispatch_quit_request();
    }
}
