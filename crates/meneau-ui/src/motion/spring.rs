//! A scalar spring integrator for velocity-preserving motion.
//!
//! [`Spring`] is an alternative to [`Animation`](crate::Animation) when a
//! transition should feel physical: it carries velocity, can overshoot, and
//! responds smoothly when the target changes mid-flight. It owns no clock and
//! requests no frames. Advance it on each frame with
//! [`FrameTime::delta`](crate::FrameTime::delta) and call
//! [`EntityContext::notify`](crate::runtime::EntityContext::notify) while
//! [`Spring::is_running`] is true.
//!
//! The integrator uses fixed substeps of at most 1/480 second and clamps one
//! call to 250 ms of simulated time. That makes large frame gaps deterministic
//! and avoids a huge integration burst after a suspended process. A spring that
//! is not settled after a clamped call continues on later frames.
//!
//! ```
//! use std::time::Duration;
//! use meneau_ui::Spring;
//!
//! let mut spring = Spring::new(0.0, 1.0);
//! for _ in 0..120 {
//!     spring.advance(Duration::from_millis(16));
//! }
//! assert!(spring.is_settled());
//! assert_eq!(spring.value(), 1.0);
//! ```

use std::time::Duration;

use super::animation::MotionPreference;

const DEFAULT_STIFFNESS: f32 = 180.0;
const DEFAULT_DAMPING: f32 = 26.0;
const DEFAULT_MASS: f32 = 1.0;
const DEFAULT_TOLERANCE: f32 = 0.001;
const MAX_STEP_SECS: f32 = 1.0 / 480.0;
const MAX_DELTA_SECS: f32 = 0.25;

/// A damped spring for one scalar value.
///
/// The default spring is slightly underdamped (`stiffness = 180`,
/// `damping = 26`, `mass = 1`), so it approaches the target quickly with a
/// small natural overshoot. [`Spring::finish`] snaps without overshoot.
///
/// Non-finite input values and invalid configuration values are ignored or
/// replaced with defaults. If an extreme but finite configuration overflows
/// during integration, the spring snaps to its target instead of retaining
/// non-finite state.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
pub struct Spring {
    value: f32,
    velocity: f32,
    target: f32,
    stiffness: f32,
    damping: f32,
    mass: f32,
    tolerance: f32,
}

impl Spring {
    /// Creates a spring at `value` targeting `target` with default dynamics.
    ///
    /// Non-finite values are treated as zero.
    pub fn new(value: f32, target: f32) -> Self {
        Self {
            value: finite_or_zero(value),
            velocity: 0.0,
            target: finite_or_zero(target),
            stiffness: DEFAULT_STIFFNESS,
            damping: DEFAULT_DAMPING,
            mass: DEFAULT_MASS,
            tolerance: DEFAULT_TOLERANCE,
        }
    }

    /// Sets the initial velocity in value units per second.
    ///
    /// Non-finite values are ignored.
    pub fn with_velocity(mut self, velocity: f32) -> Self {
        if velocity.is_finite() {
            self.velocity = velocity;
        }
        self
    }

    /// Sets the spring stiffness.
    ///
    /// Non-finite or non-positive values are ignored.
    pub fn with_stiffness(mut self, stiffness: f32) -> Self {
        if stiffness.is_finite() && stiffness > 0.0 {
            self.stiffness = stiffness;
        }
        self
    }

    /// Sets the damping coefficient.
    ///
    /// Zero damping is allowed; non-finite or negative values are ignored.
    pub fn with_damping(mut self, damping: f32) -> Self {
        if damping.is_finite() && damping >= 0.0 {
            self.damping = damping;
        }
        self
    }

    /// Sets the mass.
    ///
    /// Non-finite or non-positive values are ignored.
    pub fn with_mass(mut self, mass: f32) -> Self {
        if mass.is_finite() && mass > 0.0 {
            self.mass = mass;
        }
        self
    }

    /// Sets the position and velocity tolerance used to settle the spring.
    ///
    /// Non-finite or negative values are ignored. A zero tolerance requires
    /// exact position and velocity before the spring is considered settled.
    pub fn with_tolerance(mut self, tolerance: f32) -> Self {
        if tolerance.is_finite() && tolerance >= 0.0 {
            self.tolerance = tolerance;
        }
        self
    }

    /// Snaps to the target when `preference` requests reduced motion.
    ///
    /// This is a builder convenience. Use
    /// [`Spring::apply_motion_preference`] for a preference that can change
    /// after construction.
    pub fn with_motion_preference(mut self, preference: MotionPreference) -> Self {
        if preference.is_reduced() {
            self.finish();
        }
        self
    }

    /// Applies a motion preference and reports whether the spring snapped.
    pub fn apply_motion_preference(&mut self, preference: MotionPreference) -> bool {
        if preference.is_reduced() {
            self.finish()
        } else {
            false
        }
    }

    /// Returns the current value.
    pub const fn value(&self) -> f32 {
        self.value
    }

    /// Returns the current velocity in value units per second.
    pub const fn velocity(&self) -> f32 {
        self.velocity
    }

    /// Returns the target value.
    pub const fn target(&self) -> f32 {
        self.target
    }

    /// Returns the configured stiffness.
    pub const fn stiffness(&self) -> f32 {
        self.stiffness
    }

    /// Returns the configured damping.
    pub const fn damping(&self) -> f32 {
        self.damping
    }

    /// Returns the configured mass.
    pub const fn mass(&self) -> f32 {
        self.mass
    }

    /// Returns the settlement tolerance.
    pub const fn tolerance(&self) -> f32 {
        self.tolerance
    }

    /// Changes the target while preserving position and velocity.
    ///
    /// Non-finite targets are ignored.
    pub fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    /// Changes the target and clears velocity, starting from rest.
    pub fn retarget_from_rest(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
            self.velocity = 0.0;
        }
    }

    /// Returns `true` when the value and velocity are within tolerance.
    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() <= self.tolerance && self.velocity.abs() <= self.tolerance
    }

    /// Returns `true` while the spring still needs integration.
    pub fn is_running(&self) -> bool {
        !self.is_settled()
    }

    /// Advances by `delta` and returns whether integration ran.
    ///
    /// A zero delta or a settled spring is a no-op. The call clamps simulated
    /// time to 250 ms; later calls continue from the resulting state.
    pub fn advance(&mut self, delta: Duration) -> bool {
        if delta.is_zero() || self.is_settled() {
            return false;
        }
        let mut remaining = delta.as_secs_f32().min(MAX_DELTA_SECS);
        while remaining > 0.0 {
            let step = remaining.min(MAX_STEP_SECS);
            let displacement = self.value - self.target;
            let acceleration =
                (-self.stiffness * displacement - self.damping * self.velocity) / self.mass;
            self.velocity += acceleration * step;
            self.value += self.velocity * step;
            remaining -= step;
            if !self.value.is_finite() || !self.velocity.is_finite() {
                self.value = self.target;
                self.velocity = 0.0;
                break;
            }
        }
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
        }
        true
    }

    /// Snaps to the target and clears velocity.
    ///
    /// Returns whether anything changed.
    pub fn finish(&mut self) -> bool {
        if self.value == self.target && self.velocity == 0.0 {
            return false;
        }
        self.value = self.target;
        self.velocity = 0.0;
        true
    }
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settles_at_the_target() {
        let mut spring = Spring::new(0.0, 1.0);
        for _ in 0..120 {
            spring.advance(Duration::from_millis(16));
        }
        assert!(spring.is_settled());
        assert_eq!(spring.value(), 1.0);
        assert_eq!(spring.velocity(), 0.0);
        assert!(!spring.advance(Duration::from_millis(16)));
    }

    #[test]
    fn underdamped_spring_overshoots() {
        let mut spring = Spring::new(0.0, 1.0)
            .with_stiffness(300.0)
            .with_damping(8.0)
            .with_tolerance(0.0001);
        let mut maximum = spring.value();
        for _ in 0..40 {
            spring.advance(Duration::from_millis(16));
            maximum = maximum.max(spring.value());
        }
        assert!(maximum > 1.0);
    }

    #[test]
    fn set_target_preserves_velocity() {
        let mut spring = Spring::new(0.0, 1.0);
        spring.advance(Duration::from_millis(16));
        let velocity = spring.velocity();
        assert!(velocity > 0.0);

        spring.set_target(2.0);
        assert_eq!(spring.velocity(), velocity);
        assert_eq!(spring.target(), 2.0);
        assert!(spring.is_running());

        spring.retarget_from_rest(3.0);
        assert_eq!(spring.velocity(), 0.0);
        assert_eq!(spring.target(), 3.0);
    }

    #[test]
    fn finish_snaps_without_overshoot_and_is_idempotent() {
        let mut spring = Spring::new(0.0, 1.0)
            .with_stiffness(300.0)
            .with_damping(8.0);
        spring.advance(Duration::from_millis(50));
        assert!(spring.finish());
        assert_eq!(spring.value(), 1.0);
        assert_eq!(spring.velocity(), 0.0);
        assert!(!spring.finish());
    }

    #[test]
    fn reduced_motion_snaps_and_large_steps_stay_finite() {
        let mut spring = Spring::new(0.0, 5.0);
        assert!(spring.apply_motion_preference(MotionPreference::Reduced));
        assert_eq!(spring.value(), 5.0);
        assert!(!spring.apply_motion_preference(MotionPreference::Reduced));

        let mut spring = Spring::new(0.0, 100.0).with_damping(0.0);
        assert!(spring.advance(Duration::from_secs(3600)));
        assert!(spring.value().is_finite());
        assert!(spring.velocity().is_finite());
    }

    #[test]
    fn invalid_configuration_is_ignored() {
        let spring = Spring::new(f32::NAN, f32::INFINITY)
            .with_stiffness(f32::NAN)
            .with_stiffness(0.0)
            .with_damping(f32::NEG_INFINITY)
            .with_mass(-1.0)
            .with_tolerance(f32::NAN);
        assert_eq!(spring.value(), 0.0);
        assert_eq!(spring.target(), 0.0);
        assert_eq!(spring.stiffness(), DEFAULT_STIFFNESS);
        assert_eq!(spring.damping(), DEFAULT_DAMPING);
        assert_eq!(spring.mass(), DEFAULT_MASS);
        assert_eq!(spring.tolerance(), DEFAULT_TOLERANCE);
    }

    #[test]
    fn overflow_snaps_instead_of_poisoning_the_integrator() {
        let mut spring = Spring::new(0.0, 1.0).with_stiffness(f32::MAX);
        assert!(spring.advance(Duration::from_millis(16)));
        assert!(spring.value().is_finite());
        assert!(spring.velocity().is_finite());
        assert!(spring.is_settled());
    }
}
