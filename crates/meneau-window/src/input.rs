//! Platform-to-core input, keyboard, pointer, touch, cursor, and IME translation.

use std::collections::BTreeSet;
use std::time::Instant;

use meneau_core::{
    CursorIcon, InputKey, KeyState, Modifiers, Point, PointerButton, PointerContact, PointerEvent,
    PointerId, PointerTilt, Rect, ScrollDelta, SystemColorScheme,
};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{
    DeviceEvent as WinitDeviceEvent, ElementState, Ime, MouseButton, MouseScrollDelta,
};
use winit::keyboard::{Key as WinitKey, NamedKey as WinitNamedKey};
use winit::window::CursorIcon as WinitCursorIcon;

#[cfg(doc)]
use crate::WindowView;
#[cfg(windows)]
use crate::custom_resize;
/// An input-method event for the focused text field.
///
/// Preedit text is composition state and must not be inserted into the
/// document. Insert [`ImeEvent::Commit`] as one edit and clear the preedit.
/// Cursor offsets are byte offsets into the preedit string.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImeEvent {
    /// The platform enabled IME input for the window.
    Enabled,
    /// The composition string changed. An empty string clears the preedit.
    Preedit {
        /// The preedit string.
        text: String,
        /// Byte range of the IME cursor or selection within `text`.
        cursor: Option<(usize, usize)>,
    },
    /// Text that should be inserted once.
    Commit(String),
    /// IME input stopped; clear any preedit.
    ///
    /// The window layer emits this when the platform disables IME input and
    /// when the window loses focus.
    Disabled,
}

/// The IME enabled state the window records after the platform delivered
/// `event`.
///
/// The window enables IME itself, but a platform can also disable it without
/// being asked: macOS does it when the input source changes, and a Wayland
/// text-input object can be destroyed under the window. The event is the
/// authority on the platform state, so a disable is recorded even when the
/// window had asked for IME. `sync_ime` then asks for it again when the view
/// still wants IME, instead of leaving it off until the next focus change.
pub(crate) fn ime_allowed_after(event: &ImeEvent, allowed: bool) -> bool {
    match event {
        ImeEvent::Disabled => false,
        _ => allowed,
    }
}

pub(crate) fn convert_ime(event: Ime) -> ImeEvent {
    match event {
        Ime::Enabled => ImeEvent::Enabled,
        Ime::Preedit(text, cursor) => ImeEvent::Preedit { text, cursor },
        Ime::Commit(text) => ImeEvent::Commit(text),
        Ime::Disabled => ImeEvent::Disabled,
    }
}

/// A change in the devices attached to the system, or in its power state.
///
/// These events describe the machine rather than the content of a window, so
/// the window layer delivers them to every window. An application that cares
/// about a display being plugged in, or about the machine going to sleep,
/// receives them through [`WindowView::device_event`].
///
/// Not every platform reports every variant. A variant a platform never
/// raises is simply never delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeviceEvent {
    /// A device was connected to the system.
    ///
    /// This reports the arrival of an input device. A display that is
    /// plugged in is reported as [`DeviceEvent::DisplaysChanged`].
    Added,
    /// A device was disconnected from the system.
    ///
    /// This reports the removal of an input device. A display that is
    /// unplugged is reported as [`DeviceEvent::DisplaysChanged`].
    Removed,
    /// The set of attached displays changed.
    ///
    /// A display was plugged in or unplugged, or the desktop resolution
    /// changed. The application can ask the window for the current monitor
    /// list and repaint for the new layout.
    DisplaysChanged,
    /// The system is about to suspend the application.
    ///
    /// The application should save what it cannot rebuild and stop work
    /// that does not need to survive the suspend.
    ///
    /// The operating system stops the event loop while the machine sleeps,
    /// so this notification can reach the application only after it wakes
    /// up. Treat it as a hint that a suspend happened rather than as a
    /// deadline the application has to meet.
    Suspending,
    /// The application was resumed after a suspend.
    ///
    /// Timings measured before the suspend are stale and a surface may
    /// have been lost, so the application should rebuild what it needs.
    ///
    /// One suspend produces one resume: a resume that arrives without a
    /// suspend before it is not reported, because nothing was suspended.
    Resumed,
}

/// Translates a platform device event into a [`DeviceEvent`].
///
/// The raw motion, button, and key device events are not forwarded: they
/// are the unfiltered hardware input that the window layer already turns
/// into window events, and a graphical application has no use for them.
pub(crate) fn convert_device_event(event: WinitDeviceEvent) -> Option<DeviceEvent> {
    match event {
        WinitDeviceEvent::Added => Some(DeviceEvent::Added),
        WinitDeviceEvent::Removed => Some(DeviceEvent::Removed),
        _ => None,
    }
}

pub(crate) fn convert_system_color_scheme(theme: winit::window::Theme) -> SystemColorScheme {
    match theme {
        winit::window::Theme::Light => SystemColorScheme::Light,
        winit::window::Theme::Dark => SystemColorScheme::Dark,
    }
}

pub(crate) fn convert_modifiers(state: winit::keyboard::ModifiersState) -> Modifiers {
    Modifiers {
        shift: state.shift_key(),
        control: state.control_key(),
        alt: state.alt_key(),
        meta: state.super_key(),
    }
}

/// Converts a platform key into the backend-neutral key set.
///
/// A character key keeps the character the keyboard layout produced, so
/// Shift+A arrives as `'A'` and Ctrl+A arrives as `'a'`. The modifiers
/// travel with the key in the same event, so a shortcut can tell Ctrl+S
/// from Ctrl+Shift+S without the character having been folded.
///
/// An application that matches shortcuts decides itself whether the case
/// matters: bind the character the layout produces to match it exactly, or
/// fold the case to match both.
///
/// A key that carries more than one character has no single key to report:
/// a platform that sends a whole word as one key has no shortcut to bind.
/// The text of such a key still reaches the view through
/// [`keyboard_input`].
pub(crate) fn convert_key(key: &WinitKey) -> Option<InputKey> {
    match key {
        WinitKey::Named(key) => match key {
            WinitNamedKey::ArrowUp => Some(InputKey::ArrowUp),
            WinitNamedKey::ArrowDown => Some(InputKey::ArrowDown),
            WinitNamedKey::ArrowLeft => Some(InputKey::ArrowLeft),
            WinitNamedKey::ArrowRight => Some(InputKey::ArrowRight),
            WinitNamedKey::PageUp => Some(InputKey::PageUp),
            WinitNamedKey::PageDown => Some(InputKey::PageDown),
            WinitNamedKey::Home => Some(InputKey::Home),
            WinitNamedKey::End => Some(InputKey::End),
            WinitNamedKey::Backspace => Some(InputKey::Backspace),
            WinitNamedKey::Delete => Some(InputKey::Delete),
            WinitNamedKey::Escape => Some(InputKey::Escape),
            WinitNamedKey::Tab => Some(InputKey::Tab),
            WinitNamedKey::Enter => Some(InputKey::Enter),
            WinitNamedKey::Space => Some(InputKey::Space),
            WinitNamedKey::F1 => Some(InputKey::Function(1)),
            WinitNamedKey::F2 => Some(InputKey::Function(2)),
            WinitNamedKey::F3 => Some(InputKey::Function(3)),
            WinitNamedKey::F4 => Some(InputKey::Function(4)),
            WinitNamedKey::F5 => Some(InputKey::Function(5)),
            WinitNamedKey::F6 => Some(InputKey::Function(6)),
            WinitNamedKey::F7 => Some(InputKey::Function(7)),
            WinitNamedKey::F8 => Some(InputKey::Function(8)),
            WinitNamedKey::F9 => Some(InputKey::Function(9)),
            WinitNamedKey::F10 => Some(InputKey::Function(10)),
            WinitNamedKey::F11 => Some(InputKey::Function(11)),
            WinitNamedKey::F12 => Some(InputKey::Function(12)),
            WinitNamedKey::F13 => Some(InputKey::Function(13)),
            WinitNamedKey::F14 => Some(InputKey::Function(14)),
            WinitNamedKey::F15 => Some(InputKey::Function(15)),
            WinitNamedKey::F16 => Some(InputKey::Function(16)),
            WinitNamedKey::F17 => Some(InputKey::Function(17)),
            WinitNamedKey::F18 => Some(InputKey::Function(18)),
            WinitNamedKey::F19 => Some(InputKey::Function(19)),
            WinitNamedKey::F20 => Some(InputKey::Function(20)),
            WinitNamedKey::F21 => Some(InputKey::Function(21)),
            WinitNamedKey::F22 => Some(InputKey::Function(22)),
            WinitNamedKey::F23 => Some(InputKey::Function(23)),
            WinitNamedKey::F24 => Some(InputKey::Function(24)),
            WinitNamedKey::F25 => Some(InputKey::Function(25)),
            WinitNamedKey::F26 => Some(InputKey::Function(26)),
            WinitNamedKey::F27 => Some(InputKey::Function(27)),
            WinitNamedKey::F28 => Some(InputKey::Function(28)),
            WinitNamedKey::F29 => Some(InputKey::Function(29)),
            WinitNamedKey::F30 => Some(InputKey::Function(30)),
            WinitNamedKey::F31 => Some(InputKey::Function(31)),
            WinitNamedKey::F32 => Some(InputKey::Function(32)),
            WinitNamedKey::F33 => Some(InputKey::Function(33)),
            WinitNamedKey::F34 => Some(InputKey::Function(34)),
            WinitNamedKey::F35 => Some(InputKey::Function(35)),
            _ => None,
        },
        WinitKey::Character(text) => {
            let mut characters = text.chars();
            let first = characters.next()?;
            if characters.next().is_some() {
                return None;
            }
            Some(InputKey::Character(first))
        }
        _ => None,
    }
}

/// The text and the key one keyboard input produced.
pub(crate) struct KeyboardInput {
    pub(crate) batch: meneau_core::InputBatchId,
    /// The text the input inserted.
    pub(crate) text: Option<String>,
    /// The key the input reported, if it has a single one.
    pub(crate) key: Option<InputKey>,
    /// Whether the key was pressed or released.
    pub(crate) state: KeyState,
}

/// Reads one keyboard input.
///
/// The text does not depend on the key. A platform that sends a whole word
/// as one key, such as the macOS keyboard with a modifier that produces
/// several characters at once, has no single key to report, and the text it
/// carries still reaches the view. Only the key is left out then.
pub(crate) fn keyboard_input(
    logical_key: &WinitKey,
    text: Option<&str>,
    state: ElementState,
    modifiers: Modifiers,
    ime_composing: bool,
) -> KeyboardInput {
    let (key_state, text) = match state {
        ElementState::Pressed => (
            KeyState::Pressed,
            direct_input(text, modifiers, ime_composing),
        ),
        ElementState::Released => (KeyState::Released, None),
    };
    static NEXT_BATCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    KeyboardInput {
        batch: meneau_core::InputBatchId(
            NEXT_BATCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        ),
        text,
        key: convert_key(logical_key),
        state: key_state,
    }
}

pub(crate) fn convert_pointer_button(button: MouseButton) -> PointerButton {
    match button {
        MouseButton::Left => PointerButton::Left,
        MouseButton::Right => PointerButton::Right,
        MouseButton::Middle => PointerButton::Middle,
        MouseButton::Back => PointerButton::Back,
        MouseButton::Forward => PointerButton::Forward,
        MouseButton::Other(button) => PointerButton::Other(button),
    }
}

pub(crate) fn pointer_position(position: PhysicalPosition<f64>) -> Point {
    Point::new(position.x as f32, position.y as f32)
}

/// Converts a winit touch/pen sample into optional pressure and tilt.
pub(crate) fn pointer_contact(touch: &winit::event::Touch) -> PointerContact {
    PointerContact::new(
        touch.force.and_then(normalized_pressure),
        pen_tilt(touch.id),
    )
}

/// Normalizes a platform force into `0.0..=1.0`, rejecting non-finite values.
pub(crate) fn normalized_pressure(force: winit::event::Force) -> Option<f32> {
    let normalized = force.normalized();
    normalized
        .is_finite()
        .then_some(normalized.clamp(0.0, 1.0) as f32)
}

/// Queries Windows pen tilt, which winit does not forward.
#[cfg(windows)]
pub(crate) fn pen_tilt(pointer_id: u64) -> Option<PointerTilt> {
    use windows_sys::Win32::UI::Input::Pointer::{GetPointerPenInfo, POINTER_PEN_INFO};
    use windows_sys::Win32::UI::WindowsAndMessaging::{PEN_MASK_TILT_X, PEN_MASK_TILT_Y};

    let pointer_id = u32::try_from(pointer_id).ok()?;
    let mut info = POINTER_PEN_INFO::default();
    // SAFETY: `info` is an initialized `POINTER_PEN_INFO` and the call only
    // fills it in. The pointer id comes from the pointer the window is
    // tracking, and the call reports failure instead of writing on error.
    if unsafe { GetPointerPenInfo(pointer_id, &mut info) } == 0 {
        return None;
    }
    let x = (info.penMask & PEN_MASK_TILT_X != 0).then_some(info.tiltX as f32);
    let y = (info.penMask & PEN_MASK_TILT_Y != 0).then_some(info.tiltY as f32);
    Some(PointerTilt::new(x?, y?))
}

#[cfg(not(windows))]
pub(crate) fn pen_tilt(_pointer_id: u64) -> Option<PointerTilt> {
    None
}

/// WinIT touch ids are backend-defined. Offset them away from
/// [`PointerId::MOUSE`] so a touch never aliases the mouse.
pub(crate) fn touch_pointer_id(touch_id: u64) -> PointerId {
    PointerId::new(touch_id.saturating_add(1))
}

/// Tracks active touch contacts so duplicate and stale phases are ignored.
#[derive(Default)]
pub(crate) struct TouchPointers {
    active: BTreeSet<u64>,
}

impl TouchPointers {
    pub(crate) fn start(&mut self, id: u64) -> bool {
        self.active.insert(id)
    }

    pub(crate) fn is_active(&self, id: u64) -> bool {
        self.active.contains(&id)
    }

    pub(crate) fn end(&mut self, id: u64) -> bool {
        self.active.remove(&id)
    }

    pub(crate) fn cancel_all(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.active).into_iter().collect()
    }
}

/// The pointer event that stands in for a mouse button transition whose
/// position is unknown.
///
/// The cursor position is unknown until the first cursor move reaches the
/// window, so a press that arrives before that has no place to land. The
/// pointer is cancelled rather than the press being dropped without a word,
/// so the application can tell that the platform delivered a click the view
/// never saw.
pub(crate) fn unknown_position_event(pointer_id: PointerId) -> PointerEvent {
    PointerEvent::Cancelled { pointer_id }
}

pub(crate) fn pointer_inside_window(position: Point, size: PhysicalSize<u32>) -> bool {
    Rect::new(0.0, 0.0, size.width as f32, size.height as f32).contains(position.x, position.y)
}

/// Returns the earlier of two deadlines.
///
/// The event loop waits for the earliest deadline it knows about, so a
/// paced frame and a pending timer share one wake-up.
pub(crate) fn earliest_deadline(first: Option<Instant>, second: Instant) -> Option<Instant> {
    Some(first.map_or(second, |first| first.min(second)))
}

/// Returns whether a redraw would have no visible destination to present to.
pub(crate) fn redraw_is_suppressed(occluded: bool, minimized: Option<bool>) -> bool {
    occluded || minimized == Some(true)
}

/// Filters keyboard text before it reaches a view as [`InputEvent::Text`].
///
/// Winit reports the unmodified character for Ctrl/Cmd shortcuts (Ctrl+C
/// yields `"c"`), so command-modified text must not be inserted as well as
/// dispatched as a shortcut. Ctrl+Alt is allowed because it is AltGr on
/// layouts that use it to type characters.
pub(crate) fn direct_input(
    text: Option<&str>,
    modifiers: Modifiers,
    ime_composing: bool,
) -> Option<String> {
    let command = modifiers.meta || (modifiers.control && !modifiers.alt);
    if command || ime_composing {
        return None;
    }
    text.and_then(direct_text)
}

/// Removes control characters from keyboard text.
///
/// Enter and Tab produce control text on some platforms; they are commands,
/// not editable characters. Printable characters and spaces survive.
pub(crate) fn direct_text(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    (!text.is_empty()).then_some(text)
}

pub(crate) fn convert_scroll(delta: MouseScrollDelta, scale_factor: f64) -> ScrollDelta {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => ScrollDelta::Lines { x, y },
        MouseScrollDelta::PixelDelta(position) => {
            let scale = scale_factor.max(f64::EPSILON);
            ScrollDelta::Pixels {
                x: (position.x / scale) as f32,
                y: (position.y / scale) as f32,
            }
        }
    }
}

#[cfg(windows)]
pub(crate) fn resize_cursor_for(direction: custom_resize::Direction) -> CursorIcon {
    let horizontal = direction.left || direction.right;
    let vertical = direction.top || direction.bottom;
    if horizontal && vertical {
        if (direction.left && direction.top) || (direction.right && direction.bottom) {
            CursorIcon::ResizeNwSe
        } else {
            CursorIcon::ResizeNeSw
        }
    } else if horizontal {
        CursorIcon::ResizeHorizontal
    } else {
        CursorIcon::ResizeVertical
    }
}

pub(crate) fn convert_cursor_icon(icon: CursorIcon) -> WinitCursorIcon {
    match icon {
        CursorIcon::Default => WinitCursorIcon::Default,
        CursorIcon::Pointer => WinitCursorIcon::Pointer,
        CursorIcon::Text => WinitCursorIcon::Text,
        CursorIcon::ResizeHorizontal => WinitCursorIcon::EwResize,
        CursorIcon::ResizeVertical => WinitCursorIcon::NsResize,
        CursorIcon::ResizeNwSe => WinitCursorIcon::NwseResize,
        CursorIcon::ResizeNeSw => WinitCursorIcon::NeswResize,
        CursorIcon::NotAllowed => WinitCursorIcon::NotAllowed,
        _ => WinitCursorIcon::Default,
    }
}
