//! Frame timing for animation and time-dependent painting.
//!
//! [`FrameClock`] produces one [`FrameTime`] per frame. Time is measured from
//! the first tick, not from process start, so an animation begins at zero even
//! if the window took time to open. The clock is deliberately independent of
//! `winit` and `Instant::now`: callers can drive it with
//! [`FrameClock::tick_at`] or [`FrameClock::advance`] for deterministic tests.
//!
//! A frame time is a hint, not a guarantee of a display refresh. The window
//! may present frames late, early, or not at all; animations should integrate
//! `delta` rather than assume a fixed frame duration.
//!
//! [`Animation`] is a deterministic value transition built on those deltas.
//! It supports an optional delay, loop and ping-pong repetition, and a finite
//! iteration limit. It owns neither a clock nor a redraw schedule: advance it
//! on each frame step and call
//! [`EntityContext::notify`](crate::runtime::EntityContext::notify) while
//! [`Animation::is_running`] is true.
//!
//! [`Spring`](crate::Spring) is a scalar spring integrator for motion that needs velocity and
//! natural overshoot rather than a fixed-duration curve. [`MotionPreference`]
//! lets an application snap both primitives when the platform asks for
//! reduced motion; platforms and applications own how that preference is
//! detected and stored.

use std::time::{Duration, Instant};

use meneau_core::{Color, Length, Point, Rect, Size};

/// A normalized easing curve for time-based animation.
///
/// Curves accept any finite progress value and clamp it to `0..=1`; a
/// non-finite input is treated as zero. Meneau uses quadratic curves rather
/// than CSS cubic-bezier definitions, so the names describe the shape, not an
/// exact CSS timing function.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Easing {
    /// Constant speed.
    #[default]
    Linear,
    /// Starts slowly and accelerates, following `t²`.
    EaseIn,
    /// Starts quickly and decelerates, following `1 - (1 - t)²`.
    EaseOut,
    /// Eases in for the first half and out for the second half.
    EaseInOut,
}

impl Easing {
    /// Samples the curve at normalized progress `t`.
    pub fn sample(self, t: f32) -> f32 {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t,
            Self::EaseOut => {
                let inverse = 1.0 - t;
                1.0 - inverse * inverse
            }
            Self::EaseInOut => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    let inverse = 1.0 - t;
                    1.0 - 2.0 * inverse * inverse
                }
            }
        }
    }
}

/// How an [`Animation`] repeats after its first pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AnimationRepeat {
    /// Play once and stop at the target.
    #[default]
    Once,
    /// Restart from the initial value after each pass.
    Loop,
    /// Alternate forward and reverse passes.
    PingPong,
}

/// The direction of the current [`Animation`] pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AnimationDirection {
    /// Interpolate from the start value toward the target.
    #[default]
    Forward,
    /// Interpolate back from the target toward the start value.
    Reverse,
}

impl AnimationDirection {
    const fn toggled(self) -> Self {
        match self {
            Self::Forward => Self::Reverse,
            Self::Reverse => Self::Forward,
        }
    }
}

/// An application-supplied preference for reduced motion.
///
/// Meneau does not install a global preference or query the operating system
/// from the animation module. The application reads the platform setting,
/// stores it, and passes it to [`Animation::apply_motion_preference`] or
/// [`Spring::apply_motion_preference`](crate::Spring::apply_motion_preference).
/// Reducing motion snaps an active
/// primitive to its final value instead of animating it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MotionPreference {
    /// Animate normally.
    #[default]
    Full,
    /// Snap active motion to its final value.
    Reduced,
}

impl MotionPreference {
    /// Returns `true` for [`MotionPreference::Reduced`].
    pub const fn is_reduced(self) -> bool {
        matches!(self, Self::Reduced)
    }
}

/// A value that can be interpolated by [`Animation`].
///
/// `t` is normally in `0..=1`, but implementations should produce a sensible
/// value for any finite input and must return `to` at `t == 1`. Meneau
/// implements this trait for `f32`, [`Color`], [`Point`], [`Size`], [`Rect`],
/// and [`Length`]. Applications can implement it for their own paint values.
pub trait Animatable: Copy {
    /// Interpolates from `self` to `to` by `t`.
    fn lerp(self, to: Self, t: f32) -> Self;
}

impl Animatable for f32 {
    fn lerp(self, to: Self, t: f32) -> Self {
        self + (to - self) * t
    }
}

/// Interpolates each sRGB channel and alpha independently in gamma space,
/// matching how `Color` is consumed by scene commands. Alpha is straight, not
/// premultiplied.
impl Animatable for Color {
    fn lerp(self, to: Self, t: f32) -> Self {
        fn channel(from: u8, to: u8, t: f32) -> u8 {
            let from = f32::from(from);
            let to = f32::from(to);
            (from + (to - from) * t).round().clamp(0.0, 255.0) as u8
        }

        Self {
            r: channel(self.r, to.r, t),
            g: channel(self.g, to.g, t),
            b: channel(self.b, to.b, t),
            a: channel(self.a, to.a, t),
        }
    }
}

impl Animatable for Point {
    fn lerp(self, to: Self, t: f32) -> Self {
        Self::new(self.x + (to.x - self.x) * t, self.y + (to.y - self.y) * t)
    }
}

impl Animatable for Size {
    fn lerp(self, to: Self, t: f32) -> Self {
        Self::new(
            self.width + (to.width - self.width) * t,
            self.height + (to.height - self.height) * t,
        )
    }
}

/// Interpolates two lengths.
///
/// Pixel values interpolate with pixel values, and percentages with
/// percentages. A pair that mixes the two units, or that involves
/// [`Length::Auto`], has no shared numeric form, so it switches at the
/// midpoint: the start value is kept below `0.5` and the target value is
/// taken from `0.5` on. That keeps a transition between unlike units from
/// inventing a value that neither unit describes.
///
/// An animated length is what a width or a height needs. The application
/// reads the value and assigns it to the style property:
///
/// ```
/// use std::time::Duration;
///
/// use meneau_core::Length;
/// use meneau_ui::Animation;
///
/// let mut width =
///     Animation::new(Length::px(0.0), Length::px(200.0), Duration::from_millis(200));
/// width.advance(Duration::from_millis(100));
/// assert_eq!(width.value(), Length::px(100.0));
/// ```
impl Animatable for Length {
    fn lerp(self, to: Self, t: f32) -> Self {
        fn interpolate(from: f32, to: f32, t: f32) -> f32 {
            // The trait requires the target at the end of the range, and the
            // arithmetic would not land on it exactly.
            if t >= 1.0 { to } else { from + (to - from) * t }
        }
        match (self, to) {
            (Self::Px(from), Self::Px(target)) => Self::Px(interpolate(from, target, t)),
            (Self::Percent(from), Self::Percent(target)) => {
                Self::Percent(interpolate(from, target, t))
            }
            (Self::Auto, Self::Auto) => Self::Auto,
            _ => {
                if t >= 0.5 {
                    to
                } else {
                    self
                }
            }
        }
    }
}

impl Animatable for Rect {
    fn lerp(self, to: Self, t: f32) -> Self {
        Self::new(
            self.x + (to.x - self.x) * t,
            self.y + (to.y - self.y) * t,
            self.width + (to.width - self.width) * t,
            self.height + (to.height - self.height) * t,
        )
    }
}

/// A deterministic transition between two values.
///
/// `Animation` owns no clock and requests no frames. Advance it with the
/// current frame delta on each frame step, then call
/// [`EntityContext::notify`](crate::runtime::EntityContext::notify) while it is
/// running so the next frame is scheduled. The final frame is painted at the
/// target value.
///
/// By default the transition is one-shot. [`Animation::with_delay`] holds the
/// start value before the first pass, [`Animation::with_repeat`] restarts or
/// reverses passes, and [`Animation::with_repeat_count`] stops after a finite
/// number of passes. A loop or ping-pong animation without a repeat count is
/// infinite; call [`Animation::finish`] or provide a count to stop it.
///
/// A zero-duration animation without a delay starts complete. [`Animation::retarget`] starts a
/// new transition from the current interpolated value, which avoids a jump
/// when an interaction reverses mid-flight. It skips a configured delay and
/// resets repetition. Durations are fixed for the lifetime of one transition;
/// use [`Animation::retarget_with`] to change it.
///
/// ```
/// use std::time::Duration;
/// use meneau_ui::{Animation, AnimationRepeat, Easing};
///
/// let mut fade = Animation::new(0.0, 1.0, Duration::from_millis(100))
///     .with_easing(Easing::EaseOut);
/// assert_eq!(fade.value(), 0.0);
/// fade.advance(Duration::from_millis(50));
/// assert!(fade.value() > 0.5);
/// fade.finish();
/// assert_eq!(fade.value(), 1.0);
/// assert!(fade.is_complete());
///
/// let mut pulse = Animation::new(0.0, 1.0, Duration::from_millis(100))
///     .with_repeat(AnimationRepeat::PingPong)
///     .with_repeat_count(2);
/// pulse.advance(Duration::from_millis(100));
/// assert!(pulse.is_running());
/// pulse.advance(Duration::from_millis(100));
/// assert!(pulse.is_complete());
/// assert_eq!(pulse.value(), 0.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
pub struct Animation<T: Animatable> {
    from: T,
    to: T,
    elapsed: Duration,
    duration: Duration,
    easing: Easing,
    delay: Duration,
    delay_elapsed: Duration,
    repeat: AnimationRepeat,
    repeat_count: Option<u32>,
    iterations: u32,
    direction: AnimationDirection,
    finished: bool,
    final_value: T,
}

impl<T: Animatable> Animation<T> {
    /// Creates a transition from `from` to `to`.
    pub fn new(from: T, to: T, duration: Duration) -> Self {
        Self {
            from,
            to,
            elapsed: Duration::ZERO,
            duration,
            easing: Easing::Linear,
            delay: Duration::ZERO,
            delay_elapsed: Duration::ZERO,
            repeat: AnimationRepeat::Once,
            repeat_count: None,
            iterations: 0,
            direction: AnimationDirection::Forward,
            finished: duration.is_zero(),
            final_value: to,
        }
    }

    /// Sets the easing curve.
    pub fn with_easing(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }

    /// Sets a delay before the first pass.
    ///
    /// During the delay [`Animation::value`] remains at [`Animation::from`]
    /// and [`Animation::is_running`] is true. Configure this before advancing
    /// the animation.
    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self.delay_elapsed = Duration::ZERO;
        if self.repeat != AnimationRepeat::Once && self.repeat_count == Some(0) {
            self.finish_empty_repeat();
        } else {
            self.finished = self.duration.is_zero() && delay.is_zero();
            if self.finished {
                self.final_value = self.to;
            }
        }
        self
    }

    /// Sets how the animation repeats after each pass.
    ///
    /// [`AnimationRepeat::Once`] clears a previously configured repeat count.
    /// Loop and ping-pong without a count are infinite.
    ///
    /// A repeat count of zero that was configured for a one-shot animation is
    /// not discarded: switching to a repeating mode now makes the animation
    /// complete immediately at its start value, exactly as
    /// [`Animation::with_repeat_count`] does when the order is reversed.
    pub fn with_repeat(mut self, repeat: AnimationRepeat) -> Self {
        self.repeat = repeat;
        if repeat == AnimationRepeat::Once {
            self.repeat_count = None;
        } else {
            self.finish_empty_repeat();
        }
        self
    }

    /// Limits loop or ping-pong to `count` total passes.
    ///
    /// This is ignored for [`AnimationRepeat::Once`], which always runs one
    /// pass. A count of zero makes a looping animation complete immediately at
    /// its start value, whatever order the builder methods are called in.
    pub fn with_repeat_count(mut self, count: u32) -> Self {
        self.repeat_count = Some(count);
        self.finish_empty_repeat();
        self
    }

    /// Snaps to the final value when `preference` requests reduced motion.
    ///
    /// This is a builder convenience for code that already has a motion
    /// preference. Use [`Animation::apply_motion_preference`] for a preference
    /// that can change after construction.
    pub fn with_motion_preference(mut self, preference: MotionPreference) -> Self {
        if preference.is_reduced() {
            self.finish();
        }
        self
    }

    /// Applies a motion preference and reports whether the animation snapped.
    ///
    /// [`MotionPreference::Reduced`] calls [`Animation::finish`]; switching
    /// back to [`MotionPreference::Full`] does not restart a finished
    /// animation.
    pub fn apply_motion_preference(&mut self, preference: MotionPreference) -> bool {
        if preference.is_reduced() {
            self.finish()
        } else {
            false
        }
    }

    /// Returns the start value of the current transition.
    pub const fn from(&self) -> T {
        self.from
    }

    /// Returns the target value of the current transition.
    pub const fn to(&self) -> T {
        self.to
    }

    /// Returns the fixed duration of one pass.
    pub const fn duration(&self) -> Duration {
        self.duration
    }

    /// Returns the time advanced in the current pass, excluding delay.
    pub const fn elapsed(&self) -> Duration {
        self.elapsed
    }

    /// Returns the configured delay before the first pass.
    pub const fn delay(&self) -> Duration {
        self.delay
    }

    /// Returns the delay that has not elapsed yet.
    pub fn delay_remaining(&self) -> Duration {
        self.delay.saturating_sub(self.delay_elapsed)
    }

    /// Returns the easing curve.
    pub const fn easing(&self) -> Easing {
        self.easing
    }

    /// Returns the repeat mode.
    pub const fn repeat(&self) -> AnimationRepeat {
        self.repeat
    }

    /// Returns the configured total pass limit, if any.
    pub const fn repeat_count(&self) -> Option<u32> {
        self.repeat_count
    }

    /// Returns the number of completed passes.
    pub const fn completed_iterations(&self) -> u32 {
        self.iterations
    }

    /// Returns the direction of the current pass.
    ///
    /// Ping-pong animations alternate this after every completed pass. A
    /// one-shot or loop animation always reports forward.
    pub const fn direction(&self) -> AnimationDirection {
        self.direction
    }

    /// Returns linear progress in `0..=1`.
    ///
    /// For a reverse ping-pong pass this decreases from one to zero. A
    /// finished animation reports one.
    pub fn progress(&self) -> f32 {
        if self.finished {
            return 1.0;
        }
        if self.delay_elapsed < self.delay {
            return 0.0;
        }
        if self.duration.is_zero() {
            return 1.0;
        }
        let phase =
            (self.elapsed.as_secs_f64() / self.duration.as_secs_f64()).clamp(0.0, 1.0) as f32;
        match self.direction {
            AnimationDirection::Forward => phase,
            AnimationDirection::Reverse => 1.0 - phase,
        }
    }

    /// Returns eased progress in `0..=1`.
    pub fn eased_progress(&self) -> f32 {
        self.easing.sample(self.progress())
    }

    /// Returns the interpolated value at the current time.
    ///
    /// A complete animation returns its final pass value exactly. That is the
    /// target for one-shot and loop animations; a ping-pong animation that
    /// ends on a reverse pass returns the start value.
    pub fn value(&self) -> T {
        if self.finished {
            self.final_value
        } else {
            self.from.lerp(self.to, self.eased_progress())
        }
    }

    /// Returns `true` once the final pass has been reached.
    pub fn is_complete(&self) -> bool {
        self.finished
    }

    /// Returns `true` while another frame is needed.
    ///
    /// Infinite loop and ping-pong animations remain running until
    /// [`Animation::finish`] is called.
    pub fn is_running(&self) -> bool {
        !self.finished
    }

    /// Advances by `delta` and returns whether time moved forward.
    ///
    /// The final frame returns `true`; later calls return `false`. A zero
    /// delta or a complete animation is a no-op. The result is suitable for
    /// deciding whether to notify and request another frame. Equal start and
    /// target values still advance for the configured duration.
    ///
    /// A delta may cross several loop or ping-pong passes. The iteration count
    /// and direction are resolved without requiring one call per pass.
    pub fn advance(&mut self, delta: Duration) -> bool {
        if delta.is_zero() || self.finished {
            return false;
        }

        let mut remaining = delta;
        if self.delay_elapsed < self.delay {
            let needed = self.delay - self.delay_elapsed;
            if remaining < needed {
                self.delay_elapsed = self.delay_elapsed.saturating_add(remaining);
                return true;
            }
            self.delay_elapsed = self.delay;
            remaining -= needed;
            if self.duration.is_zero() {
                self.finish();
                return true;
            }
            if remaining.is_zero() {
                return true;
            }
        }

        if self.duration.is_zero() {
            self.finish();
            return true;
        }

        let to_end = self.duration.saturating_sub(self.elapsed);
        if remaining < to_end {
            self.elapsed = self.elapsed.saturating_add(remaining);
            return true;
        }
        remaining -= to_end;
        self.elapsed = self.duration;
        if self.finish_pass() {
            return true;
        }
        if remaining.is_zero() {
            return true;
        }

        let duration_nanos = self.duration.as_nanos();
        let full_passes = remaining.as_nanos() / duration_nanos;
        let remainder_nanos = remaining.as_nanos() % duration_nanos;
        if full_passes > 0 {
            let max_remaining = match self.max_iterations() {
                Some(max) => u128::from(max.saturating_sub(self.iterations)),
                None => u128::MAX,
            };
            let applied = full_passes.min(max_remaining);
            if applied > 0 {
                let ended_direction =
                    if self.repeat == AnimationRepeat::PingPong && applied % 2 == 0 {
                        self.direction.toggled()
                    } else {
                        self.direction
                    };
                self.iterations = self
                    .iterations
                    .saturating_add(u32::try_from(applied).unwrap_or(u32::MAX));
                if self.repeat == AnimationRepeat::PingPong && applied % 2 == 1 {
                    self.direction = self.direction.toggled();
                }
                if self
                    .max_iterations()
                    .is_some_and(|max| self.iterations >= max)
                {
                    self.final_value = self.end_value(ended_direction);
                    self.finished = true;
                    self.elapsed = self.duration;
                    return true;
                }
            }
        }

        self.elapsed = duration_from_nanos(remainder_nanos);
        true
    }

    /// Jumps to the target value and returns whether anything changed.
    ///
    /// This ends a loop or ping-pong animation at the target rather than at
    /// the value of its current pass.
    pub fn finish(&mut self) -> bool {
        if self.finished {
            return false;
        }
        self.delay_elapsed = self.delay;
        self.elapsed = self.duration;
        self.direction = AnimationDirection::Forward;
        self.finished = true;
        self.final_value = self.to;
        true
    }

    /// Starts a new transition from the current value to `to`.
    ///
    /// The easing, duration, and repeat configuration are retained. A
    /// configured delay is skipped and repetition starts over with a forward
    /// pass. This is the correct operation for reversing a hover or open
    /// state mid-flight.
    pub fn retarget(&mut self, to: T) {
        let value = self.value();
        self.from = value;
        self.to = to;
        self.elapsed = Duration::ZERO;
        self.delay_elapsed = self.delay;
        self.iterations = 0;
        self.direction = AnimationDirection::Forward;
        self.finished = self.duration.is_zero();
        self.final_value = to;
        if !self.finished {
            self.finish_if_empty_repeat(value);
        }
    }

    /// Starts a new transition from the current value with a new duration.
    ///
    /// The easing and repeat configuration are retained. A zero duration makes
    /// the animation complete immediately at `to`.
    pub fn retarget_with(&mut self, to: T, duration: Duration) {
        let value = self.value();
        self.from = value;
        self.to = to;
        self.duration = duration;
        self.elapsed = Duration::ZERO;
        self.delay_elapsed = self.delay;
        self.iterations = 0;
        self.direction = AnimationDirection::Forward;
        self.finished = false;
        self.final_value = to;
        if duration.is_zero() {
            self.finished = true;
        } else {
            self.finish_if_empty_repeat(value);
        }
    }

    fn max_iterations(&self) -> Option<u32> {
        match self.repeat {
            AnimationRepeat::Once => Some(1),
            AnimationRepeat::Loop | AnimationRepeat::PingPong => self.repeat_count,
        }
    }

    fn end_value(&self, direction: AnimationDirection) -> T {
        match self.repeat {
            AnimationRepeat::Once | AnimationRepeat::Loop => self.to,
            AnimationRepeat::PingPong => match direction {
                AnimationDirection::Forward => self.to,
                AnimationDirection::Reverse => self.from,
            },
        }
    }

    /// Completes the current pass. Returns true when the whole animation is
    /// complete; otherwise starts the next pass.
    fn finish_pass(&mut self) -> bool {
        let ended_direction = self.direction;
        self.iterations = self.iterations.saturating_add(1);
        if self
            .max_iterations()
            .is_some_and(|max| self.iterations >= max)
        {
            self.final_value = self.end_value(ended_direction);
            self.finished = true;
            self.elapsed = self.duration;
            self.direction = ended_direction;
            return true;
        }
        self.elapsed = Duration::ZERO;
        if self.repeat == AnimationRepeat::PingPong {
            self.direction = self.direction.toggled();
        }
        false
    }

    fn finish_if_empty_repeat(&mut self, value: T) {
        if self.repeat != AnimationRepeat::Once && self.repeat_count == Some(0) {
            self.finished = true;
            self.final_value = value;
            self.elapsed = Duration::ZERO;
        }
    }

    /// Completes the animation at its start value when the configured repeat
    /// count is zero.
    ///
    /// A zero count is only meaningful for a repeating animation; the caller
    /// checks the repeat mode. Both repeat builders use this, so a zero count
    /// takes effect whichever of them is called last.
    fn finish_empty_repeat(&mut self) {
        if self.repeat != AnimationRepeat::Once && self.repeat_count == Some(0) {
            self.finished = true;
            self.final_value = self.from;
            self.elapsed = Duration::ZERO;
            self.delay_elapsed = self.delay;
        }
    }
}

fn duration_from_nanos(nanos: u128) -> Duration {
    Duration::new(
        (nanos / 1_000_000_000) as u64,
        (nanos % 1_000_000_000) as u32,
    )
}

/// Timing information for one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameTime {
    frame: u64,
    elapsed: Duration,
    delta: Duration,
}

impl FrameTime {
    /// Creates a frame time with explicit values.
    pub const fn new(frame: u64, elapsed: Duration, delta: Duration) -> Self {
        Self {
            frame,
            elapsed,
            delta,
        }
    }

    /// Returns the zero-based frame index.
    ///
    /// The first tick is frame `0`. A retried frame keeps the same index until
    /// the caller starts another frame.
    pub const fn frame(self) -> u64 {
        self.frame
    }

    /// Returns the time since the first tick.
    pub const fn elapsed(self) -> Duration {
        self.elapsed
    }

    /// Returns the time since the previous tick, or zero on the first frame.
    ///
    /// The value is the interval since the previous tick clamped to
    /// [`FrameClock::max_delta`], which is
    /// [`FrameClock::DEFAULT_MAX_DELTA`] (100 ms) unless the clock was
    /// configured with [`FrameClock::set_max_delta`]. A long idle gap
    /// therefore advances animation time by at most one clamped step.
    pub const fn delta(self) -> Duration {
        self.delta
    }

    /// Returns the elapsed time in seconds.
    pub fn elapsed_secs(self) -> f64 {
        self.elapsed.as_secs_f64()
    }

    /// Returns the frame delta in seconds.
    pub fn delta_secs(self) -> f64 {
        self.delta.as_secs_f64()
    }

    /// Returns `true` for the first tick.
    pub const fn is_first(self) -> bool {
        self.frame == 0
    }
}

/// The longest step [`FrameClock::advance`] takes in one call.
///
/// A longer step would overflow the range of the clock, so the step is
/// shortened to this bound instead of panicking.
const MAX_CLOCK_STEP: Duration = Duration::from_secs(86_400 * 365);

/// Monotonic frame clock for one application.
///
/// The clock starts on construction. The first [`FrameClock::tick_at`] reports
/// zero elapsed time and zero delta; later ticks report the interval since the
/// previous tick, clamped to [`FrameClock::max_delta`] (100 ms by default).
/// [`FrameTime::elapsed`] stays the unclamped time since the clock started.
/// A timestamp before the previous tick is treated as no progress rather than
/// moving time backwards.
#[derive(Clone, Debug)]
pub struct FrameClock {
    clock: Option<crate::runtime::VirtualClock>,
    start: Instant,
    last: Instant,
    next_frame: u64,
    time: FrameTime,
    started: bool,
    max_delta: Option<Duration>,
}

impl FrameClock {
    /// Default upper bound on per-frame delta (`100 ms`), preventing animations
    /// from teleporting to completion on the first frame after an idle period.
    pub const DEFAULT_MAX_DELTA: Duration = Duration::from_millis(100);

    /// Creates a clock starting now.
    pub fn new() -> Self {
        Self::new_at(crate::runtime::Clock::now(&crate::runtime::SystemClock))
    }

    /// Use the same virtual time source as the UI session.
    pub fn with_clock(clock: crate::runtime::VirtualClock) -> Self {
        let mut frame = Self::new_at(clock.now());
        frame.clock = Some(clock);
        frame
    }
    fn now(&self) -> Instant {
        self.clock.as_ref().map_or_else(
            || crate::runtime::Clock::now(&crate::runtime::SystemClock),
            crate::runtime::VirtualClock::now,
        )
    }
    /// Creates a clock starting at `start`.
    pub fn new_at(start: Instant) -> Self {
        Self {
            start,
            clock: None,
            last: start,
            next_frame: 0,
            time: FrameTime::default(),
            started: false,
            max_delta: Some(Self::DEFAULT_MAX_DELTA),
        }
    }

    /// Returns the maximum delta reported per frame, or `None` when unclamped.
    pub const fn max_delta(&self) -> Option<Duration> {
        self.max_delta
    }

    /// Sets the maximum delta reported per frame.
    ///
    /// Pass `None` to disable clamping for offline or synthetic benchmarks.
    pub fn set_max_delta(&mut self, max_delta: Option<Duration>) {
        self.max_delta = max_delta;
    }

    /// Starts a new frame at the current time.
    pub fn tick(&mut self) -> FrameTime {
        self.tick_at(self.now())
    }

    /// Starts a new frame at `now`.
    pub fn tick_at(&mut self, now: Instant) -> FrameTime {
        let (elapsed, delta) = if !self.started {
            self.started = true;
            if now >= self.start {
                self.last = now;
            }
            (Duration::ZERO, Duration::ZERO)
        } else if now > self.last {
            let raw_delta = now.duration_since(self.last);
            let delta = match self.max_delta {
                Some(limit) => raw_delta.min(limit),
                None => raw_delta,
            };
            self.last = now;
            (now.saturating_duration_since(self.start), delta)
        } else {
            (self.time.elapsed(), Duration::ZERO)
        };
        self.time = FrameTime::new(self.next_frame, elapsed, delta);
        self.next_frame = self.next_frame.saturating_add(1);
        self.time
    }

    /// Advances by `delta` from the previous timestamp.
    ///
    /// This is intended for deterministic tests and offline animation. The
    /// first call still reports zero delta; use [`FrameClock::reset_at`] before
    /// the sequence when the absolute origin matters.
    ///
    /// A step that overflows the range of the clock is shortened to
    /// `MAX_CLOCK_STEP` or zero if even that interval overflows.
    pub fn advance(&mut self, delta: Duration) -> FrameTime {
        let now = self
            .last
            .checked_add(delta)
            .or_else(|| self.last.checked_add(MAX_CLOCK_STEP))
            .unwrap_or(self.last);
        self.tick_at(now)
    }

    /// Returns the most recent frame time.
    pub const fn time(&self) -> FrameTime {
        self.time
    }

    /// Returns the timestamp of the last tick.
    pub const fn last(&self) -> Instant {
        self.last
    }

    /// Restarts the clock at the current time.
    pub fn reset(&mut self) {
        self.reset_at(self.now());
    }

    /// Restarts the clock at `start`.
    ///
    /// The per-frame clamp is kept, so a clock configured with
    /// [`FrameClock::set_max_delta`] keeps that setting across a reset. Only
    /// the timing state starts over.
    pub fn reset_at(&mut self, start: Instant) {
        let max_delta = self.max_delta;
        let clock = self.clock.take();
        *self = Self::new_at(start);
        self.clock = clock;
        self.max_delta = max_delta;
    }
}

impl Default for FrameClock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_frame_has_zero_elapsed_and_delta() {
        let start = Instant::now();
        let mut clock = FrameClock::new_at(start);
        let time = clock.tick_at(start);
        assert_eq!(time.frame(), 0);
        assert_eq!(time.elapsed(), Duration::ZERO);
        assert_eq!(time.delta(), Duration::ZERO);
        assert!(time.is_first());
        assert_eq!(clock.time(), time);
    }

    #[test]
    fn subsequent_frames_report_delta_and_elapsed() {
        let start = Instant::now();
        let mut clock = FrameClock::new_at(start);
        clock.tick_at(start);
        let time = clock.tick_at(start + Duration::from_millis(16));
        assert_eq!(time.frame(), 1);
        assert_eq!(time.elapsed(), Duration::from_millis(16));
        assert_eq!(time.delta(), Duration::from_millis(16));

        let time = clock.tick_at(start + Duration::from_millis(40));
        assert_eq!(time.frame(), 2);
        assert_eq!(time.elapsed(), Duration::from_millis(40));
        assert_eq!(time.delta(), Duration::from_millis(24));
    }

    #[test]
    fn backwards_time_does_not_move_the_clock_backwards() {
        let start = Instant::now();
        let mut clock = FrameClock::new_at(start);
        clock.tick_at(start + Duration::from_millis(20));
        let time = clock.tick_at(start + Duration::from_millis(10));
        assert_eq!(time.frame(), 1);
        assert_eq!(time.delta(), Duration::ZERO);
        assert_eq!(time.elapsed(), Duration::ZERO);
        assert_eq!(clock.last(), start + Duration::from_millis(20));
    }

    #[test]
    fn advance_is_deterministic() {
        let mut clock = FrameClock::new_at(Instant::now());
        clock.tick();
        let time = clock.advance(Duration::from_millis(8));
        assert_eq!(time.frame(), 1);
        assert_eq!(time.delta(), Duration::from_millis(8));
        assert!(time.elapsed() >= Duration::from_millis(8));
    }

    #[test]
    fn reset_restarts_frame_numbering() {
        let start = Instant::now();
        let mut clock = FrameClock::new_at(start);
        clock.tick_at(start);
        clock.tick_at(start + Duration::from_millis(16));
        clock.reset_at(start + Duration::from_secs(1));
        let time = clock.tick_at(start + Duration::from_secs(1));
        assert_eq!(time.frame(), 0);
        assert_eq!(time.elapsed(), Duration::ZERO);
    }

    #[test]
    fn idle_gap_delta_is_clamped_so_animations_do_not_teleport() {
        let start = Instant::now();
        let mut clock = FrameClock::new_at(start);
        clock.tick_at(start);
        let after_idle = clock.tick_at(start + Duration::from_secs(5));
        assert_eq!(after_idle.delta(), FrameClock::DEFAULT_MAX_DELTA);
        assert_eq!(after_idle.elapsed(), Duration::from_secs(5));

        clock.set_max_delta(None);
        let unclamped = clock.tick_at(start + Duration::from_secs(8));
        assert_eq!(unclamped.delta(), Duration::from_secs(3));
    }

    #[test]
    fn an_advancing_step_that_overflows_saturates_instead_of_panicking() {
        let start = Instant::now();
        let mut clock = FrameClock::new_at(start);
        clock.tick_at(start);
        // The step cannot be represented on the clock, so it is shortened to
        // the largest one this method accepts.
        let time = clock.advance(Duration::MAX);
        assert_eq!(
            time.delta(),
            MAX_CLOCK_STEP.min(FrameClock::DEFAULT_MAX_DELTA)
        );
        assert_eq!(clock.last(), start + MAX_CLOCK_STEP);
    }

    #[test]
    fn reset_at_keeps_the_configured_delta_clamp() {
        let mut clock = FrameClock::new_at(Instant::now());
        clock.set_max_delta(None);
        clock.tick();
        clock.reset_at(Instant::now());
        assert_eq!(clock.max_delta(), None);
        assert_eq!(clock.time().frame(), 0);
    }

    #[test]
    fn easing_curves_are_normalized_and_clamped() {
        for easing in [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
        ] {
            assert_eq!(easing.sample(0.0), 0.0);
            assert_eq!(easing.sample(1.0), 1.0);
            assert_eq!(easing.sample(-1.0), 0.0);
            assert_eq!(easing.sample(2.0), 1.0);
            assert_eq!(easing.sample(f32::NAN), 0.0);
            assert_eq!(easing.sample(f32::INFINITY), 0.0);
        }
        assert_eq!(Easing::Linear.sample(0.25), 0.25);
        assert!(Easing::EaseIn.sample(0.5) < 0.5);
        assert!(Easing::EaseOut.sample(0.5) > 0.5);
        assert_eq!(Easing::EaseInOut.sample(0.5), 0.5);
        assert!(Easing::EaseInOut.sample(0.25) < 0.25);
        assert!(Easing::EaseInOut.sample(0.75) > 0.75);
    }

    #[test]
    fn a_linear_animation_advances_to_the_exact_target() {
        let mut animation = Animation::new(0.0, 10.0, Duration::from_millis(100));
        assert_eq!(animation.progress(), 0.0);
        assert_eq!(animation.value(), 0.0);
        assert!(animation.is_running());

        assert!(animation.advance(Duration::from_millis(50)));
        assert_eq!(animation.progress(), 0.5);
        assert_eq!(animation.value(), 5.0);
        assert!(animation.advance(Duration::from_millis(50)));
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 10.0);

        assert!(!animation.advance(Duration::from_millis(1)));
        assert_eq!(animation.value(), 10.0);
    }

    #[test]
    fn zero_duration_and_finish_are_immediate() {
        let mut immediate = Animation::new(1.0, 2.0, Duration::ZERO);
        assert!(immediate.is_complete());
        assert_eq!(immediate.progress(), 1.0);
        assert_eq!(immediate.value(), 2.0);
        assert!(!immediate.advance(Duration::from_millis(1)));
        assert!(!immediate.finish());

        let mut animation = Animation::new(0.0, 100.0, Duration::from_secs(1));
        assert!(animation.advance(Duration::from_millis(250)));
        assert!(animation.finish());
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 100.0);
        assert!(!animation.finish());
    }

    #[test]
    fn easing_changes_the_value_but_not_linear_progress() {
        let mut animation =
            Animation::new(0.0, 100.0, Duration::from_millis(100)).with_easing(Easing::EaseIn);
        animation.advance(Duration::from_millis(50));
        assert_eq!(animation.progress(), 0.5);
        assert_eq!(animation.eased_progress(), 0.25);
        assert_eq!(animation.value(), 25.0);
    }

    #[test]
    fn retarget_starts_from_the_current_interpolated_value() {
        let mut animation = Animation::new(0.0, 100.0, Duration::from_millis(100));
        animation.advance(Duration::from_millis(50));
        assert_eq!(animation.value(), 50.0);

        animation.retarget(0.0);
        assert_eq!(animation.from(), 50.0);
        assert_eq!(animation.to(), 0.0);
        assert_eq!(animation.elapsed(), Duration::ZERO);
        assert_eq!(animation.value(), 50.0);

        animation.advance(Duration::from_millis(50));
        assert_eq!(animation.value(), 25.0);
    }

    #[test]
    fn retarget_with_changes_the_duration_and_keeps_the_easing() {
        let mut animation =
            Animation::new(0.0, 10.0, Duration::from_secs(1)).with_easing(Easing::EaseOut);
        animation.advance(Duration::from_millis(500));
        let current = animation.value();
        animation.retarget_with(20.0, Duration::from_millis(100));
        assert_eq!(animation.from(), current);
        assert_eq!(animation.duration(), Duration::from_millis(100));
        assert_eq!(animation.easing(), Easing::EaseOut);
        assert_eq!(animation.elapsed(), Duration::ZERO);
        assert!(animation.value() < 20.0);
    }

    #[test]
    fn lengths_interpolate_within_their_unit() {
        assert_eq!(
            Length::px(0.0).lerp(Length::px(100.0), 0.25),
            Length::px(25.0)
        );
        assert_eq!(
            Length::percent(0.0).lerp(Length::percent(1.0), 0.25),
            Length::percent(0.25)
        );
        assert_eq!(Length::Auto.lerp(Length::Auto, 0.5), Length::Auto);
        // The trait requires the target at the end of the range.
        assert_eq!(
            Length::px(10.0).lerp(Length::px(20.0), 1.0),
            Length::px(20.0)
        );
        assert_eq!(
            Length::percent(0.1).lerp(Length::percent(0.9), 1.0),
            Length::percent(0.9)
        );
    }

    #[test]
    fn lengths_with_different_units_switch_at_the_midpoint() {
        let from = Length::px(10.0);
        let to = Length::percent(0.5);
        assert_eq!(from.lerp(to, 0.0), from);
        assert_eq!(from.lerp(to, 0.49), from);
        assert_eq!(from.lerp(to, 0.5), to);
        assert_eq!(from.lerp(to, 1.0), to);
        assert_eq!(Length::Auto.lerp(Length::px(10.0), 0.25), Length::Auto);
        assert_eq!(Length::Auto.lerp(Length::px(10.0), 1.0), Length::px(10.0));
    }

    #[test]
    fn a_length_animation_reaches_its_target() {
        // An animated length is what a width or a height needs, so the
        // value can be read and assigned to a style property.
        let mut animation = Animation::new(
            Length::px(0.0),
            Length::px(100.0),
            Duration::from_millis(100),
        );
        animation.advance(Duration::from_millis(50));
        assert_eq!(animation.value(), Length::px(50.0));
        animation.advance(Duration::from_millis(50));
        assert_eq!(animation.value(), Length::px(100.0));
    }

    #[test]
    fn built_in_animatable_types_interpolate() {
        assert_eq!(2.0f32.lerp(4.0, 0.25), 2.5);
        assert_eq!(
            Color::BLACK.lerp(Color::WHITE, 0.5),
            Color::rgba(128, 128, 128, 255)
        );
        assert_eq!(
            Point::new(0.0, 10.0).lerp(Point::new(10.0, 0.0), 0.5),
            Point::new(5.0, 5.0)
        );
        assert_eq!(
            Size::new(0.0, 10.0).lerp(Size::new(10.0, 0.0), 0.5),
            Size::new(5.0, 5.0)
        );
        assert_eq!(
            Rect::new(0.0, 0.0, 10.0, 20.0).lerp(Rect::new(10.0, 20.0, 30.0, 40.0), 0.5),
            Rect::new(5.0, 10.0, 20.0, 30.0)
        );
    }

    #[test]
    fn delay_holds_the_start_value_before_the_first_pass() {
        let mut animation = Animation::new(0.0, 10.0, Duration::from_millis(100))
            .with_delay(Duration::from_millis(50));
        assert!(animation.is_running());
        assert_eq!(animation.value(), 0.0);

        assert!(animation.advance(Duration::from_millis(25)));
        assert_eq!(animation.delay_remaining(), Duration::from_millis(25));
        assert_eq!(animation.value(), 0.0);

        assert!(animation.advance(Duration::from_millis(25)));
        assert_eq!(animation.delay_remaining(), Duration::ZERO);
        assert_eq!(animation.value(), 0.0);
        assert!(animation.is_running());

        assert!(animation.advance(Duration::from_millis(50)));
        assert_eq!(animation.value(), 5.0);
    }

    #[test]
    fn a_finite_loop_restarts_and_ends_at_the_target() {
        let mut animation = Animation::new(0.0, 10.0, Duration::from_millis(100))
            .with_repeat(AnimationRepeat::Loop)
            .with_repeat_count(2);
        assert_eq!(animation.repeat(), AnimationRepeat::Loop);
        assert_eq!(animation.repeat_count(), Some(2));

        assert!(animation.advance(Duration::from_millis(50)));
        assert_eq!(animation.value(), 5.0);

        assert!(animation.advance(Duration::from_millis(50)));
        assert_eq!(animation.completed_iterations(), 1);
        assert!(animation.is_running());
        assert_eq!(animation.value(), 0.0);

        assert!(animation.advance(Duration::from_millis(100)));
        assert_eq!(animation.completed_iterations(), 2);
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 10.0);
        assert!(!animation.advance(Duration::from_millis(1)));
    }

    #[test]
    fn ping_pong_alternates_direction_and_final_value() {
        let mut animation = Animation::new(0.0, 10.0, Duration::from_millis(100))
            .with_repeat(AnimationRepeat::PingPong)
            .with_repeat_count(2);
        assert_eq!(animation.direction(), AnimationDirection::Forward);

        animation.advance(Duration::from_millis(50));
        assert_eq!(animation.value(), 5.0);

        animation.advance(Duration::from_millis(50));
        assert_eq!(animation.direction(), AnimationDirection::Reverse);
        assert_eq!(animation.completed_iterations(), 1);
        assert_eq!(animation.progress(), 1.0);
        assert_eq!(animation.value(), 10.0);

        animation.advance(Duration::from_millis(50));
        assert_eq!(animation.progress(), 0.5);
        assert_eq!(animation.value(), 5.0);

        animation.advance(Duration::from_millis(50));
        assert!(animation.is_complete());
        assert_eq!(animation.completed_iterations(), 2);
        assert_eq!(animation.value(), 0.0);
    }

    #[test]
    fn a_large_delta_crosses_multiple_ping_pong_passes() {
        let mut animation = Animation::new(0.0, 10.0, Duration::from_millis(100))
            .with_repeat(AnimationRepeat::PingPong)
            .with_repeat_count(5);

        assert!(animation.advance(Duration::from_millis(250)));
        assert_eq!(animation.completed_iterations(), 2);
        assert_eq!(animation.direction(), AnimationDirection::Forward);
        assert_eq!(animation.progress(), 0.5);
        assert_eq!(animation.value(), 5.0);
    }

    #[test]
    fn infinite_loop_stays_running_until_finished() {
        let mut animation = Animation::new(0.0, 10.0, Duration::from_millis(100))
            .with_repeat(AnimationRepeat::Loop);
        assert!(animation.advance(Duration::from_secs(1)));
        assert!(animation.is_running());
        assert_eq!(animation.completed_iterations(), 10);
        assert_eq!(animation.value(), 0.0);

        assert!(animation.finish());
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 10.0);
    }

    #[test]
    fn zero_duration_and_zero_repeat_count_complete_immediately() {
        let animation = Animation::new(0.0, 1.0, Duration::ZERO)
            .with_repeat(AnimationRepeat::Loop)
            .with_repeat_count(3);
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 1.0);

        let animation = Animation::new(0.0, 1.0, Duration::from_millis(100))
            .with_repeat(AnimationRepeat::Loop)
            .with_repeat_count(0);
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 0.0);
    }

    #[test]
    fn a_zero_repeat_count_applies_in_either_builder_order() {
        // The count comes first, while the animation is still a one-shot, and
        // the repeating mode is chosen afterwards.
        let animation = Animation::new(0.0, 1.0, Duration::from_millis(100))
            .with_repeat_count(0)
            .with_repeat(AnimationRepeat::Loop);
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 0.0);
        assert_eq!(animation.elapsed(), Duration::ZERO);

        let animation = Animation::new(0.0, 1.0, Duration::from_millis(100))
            .with_repeat_count(0)
            .with_repeat(AnimationRepeat::PingPong);
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 0.0);
    }

    #[test]
    fn a_zero_repeat_count_is_ignored_for_a_one_shot_animation() {
        let mut animation =
            Animation::new(0.0, 1.0, Duration::from_millis(100)).with_repeat_count(0);
        assert!(!animation.is_complete());
        animation.advance(Duration::from_millis(100));
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 1.0);
    }

    #[test]
    fn retarget_skips_delay_and_resets_repetition() {
        let mut animation = Animation::new(0.0, 10.0, Duration::from_millis(100))
            .with_delay(Duration::from_millis(50))
            .with_repeat(AnimationRepeat::PingPong)
            .with_repeat_count(4);
        animation.advance(Duration::from_millis(150));
        assert_eq!(animation.completed_iterations(), 1);
        assert_eq!(animation.direction(), AnimationDirection::Reverse);

        animation.retarget(20.0);
        assert_eq!(animation.from(), 10.0);
        assert_eq!(animation.to(), 20.0);
        assert_eq!(animation.delay_remaining(), Duration::ZERO);
        assert_eq!(animation.completed_iterations(), 0);
        assert_eq!(animation.direction(), AnimationDirection::Forward);
        assert_eq!(animation.value(), 10.0);

        animation.advance(Duration::from_millis(50));
        assert_eq!(animation.value(), 15.0);
    }

    #[test]
    fn reduced_motion_snaps_to_the_final_value() {
        let mut animation = Animation::new(0.0, 100.0, Duration::from_secs(1));
        animation.advance(Duration::from_millis(100));
        assert!(animation.apply_motion_preference(MotionPreference::Reduced));
        assert!(animation.is_complete());
        assert_eq!(animation.value(), 100.0);
        assert!(!animation.apply_motion_preference(MotionPreference::Reduced));
        assert!(!animation.apply_motion_preference(MotionPreference::Full));
    }

    #[test]
    fn delayed_zero_duration_animation_holds_start_until_delay_expires() {
        let mut animation =
            Animation::new(10.0_f32, 90.0, Duration::ZERO).with_delay(Duration::from_millis(120));
        assert!(animation.is_running());
        assert!(!animation.is_complete());
        assert_eq!(animation.progress(), 0.0);
        assert_eq!(animation.value(), 10.0);

        assert!(!animation.advance(Duration::ZERO));
        assert!(animation.is_running());
        assert_eq!(animation.value(), 10.0);

        assert!(animation.advance(Duration::from_millis(119)));
        assert!(animation.is_running());
        assert_eq!(animation.delay_remaining(), Duration::from_millis(1));
        assert_eq!(animation.progress(), 0.0);
        assert_eq!(animation.value(), 10.0);

        assert!(animation.advance(Duration::from_millis(1)));
        assert!(animation.is_complete());
        assert!(!animation.is_running());
        assert_eq!(animation.delay_remaining(), Duration::ZERO);
        assert_eq!(animation.progress(), 1.0);
        assert_eq!(animation.value(), 90.0);
        assert!(!animation.advance(Duration::from_millis(10)));

        let empty_repeat = Animation::new(10.0_f32, 90.0, Duration::ZERO)
            .with_repeat(AnimationRepeat::Loop)
            .with_repeat_count(0)
            .with_delay(Duration::from_millis(120));
        assert!(empty_repeat.is_complete());
        assert_eq!(empty_repeat.value(), 10.0);
    }
}
