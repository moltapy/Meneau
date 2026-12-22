//! Intrinsic measurement for leaf elements.
//!
//! Layout can size a leaf from content instead of an explicit width or height.
//! The content owns the measurement policy: Meneau core does not know about
//! text shaping, images, or widgets. A text layer implements [`Measure`] for
//! a shaped line; a widget layer can implement it for icons or composed
//! content.
//!
//! Measurement is consulted only when Taffy needs an intrinsic size and the
//! corresponding dimension is not already fixed by style. Measure values are
//! expected to be immutable. Replacing the handle on an [`Element`](crate::Element)
//! invalidates retained layout; mutating shared state behind the same handle
//! is not observed.

use std::fmt;

use crate::Size;

/// The space available to a measured element along one axis.
///
/// This mirrors CSS intrinsic sizing without exposing Taffy types.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum AvailableSpace {
    /// A definite number of logical pixels.
    Definite(f32),
    /// The smallest size that avoids overflow.
    MinContent,
    /// The largest size the content can use without wrapping.
    MaxContent,
}

/// Inputs supplied to [`Measure::measure`].
///
/// Known dimensions come from layout constraints such as a fixed width or a
/// stretched cross axis. A measurement should honor them when the content can
/// adapt (for example, wrapped text) and otherwise return its intrinsic size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasureInput {
    /// Width already fixed by layout, in logical pixels.
    pub known_width: Option<f32>,
    /// Height already fixed by layout, in logical pixels.
    pub known_height: Option<f32>,
    /// Space available along the horizontal axis.
    pub available_width: AvailableSpace,
    /// Space available along the vertical axis.
    pub available_height: AvailableSpace,
}

impl MeasureInput {
    /// Creates measurement inputs.
    pub const fn new(
        known_width: Option<f32>,
        known_height: Option<f32>,
        available_width: AvailableSpace,
        available_height: AvailableSpace,
    ) -> Self {
        Self {
            known_width,
            known_height,
            available_width,
            available_height,
        }
    }
}

/// Intrinsic content measurement for a leaf element.
///
/// Implementations must be immutable from the caller's point of view: return
/// values depend only on the receiver. Use a new measurement handle when the
/// content changes so retained layout can detect the update.
///
/// # Example
///
/// ```
/// use meneau_core::{Measure, MeasureInput, Size};
///
/// #[derive(Debug)]
/// struct Fixed(Size);
///
/// impl Measure for Fixed {
///     fn measure(&self, _input: MeasureInput) -> Size {
///         self.0
///     }
/// }
/// ```
pub trait Measure: fmt::Debug {
    /// Returns the content size in logical pixels.
    ///
    /// The returned size is the content box. Layout adds padding and enforces
    /// explicit sizes, minimums, and maximums.
    fn measure(&self, input: MeasureInput) -> Size;
}
