//! Input event payloads, capture/bubble propagation control, [`KeyAction`], and [`FocusId`].

use std::any::Any;
use std::sync::atomic::{AtomicU64, Ordering};

use meneau_core::{
    ClickCount, FileDropEvent, InputKey, Modifiers, Point, PointerButton, Rect, ScrollDelta,
};

/// Typed keyboard/command action dispatched along the focused element ancestor chain.
///
/// Distinct from [`UiAction`](crate::runtime::UiAction), which mutates a [`View`](crate::runtime::View)
/// through a [`Transaction`](crate::runtime::Transaction).
pub trait KeyAction: Any + Send + Sync + 'static {
    /// Human-readable action name for keymaps and debugging.
    fn action_name(&self) -> &'static str;

    /// Clones the action into a type-erased box.
    fn boxed_clone(&self) -> Box<dyn KeyAction>;
}

/// Propagation phase of an interactive event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EventPhase {
    /// Top-down capture phase (root toward target).
    Capture,
    /// Bottom-up bubble phase (target toward root).
    Bubble,
}

/// Controls propagation and default handling of an event listener.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventControl {
    pub(crate) scroll_pending: bool,
    stopped: bool,
    default_prevented: bool,
}

impl EventControl {
    /// Stops propagation to subsequent listeners along the event path.
    pub fn stop_propagation(&mut self) {
        self.stopped = true;
    }

    /// Prevents default framework behavior (such as focus transfer or text insertion).
    pub fn prevent_default(&mut self) {
        self.default_prevented = true;
    }

    /// Returns whether propagation was stopped.
    pub const fn is_stopped(self) -> bool {
        self.stopped
    }

    /// Returns whether default handling was prevented.
    pub const fn is_default_prevented(self) -> bool {
        self.default_prevented
    }
}

#[inline]
const fn relative_point(position: Point, bounds: Rect) -> Point {
    Point::new(position.x - bounds.x, position.y - bounds.y)
}

#[inline]
fn point_inside_bounds(position: Point, bounds: Rect) -> bool {
    !bounds.is_empty() && bounds.contains(position.x, position.y)
}

/// Logical-pixel mouse button press event.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct MouseDownEvent {
    /// Pointer position in logical window pixels.
    pub position: Point,
    /// Pointer position relative to the current listener's `bounds`.
    pub local_position: Point,
    /// Unclipped logical-pixel layout bounds of the current listener.
    pub bounds: Rect,
    /// Which button was pressed.
    pub button: PointerButton,
    /// Multi-click count (single/double/triple).
    pub click_count: ClickCount,
    /// Active keyboard modifiers at press time.
    pub modifiers: Modifiers,
}

impl MouseDownEvent {
    /// Creates a logical-pixel mouse button press event anchored at the window origin.
    pub const fn new(
        position: Point,
        button: PointerButton,
        click_count: ClickCount,
        modifiers: Modifiers,
    ) -> Self {
        Self {
            position,
            local_position: position,
            bounds: Rect::ZERO,
            button,
            click_count,
            modifiers,
        }
    }

    /// Returns a copy of this event localized to `bounds`.
    pub const fn with_bounds(mut self, bounds: Rect) -> Self {
        self.local_position = relative_point(self.position, bounds);
        self.bounds = bounds;
        self
    }

    /// Returns the pointer position relative to [`Self::bounds`].
    pub const fn local_position(&self) -> Point {
        self.local_position
    }

    /// Returns the unclipped layout bounds of the current listener.
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Returns whether [`Self::position`] lies inside [`Self::bounds`].
    #[must_use]
    pub fn is_inside(&self) -> bool {
        point_inside_bounds(self.position, self.bounds)
    }
}

/// Logical-pixel mouse move event.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct MouseMoveEvent {
    /// Pointer position in logical window pixels.
    pub position: Point,
    /// Pointer position relative to the current listener's `bounds`.
    pub local_position: Point,
    /// Unclipped logical-pixel layout bounds of the current listener.
    pub bounds: Rect,
    /// Active keyboard modifiers.
    pub modifiers: Modifiers,
}

impl MouseMoveEvent {
    /// Creates a logical-pixel mouse move event anchored at the window origin.
    pub const fn new(position: Point, modifiers: Modifiers) -> Self {
        Self {
            position,
            local_position: position,
            bounds: Rect::ZERO,
            modifiers,
        }
    }

    /// Returns a copy of this event localized to `bounds`.
    pub const fn with_bounds(mut self, bounds: Rect) -> Self {
        self.local_position = relative_point(self.position, bounds);
        self.bounds = bounds;
        self
    }

    /// Returns the pointer position relative to [`Self::bounds`].
    pub const fn local_position(&self) -> Point {
        self.local_position
    }

    /// Returns the unclipped layout bounds of the current listener.
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Returns whether [`Self::position`] lies inside [`Self::bounds`].
    #[must_use]
    pub fn is_inside(&self) -> bool {
        point_inside_bounds(self.position, self.bounds)
    }
}

/// Logical-pixel mouse button release event.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct MouseUpEvent {
    /// Pointer position in logical window pixels.
    pub position: Point,
    /// Pointer position relative to the current listener's `bounds`.
    pub local_position: Point,
    /// Unclipped logical-pixel layout bounds of the current listener.
    pub bounds: Rect,
    /// Which button was released.
    pub button: PointerButton,
    /// Active keyboard modifiers.
    pub modifiers: Modifiers,
}

impl MouseUpEvent {
    /// Creates a logical-pixel mouse button release event anchored at the window origin.
    pub const fn new(position: Point, button: PointerButton, modifiers: Modifiers) -> Self {
        Self {
            position,
            local_position: position,
            bounds: Rect::ZERO,
            button,
            modifiers,
        }
    }

    /// Returns a copy of this event localized to `bounds`.
    pub const fn with_bounds(mut self, bounds: Rect) -> Self {
        self.local_position = relative_point(self.position, bounds);
        self.bounds = bounds;
        self
    }

    /// Returns the pointer position relative to [`Self::bounds`].
    pub const fn local_position(&self) -> Point {
        self.local_position
    }

    /// Returns the unclipped layout bounds of the current listener.
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Returns whether [`Self::position`] lies inside [`Self::bounds`].
    #[must_use]
    pub fn is_inside(&self) -> bool {
        point_inside_bounds(self.position, self.bounds)
    }
}

/// Logical-pixel click event (press + release inside the same element).
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct ClickEvent {
    /// Release position in logical window pixels.
    pub position: Point,
    /// Release position relative to the current listener's `bounds`.
    pub local_position: Point,
    /// Unclipped logical-pixel layout bounds of the current listener.
    pub bounds: Rect,
    /// Which button completed the click.
    pub button: PointerButton,
    /// Multi-click count.
    pub click_count: ClickCount,
    /// Active keyboard modifiers.
    pub modifiers: Modifiers,
}

impl ClickEvent {
    /// Creates a logical-pixel click event anchored at the window origin.
    pub const fn new(
        position: Point,
        button: PointerButton,
        click_count: ClickCount,
        modifiers: Modifiers,
    ) -> Self {
        Self {
            position,
            local_position: position,
            bounds: Rect::ZERO,
            button,
            click_count,
            modifiers,
        }
    }

    /// Returns a copy of this event localized to `bounds`.
    pub const fn with_bounds(mut self, bounds: Rect) -> Self {
        self.local_position = relative_point(self.position, bounds);
        self.bounds = bounds;
        self
    }

    /// Returns the pointer position relative to [`Self::bounds`].
    pub const fn local_position(&self) -> Point {
        self.local_position
    }

    /// Returns the unclipped layout bounds of the current listener.
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Returns whether [`Self::position`] lies inside [`Self::bounds`].
    #[must_use]
    pub fn is_inside(&self) -> bool {
        point_inside_bounds(self.position, self.bounds)
    }
}

/// Logical-pixel scroll wheel event.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct ScrollEvent {
    /// Pointer position in logical window pixels.
    pub position: Point,
    /// Pointer position relative to the current listener's `bounds`.
    pub local_position: Point,
    /// Unclipped logical-pixel layout bounds of the current listener.
    pub bounds: Rect,
    /// Scroll delta.
    pub delta: ScrollDelta,
    /// Active keyboard modifiers.
    pub modifiers: Modifiers,
}

impl ScrollEvent {
    /// Creates a logical-pixel scroll wheel event anchored at the window origin.
    pub const fn new(position: Point, delta: ScrollDelta, modifiers: Modifiers) -> Self {
        Self {
            position,
            local_position: position,
            bounds: Rect::ZERO,
            delta,
            modifiers,
        }
    }

    /// Returns a copy of this event localized to `bounds`.
    pub const fn with_bounds(mut self, bounds: Rect) -> Self {
        self.local_position = relative_point(self.position, bounds);
        self.bounds = bounds;
        self
    }

    /// Returns the pointer position relative to [`Self::bounds`].
    pub const fn local_position(&self) -> Point {
        self.local_position
    }

    /// Returns the unclipped layout bounds of the current listener.
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Returns whether [`Self::position`] lies inside [`Self::bounds`].
    #[must_use]
    pub fn is_inside(&self) -> bool {
        point_inside_bounds(self.position, self.bounds)
    }
}

/// Native file drop event paired with listener-relative geometry when cursor coordinates are known.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct LocalFileDropEvent {
    /// Underlying file drop event payload.
    pub event: FileDropEvent,
    /// Last known logical window cursor position, if available.
    pub position: Option<Point>,
    /// Cursor position relative to [`Self::bounds`], if [`Self::position`] is available.
    pub local_position: Option<Point>,
    /// Unclipped logical-pixel layout bounds of the current listener.
    pub bounds: Rect,
}

impl LocalFileDropEvent {
    /// Wraps a [`FileDropEvent`] with optional window cursor position and listener `bounds`.
    pub fn new(event: FileDropEvent, position: Option<Point>, bounds: Rect) -> Self {
        let local_position = position.map(|pos| relative_point(pos, bounds));
        Self {
            event,
            position,
            local_position,
            bounds,
        }
    }

    /// Returns a copy of this event localized to `bounds`.
    pub fn with_bounds(mut self, bounds: Rect) -> Self {
        self.local_position = self.position.map(|pos| relative_point(pos, bounds));
        self.bounds = bounds;
        self
    }

    /// Returns the window cursor position, if known.
    #[must_use]
    pub const fn position(&self) -> Option<Point> {
        self.position
    }

    /// Returns the cursor position relative to [`Self::bounds`], if known.
    #[must_use]
    pub const fn local_position(&self) -> Option<Point> {
        self.local_position
    }

    /// Returns the unclipped layout bounds of the current listener.
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Returns whether a known cursor position lies inside [`Self::bounds`].
    #[must_use]
    pub fn is_inside(&self) -> bool {
        self.position
            .is_some_and(|pos| point_inside_bounds(pos, self.bounds))
    }
}

/// Keyboard press event routed along the focused element chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyDownEvent {
    /// Key that was pressed.
    pub key: InputKey,
    /// Active modifiers.
    pub modifiers: Modifiers,
    /// Whether this event is an OS auto-repeat.
    pub repeat: bool,
}

impl KeyDownEvent {
    /// Creates a keyboard press event.
    #[must_use]
    pub const fn new(key: InputKey, modifiers: Modifiers, repeat: bool) -> Self {
        Self {
            key,
            modifiers,
            repeat,
        }
    }
}

/// Committed keyboard text event routed along the focused element chain.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextInputEvent {
    /// UTF-8 text committed by the keyboard.
    pub text: String,
}

impl TextInputEvent {
    /// Creates a committed keyboard text input event.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }
}

/// Input-method (IME) composition update routed along the focused element chain.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImeUpdate {
    /// The platform enabled IME input for the window.
    Enabled,
    /// Active preedit text changed; an empty string cancels composition.
    Preedit {
        /// Current preedit composition text.
        text: String,
        /// Optional UTF-8 byte range of the IME caret/selection inside `text`.
        cursor: Option<(usize, usize)>,
    },
    /// The IME committed final text into the document.
    Commit(String),
    /// IME input was disabled or the window lost focus.
    Disabled,
}

/// Stable identifier for programmatic and interactive keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FocusId(u64);

static NEXT_FOCUS_ID: AtomicU64 = AtomicU64::new(1);

impl FocusId {
    /// Allocates a fresh, globally unique [`FocusId`].
    pub fn new() -> Self {
        Self(NEXT_FOCUS_ID.fetch_add(1, Ordering::Relaxed))
    }
}

impl Default for FocusId {
    fn default() -> Self {
        Self::new()
    }
}
