use meneau_core::Damage;

/// Result of submitting a prepared frame to a particular window.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PresentationOutcome {
    /// The surface accepted the frame.
    Presented {
        /// Actual target damage after clipping and any full repaint promotion.
        damage: Damage,
    },
    /// The retained target already contained the requested image.
    Unchanged,
    /// Requeue work when the surface can be acquired again.
    Retry,
    /// Hold outstanding work until the window is visible.
    Occluded,
    /// Rebuild physical state and fully repaint the next target.
    TargetInvalidated,
}
