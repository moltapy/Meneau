//! Declarative and imperative animation specifications, spring configurations, and property transitions.

use std::time::Duration;

use super::animation::Easing;

const DEFAULT_STIFFNESS: f32 = 180.0;
const DEFAULT_DAMPING: f32 = 26.0;
const DEFAULT_MASS: f32 = 1.0;
const DEFAULT_TOLERANCE: f32 = 0.001;

/// Timing and easing configuration for a one-shot value animation.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct AnimationSpec {
    /// Duration of the transition after any initial delay.
    pub duration: Duration,
    /// Optional delay before interpolation begins.
    pub delay: Duration,
    /// Easing curve applied to normalized progress.
    pub easing: Easing,
}

impl AnimationSpec {
    /// Creates an animation specification with `duration`, zero delay, and [`Easing::Linear`].
    pub const fn new(duration: Duration) -> Self {
        Self {
            duration,
            delay: Duration::ZERO,
            easing: Easing::Linear,
        }
    }

    /// Sets the easing curve.
    pub const fn easing(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }

    /// Sets the delay before interpolation begins.
    pub const fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

impl Default for AnimationSpec {
    fn default() -> Self {
        Self::new(Duration::from_millis(180))
    }
}

/// Physical parameters for a scalar spring animation.
///
/// Invalid or non-finite values are ignored by builders and normalized to safe
/// defaults (`stiffness = 180.0`, `damping = 26.0`, `mass = 1.0`, `tolerance = 0.001`),
/// matching [`Spring`](crate::Spring).
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct SpringConfig {
    /// Spring stiffness (`> 0.0`, default `180.0`).
    pub stiffness: f32,
    /// Damping coefficient (`>= 0.0`, default `26.0`).
    pub damping: f32,
    /// Mass (`> 0.0`, default `1.0`).
    pub mass: f32,
    /// Position and velocity settlement tolerance (`>= 0.0`, default `0.001`).
    pub tolerance: f32,
}

impl SpringConfig {
    /// Creates a spring configuration with Meneau's default dynamics.
    pub const fn new() -> Self {
        Self {
            stiffness: DEFAULT_STIFFNESS,
            damping: DEFAULT_DAMPING,
            mass: DEFAULT_MASS,
            tolerance: DEFAULT_TOLERANCE,
        }
    }

    /// Sets the spring stiffness (`> 0.0`). Non-finite or non-positive values are ignored.
    pub fn stiffness(mut self, stiffness: f32) -> Self {
        if stiffness.is_finite() && stiffness > 0.0 {
            self.stiffness = stiffness;
        }
        self
    }

    /// Sets the damping coefficient (`>= 0.0`). Non-finite or negative values are ignored.
    pub fn damping(mut self, damping: f32) -> Self {
        if damping.is_finite() && damping >= 0.0 {
            self.damping = damping;
        }
        self
    }

    /// Sets the mass (`> 0.0`). Non-finite or non-positive values are ignored.
    pub fn mass(mut self, mass: f32) -> Self {
        if mass.is_finite() && mass > 0.0 {
            self.mass = mass;
        }
        self
    }

    /// Sets the settlement tolerance (`>= 0.0`). Non-finite or negative values are ignored.
    pub fn tolerance(mut self, tolerance: f32) -> Self {
        if tolerance.is_finite() && tolerance >= 0.0 {
            self.tolerance = tolerance;
        }
        self
    }

    /// Normalizes any invalid directly mutated fields back to safe defaults.
    pub(crate) fn normalized(self) -> Self {
        Self::new()
            .stiffness(self.stiffness)
            .damping(self.damping)
            .mass(self.mass)
            .tolerance(self.tolerance)
    }
}

impl Default for SpringConfig {
    fn default() -> Self {
        Self::new()
    }
}

/// Paint property eligible for declarative [`Div::transition`](crate::runtime::Div::transition) interpolation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransitionProperty {
    /// Solid background fill color.
    Background,
    /// Border stroke color.
    BorderColor,
    /// Element group opacity (`0.0..=1.0`).
    Opacity,
}

impl TransitionProperty {
    const fn bit(self) -> u8 {
        match self {
            Self::Background => 1 << 0,
            Self::BorderColor => 1 << 1,
            Self::Opacity => 1 << 2,
        }
    }
}

/// Declarative paint-property transition configuration for [`Div::transition`](crate::runtime::Div::transition).
///
/// Select which paint properties participate with [`Transition::background`],
/// [`Transition::border_color`], [`Transition::opacity`], or [`Transition::all`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct Transition {
    spec: AnimationSpec,
    mask: u8,
}

impl Transition {
    const ALL_MASK: u8 = (1 << 0) | (1 << 1) | (1 << 2);

    /// Starts a transition specification with `duration` and no properties selected yet.
    pub const fn new(duration: Duration) -> Self {
        Self {
            spec: AnimationSpec::new(duration),
            mask: 0,
        }
    }

    /// Starts a transition specification from an [`AnimationSpec`] with no properties selected yet.
    pub const fn from_spec(spec: AnimationSpec) -> Self {
        Self { spec, mask: 0 }
    }

    /// Creates a transition enabling all supported paint properties (`Background`, `BorderColor`, `Opacity`).
    pub const fn all(duration: Duration) -> Self {
        Self {
            spec: AnimationSpec::new(duration),
            mask: Self::ALL_MASK,
        }
    }

    /// Enables transitioning solid background fill colors (including hover overrides).
    pub const fn background(self) -> Self {
        self.property(TransitionProperty::Background)
    }

    /// Enables transitioning border stroke colors.
    pub const fn border_color(self) -> Self {
        self.property(TransitionProperty::BorderColor)
    }

    /// Enables transitioning element group opacity.
    pub const fn opacity(self) -> Self {
        self.property(TransitionProperty::Opacity)
    }

    /// Enables transitioning a specific [`TransitionProperty`].
    pub const fn property(mut self, property: TransitionProperty) -> Self {
        self.mask |= property.bit();
        self
    }

    /// Sets the easing curve applied to enabled property transitions.
    pub const fn easing(mut self, easing: Easing) -> Self {
        self.spec = self.spec.easing(easing);
        self
    }

    /// Sets the delay before enabled property transitions begin interpolating.
    pub const fn delay(mut self, delay: Duration) -> Self {
        self.spec = self.spec.delay(delay);
        self
    }

    /// Returns the configured transition duration.
    #[must_use]
    pub const fn duration(&self) -> Duration {
        self.spec.duration
    }

    /// Returns the underlying [`AnimationSpec`].
    pub const fn spec(&self) -> AnimationSpec {
        self.spec
    }

    /// Returns whether `property` is enabled in this transition.
    #[must_use]
    pub const fn has_property(&self, property: TransitionProperty) -> bool {
        (self.mask & property.bit()) != 0
    }

    /// Returns `true` when no properties have been enabled on this transition.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.mask == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_config_normalizes_invalid_inputs() {
        let mut cfg = SpringConfig::new()
            .stiffness(-5.0)
            .stiffness(f32::NAN)
            .damping(-1.0)
            .mass(0.0)
            .tolerance(f32::INFINITY);
        assert_eq!(cfg, SpringConfig::default());

        cfg.stiffness = -10.0;
        cfg.mass = f32::NAN;
        assert_eq!(cfg.normalized(), SpringConfig::default());
    }

    #[test]
    fn transition_property_mask_builders() {
        let tr = Transition::new(Duration::from_millis(160))
            .background()
            .opacity()
            .easing(Easing::EaseOut)
            .delay(Duration::from_millis(20));
        assert!(!tr.is_empty());
        assert!(tr.has_property(TransitionProperty::Background));
        assert!(!tr.has_property(TransitionProperty::BorderColor));
        assert!(tr.has_property(TransitionProperty::Opacity));
        assert_eq!(tr.duration(), Duration::from_millis(160));
        assert_eq!(tr.spec().easing, Easing::EaseOut);
        assert_eq!(tr.spec().delay, Duration::from_millis(20));

        let all = Transition::all(Duration::from_millis(100));
        assert!(all.has_property(TransitionProperty::Background));
        assert!(all.has_property(TransitionProperty::BorderColor));
        assert!(all.has_property(TransitionProperty::Opacity));
    }
}
