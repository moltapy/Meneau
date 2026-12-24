//! Application-owned signal animation registry and retained declarative element transitions.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use meneau_core::Color;

use crate::motion::animation::{Animatable, Animation, MotionPreference};
use crate::motion::spec::{AnimationSpec, SpringConfig, TransitionProperty};
use crate::motion::spring::Spring;

use super::change_set::FrameToken;
use super::dependency::{DependencySource, WindowKey};
use super::element::{InteractKey, ViewMountId};
use super::executor::TaskScope;
use super::store::{AppContext, AppId, ReadSignal, Signal, SlotId, WeakSignal, WriteOrigin};
use super::transaction::ActionError;

/// Default target frame sampling interval (~60 Hz, 16.67 ms).
const ANIMATION_FRAME_STEP: Duration = Duration::from_nanos(16_666_667);

/// Fixed deterministic integration substep for runtime-driven springs (2 ms, <= 1/480 s).
const SPRING_FIXED_STEP: Duration = Duration::from_micros(2_000);

/// Maximum suspension gap before a spring converges directly to its resting target.
const SPRING_SNAP_GAP: Duration = Duration::from_secs(2);

/// Opaque generational token identifying one scheduled signal animation.
///
/// Unlike [`Task`](crate::runtime::Task), dropping an `AnimationId` does **not**
/// cancel the animation. Pass it to
/// [`Transaction::cancel_animation`](crate::runtime::Transaction::cancel_animation)
/// or write directly to the animated [`Signal`] to stop it early.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AnimationId {
    pub(crate) app_id: AppId,
    pub(crate) slot: SlotId,
    pub(crate) generation: u64,
}

enum AnimationOutcome {
    Running(Option<Instant>),
    Completed,
    Expired,
}

trait RunningAnimation {
    fn scope(&self) -> TaskScope;
    fn is_live(&self, cx: &AppContext) -> bool;
    fn sample_and_commit(
        &mut self,
        id: AnimationId,
        now: Instant,
        cx: &mut AppContext,
    ) -> AnimationOutcome;
    fn commit_current_for_preemption(&mut self, now: Instant, cx: &mut AppContext);
    fn snap_to_target(&mut self, cx: &mut AppContext);
    fn spring_handoff(&self) -> Option<(SpringConfig, f32)> {
        None
    }
}

struct TweenRunner<T: Animatable + PartialEq + 'static> {
    scope: TaskScope,
    target_signal: WeakSignal<T>,
    animation: Animation<T>,
    last_tick: Instant,
}

impl<T: Animatable + PartialEq + 'static> RunningAnimation for TweenRunner<T> {
    fn scope(&self) -> TaskScope {
        self.scope
    }

    fn is_live(&self, cx: &AppContext) -> bool {
        cx.valid_scope(self.scope) && self.target_signal.upgrade(cx).is_some()
    }

    fn sample_and_commit(
        &mut self,
        id: AnimationId,
        now: Instant,
        cx: &mut AppContext,
    ) -> AnimationOutcome {
        if !cx.valid_scope(self.scope) {
            return AnimationOutcome::Expired;
        }
        let Some(signal) = self.target_signal.upgrade(cx) else {
            return AnimationOutcome::Expired;
        };
        let delta = now.saturating_duration_since(self.last_tick);
        if !delta.is_zero() {
            self.last_tick = now;
            self.animation.advance(delta);
            let value = self.animation.value();
            cx.set_signal_with_origin(signal.id(), value, WriteOrigin::Animation(id));
        }
        if self.animation.is_complete() {
            return AnimationOutcome::Completed;
        }
        let delay_rem = self.animation.delay_remaining();
        let next_wait = if !delay_rem.is_zero() {
            delay_rem
        } else {
            let pass_rem = self
                .animation
                .duration()
                .saturating_sub(self.animation.elapsed());
            if pass_rem.is_zero() {
                ANIMATION_FRAME_STEP
            } else {
                pass_rem.min(ANIMATION_FRAME_STEP)
            }
        };
        AnimationOutcome::Running(now.checked_add(next_wait))
    }

    fn commit_current_for_preemption(&mut self, now: Instant, cx: &mut AppContext) {
        if !cx.valid_scope(self.scope) {
            return;
        }
        let Some(signal) = self.target_signal.upgrade(cx) else {
            return;
        };
        let delta = now.saturating_duration_since(self.last_tick);
        if !delta.is_zero() {
            self.last_tick = now;
            self.animation.advance(delta);
        }
        let value = self.animation.value();
        cx.set_signal_with_origin(signal.id(), value, WriteOrigin::Runtime);
    }

    fn snap_to_target(&mut self, cx: &mut AppContext) {
        if !cx.valid_scope(self.scope) {
            return;
        }
        let Some(signal) = self.target_signal.upgrade(cx) else {
            return;
        };
        self.animation.finish();
        let value = self.animation.value();
        cx.set_signal_with_origin(signal.id(), value, WriteOrigin::Runtime);
    }
}

struct SpringRunner {
    scope: TaskScope,
    target_signal: WeakSignal<f32>,
    config: SpringConfig,
    spring: Spring,
    last_tick: Instant,
    remainder: Duration,
}

impl SpringRunner {
    fn integrate_to(&mut self, now: Instant) -> bool {
        let delta = now.saturating_duration_since(self.last_tick);
        if delta.is_zero() {
            return false;
        }
        self.last_tick = now;
        if delta >= SPRING_SNAP_GAP {
            self.remainder = Duration::ZERO;
            self.spring.finish();
            return true;
        }
        let mut total = self.remainder.saturating_add(delta);
        let mut stepped = false;
        while total >= SPRING_FIXED_STEP && !self.spring.is_settled() {
            self.spring.advance(SPRING_FIXED_STEP);
            total = total.saturating_sub(SPRING_FIXED_STEP);
            stepped = true;
        }
        if self.spring.is_settled() {
            self.remainder = Duration::ZERO;
            self.spring.finish();
            true
        } else {
            self.remainder = total;
            stepped
        }
    }
}

impl RunningAnimation for SpringRunner {
    fn scope(&self) -> TaskScope {
        self.scope
    }

    fn is_live(&self, cx: &AppContext) -> bool {
        cx.valid_scope(self.scope) && self.target_signal.upgrade(cx).is_some()
    }

    fn sample_and_commit(
        &mut self,
        id: AnimationId,
        now: Instant,
        cx: &mut AppContext,
    ) -> AnimationOutcome {
        if !cx.valid_scope(self.scope) {
            return AnimationOutcome::Expired;
        }
        let Some(signal) = self.target_signal.upgrade(cx) else {
            return AnimationOutcome::Expired;
        };
        if self.integrate_to(now) {
            cx.set_signal_with_origin(signal.id(), self.spring.value(), WriteOrigin::Animation(id));
        }
        if self.spring.is_settled() {
            AnimationOutcome::Completed
        } else {
            AnimationOutcome::Running(now.checked_add(ANIMATION_FRAME_STEP))
        }
    }

    fn commit_current_for_preemption(&mut self, now: Instant, cx: &mut AppContext) {
        if !cx.valid_scope(self.scope) {
            return;
        }
        let Some(signal) = self.target_signal.upgrade(cx) else {
            return;
        };
        if self.integrate_to(now) {
            cx.set_signal_with_origin(signal.id(), self.spring.value(), WriteOrigin::Runtime);
        }
    }

    fn snap_to_target(&mut self, cx: &mut AppContext) {
        if !cx.valid_scope(self.scope) {
            return;
        }
        let Some(signal) = self.target_signal.upgrade(cx) else {
            return;
        };
        self.remainder = Duration::ZERO;
        self.spring.finish();
        cx.set_signal_with_origin(signal.id(), self.spring.value(), WriteOrigin::Runtime);
    }

    fn spring_handoff(&self) -> Option<(SpringConfig, f32)> {
        Some((self.config, self.spring.velocity()))
    }
}

struct AnimationEntry {
    id: AnimationId,
    runner: Box<dyn RunningAnimation>,
}

#[derive(Default)]
pub(crate) struct AnimationRegistry {
    entries: HashMap<SlotId, AnimationEntry>,
    active_ids: HashMap<SlotId, AnimationId>,
    next_generation: u64,
}

impl AnimationRegistry {
    fn mint_id(&mut self, app_id: AppId, slot: SlotId) -> AnimationId {
        self.next_generation = self.next_generation.saturating_add(1);
        AnimationId {
            app_id,
            slot,
            generation: self.next_generation,
        }
    }

    pub(crate) fn is_current(&self, slot: SlotId, id: AnimationId) -> bool {
        self.active_ids.get(&slot) == Some(&id)
    }

    pub(crate) fn cancel_slot(&mut self, slot: SlotId) -> bool {
        let removed_active = self.active_ids.remove(&slot).is_some();
        let removed_entry = self.entries.remove(&slot).is_some();
        removed_active || removed_entry
    }

    pub(crate) fn cancel_id(&mut self, id: AnimationId) -> bool {
        if self.active_ids.get(&id.slot) == Some(&id) {
            self.active_ids.remove(&id.slot);
            self.entries.remove(&id.slot);
            true
        } else {
            false
        }
    }

    pub(crate) fn revoke(&mut self, ends: impl Fn(TaskScope) -> bool) {
        let mut expired = Vec::new();
        self.entries.retain(|slot, entry| {
            if ends(entry.runner.scope()) {
                expired.push((*slot, entry.id));
                false
            } else {
                true
            }
        });
        for (slot, id) in expired {
            if self.active_ids.get(&slot) == Some(&id) {
                self.active_ids.remove(&slot);
            }
        }
    }

    pub(crate) fn remove_dead_slots(&mut self, dead: &std::collections::HashSet<SlotId>) {
        for slot in dead {
            self.active_ids.remove(slot);
            self.entries.remove(slot);
        }
    }
}

impl AppContext {
    /// Returns the application's current [`MotionPreference`] (defaults to [`MotionPreference::Full`]).
    ///
    /// Reading this inside [`View::view`](crate::runtime::View::view) or [`Memo`](crate::runtime::Memo)
    /// computation registers a reactive dependency on motion preference changes.
    pub fn motion_preference(&self) -> MotionPreference {
        self.record_read(DependencySource::Global(std::any::TypeId::of::<
            MotionPreference,
        >()));
        self.motion_preference
    }

    /// Sets the application's [`MotionPreference`].
    ///
    /// Switching to [`MotionPreference::Reduced`] immediately snaps all in-flight
    /// animations and springs to their final target values and clears animation deadlines.
    pub fn set_motion_preference(&mut self, preference: MotionPreference) {
        if self.motion_preference == preference {
            return;
        }
        self.motion_preference = preference;
        if preference.is_reduced() {
            self.snap_all_animations();
        }
        self.source_changed(DependencySource::Global(std::any::TypeId::of::<
            MotionPreference,
        >()));
        self.needs_redraw = true;
    }

    pub(crate) fn validate_signal_slot(&self, slot: SlotId) -> Result<(), ActionError> {
        if slot.app_id() != self.app_id() {
            Err(ActionError::ForeignApplication)
        } else if !self.is_live(slot) {
            Err(ActionError::StaleTarget)
        } else {
            Ok(())
        }
    }

    fn preempt_slot(&mut self, slot: SlotId, now: Instant) -> Option<(SpringConfig, f32)> {
        self.animations.active_ids.remove(&slot);
        let mut old = self.animations.entries.remove(&slot)?;
        old.runner.commit_current_for_preemption(now, self);
        old.runner.spring_handoff()
    }

    pub(crate) fn start_tween_animation<T>(
        &mut self,
        signal: &Signal<T>,
        to: T,
        spec: AnimationSpec,
        scope: TaskScope,
    ) -> Result<AnimationId, ActionError>
    where
        T: Animatable + PartialEq + 'static,
    {
        let slot = signal.id();
        if let Err(err) = self.validate_signal_slot(slot) {
            self.animations.cancel_slot(slot);
            return Err(err);
        }
        if !self.valid_scope(scope) {
            return Err(ActionError::Unmounted);
        }
        let now = self.now();
        let _ = self.preempt_slot(slot, now);
        let Some(from) = signal.peek(self).copied() else {
            self.animations.cancel_slot(slot);
            return Err(ActionError::StaleTarget);
        };
        let id = self.animations.mint_id(self.app_id(), slot);
        if self.motion_preference.is_reduced()
            || (spec.duration.is_zero() && spec.delay.is_zero())
            || (from == to && spec.delay.is_zero())
        {
            self.set_signal_with_origin(slot, to, WriteOrigin::Runtime);
            return Ok(id);
        }
        let animation = Animation::new(from, to, spec.duration)
            .with_easing(spec.easing)
            .with_delay(spec.delay);
        let runner = TweenRunner {
            scope,
            target_signal: signal.downgrade(),
            animation,
            last_tick: now,
        };
        self.animations.active_ids.insert(slot, id);
        self.animations.entries.insert(
            slot,
            AnimationEntry {
                id,
                runner: Box::new(runner),
            },
        );
        self.executor.wake();
        Ok(id)
    }

    pub(crate) fn start_spring_animation(
        &mut self,
        signal: &Signal<f32>,
        target: f32,
        config: SpringConfig,
        scope: TaskScope,
    ) -> Result<AnimationId, ActionError> {
        let slot = signal.id();
        if let Err(err) = self.validate_signal_slot(slot) {
            self.animations.cancel_slot(slot);
            return Err(err);
        }
        if !self.valid_scope(scope) {
            return Err(ActionError::Unmounted);
        }
        let config = config.normalized();
        let safe_target = if target.is_finite() { target } else { 0.0 };
        let now = self.now();
        let handoff = self.preempt_slot(slot, now);
        let Some(from) = signal.peek(self).copied() else {
            self.animations.cancel_slot(slot);
            return Err(ActionError::StaleTarget);
        };
        let id = self.animations.mint_id(self.app_id(), slot);
        if self.motion_preference.is_reduced() {
            self.set_signal_with_origin(slot, safe_target, WriteOrigin::Runtime);
            return Ok(id);
        }
        let initial_velocity = match handoff {
            Some((old_cfg, vel)) if old_cfg == config => vel,
            _ => 0.0,
        };
        let spring = Spring::new(from, safe_target)
            .with_stiffness(config.stiffness)
            .with_damping(config.damping)
            .with_mass(config.mass)
            .with_tolerance(config.tolerance)
            .with_velocity(initial_velocity);
        if spring.is_settled() {
            self.set_signal_with_origin(slot, safe_target, WriteOrigin::Runtime);
            return Ok(id);
        }
        let runner = SpringRunner {
            scope,
            target_signal: signal.downgrade(),
            config,
            spring,
            last_tick: now,
            remainder: Duration::ZERO,
        };
        self.animations.active_ids.insert(slot, id);
        self.animations.entries.insert(
            slot,
            AnimationEntry {
                id,
                runner: Box::new(runner),
            },
        );
        self.executor.wake();
        Ok(id)
    }

    pub(crate) fn cancel_animation_by_id(&mut self, id: AnimationId) -> Result<bool, ActionError> {
        if id.app_id != self.app_id() {
            return Err(ActionError::ForeignApplication);
        }
        Ok(self.animations.cancel_id(id))
    }

    pub(crate) fn stop_signal_animation(&mut self, slot: SlotId) -> Result<bool, ActionError> {
        self.validate_signal_slot(slot)?;
        Ok(self.animations.cancel_slot(slot))
    }

    pub(crate) fn is_signal_animating(&self, slot: SlotId) -> bool {
        if slot.app_id() != self.app_id() || !self.is_live(slot) {
            return false;
        }
        if let Some(entry) = self.animations.entries.get(&slot) {
            entry.runner.is_live(self)
        } else {
            self.animations.active_ids.contains_key(&slot)
        }
    }

    pub(super) fn snap_all_animations(&mut self) {
        self.animations.active_ids.clear();
        let entries = std::mem::take(&mut self.animations.entries);
        for (_, mut entry) in entries {
            entry.runner.snap_to_target(self);
        }
    }

    pub(super) fn step_animations(&mut self, now: Instant) -> Option<Instant> {
        if self.animations.entries.is_empty() {
            return None;
        }
        if self.motion_preference.is_reduced() {
            self.snap_all_animations();
            return None;
        }
        let entries = std::mem::take(&mut self.animations.entries);
        let mut kept = HashMap::with_capacity(entries.len());
        let mut earliest_deadline: Option<Instant> = None;
        for (slot, mut entry) in entries {
            if !self.animations.is_current(slot, entry.id) {
                continue;
            }
            match entry.runner.sample_and_commit(entry.id, now, self) {
                AnimationOutcome::Running(next) => {
                    if self.animations.is_current(slot, entry.id) {
                        if let Some(at) = next {
                            earliest_deadline =
                                Some(earliest_deadline.map_or(at, |prev| prev.min(at)));
                        }
                        kept.insert(slot, entry);
                    }
                }
                AnimationOutcome::Completed | AnimationOutcome::Expired => {
                    if self.animations.is_current(slot, entry.id) {
                        self.animations.active_ids.remove(&slot);
                    }
                }
            }
        }
        // Preserve any entries newly added during callbacks, while restoring surviving runners.
        for (slot, entry) in kept {
            self.animations.entries.entry(slot).or_insert(entry);
        }
        earliest_deadline
    }
}

// ============================================================================
// Retained Declarative Element Transitions (`Div::transition`)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TransitionKey {
    pub(crate) window: WindowKey,
    pub(crate) mount: ViewMountId,
    pub(crate) element: InteractKey,
    pub(crate) property: TransitionProperty,
}

struct TransitionState<T: 'static> {
    target: T,
    presentation: Signal<T>,
    active: Option<AnimationId>,
}

enum StagedTransition<T: 'static> {
    Added { target: T, presentation: Signal<T> },
    Existing { target: T, spec: AnimationSpec },
}

struct PendingTransitionReceipt<T: 'static> {
    token: FrameToken,
    window_scope: Option<TaskScope>,
    staged: HashMap<TransitionKey, StagedTransition<T>>,
}

struct TransitionMap<T: 'static> {
    committed: HashMap<TransitionKey, TransitionState<T>>,
    staged: HashMap<TransitionKey, StagedTransition<T>>,
    pending_receipt: Option<PendingTransitionReceipt<T>>,
}

impl<T: 'static> Default for TransitionMap<T> {
    fn default() -> Self {
        Self {
            committed: HashMap::new(),
            staged: HashMap::new(),
            pending_receipt: None,
        }
    }
}

impl<T: Animatable + PartialEq + 'static> TransitionMap<T> {
    fn begin(&mut self) {
        self.staged.clear();
        self.pending_receipt = None;
    }

    fn resolve_for_paint(
        &mut self,
        key: TransitionKey,
        target: T,
        spec: AnimationSpec,
        cx: &mut AppContext,
    ) -> (T, ReadSignal<T>) {
        if let Some(already) = self.staged.get(&key) {
            match already {
                StagedTransition::Added { presentation, .. } => {
                    return (target, presentation.read_only());
                }
                StagedTransition::Existing { .. } => {
                    if let Some(committed) = self.committed.get(&key) {
                        let immediate = cx.motion_preference.is_reduced()
                            || (spec.duration.is_zero() && spec.delay.is_zero());
                        let val = if committed.target != target && immediate {
                            target
                        } else {
                            committed.presentation.peek(cx).copied().unwrap_or(target)
                        };
                        return (val, committed.presentation.read_only());
                    }
                }
            }
        }
        if let Some(committed) = self.committed.get(&key) {
            let immediate = cx.motion_preference.is_reduced()
                || (spec.duration.is_zero() && spec.delay.is_zero());
            let paint_val = if committed.target != target && immediate {
                target
            } else {
                committed.presentation.peek(cx).copied().unwrap_or(target)
            };
            let read_only = committed.presentation.read_only();
            self.staged
                .insert(key, StagedTransition::Existing { target, spec });
            (paint_val, read_only)
        } else {
            let presentation = cx.signal(target);
            let read_only = presentation.read_only();
            self.staged.insert(
                key,
                StagedTransition::Added {
                    target,
                    presentation,
                },
            );
            (target, read_only)
        }
    }

    fn stage_for_receipt(&mut self, token: FrameToken, window_scope: Option<TaskScope>) {
        let staged = std::mem::take(&mut self.staged);
        self.pending_receipt = Some(PendingTransitionReceipt {
            token,
            window_scope,
            staged,
        });
    }

    fn acknowledge(&mut self, token: FrameToken, cx: &mut AppContext) {
        let Some(receipt) = self.pending_receipt.take_if(|r| r.token == token) else {
            return;
        };
        let window_scope = receipt.window_scope;
        let staged = receipt.staged;
        self.committed.retain(|key, state| {
            if staged.contains_key(key) {
                true
            } else {
                if let Some(id) = state.active.take() {
                    let _ = cx.cancel_animation_by_id(id);
                }
                let _ = cx.stop_signal_animation(state.presentation.id());
                false
            }
        });
        for (key, entry) in staged {
            match entry {
                StagedTransition::Added {
                    target,
                    presentation,
                } => {
                    self.committed.insert(
                        key,
                        TransitionState {
                            target,
                            presentation,
                            active: None,
                        },
                    );
                }
                StagedTransition::Existing { target, spec } => {
                    if let Some(state) = self.committed.get_mut(&key)
                        && state.target != target
                    {
                        state.target = target;
                        let scope = cx.view_scope(key.mount, window_scope);
                        state.active = cx
                            .start_tween_animation(&state.presentation, target, spec, scope)
                            .ok()
                            .filter(|_| cx.is_signal_animating(state.presentation.id()));
                    }
                }
            }
        }
    }

    fn retry(&mut self, token: FrameToken) {
        let _ = self.pending_receipt.take_if(|r| r.token == token);
    }

    fn discard(&mut self) {
        self.staged.clear();
        self.pending_receipt = None;
    }

    fn unmount(&mut self, cx: &mut AppContext) {
        self.staged.clear();
        self.pending_receipt = None;
        for (_, mut state) in self.committed.drain() {
            if let Some(id) = state.active.take() {
                let _ = cx.cancel_animation_by_id(id);
            }
            let _ = cx.stop_signal_animation(state.presentation.id());
        }
    }
}

#[derive(Default)]
pub(crate) struct TransitionRegistry {
    colors: TransitionMap<Color>,
    scalars: TransitionMap<f32>,
    unkeyed_count: u64,
}

impl TransitionRegistry {
    pub(crate) fn begin_frame(&mut self) {
        self.colors.begin();
        self.scalars.begin();
    }

    pub(crate) fn record_unkeyed(&mut self) {
        self.unkeyed_count = self.unkeyed_count.saturating_add(1);
    }

    pub(crate) const fn unkeyed_count(&self) -> u64 {
        self.unkeyed_count
    }

    pub(crate) fn peek_color(
        &self,
        key: &TransitionKey,
        target: Color,
        spec: AnimationSpec,
        cx: &AppContext,
    ) -> Color {
        if let Some(committed) = self.colors.committed.get(key) {
            let immediate = cx.motion_preference.is_reduced()
                || (spec.duration.is_zero() && spec.delay.is_zero());
            if committed.target != target && immediate {
                target
            } else {
                committed.presentation.peek(cx).copied().unwrap_or(target)
            }
        } else {
            target
        }
    }

    pub(crate) fn resolve_color(
        &mut self,
        key: TransitionKey,
        target: Color,
        spec: AnimationSpec,
        cx: &mut AppContext,
    ) -> (Color, ReadSignal<Color>) {
        self.colors.resolve_for_paint(key, target, spec, cx)
    }

    pub(crate) fn resolve_f32(
        &mut self,
        key: TransitionKey,
        target: f32,
        spec: AnimationSpec,
        cx: &mut AppContext,
    ) -> (f32, ReadSignal<f32>) {
        self.scalars.resolve_for_paint(key, target, spec, cx)
    }

    pub(crate) fn stage_for_receipt(&mut self, token: FrameToken, window_scope: Option<TaskScope>) {
        self.colors.stage_for_receipt(token, window_scope);
        self.scalars.stage_for_receipt(token, window_scope);
    }

    pub(crate) fn acknowledge(&mut self, token: FrameToken, cx: &mut AppContext) {
        self.colors.acknowledge(token, cx);
        self.scalars.acknowledge(token, cx);
    }

    pub(crate) fn retry(&mut self, token: FrameToken) {
        self.colors.retry(token);
        self.scalars.retry(token);
    }

    pub(crate) fn discard(&mut self) {
        self.colors.discard();
        self.scalars.discard();
    }

    pub(crate) fn unmount(&mut self, cx: &mut AppContext) {
        self.colors.unmount(cx);
        self.scalars.unmount(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::animation::Easing;
    use crate::runtime::VirtualClock;

    #[test]
    fn tween_advances_on_virtual_clock_and_clears_deadline_when_done() {
        let t0 = Instant::now();
        let clock = VirtualClock::new(t0);
        let mut cx = AppContext::with_clock(clock.clone());
        let sig = cx.signal(0.0_f32);

        let id = cx
            .start_tween_animation(
                &sig,
                100.0,
                AnimationSpec::new(Duration::from_millis(100)).easing(Easing::Linear),
                TaskScope::App,
            )
            .unwrap();
        // Dropping AnimationId does not cancel the animation.
        let _ = id;
        assert!(cx.is_signal_animating(sig.id()));

        // Same-instant pump does not advance time.
        let d0 = cx.update_foreground(t0);
        assert!(d0.is_some());
        assert_eq!(sig.get(&cx), Some(0.0));

        clock.advance(Duration::from_millis(50));
        let d1 = cx.update_foreground(clock.now());
        assert!(d1.is_some());
        assert_eq!(sig.get(&cx), Some(50.0));

        clock.advance(Duration::from_millis(50));
        let d2 = cx.update_foreground(clock.now());
        assert_eq!(d2, None);
        assert_eq!(sig.get(&cx), Some(100.0));
        assert!(!cx.is_signal_animating(sig.id()));
    }

    #[test]
    fn user_signal_write_cancels_active_animation_and_stale_token_returns_false() {
        let t0 = Instant::now();
        let clock = VirtualClock::new(t0);
        let mut cx = AppContext::with_clock(clock.clone());
        let sig = cx.signal(0.0_f32);

        let old_id = cx
            .start_tween_animation(
                &sig,
                1.0,
                AnimationSpec::new(Duration::from_millis(200)),
                TaskScope::App,
            )
            .unwrap();
        clock.advance(Duration::from_millis(100));
        cx.update_foreground(clock.now());
        assert_eq!(sig.get(&cx), Some(0.5));

        // Preempt with a second animation; old token can no longer cancel the new one.
        let new_id = cx
            .start_tween_animation(
                &sig,
                0.0,
                AnimationSpec::new(Duration::from_millis(200)),
                TaskScope::App,
            )
            .unwrap();
        assert_ne!(old_id, new_id);
        assert_eq!(cx.cancel_animation_by_id(old_id), Ok(false));
        assert!(cx.is_signal_animating(sig.id()));

        // Direct user write takes ownership and cancels the running animation.
        sig.set(0.75, &mut cx);
        assert!(!cx.is_signal_animating(sig.id()));
        clock.advance(Duration::from_millis(100));
        assert_eq!(cx.update_foreground(clock.now()), None);
        assert_eq!(sig.get(&cx), Some(0.75));
    }

    #[test]
    fn reduced_motion_snaps_active_and_new_animations() {
        let t0 = Instant::now();
        let clock = VirtualClock::new(t0);
        let mut cx = AppContext::with_clock(clock.clone());
        let sig = cx.signal(0.0_f32);

        let _ = cx
            .start_spring_animation(&sig, 10.0, SpringConfig::default(), TaskScope::App)
            .unwrap();
        assert!(cx.is_signal_animating(sig.id()));

        cx.set_motion_preference(MotionPreference::Reduced);
        assert!(!cx.is_signal_animating(sig.id()));
        assert_eq!(sig.get(&cx), Some(10.0));
        assert_eq!(cx.update_foreground(clock.now()), None);

        // New animation under Reduced motion completes immediately.
        let _ = cx
            .start_tween_animation(
                &sig,
                25.0,
                AnimationSpec::new(Duration::from_millis(500)).delay(Duration::from_millis(200)),
                TaskScope::App,
            )
            .unwrap();
        assert!(!cx.is_signal_animating(sig.id()));
        assert_eq!(sig.get(&cx), Some(25.0));
    }
}
