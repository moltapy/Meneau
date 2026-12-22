//! Backend-neutral pointer cursor shapes.
//!
//! A view returns a [`CursorIcon`] to describe what the pointer currently
//! hovers; the window layer maps it to the platform cursor. Cursor state is
//! presentation-only and does not affect layout or hit testing.

/// The shape of the mouse pointer.
///
/// This is a small cross-platform set. Platform backends may substitute a
/// visually equivalent native cursor when an exact match is unavailable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CursorIcon {
    /// The platform's default arrow.
    #[default]
    Default,
    /// A hand indicating an activatable control.
    Pointer,
    /// An I-beam indicating selectable text.
    Text,
    /// A horizontal resize cursor for a vertical splitter.
    ResizeHorizontal,
    /// A vertical resize cursor for a horizontal splitter.
    ResizeVertical,
    /// A diagonal resize cursor from the top-left to the bottom-right.
    ResizeNwSe,
    /// A diagonal resize cursor from the top-right to the bottom-left.
    ResizeNeSw,
    /// A disabled or forbidden action.
    NotAllowed,
}
