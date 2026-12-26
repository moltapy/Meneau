//! Backend-neutral input events.
//!
//! The window layer translates platform events into these values before they
//! reach a view. Positions and scroll amounts are in physical window pixels or
//! logical pixels as documented on each type; no platform event types appear
//! in this API. Native file drags arrive as [`FileDropEvent`] values; internal
//! drag-and-drop is built from [`PointerEvent`] and [`PointerCapture`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::Point;

/// Keyboard modifiers held during an input event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    /// Shift is held.
    pub shift: bool,
    /// Control is held.
    pub control: bool,
    /// Alt is held.
    pub alt: bool,
    /// The Windows key or Command key is held.
    pub meta: bool,
}

impl Modifiers {
    /// No modifiers held.
    pub const NONE: Self = Self {
        shift: false,
        control: false,
        alt: false,
        meta: false,
    };

    /// Shift held.
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };

    /// Control held.
    pub const CONTROL: Self = Self {
        control: true,
        ..Self::NONE
    };

    /// Alt held.
    pub const ALT: Self = Self {
        alt: true,
        ..Self::NONE
    };

    /// The Windows key or Command key held.
    pub const META: Self = Self {
        meta: true,
        ..Self::NONE
    };

    /// The platform's primary shortcut modifier (`Command` on macOS, `Control`
    /// on Windows and Linux).
    pub const PRIMARY: Self = if cfg!(target_os = "macos") {
        Self::META
    } else {
        Self::CONTROL
    };

    /// The platform's primary shortcut modifier combined with `Shift`.
    pub const PRIMARY_SHIFT: Self = Self {
        shift: true,
        ..Self::PRIMARY
    };

    /// Returns `true` when the platform's primary shortcut modifier is held
    /// (`Command` on macOS, `Control` elsewhere).
    pub const fn primary(self) -> bool {
        if cfg!(target_os = "macos") {
            self.meta
        } else {
            self.control
        }
    }

    /// Returns `true` when an OS-level command modifier is held that should not
    /// be forwarded as raw terminal/PTY text (`Command` on macOS, `false`
    /// elsewhere).
    pub const fn is_platform_command(self) -> bool {
        cfg!(target_os = "macos") && self.meta
    }
}

/// Selects a platform-native shortcut label at compile time (`macos` on macOS,
/// `standard` on Windows and Linux).
#[inline]
pub const fn platform_shortcut(macos: &'static str, standard: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        macos
    } else {
        standard
    }
}

/// Formats a portable shortcut specification (using `Primary+`, `Ctrl+`,
/// `Alt+`, `Shift+`, `Enter`) into the active operating system's native glyph
/// convention (`⌘⇧F`, `⌃\``, `⌥\\`, `⌘↵` on macOS; `Ctrl+Shift+F`, `Ctrl+\``,
/// `Alt+\\`, `Ctrl+Enter` on Windows/Linux).
pub fn format_shortcut(spec: &str) -> String {
    if cfg!(target_os = "macos") {
        let mut out = spec
            .replace("Primary+", "⌘")
            .replace("Ctrl+", "⌃")
            .replace("Alt+", "⌥")
            .replace("Shift+", "⇧");
        if out.contains(['⌘', '⌃', '⌥', '⇧']) {
            out = out.replace("Enter", "↵");
        }
        out
    } else {
        spec.replace("Primary+", "Ctrl+")
    }
}

/// Whether a key transition is a press or a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KeyState {
    /// The key was pressed.
    Pressed,
    /// The key was released.
    Released,
}

/// A key Meneau routes to views.
///
/// This is intentionally a small, backend-neutral set. Printable text arrives
/// through [`InputEvent::Text`] or IME events; [`InputKey::Character`] exists
/// so shortcuts can bind printable keys without exposing platform key codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum InputKey {
    /// Up arrow.
    ArrowUp,
    /// Down arrow.
    ArrowDown,
    /// Left arrow.
    ArrowLeft,
    /// Right arrow.
    ArrowRight,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Home.
    Home,
    /// End.
    End,
    /// Backspace.
    Backspace,
    /// Delete.
    Delete,
    /// Escape.
    Escape,
    /// Tab.
    Tab,
    /// Enter or Return.
    Enter,
    /// Space.
    Space,
    /// A function key, numbered from 1 through 35.
    ///
    /// The range is deliberately bounded even though the variant can carry any
    /// `u8`; keymap parsing rejects values outside `1..=35`.
    Function(u8),
    /// A single logical character from the active keyboard layout.
    ///
    /// The character is the one the layout produced: `Shift+A` arrives as
    /// `'A'` and `Ctrl+A` arrives as `'a'`. The modifiers travel with the
    /// key in the same event, so a shortcut can tell `Ctrl+S` from
    /// `Ctrl+Shift+S` without the character having been folded.
    ///
    /// A shortcut that wants to match either case folds it itself; the
    /// keymap compares letter chords without regard to case.
    ///
    /// This variant is intended for shortcuts, not text insertion.
    Character(char),
}

/// A scroll amount in lines or logical pixels.
///
/// Positive values move content right and down, revealing content to the left
/// and above. This follows the platform convention used by `winit`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ScrollDelta {
    /// Scroll by a number of lines.
    Lines {
        /// Horizontal lines.
        x: f32,
        /// Vertical lines.
        y: f32,
    },
    /// Scroll by logical pixels.
    Pixels {
        /// Horizontal logical pixels.
        x: f32,
        /// Vertical logical pixels.
        y: f32,
    },
}

/// A direction for an accessibility or keyboard scroll request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScrollDirection {
    /// Reveal earlier content.
    Up,
    /// Reveal later content.
    Down,
    /// Reveal content to the left.
    Left,
    /// Reveal content to the right.
    Right,
}

/// The amount scrolled by one [`ScrollDirection`] request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScrollUnit {
    /// One item, line, or character, or an approximation of one.
    #[default]
    Item,
    /// The amount of content that fits in the viewport.
    Page,
}

/// A mouse button delivered in a [`PointerEvent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PointerButton {
    /// The primary button.
    Left,
    /// The secondary button.
    Right,
    /// The middle button.
    Middle,
    /// The back navigation button.
    Back,
    /// The forward navigation button.
    Forward,
    /// A platform-specific button.
    Other(u16),
}

/// Identifies one pointer device or contact.
///
/// A mouse uses [`PointerId::MOUSE`]. Touch and pen backends assign a distinct
/// id per contact, so a view can keep independent drag state for each pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PointerId(u64);

impl PointerId {
    /// The mouse pointer.
    pub const MOUSE: Self = Self(0);

    /// Creates a pointer id from a backend-defined number.
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns the backend-defined number.
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl Default for PointerId {
    fn default() -> Self {
        Self::MOUSE
    }
}

/// The number of consecutive clicks represented by one press or release.
///
/// A value of [`ClickCount::SINGLE`] is an ordinary click. Backends that detect
/// multi-click gestures use [`ClickCount::DOUBLE`] or [`ClickCount::TRIPLE`].
/// Consecutive clicks beyond the third start over at a single click.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClickCount(u8);

impl ClickCount {
    /// One click.
    pub const SINGLE: Self = Self(1);
    /// Two consecutive clicks.
    pub const DOUBLE: Self = Self(2);
    /// Three consecutive clicks.
    pub const TRIPLE: Self = Self(3);

    /// Returns the numeric count.
    pub const fn get(self) -> u8 {
        self.0
    }

    /// Returns whether this is a single click.
    pub const fn is_single(self) -> bool {
        self.0 == 1
    }

    /// Returns whether this is a double click.
    pub const fn is_double(self) -> bool {
        self.0 == 2
    }

    /// Returns whether this is a triple click.
    pub const fn is_triple(self) -> bool {
        self.0 == 3
    }

    const fn next(self) -> Self {
        if self.0 >= Self::TRIPLE.0 {
            Self::SINGLE
        } else {
            Self(self.0 + 1)
        }
    }
}

impl Default for ClickCount {
    fn default() -> Self {
        Self::SINGLE
    }
}

/// Distinguishes consecutive clicks for one pointer and button.
///
/// The tracker is backend-neutral: callers supply a monotonic timestamp and
/// positions in the same coordinate space used for hit testing. A press starts
/// a new count; a release within the movement threshold records a completed
/// click for the next press. Moving beyond the threshold or calling
/// [`ClickTracker::cancel`] breaks the chain.
///
/// The default interval is 500 ms and the default movement threshold is 4
/// physical pixels. Window backends using a scaled coordinate space should
/// pass a scaled threshold to [`ClickTracker::with_settings`].
#[derive(Clone, Debug)]
pub struct ClickTracker {
    interval: Duration,
    distance: f32,
    last: Vec<LastClick>,
    active: Vec<ActiveClick>,
}

impl ClickTracker {
    /// Default maximum time between start of consecutive clicks.
    pub const DEFAULT_INTERVAL: Duration = Duration::from_millis(500);
    /// Default maximum movement between click points.
    pub const DEFAULT_DISTANCE: f32 = 4.0;
    const MAX_LAST_CLICKS: usize = 8;

    /// Creates a tracker with the default interval and movement threshold.
    pub fn new() -> Self {
        Self::with_settings(Self::DEFAULT_INTERVAL, Self::DEFAULT_DISTANCE)
    }

    /// Creates a tracker with an explicit interval and movement threshold.
    ///
    /// A non-finite or non-positive distance is replaced by the default.
    pub fn with_settings(interval: Duration, distance: f32) -> Self {
        let distance = if distance.is_finite() && distance > 0.0 {
            distance
        } else {
            Self::DEFAULT_DISTANCE
        };
        Self {
            interval,
            distance,
            last: Vec::new(),
            active: Vec::new(),
        }
    }

    /// Returns the maximum time between consecutive clicks.
    pub const fn interval(&self) -> Duration {
        self.interval
    }

    /// Returns the maximum movement between consecutive clicks.
    pub const fn distance(&self) -> f32 {
        self.distance
    }

    /// Registers a press and returns its click count.
    ///
    /// A second press for the same pointer and button while the first is still
    /// down starts a new chain. Positions must use the same coordinate space as
    /// later calls to [`Self::pointer_moved`] and [`Self::release`].
    pub fn press(
        &mut self,
        pointer_id: PointerId,
        button: PointerButton,
        position: Point,
        at: Duration,
    ) -> ClickCount {
        let repeated = self
            .active
            .iter()
            .any(|click| click.pointer_id == pointer_id && click.button == button);
        let previous = self
            .last
            .iter()
            .find(|click| click.pointer_id == pointer_id && click.button == button)
            .copied();
        let chained = !repeated
            && previous.is_some_and(|previous| {
                at >= previous.pressed_at
                    && at.saturating_sub(previous.pressed_at) <= self.interval
                    && within(position, previous.position, self.distance)
            });
        if !chained {
            self.last
                .retain(|click| click.pointer_id != pointer_id || click.button != button);
        }
        let count = if chained {
            previous
                .expect("chained press has previous click")
                .count
                .next()
        } else {
            ClickCount::SINGLE
        };

        self.active
            .retain(|click| click.pointer_id != pointer_id || click.button != button);
        self.active.push(ActiveClick {
            pointer_id,
            button,
            position,
            pressed_at: at,
            count,
            moved: false,
        });
        count
    }

    /// Registers a release and returns the count from the matching press.
    ///
    /// A press that moved beyond the threshold still reports its count, but it
    /// does not start a new consecutive-click chain.
    pub fn release(
        &mut self,
        pointer_id: PointerId,
        button: PointerButton,
        position: Point,
        at: Duration,
    ) -> ClickCount {
        let Some(index) = self
            .active
            .iter()
            .position(|click| click.pointer_id == pointer_id && click.button == button)
        else {
            return ClickCount::SINGLE;
        };
        let active = self.active.swap_remove(index);
        let completed = !active.moved
            && at >= active.pressed_at
            && within(position, active.position, self.distance);
        if completed {
            if let Some(previous) = self
                .last
                .iter_mut()
                .find(|click| click.pointer_id == pointer_id && click.button == button)
            {
                *previous = LastClick {
                    pointer_id,
                    button,
                    position: active.position,
                    pressed_at: active.pressed_at,
                    count: active.count,
                };
            } else {
                if self.last.len() >= Self::MAX_LAST_CLICKS {
                    self.last.remove(0);
                }
                self.last.push(LastClick {
                    pointer_id,
                    button,
                    position: active.position,
                    pressed_at: active.pressed_at,
                    count: active.count,
                });
            }
        } else {
            self.last
                .retain(|click| click.pointer_id != pointer_id || click.button != button);
        }
        active.count
    }

    /// Marks an active press as moved when it leaves the click threshold.
    pub fn pointer_moved(&mut self, pointer_id: PointerId, position: Point) {
        if !self
            .active
            .iter()
            .any(|click| click.pointer_id == pointer_id)
        {
            return;
        }
        let distance = self.distance;
        for click in self
            .active
            .iter_mut()
            .filter(|click| click.pointer_id == pointer_id)
        {
            if !within(position, click.position, distance) {
                click.moved = true;
            }
        }
        let active = &self.active;
        self.last.retain(|click| {
            click.pointer_id != pointer_id
                || !active.iter().any(|active| {
                    active.pointer_id == pointer_id && active.button == click.button && active.moved
                })
        });
    }

    /// Forgets active and completed clicks for `pointer_id`.
    ///
    /// Call this when a pointer leaves without a release, when the window loses
    /// focus, or when a platform capture is cancelled.
    pub fn cancel(&mut self, pointer_id: PointerId) {
        self.active.retain(|click| click.pointer_id != pointer_id);
        self.last.retain(|click| click.pointer_id != pointer_id);
    }

    /// Forgets every active and completed click.
    pub fn reset(&mut self) {
        self.active.clear();
        self.last.clear();
    }
}

impl Default for ClickTracker {
    fn default() -> Self {
        Self::new()
    }
}

fn within(a: Point, b: Point, distance: f32) -> bool {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    dx.is_finite() && dy.is_finite() && dx * dx + dy * dy <= distance * distance
}

#[derive(Clone, Copy, Debug)]
struct ActiveClick {
    pointer_id: PointerId,
    button: PointerButton,
    position: Point,
    pressed_at: Duration,
    count: ClickCount,
    moved: bool,
}

#[derive(Clone, Copy, Debug)]
struct LastClick {
    pointer_id: PointerId,
    button: PointerButton,
    position: Point,
    pressed_at: Duration,
    count: ClickCount,
}

/// Per-pointer capture state for applications that route pointer input.
///
/// Capture is application-level: on a press, the application records the
/// target that should continue receiving moves and the matching release.
/// Subsequent events for that pointer are routed to the captured target even
/// when they leave the original element or window. Call [`Self::release`] with
/// the matching button, or [`Self::cancel`] on
/// [`PointerEvent::Cancelled`](crate::PointerEvent::Cancelled) and focus loss.
///
/// The target is an application-defined token, usually a widget id or
/// [`ElementKey`](crate::ElementKey). Capture stores no element tree and does
/// not perform hit testing.
///
/// ```
/// use meneau_core::{PointerButton, PointerCapture, PointerId};
///
/// let mut capture = PointerCapture::<u32>::new();
/// assert_eq!(
///     capture.capture(PointerId::MOUSE, PointerButton::Left, 7),
///     None
/// );
/// assert_eq!(capture.target(PointerId::MOUSE), Some(&7));
/// assert_eq!(
///     capture.release(PointerId::MOUSE, PointerButton::Left),
///     Some(7)
/// );
/// assert!(!capture.is_captured(PointerId::MOUSE));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointerCapture<T> {
    captures: Vec<CapturedPointer<T>>,
}

impl<T> PointerCapture<T> {
    /// Creates an empty capture set.
    pub const fn new() -> Self {
        Self {
            captures: Vec::new(),
        }
    }

    /// Captures `pointer_id` for `button` and returns the previous target.
    ///
    /// Capturing the same pointer again replaces its target and button.
    pub fn capture(
        &mut self,
        pointer_id: PointerId,
        button: PointerButton,
        target: T,
    ) -> Option<T> {
        if let Some(captured) = self
            .captures
            .iter_mut()
            .find(|captured| captured.pointer_id == pointer_id)
        {
            captured.button = button;
            Some(std::mem::replace(&mut captured.target, target))
        } else {
            self.captures.push(CapturedPointer {
                pointer_id,
                button,
                target,
            });
            None
        }
    }

    /// Returns the captured target for `pointer_id`.
    pub fn target(&self, pointer_id: PointerId) -> Option<&T> {
        self.captures
            .iter()
            .find(|captured| captured.pointer_id == pointer_id)
            .map(|captured| &captured.target)
    }

    /// Returns the button that owns the capture for `pointer_id`.
    pub fn button(&self, pointer_id: PointerId) -> Option<PointerButton> {
        self.captures
            .iter()
            .find(|captured| captured.pointer_id == pointer_id)
            .map(|captured| captured.button)
    }

    /// Returns whether `pointer_id` is captured.
    pub fn is_captured(&self, pointer_id: PointerId) -> bool {
        self.captures
            .iter()
            .any(|captured| captured.pointer_id == pointer_id)
    }

    /// Releases the capture for `pointer_id` when `button` matches.
    ///
    /// Releasing a different button leaves the capture active.
    pub fn release(&mut self, pointer_id: PointerId, button: PointerButton) -> Option<T> {
        let index = self
            .captures
            .iter()
            .position(|captured| captured.pointer_id == pointer_id && captured.button == button)?;
        Some(self.captures.swap_remove(index).target)
    }

    /// Cancels and returns the capture for `pointer_id`, regardless of button.
    pub fn cancel(&mut self, pointer_id: PointerId) -> Option<T> {
        let index = self
            .captures
            .iter()
            .position(|captured| captured.pointer_id == pointer_id)?;
        Some(self.captures.swap_remove(index).target)
    }

    /// Removes every capture.
    pub fn clear(&mut self) {
        self.captures.clear();
    }

    /// Returns the number of captured pointers.
    pub fn len(&self) -> usize {
        self.captures.len()
    }

    /// Returns whether no pointers are captured.
    pub fn is_empty(&self) -> bool {
        self.captures.is_empty()
    }
}

impl<T> Default for PointerCapture<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CapturedPointer<T> {
    pointer_id: PointerId,
    button: PointerButton,
    target: T,
}

/// Stylus or touch tilt in signed degrees.
///
/// Windows reports pen tilt around the X and Y axes in `-90..=90`; other
/// backends may leave tilt unavailable. Tilt is meaningful only while the
/// platform supplies it and does not affect hit testing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerTilt {
    /// Tilt around the horizontal axis, in degrees.
    pub x: f32,
    /// Tilt around the vertical axis, in degrees.
    pub y: f32,
}

impl PointerTilt {
    /// Creates a tilt sample.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Optional pressure and tilt for a pointer event.
///
/// `pressure` is normalized to `0.0..=1.0` by the window layer when the
/// platform reports it; `None` means the backend does not expose pressure for
/// this event. `tilt` is `None` for mice, most touchscreens, and backends that
/// do not report pen angles. Both values are descriptive: Meneau does not
/// change hit testing or gesture recognition based on them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerContact {
    /// Normalized pressure, if available.
    pub pressure: Option<f32>,
    /// Pen tilt in degrees, if available.
    pub tilt: Option<PointerTilt>,
}

impl PointerContact {
    /// No pressure or tilt information.
    pub const NONE: Self = Self {
        pressure: None,
        tilt: None,
    };

    /// Creates a contact sample from optional pressure and tilt.
    pub const fn new(pressure: Option<f32>, tilt: Option<PointerTilt>) -> Self {
        Self { pressure, tilt }
    }

    /// Returns whether neither pressure nor tilt is present.
    pub const fn is_none(self) -> bool {
        self.pressure.is_none() && self.tilt.is_none()
    }
}

/// A pointer event delivered to a view.
///
/// Positions are physical window pixels, matching the rectangles produced by
/// [`layout`](crate::layout) and consumed by pointer hit-testing.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PointerEvent {
    /// The pointer moved to a new position.
    Moved {
        /// The pointer that moved.
        pointer_id: PointerId,
        /// The new position.
        position: Point,
        /// Pressure and tilt reported for this sample.
        contact: PointerContact,
    },
    /// A pointer button was pressed.
    Pressed {
        /// The pointer that pressed the button.
        pointer_id: PointerId,
        /// The position where the button went down.
        position: Point,
        /// The button that was pressed.
        button: PointerButton,
        /// Consecutive click count at this press.
        click_count: ClickCount,
        /// Pressure and tilt reported for this sample.
        contact: PointerContact,
    },
    /// A pointer button was released.
    Released {
        /// The pointer that released the button.
        pointer_id: PointerId,
        /// The position where the button came up.
        position: Point,
        /// The button that was released.
        button: PointerButton,
        /// Consecutive click count from the matching press.
        click_count: ClickCount,
        /// Pressure and tilt reported for this sample.
        contact: PointerContact,
    },
    /// The pointer left the window.
    ///
    /// Views should clear hover state. A drag remains active when a button is
    /// still down; the window keeps delivering moves and the release unless it
    /// emits [`PointerEvent::Cancelled`] first.
    Left {
        /// The pointer that left the window.
        pointer_id: PointerId,
    },
    /// The operating system cancelled the pointer interaction.
    ///
    /// The window emits this when it loses focus while a button is down or a
    /// platform capture ends unexpectedly. Views should release drag state and
    /// any matching [`PointerCapture`]. A later button-up may still arrive, but
    /// it must not resume the cancelled interaction.
    Cancelled {
        /// The pointer whose interaction was cancelled.
        pointer_id: PointerId,
    },
}

impl PointerEvent {
    /// Returns the pointer this event belongs to.
    pub const fn pointer_id(self) -> PointerId {
        match self {
            Self::Moved { pointer_id, .. }
            | Self::Pressed { pointer_id, .. }
            | Self::Released { pointer_id, .. }
            | Self::Left { pointer_id }
            | Self::Cancelled { pointer_id } => pointer_id,
        }
    }

    /// Returns the event position, when it has one.
    pub const fn position(self) -> Option<Point> {
        match self {
            Self::Moved { position, .. }
            | Self::Pressed { position, .. }
            | Self::Released { position, .. } => Some(position),
            Self::Left { .. } | Self::Cancelled { .. } => None,
        }
    }

    /// Returns the button for a press or release.
    pub const fn button(self) -> Option<PointerButton> {
        match self {
            Self::Pressed { button, .. } | Self::Released { button, .. } => Some(button),
            _ => None,
        }
    }

    /// Returns the consecutive click count for a press or release.
    pub const fn click_count(self) -> Option<ClickCount> {
        match self {
            Self::Pressed { click_count, .. } | Self::Released { click_count, .. } => {
                Some(click_count)
            }
            _ => None,
        }
    }

    /// Returns pressure and tilt for a move, press, or release.
    ///
    /// Non-positional events return [`PointerContact::NONE`].
    pub const fn contact(self) -> PointerContact {
        match self {
            Self::Moved { contact, .. }
            | Self::Pressed { contact, .. }
            | Self::Released { contact, .. } => contact,
            Self::Left { .. } | Self::Cancelled { .. } => PointerContact::NONE,
        }
    }

    /// Returns normalized pressure for this event, if the backend supplies it.
    pub const fn pressure(self) -> Option<f32> {
        self.contact().pressure
    }

    /// Returns pen tilt for this event, if the backend supplies it.
    pub const fn tilt(self) -> Option<PointerTilt> {
        self.contact().tilt
    }
}

/// A native file drag or drop reported by the window system.
///
/// The platform delivers one path at a time. A multi-file drag therefore
/// produces consecutive [`FileDropEvent::Entered`] events followed by
/// consecutive [`FileDropEvent::Dropped`] events; the view should accumulate
/// paths until [`FileDropEvent::Cancelled`] or until it decides the drop is
/// complete. File drops carry no pointer position in this API, because the
/// underlying window backend does not report one.
///
/// These events describe files from outside the application, not an internal
/// drag gesture. Internal drag and drop remains an application-owned
/// interaction built from [`PointerEvent`] and [`PointerCapture`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FileDropEvent {
    /// A file entered the window's drop area.
    Entered {
        /// The file path reported by the platform.
        path: PathBuf,
    },
    /// A file was dropped on the window.
    ///
    /// A multi-file drop emits this variant once per path.
    Dropped {
        /// The file path reported by the platform.
        path: PathBuf,
    },
    /// The drag left the window or was aborted.
    Cancelled,
}

impl FileDropEvent {
    /// Returns the path for an entered or dropped file.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Entered { path } | Self::Dropped { path } => Some(path),
            Self::Cancelled => None,
        }
    }

    /// Returns whether a file entered the drop area.
    pub const fn is_entered(&self) -> bool {
        matches!(self, Self::Entered { .. })
    }

    /// Returns whether a file was dropped.
    pub const fn is_dropped(&self) -> bool {
        matches!(self, Self::Dropped { .. })
    }

    /// Returns whether the drag left or was aborted.
    pub const fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }
}

/// One input event delivered to a view.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum InputEvent {
    /// The pointer or trackpad scrolled.
    Scroll(ScrollDelta),
    /// The pointer moved or a button changed state.
    Pointer(PointerEvent),
    /// A routed key changed state.
    Key {
        /// The logical key.
        key: InputKey,
        /// Press or release.
        state: KeyState,
        /// Modifiers held at the time of the event.
        modifiers: Modifiers,
        /// Whether this is an operating-system key repeat.
        repeat: bool,
    },
    /// Text produced directly by the keyboard layout.
    ///
    /// This is committed text, not a key shortcut: editing controls insert it
    /// at the caret. Input-method composition and commits still arrive through
    /// the window's IME callback instead. The window suppresses this event
    /// while an IME composition is active.
    Text(String),
    /// Keyboard modifier keys changed state (Shift, Control, Alt, Meta).
    ///
    /// Emitted when standalone modifier keys are pressed or released, or when
    /// window focus loss clears active modifiers, so views tracking pointer or
    /// scroll modifiers (`Shift+Click`, `Ctrl+Scroll`, `Alt+Drag`) always have
    /// up-to-date modifier state.
    ModifiersChanged(Modifiers),
    /// A native file drag entered, dropped on, or left the window.
    FileDrop(FileDropEvent),
}

/// Correlates the key and direct text produced by one native keyboard event.
/// IME commits are independent of keyboard batches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InputBatchId(pub u64);

#[cfg(test)]
mod tests {
    use super::*;

    fn at(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn click_tracker_counts_single_double_triple_then_restarts() {
        let mut clicks = ClickTracker::new();
        let pointer = PointerId::MOUSE;
        let button = PointerButton::Left;
        let point = Point::new(10.0, 20.0);

        assert_eq!(
            clicks.press(pointer, button, point, at(0)),
            ClickCount::SINGLE
        );
        assert_eq!(
            clicks.release(pointer, button, point, at(20)),
            ClickCount::SINGLE
        );
        assert_eq!(
            clicks.press(pointer, button, point, at(100)),
            ClickCount::DOUBLE
        );
        assert_eq!(
            clicks.release(pointer, button, point, at(120)),
            ClickCount::DOUBLE
        );
        assert_eq!(
            clicks.press(pointer, button, point, at(200)),
            ClickCount::TRIPLE
        );
        assert_eq!(
            clicks.release(pointer, button, point, at(220)),
            ClickCount::TRIPLE
        );
        assert_eq!(
            clicks.press(pointer, button, point, at(300)),
            ClickCount::SINGLE
        );
    }

    #[test]
    fn click_tracker_breaks_a_chain_after_the_interval() {
        let mut clicks = ClickTracker::new();
        let pointer = PointerId::MOUSE;
        let button = PointerButton::Left;
        let point = Point::ZERO;

        clicks.press(pointer, button, point, at(0));
        clicks.release(pointer, button, point, at(10));
        assert_eq!(
            clicks.press(pointer, button, point, at(600)),
            ClickCount::SINGLE
        );
    }

    #[test]
    fn click_tracker_breaks_a_chain_after_movement() {
        let mut clicks = ClickTracker::new();
        let pointer = PointerId::MOUSE;
        let button = PointerButton::Left;

        clicks.press(pointer, button, Point::ZERO, at(0));
        clicks.release(pointer, button, Point::ZERO, at(10));
        assert_eq!(
            clicks.press(pointer, button, Point::new(2.0, 2.0), at(100)),
            ClickCount::DOUBLE
        );

        clicks.pointer_moved(pointer, Point::new(50.0, 50.0));
        clicks.release(pointer, button, Point::new(50.0, 50.0), at(110));
        assert_eq!(
            clicks.press(pointer, button, Point::ZERO, at(120)),
            ClickCount::SINGLE
        );
        clicks.release(pointer, button, Point::ZERO, at(130));
        assert_eq!(
            clicks.press(pointer, button, Point::new(50.0, 50.0), at(200)),
            ClickCount::SINGLE
        );
    }

    #[test]
    fn click_tracker_repeated_press_starts_a_new_chain() {
        let mut clicks = ClickTracker::new();
        let pointer = PointerId::MOUSE;
        let button = PointerButton::Left;

        clicks.press(pointer, button, Point::ZERO, at(0));
        clicks.release(pointer, button, Point::ZERO, at(10));
        assert_eq!(
            clicks.press(pointer, button, Point::ZERO, at(100)),
            ClickCount::DOUBLE
        );
        assert_eq!(
            clicks.press(pointer, button, Point::ZERO, at(110)),
            ClickCount::SINGLE
        );
    }

    #[test]
    fn click_tracker_release_position_breaks_the_chain() {
        let mut clicks = ClickTracker::new();
        let pointer = PointerId::MOUSE;
        let button = PointerButton::Left;

        clicks.press(pointer, button, Point::ZERO, at(0));
        clicks.release(pointer, button, Point::new(20.0, 0.0), at(10));
        assert_eq!(
            clicks.press(pointer, button, Point::ZERO, at(100)),
            ClickCount::SINGLE
        );
    }

    #[test]
    fn click_tracker_keeps_pointers_and_buttons_independent() {
        let mut clicks = ClickTracker::new();
        let mouse = PointerId::MOUSE;
        let pen = PointerId::new(2);

        clicks.press(mouse, PointerButton::Left, Point::ZERO, at(0));
        clicks.release(mouse, PointerButton::Left, Point::ZERO, at(10));
        clicks.press(mouse, PointerButton::Right, Point::ZERO, at(20));
        clicks.release(mouse, PointerButton::Right, Point::ZERO, at(30));

        assert_eq!(
            clicks.press(mouse, PointerButton::Left, Point::ZERO, at(100)),
            ClickCount::DOUBLE
        );
        assert_eq!(
            clicks.press(pen, PointerButton::Left, Point::ZERO, at(110)),
            ClickCount::SINGLE
        );
    }

    #[test]
    fn click_tracker_cancel_and_reset_forget_the_chain() {
        let mut clicks = ClickTracker::new();
        let pointer = PointerId::MOUSE;
        let button = PointerButton::Left;

        clicks.press(pointer, button, Point::ZERO, at(0));
        clicks.release(pointer, button, Point::ZERO, at(10));
        clicks.cancel(pointer);
        assert_eq!(
            clicks.press(pointer, button, Point::ZERO, at(20)),
            ClickCount::SINGLE
        );

        clicks.release(pointer, button, Point::ZERO, at(30));
        clicks.reset();
        assert_eq!(
            clicks.press(pointer, button, Point::ZERO, at(40)),
            ClickCount::SINGLE
        );
    }

    #[test]
    fn click_tracker_rejects_a_backwards_clock() {
        let mut clicks = ClickTracker::new();
        let pointer = PointerId::MOUSE;
        let button = PointerButton::Left;

        clicks.press(pointer, button, Point::ZERO, at(500));
        clicks.release(pointer, button, Point::ZERO, at(510));
        assert_eq!(
            clicks.press(pointer, button, Point::ZERO, at(100)),
            ClickCount::SINGLE
        );
    }

    #[test]
    fn click_tracker_sanitizes_invalid_distance() {
        let clicks = ClickTracker::with_settings(Duration::from_millis(12), f32::NAN);
        assert_eq!(clicks.interval(), Duration::from_millis(12));
        assert_eq!(clicks.distance(), ClickTracker::DEFAULT_DISTANCE);
        assert_eq!(
            ClickTracker::with_settings(Duration::from_millis(12), 0.0).distance(),
            ClickTracker::DEFAULT_DISTANCE
        );
        assert_eq!(
            ClickTracker::with_settings(Duration::from_millis(12), -3.0).distance(),
            ClickTracker::DEFAULT_DISTANCE
        );
    }

    #[test]
    fn pointer_capture_is_per_pointer_and_button() {
        let mut capture = PointerCapture::<u32>::new();
        let pointer = PointerId::MOUSE;

        assert_eq!(capture.target(pointer), None);
        assert!(!capture.is_captured(pointer));
        assert_eq!(capture.capture(pointer, PointerButton::Left, 7), None);
        assert_eq!(capture.target(pointer), Some(&7));
        assert_eq!(capture.button(pointer), Some(PointerButton::Left));
        assert_eq!(capture.len(), 1);

        assert_eq!(capture.capture(pointer, PointerButton::Right, 9), Some(7));
        assert_eq!(capture.target(pointer), Some(&9));
        assert_eq!(capture.button(pointer), Some(PointerButton::Right));

        assert_eq!(capture.release(pointer, PointerButton::Left), None);
        assert_eq!(capture.target(pointer), Some(&9));
        assert_eq!(capture.release(pointer, PointerButton::Right), Some(9));
        assert!(capture.is_empty());

        assert_eq!(capture.capture(pointer, PointerButton::Left, 1), None);
        assert_eq!(capture.cancel(pointer), Some(1));
        assert_eq!(capture.cancel(pointer), None);
    }

    #[test]
    fn pointer_events_expose_their_pointer_and_click_count() {
        let pressed = PointerEvent::Pressed {
            pointer_id: PointerId::MOUSE,
            position: Point::new(3.0, 4.0),
            button: PointerButton::Left,
            click_count: ClickCount::DOUBLE,
            contact: PointerContact::new(Some(0.75), Some(PointerTilt::new(10.0, -20.0))),
        };
        assert_eq!(pressed.pointer_id(), PointerId::MOUSE);
        assert_eq!(pressed.position(), Some(Point::new(3.0, 4.0)));
        assert_eq!(pressed.button(), Some(PointerButton::Left));
        assert_eq!(pressed.click_count(), Some(ClickCount::DOUBLE));
        assert_eq!(pressed.pressure(), Some(0.75));
        assert_eq!(pressed.tilt(), Some(PointerTilt::new(10.0, -20.0)));
        assert_eq!(
            pressed.contact(),
            PointerContact::new(Some(0.75), Some(PointerTilt::new(10.0, -20.0)))
        );

        let cancelled = PointerEvent::Cancelled {
            pointer_id: PointerId::new(5),
        };
        assert_eq!(cancelled.pointer_id(), PointerId::new(5));
        assert_eq!(cancelled.position(), None);
        assert_eq!(cancelled.button(), None);
        assert_eq!(cancelled.click_count(), None);
        assert_eq!(cancelled.contact(), PointerContact::NONE);
        assert_eq!(cancelled.pressure(), None);
        assert_eq!(cancelled.tilt(), None);
        assert_eq!(PointerContact::default(), PointerContact::NONE);
    }

    #[test]
    fn file_drop_events_expose_paths_and_kind() {
        let entered = FileDropEvent::Entered {
            path: PathBuf::from("C:/work/a.txt"),
        };
        assert_eq!(entered.path(), Some(Path::new("C:/work/a.txt")));
        assert!(entered.is_entered());
        assert!(!entered.is_dropped());
        assert!(!entered.is_cancelled());

        let dropped = FileDropEvent::Dropped {
            path: PathBuf::from("C:/work/b.txt"),
        };
        assert_eq!(dropped.path(), Some(Path::new("C:/work/b.txt")));
        assert!(!dropped.is_entered());
        assert!(dropped.is_dropped());
        assert!(!dropped.is_cancelled());

        assert_eq!(FileDropEvent::Cancelled.path(), None);
        assert!(FileDropEvent::Cancelled.is_cancelled());
    }
}
