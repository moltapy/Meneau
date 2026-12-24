//! Input and semantics declared by one successfully prepared surface.
use super::super::{
    CaptureEndReason, ClickEvent, FocusId, ImeUpdate, InteractKey, KeyDownEvent, KeyUpEvent,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollEvent, TextInputEvent, UiAction,
};
use meneau_core::{A11yActionKind, Accessibility, CursorIcon, Rect};

/// A logical window rectangle participating in the normal dispatch tree.
#[must_use]
pub struct HitRegion {
    pub(crate) key: InteractKey,
    pub(crate) bounds: Rect,
    pub(crate) focus: Option<FocusId>,
    pub(crate) cursor: Option<CursorIcon>,
    pub(crate) action: Option<UiAction<SurfaceEvent>>,
    pub(crate) semantic: Option<Accessibility>,
}

impl HitRegion {
    /// Creates a region with stable identity and logical window bounds.
    ///
    /// Hit-testing is clipped to the enclosing surface, while delivered pointer
    /// events calculate `local_position` relative to the unclipped `bounds`.
    pub fn new(key: impl Into<InteractKey>, bounds: Rect) -> Self {
        Self {
            key: key.into(),
            bounds,
            focus: None,
            cursor: None,
            action: None,
            semantic: None,
        }
    }

    /// Makes this region focusable for keyboard and text input.
    pub fn focus(mut self, id: FocusId) -> Self {
        self.focus = Some(id);
        self
    }

    /// Sets the cursor used while hovering over the region.
    pub fn cursor(mut self, cursor: CursorIcon) -> Self {
        self.cursor = Some(cursor);
        self
    }

    /// Receives events in the enclosing view's transaction.
    pub fn on_input(mut self, action: UiAction<SurfaceEvent>) -> Self {
        self.action = Some(action);
        self
    }

    /// Describes this region in the window's accessibility tree.
    pub fn accessibility(mut self, value: Accessibility) -> Self {
        self.semantic = Some(value);
        self
    }
}

/// Input routed to a registered surface region.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum SurfaceEvent {
    /// Press inside this region.
    PointerDown(MouseDownEvent),
    /// Pointer motion, including motion outside while captured.
    PointerMove(MouseMoveEvent),
    /// Button release.
    PointerUp(MouseUpEvent),
    /// Activation after an uncaptured press and release.
    Click(ClickEvent),
    /// Scroll wheel or trackpad gesture.
    Scroll(ScrollEvent),
    /// Focused key press.
    KeyDown(KeyDownEvent),
    /// Focused key release.
    KeyUp(KeyUpEvent),
    /// Text from a keyboard.
    TextInput(TextInputEvent),
    /// Input method composition or commit.
    Ime(ImeUpdate),
    /// Assistive-technology request for this semantic node.
    Accessibility(A11yActionKind),
    /// Exactly one terminal event for the region's pointer capture.
    CaptureEnded(CaptureEndReason),
}
