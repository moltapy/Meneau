//! Unified generational store for strong [`Entity<T>`] and fine-grained [`Signal<T>`].
//!
//! Both [`Entity<T>`] and [`Signal<T>`] live in the same [`AppContext`] arena
//! with automatic cleanup on drop, while enforcing strict role separation:
//!
//! - [`Entity<T>`]: structural views, domain models, methods, observers,
//!   [`EventEmitter`] subscriptions, and explicit [`EntityContext::notify`].
//! - [`Signal<T>`] / [`Memo<T>`]: behavior-free leaf reactive values with
//!   automatic `PartialEq` deduplication and direct element property binding
//!   via [`Reactive<T>`].
//!
//! # Reclamation and reference cycles
//!
//! Reclamation is reference-counted, not traced. A slot is freed when its last
//! strong handle has been dropped and the next flush sees a refcount of zero;
//! dropping a handle does not free anything by itself. Nothing breaks cycles.
//!
//! Two entities that each hold a strong [`Entity<T>`] to the other -- a parent
//! model that owns its children while every child keeps a strong back-link to
//! the parent -- therefore keep each other alive forever, together with their
//! observers, subscriptions, and callbacks.
//!
//! The convention is that ownership edges point one way and back-edges are
//! [`WeakEntity<T>`]. A model may hold `Entity` children; a child that must
//! reach its owner stores a `WeakEntity` and calls [`WeakEntity::upgrade`]
//! inside the operation. `upgrade` returns `None` once the owner is gone, so a
//! callback can never resurrect a collected entity.

mod entity_context;
mod handles;
mod reactive;
#[cfg(test)]
mod tests;

use super::{change_set::*, dependency::*};
use meneau_core::{FallbackReason, TextDirection};
use std::any::{Any, TypeId};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use meneau_theme::Theme;

pub use entity_context::EntityContext;
pub use handles::{
    AppId, Entity, EventEmitter, Memo, Reactive, ReadSignal, SharedString, Signal, SlotId,
    Subscription, WeakEntity, WeakSignal,
};
use handles::{Candidate, Candidates, Lifetime};
pub(super) use handles::{MountLease, WindowLease};

struct LocaleState;

struct Slot {
    generation: u64,
    value: Option<Box<dyn Any>>,
    returned: Option<Rc<OnceCell<Box<dyn Any>>>>,
    ref_count: Weak<Lifetime>,
    leased: bool,
    is_signal: bool,
}

type ObserverFn = Box<dyn FnMut(&mut AppContext) -> bool>;
type EventHandlerFn = Box<dyn FnMut(&dyn Any, &mut AppContext) -> bool>;
type MemoComputeFn = Box<dyn FnMut(&AppContext, &dyn Any) -> (Box<dyn Any>, bool)>;
type ReturnedListeners<T> = Rc<RefCell<Vec<(SlotId, Vec<T>)>>>;

struct ObserverEntry {
    owner: SlotId,
    active: Arc<AtomicBool>,
    callback: ObserverFn,
}

struct EventEntry {
    owner: SlotId,
    active: Arc<AtomicBool>,
    event_type: TypeId,
    callback: EventHandlerFn,
}

struct MemoEntry {
    compute: RefCell<MemoComputeFn>,
    preview: OnceCell<Option<MemoResult>>,
    evaluating: Cell<bool>,
}
struct MemoResult {
    value: Box<dyn Any>,
    changed: bool,
    reads: HashSet<DependencySource>,
}
struct EvaluationGuard<'a>(&'a Cell<bool>);
impl Drop for EvaluationGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

type ReadStack = Rc<RefCell<Vec<HashSet<DependencySource>>>>;
struct ReadGuard(ReadStack);
impl Drop for ReadGuard {
    fn drop(&mut self) {
        self.0.borrow_mut().pop();
    }
}
impl ReadGuard {
    fn push(stack: &ReadStack) -> Self {
        stack.borrow_mut().push(HashSet::new());
        Self(stack.clone())
    }
    fn finish(self) -> HashSet<DependencySource> {
        self.0
            .borrow_mut()
            .last_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }
}

// Guards must unwind the original depths even if user code moves the app out.
#[derive(Default)]
struct BatchState {
    depth: Cell<usize>,
    notified: RefCell<HashSet<SlotId>>,
}

struct Lease<'a, T: 'static> {
    app: &'a mut AppContext,
    id: SlotId,
    value: Option<Box<T>>,
    returned: Rc<OnceCell<Box<dyn Any>>>,
    depth: Rc<Cell<usize>>,
}
impl<T> Drop for Lease<'_, T> {
    fn drop(&mut self) {
        self.depth.set(self.depth.get() - 1);
        let value = self.value.take().map(|v| v as Box<dyn Any>);
        if self.app.app_id != self.id.app_id {
            if let Some(value) = value {
                let _ = self.returned.set(value);
            }
            return;
        }
        let slot = &mut self.app.slots[self.id.index];
        slot.value = value;
        slot.returned = None;
        slot.leased = false;
    }
}

// Keep the batch alive across multiple independent leases (e.g. observations).
// A panic restores the depth even if we never reach the normal effects flush.
struct ActionBatch<'a>(&'a mut AppContext, AppId, Rc<BatchState>);
impl Drop for ActionBatch<'_> {
    fn drop(&mut self) {
        let batch = if self.0.app_id == self.1 {
            &self.0.batch
        } else {
            &self.2
        };
        batch.depth.set(batch.depth.get() - 1);
        if batch.depth.get() == 0 {
            batch.notified.borrow_mut().clear();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteOrigin {
    User,
    Animation(super::animation::AnimationId),
    Runtime,
}

/// Application-owned entities, reactive graph and global state.
pub struct AppContext {
    pub(super) executor: super::ForegroundExecutor,
    pub(super) animations: super::animation::AnimationRegistry,
    pub(super) desktop: super::desktop::DesktopQueue,
    pub(super) motion_preference: crate::MotionPreference,
    app_id: AppId,
    candidates: Arc<Candidates>,
    slots: Vec<Slot>,
    free: Vec<usize>,
    next_generation: u64,
    globals: HashMap<TypeId, Box<dyn Any>>,
    observers: HashMap<SlotId, Vec<ObserverEntry>>,
    /// Sources whose observer list is being drained right now.
    observers_in_flight: Rc<RefCell<HashSet<SlotId>>>,
    /// Observer lists returned by guards whose callbacks swapped or took `AppContext`.
    returned_observers: ReturnedListeners<ObserverEntry>,
    /// Notifications issued to a source that was already flushing.
    deferred_notifications: VecDeque<SlotId>,
    subscribers: HashMap<SlotId, Vec<EventEntry>>,
    /// Sources whose subscriber list is being drained right now.
    subscribers_in_flight: Rc<RefCell<HashSet<SlotId>>>,
    /// Subscriber lists returned by guards whose callbacks swapped or took `AppContext`.
    returned_subscribers: ReturnedListeners<EventEntry>,
    /// Events emitted to a source that was already flushing.
    deferred_events: VecDeque<(SlotId, TypeId, Box<dyn Any>)>,
    batch: Rc<BatchState>,
    pub(super) graph: DependencyGraph,
    pub(super) windows: HashMap<WindowKey, WindowInvalidation>,
    leases: HashMap<WindowKey, u64>,
    pub(super) building: HashMap<WindowKey, ChangeSet>,
    changes: ChangeSet,
    affected: HashSet<SlotId>,
    cyclic: Cell<bool>,
    frame_serial: u64,
    memos: HashMap<SlotId, MemoEntry>,
    pending_notifications: VecDeque<SlotId>,
    pending_events: VecDeque<(SlotId, TypeId, Box<dyn Any>)>,
    frame_views: HashSet<SlotId>,
    frame_signals: HashSet<SlotId>,
    dirty_views: HashSet<SlotId>,
    dirty_signals: HashSet<SlotId>,
    /// Interior-mutable tracking stack used during read-only `&AppContext`
    /// signal reads inside `render()` or `Memo` evaluation.
    tracked_reads: ReadStack,
    /// Number of active nested `update_entity` leases. `flush_effects()` is
    /// deferred until this returns to 0 so observers/subscribers never run
    /// while an outer entity is leased out.
    lease_depth: Rc<Cell<usize>>,
    pub(super) needs_redraw: bool,
    text_scale: f32,
    locale: SharedString,
    text_direction: TextDirection,
}

impl Default for AppContext {
    fn default() -> Self {
        Self::new()
    }
}

impl AppContext {
    /// Creates an [`AppContext`] pre-populated with [`Theme::dark()`] as the
    /// default global theme.
    pub fn new() -> Self {
        let mut cx = Self {
            executor: Default::default(),
            animations: Default::default(),
            desktop: Default::default(),
            motion_preference: crate::MotionPreference::Full,
            slots: Vec::new(),
            free: Vec::new(),
            next_generation: 1,
            globals: HashMap::new(),
            observers: HashMap::new(),
            observers_in_flight: Rc::new(RefCell::new(HashSet::new())),
            returned_observers: Rc::new(RefCell::new(Vec::new())),
            deferred_notifications: VecDeque::new(),
            subscribers: HashMap::new(),
            subscribers_in_flight: Rc::new(RefCell::new(HashSet::new())),
            returned_subscribers: Rc::new(RefCell::new(Vec::new())),
            deferred_events: VecDeque::new(),
            batch: Rc::default(),
            graph: Default::default(),
            windows: Default::default(),
            leases: Default::default(),
            building: Default::default(),
            changes: Default::default(),
            affected: Default::default(),
            cyclic: Default::default(),
            frame_serial: 0,
            memos: HashMap::new(),
            pending_notifications: VecDeque::new(),
            pending_events: VecDeque::new(),
            frame_views: HashSet::new(),
            frame_signals: HashSet::new(),
            dirty_views: HashSet::new(),
            dirty_signals: HashSet::new(),
            tracked_reads: Default::default(),
            app_id: AppId::allocate(),
            candidates: Default::default(),
            lease_depth: Rc::default(),
            needs_redraw: true,
            text_scale: 1.0,
            locale: SharedString::from("en-US"),
            text_direction: TextDirection::Ltr,
        };
        cx.set_global(Theme::dark());
        cx
    }

    /// Identity shared by all handles allocated by this context.
    pub const fn app_id(&self) -> AppId {
        self.app_id
    }
    /// Checks ownership and generation, including handles currently leased.
    pub fn is_live(&self, id: SlotId) -> bool {
        id.app_id == self.app_id
            && self
                .slots
                .get(id.index)
                .is_some_and(|s| s.generation == id.generation && s.ref_count.strong_count() != 0)
    }

    /// Replaces the value of this concrete type in this application (for example, [`Theme`]).
    pub fn set_global<G: 'static>(&mut self, value: G) {
        self.globals.insert(TypeId::of::<G>(), Box::new(value));
        self.source_changed(DependencySource::Global(TypeId::of::<G>()));
        self.needs_redraw = true;
    }

    /// Reads a global singleton value if registered.
    pub fn global<G: 'static>(&self) -> Option<&G> {
        self.record_read(DependencySource::Global(TypeId::of::<G>()));
        self.globals
            .get(&TypeId::of::<G>())
            .and_then(|boxed| boxed.downcast_ref::<G>())
    }

    /// Mutates a global singleton value and schedules a redraw.
    pub fn update_global<G: 'static, R>(&mut self, f: impl FnOnce(&mut G) -> R) -> Option<R> {
        let result = self
            .globals
            .get_mut(&TypeId::of::<G>())
            .and_then(|boxed| boxed.downcast_mut::<G>())
            .map(f)?;
        self.source_changed(DependencySource::Global(TypeId::of::<G>()));
        self.needs_redraw = true;
        Some(result)
    }

    /// Returns the active global [`Theme`], falling back to dark mode if none
    /// was explicitly installed.
    pub fn theme(&self) -> Theme {
        self.global::<Theme>().copied().unwrap_or_else(Theme::dark)
    }

    /// Returns the global typography scale multiplier (`0.8..=1.6`, default `1.0`).
    ///
    /// Scales text runs, rich text, text fields, text areas, and tab labels without
    /// altering outer container widths, sidebars, or margins.
    pub const fn text_scale(&self) -> f32 {
        self.text_scale
    }

    /// Sets the global typography scale multiplier (`0.8..=1.6`) and schedules a redraw.
    pub fn set_text_scale(&mut self, scale: f32) {
        let clamped = if scale.is_finite() {
            scale.clamp(0.8, 1.6)
        } else {
            1.0
        };
        if (self.text_scale - clamped).abs() > 1e-4 {
            self.text_scale = clamped;
            self.invalidate_all(FallbackReason::EnvironmentChanged);
            self.needs_redraw = true;
        }
    }

    /// Returns the application's active BCP-47 locale tag (defaults to `"en-US"`).
    ///
    /// Reading this inside [`View::view`](super::View::view) or [`Memo`] evaluation
    /// records a reactive dependency on locale changes.
    pub fn locale(&self) -> SharedString {
        self.record_read(DependencySource::Global(TypeId::of::<LocaleState>()));
        self.locale.clone()
    }

    /// Sets the application's active BCP-47 locale tag and schedules a redraw when changed.
    pub fn set_locale(&mut self, locale: impl Into<SharedString>) {
        let next = locale.into();
        if self.locale != next {
            self.locale = next;
            self.source_changed(DependencySource::Global(TypeId::of::<LocaleState>()));
            self.needs_redraw = true;
        }
    }

    /// Returns the application's primary [`TextDirection`] (defaults to [`TextDirection::Ltr`]).
    ///
    /// Reading this inside [`View::view`](super::View::view) or [`Memo`] evaluation
    /// records a reactive dependency on text-direction changes.
    pub fn text_direction(&self) -> TextDirection {
        self.record_read(DependencySource::Global(TypeId::of::<TextDirection>()));
        self.text_direction
    }

    /// Sets the application's primary [`TextDirection`] and schedules a redraw when changed.
    pub fn set_text_direction(&mut self, direction: TextDirection) {
        if self.text_direction != direction {
            self.text_direction = direction;
            self.source_changed(DependencySource::Global(TypeId::of::<TextDirection>()));
            self.needs_redraw = true;
        }
    }

    pub(crate) fn is_entity_leased(&self, id: SlotId) -> bool {
        id.app_id == self.app_id
            && self.slots.get(id.index).is_some_and(|s| {
                s.generation == id.generation
                    && s.leased
                    && !s
                        .returned
                        .as_ref()
                        .is_some_and(|r| Rc::strong_count(r) == 1 && r.get().is_some())
            })
    }

    pub(super) fn has_active_lease_or_batch(&self) -> bool {
        self.lease_depth.get() != 0 || self.batch.depth.get() != 0
    }

    /// Allocates a new strong [`Entity<T>`].
    pub fn new_entity<T: 'static>(
        &mut self,
        build: impl FnOnce(&mut EntityContext<'_, T>) -> T,
    ) -> Entity<T> {
        let (id, rc) = self.alloc_slot(false);
        let returned = Rc::new(OnceCell::new());
        if let Some(slot) = self.slots.get_mut(id.index) {
            slot.returned = Some(returned.clone());
            slot.leased = true;
        }
        struct BuildGuard<'a> {
            app: &'a mut AppContext,
            id: SlotId,
            completed: bool,
        }
        impl Drop for BuildGuard<'_> {
            fn drop(&mut self) {
                if !self.completed
                    && self.app.app_id == self.id.app_id
                    && let Some(slot) = self.app.slots.get_mut(self.id.index)
                    && slot.generation == self.id.generation
                {
                    slot.returned = None;
                    slot.leased = false;
                }
            }
        }
        let mut guard = BuildGuard {
            app: self,
            id,
            completed: false,
        };
        let value = {
            let mut entity_cx = EntityContext {
                id,
                app: guard.app,
                _marker: PhantomData,
            };
            build(&mut entity_cx)
        };
        guard.completed = true;
        if guard.app.app_id == id.app_id {
            if let Some(slot) = guard.app.slots.get_mut(id.index)
                && slot.generation == id.generation
            {
                slot.value = Some(Box::new(value));
                slot.returned = None;
                slot.leased = false;
            }
            guard.app.dirty_views.insert(id);
            guard.app.needs_redraw = true;
        } else {
            // `build` swapped or moved `cx.app()` out of place. Deposit the
            // constructed value into the original slot's `returned` channel
            // without corrupting the replacement `AppContext`.
            let _ = returned.set(Box::new(value));
        }
        Entity {
            id,
            ref_count: rc,
            _marker: PhantomData,
        }
    }

    /// Allocates a new fine-grained [`Signal<T>`].
    pub fn signal<T: 'static>(&mut self, initial: T) -> Signal<T> {
        let (id, rc) = self.alloc_slot(true);
        if let Some(slot) = self.slots.get_mut(id.index) {
            slot.value = Some(Box::new(initial));
        }
        Signal {
            id,
            ref_count: rc,
            _marker: PhantomData,
        }
    }

    /// Creates a derived [`Memo<T>`] whose dependencies are automatically
    /// tracked from [`Signal::read`] / [`Signal::get`] calls inside `compute`.
    pub fn memo<T: PartialEq + Clone + 'static>(
        &mut self,
        mut compute: impl FnMut(&AppContext) -> T + 'static,
    ) -> Memo<T> {
        let (initial, deps) = self.track_reads(|cx| compute(cx));
        let output = self.signal(initial);
        let output_id = output.id();
        self.graph
            .replace_reads(DependencyTarget::Derived(output_id), deps);
        self.memos.insert(
            output_id,
            MemoEntry {
                compute: RefCell::new(Box::new(move |app, old| {
                    let value = compute(app);
                    let changed = old.downcast_ref::<T>() != Some(&value);
                    (Box::new(value), changed)
                })),
                preview: OnceCell::new(),
                evaluating: Cell::new(false),
            },
        );
        Memo { output }
    }

    /// Returns whether any view, signal, or global changed since the last frame.
    pub const fn needs_redraw(&self) -> bool {
        self.needs_redraw
    }

    /// Marks the application as needing a redraw.
    pub fn request_redraw(&mut self) {
        self.invalidate_all(FallbackReason::ExplicitInvalidation);
        self.needs_redraw = true;
    }

    /// Swaps pending changes into the current frame before any user code runs.
    /// Writes during this frame accumulate independently for the next frame.
    /// Ignored during an action so a callback cannot consume pending changes.
    pub fn clear_frame_dirty(&mut self) {
        if self.batch.depth.get() != 0 {
            return;
        }
        self.needs_redraw = false;
        std::mem::swap(&mut self.frame_views, &mut self.dirty_views);
        std::mem::swap(&mut self.frame_signals, &mut self.dirty_signals);
        self.dirty_views.clear();
        self.dirty_signals.clear();
    }

    /// Returns the set of entity views marked dirty since the last frame.
    pub fn dirty_views(&self) -> &HashSet<SlotId> {
        &self.dirty_views
    }

    /// Returns the set of leaf signals whose value changed since the last frame.
    pub fn dirty_signals(&self) -> &HashSet<SlotId> {
        &self.dirty_signals
    }

    pub(super) fn action_batch<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.batch.depth.set(self.batch.depth.get() + 1);
        let result = {
            let batch = ActionBatch(self, self.app_id, self.batch.clone());
            f(batch.0)
        };
        if self.batch.depth.get() == 0 && self.lease_depth.get() == 0 {
            self.flush_effects();
            self.drain_deferred_completions();
        }
        result
    }

    fn drain_returned_listeners(&mut self) {
        let returned_obs = std::mem::take(&mut *self.returned_observers.borrow_mut());
        for (source, mut entries) in returned_obs {
            if !entries.is_empty() {
                self.observers
                    .entry(source)
                    .or_default()
                    .append(&mut entries);
            }
        }
        let returned_subs = std::mem::take(&mut *self.returned_subscribers.borrow_mut());
        for (source, mut entries) in returned_subs {
            if !entries.is_empty() {
                self.subscribers
                    .entry(source)
                    .or_default()
                    .append(&mut entries);
            }
        }
    }

    /// Flushes queued entity notifications, event emissions, and reclaims
    /// dropped entities and signals whose strong refcount reached zero.
    pub fn flush_effects(&mut self) {
        if self.batch.depth.get() != 0 {
            return;
        }
        self.drain_returned_listeners();
        self.propagate();
        // Bounded iterations prevent infinite notification loops.
        for _ in 0..64 {
            self.drain_returned_listeners();
            let mut progressed = false;

            while let Some(source) = self.pending_notifications.pop_front() {
                progressed = true;
                self.dirty_views.insert(source);
                self.needs_redraw = true;
                if self.observers_in_flight.borrow().contains(&source) {
                    // A `notify()` issued from inside this source's own observer
                    // callbacks (a nested flush from `Entity::update`) used to be
                    // dropped because the list was out of the map. Defer it to a
                    // later round instead, which is what an observer registered
                    // during the callback already gets.
                    self.deferred_notifications.push_back(source);
                    continue;
                }
                if let Some(list) = self.observers.remove(&source) {
                    struct ObserverGuard<'a> {
                        app: &'a mut AppContext,
                        origin_app_id: AppId,
                        in_flight: Rc<RefCell<HashSet<SlotId>>>,
                        returned: ReturnedListeners<ObserverEntry>,
                        source: SlotId,
                        remaining: VecDeque<ObserverEntry>,
                        kept: Vec<ObserverEntry>,
                    }
                    impl Drop for ObserverGuard<'_> {
                        fn drop(&mut self) {
                            self.in_flight.borrow_mut().remove(&self.source);
                            self.kept.extend(self.remaining.drain(..));
                            if !self.kept.is_empty() {
                                if self.app.app_id == self.origin_app_id {
                                    self.app
                                        .observers
                                        .entry(self.source)
                                        .or_default()
                                        .append(&mut self.kept);
                                } else {
                                    self.returned
                                        .borrow_mut()
                                        .push((self.source, std::mem::take(&mut self.kept)));
                                }
                            }
                        }
                    }
                    let origin_app_id = self.app_id;
                    let in_flight = self.observers_in_flight.clone();
                    let returned = self.returned_observers.clone();
                    in_flight.borrow_mut().insert(source);
                    let mut guard = ObserverGuard {
                        app: self,
                        origin_app_id,
                        in_flight,
                        returned,
                        source,
                        remaining: list.into(),
                        kept: Vec::new(),
                    };
                    while let Some(mut entry) = guard.remaining.pop_front() {
                        if !entry.active.load(Ordering::Acquire) {
                            continue;
                        }
                        if (entry.callback)(guard.app) && entry.active.load(Ordering::Acquire) {
                            guard.kept.push(entry);
                        }
                        if guard.app.app_id != guard.origin_app_id {
                            break;
                        }
                    }
                    drop(guard);
                }
            }

            while let Some((source, event_type, payload)) = self.pending_events.pop_front() {
                progressed = true;
                if self.subscribers_in_flight.borrow().contains(&source) {
                    self.deferred_events
                        .push_back((source, event_type, payload));
                    continue;
                }
                if let Some(list) = self.subscribers.remove(&source) {
                    struct SubscriberGuard<'a> {
                        app: &'a mut AppContext,
                        origin_app_id: AppId,
                        in_flight: Rc<RefCell<HashSet<SlotId>>>,
                        returned: ReturnedListeners<EventEntry>,
                        source: SlotId,
                        remaining: VecDeque<EventEntry>,
                        kept: Vec<EventEntry>,
                    }
                    impl Drop for SubscriberGuard<'_> {
                        fn drop(&mut self) {
                            self.in_flight.borrow_mut().remove(&self.source);
                            self.kept.extend(self.remaining.drain(..));
                            if !self.kept.is_empty() {
                                if self.app.app_id == self.origin_app_id {
                                    self.app
                                        .subscribers
                                        .entry(self.source)
                                        .or_default()
                                        .append(&mut self.kept);
                                } else {
                                    self.returned
                                        .borrow_mut()
                                        .push((self.source, std::mem::take(&mut self.kept)));
                                }
                            }
                        }
                    }
                    let origin_app_id = self.app_id;
                    let in_flight = self.subscribers_in_flight.clone();
                    let returned = self.returned_subscribers.clone();
                    in_flight.borrow_mut().insert(source);
                    let mut guard = SubscriberGuard {
                        app: self,
                        origin_app_id,
                        in_flight,
                        returned,
                        source,
                        remaining: list.into(),
                        kept: Vec::new(),
                    };
                    while let Some(mut entry) = guard.remaining.pop_front() {
                        if !entry.active.load(Ordering::Acquire) {
                            continue;
                        }
                        let alive = if entry.event_type == event_type {
                            (entry.callback)(payload.as_ref(), guard.app)
                        } else {
                            true
                        };
                        if alive && entry.active.load(Ordering::Acquire) {
                            guard.kept.push(entry);
                        }
                        if guard.app.app_id != guard.origin_app_id {
                            break;
                        }
                    }
                    drop(guard);
                }
            }

            // Deferred work is re-queued only once no list is being drained: a
            // nested flush (from `Entity::update` inside a callback) must not
            // pick up what the outer flush is about to reinstate.
            if self.observers_in_flight.borrow().is_empty()
                && !self.deferred_notifications.is_empty()
            {
                progressed = true;
                self.pending_notifications
                    .extend(self.deferred_notifications.drain(..));
            }
            if self.subscribers_in_flight.borrow().is_empty() && !self.deferred_events.is_empty() {
                progressed = true;
                self.pending_events.extend(self.deferred_events.drain(..));
            }

            if !progressed {
                break;
            }
        }

        self.collect_garbage();
    }

    /// Reclaims all slots whose strong refcount dropped to zero.
    /// A transaction defers collection to its effects flush so weak reads
    /// are invalidated against the final values and intact dependency graph.
    pub fn collect_garbage(&mut self) {
        if self.lease_depth.get() != 0 || self.batch.depth.get() != 0 {
            return;
        }
        self.drain_returned_listeners();
        loop {
            let batch = std::mem::take(
                &mut *self
                    .candidates
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            if batch.is_empty() {
                break;
            }
            let mut dead = HashSet::new();
            for candidate in batch {
                let id = match candidate {
                    Candidate::Slot(id) => id,
                    Candidate::Window(key, generation) => {
                        if self.leases.get(&key) == Some(&generation) {
                            self.remove_window(key);
                        }
                        continue;
                    }
                    Candidate::Mount(mount) => {
                        self.unmount_view(mount);
                        continue;
                    }
                    Candidate::Listeners(source) => {
                        if let Some(entries) = self.observers.get_mut(&source) {
                            entries.retain(|e| e.active.load(Ordering::Acquire));
                        }
                        if let Some(entries) = self.subscribers.get_mut(&source) {
                            entries.retain(|e| e.active.load(Ordering::Acquire));
                        }
                        continue;
                    }
                };
                if id.app_id != self.app_id {
                    continue;
                }
                let slot = &mut self.slots[id.index];
                if slot.generation != id.generation || slot.ref_count.strong_count() != 0 {
                    continue;
                }
                slot.value = None;
                slot.returned = None;
                slot.leased = false;
                self.free.push(id.index);
                self.observers.remove(&id);
                self.subscribers.remove(&id);
                self.dirty_views.remove(&id);
                self.dirty_signals.remove(&id);
                dead.insert(id);
            }
            if dead.is_empty() {
                continue;
            }
            self.executor.cancel_entities(&dead);
            self.animations.remove_dead_slots(&dead);
            self.animations.revoke(
                |s| matches!(s, super::TaskScope::View(v) if dead.contains(&v.mount().owner)),
            );
            self.desktop.revoke(
                |s| matches!(s, super::TaskScope::View(v) if dead.contains(&v.mount().owner)),
            );
            self.observers.retain(|_, entries| {
                entries.retain(|e| !dead.contains(&e.owner));
                !entries.is_empty()
            });
            self.subscribers.retain(|_, entries| {
                entries.retain(|e| !dead.contains(&e.owner));
                !entries.is_empty()
            });
            // Weak readers now see None. Propagate that transition before
            // pruning the edges that identify those readers.
            let expired = dead
                .iter()
                .copied()
                .map(DependencySource::Signal)
                .filter(|source| self.graph.consumers.contains_key(source))
                .collect::<Vec<_>>();
            if !expired.is_empty() {
                self.needs_redraw = true;
                self.sources_changed(expired);
            }
            self.prune_reactive_sets(&dead);
        }
    }

    /// Number of active observers and event listeners.
    pub fn live_subscription_count(&self) -> usize {
        self.observers
            .values()
            .flatten()
            .filter(|e| e.active.load(Ordering::Acquire))
            .count()
            + self
                .returned_observers
                .borrow()
                .iter()
                .flat_map(|(_, entries)| entries.iter())
                .filter(|e| e.active.load(Ordering::Acquire))
                .count()
            + self
                .subscribers
                .values()
                .flatten()
                .filter(|e| e.active.load(Ordering::Acquire))
                .count()
            + self
                .returned_subscribers
                .borrow()
                .iter()
                .flat_map(|(_, entries)| entries.iter())
                .filter(|e| e.active.load(Ordering::Acquire))
                .count()
    }

    fn alloc_slot(&mut self, is_signal: bool) -> (SlotId, Arc<Lifetime>) {
        let generation = self.next_generation;
        self.next_generation = generation
            .checked_add(1)
            .unwrap_or_else(|| std::process::abort());
        let index = self.free.pop().unwrap_or(self.slots.len());
        let id = SlotId {
            app_id: self.app_id,
            index,
            generation,
        };
        let rc = Arc::new(Lifetime {
            id,
            queue: Arc::downgrade(&self.candidates),
            wake: self.wake_handle(),
        });
        let slot = Slot {
            generation,
            value: None,
            returned: None,
            ref_count: Arc::downgrade(&rc),
            leased: false,
            is_signal,
        };
        if index == self.slots.len() {
            self.slots.push(slot);
        } else {
            self.slots[index] = slot;
        }
        (id, rc)
    }

    pub(crate) fn read_slot<T: 'static>(&self, id: SlotId) -> Option<&T> {
        if id.app_id != self.app_id {
            return None;
        }
        let slot = self.slots.get(id.index)?;
        if slot.generation != id.generation {
            return None;
        }
        if slot.leased {
            let returned = slot.returned.as_deref().and_then(OnceCell::get)?;
            return returned.downcast_ref::<T>();
        }
        if let Some(result) = self.preview(id) {
            return result.value.downcast_ref::<T>();
        }
        slot.value.as_deref()?.downcast_ref::<T>()
    }

    fn set_signal<T: PartialEq + 'static>(&mut self, id: SlotId, value: T) -> bool {
        self.set_signal_with_origin(id, value, WriteOrigin::User)
    }

    pub(crate) fn set_signal_with_origin<T: PartialEq + 'static>(
        &mut self,
        id: SlotId,
        value: T,
        origin: WriteOrigin,
    ) -> bool {
        if id.app_id != self.app_id {
            return false;
        }
        if let WriteOrigin::Animation(anim_id) = origin
            && !self.animations.is_current(id, anim_id)
        {
            return false;
        }
        let (valid_slot, changed) = {
            let Some(slot) = self.slots.get_mut(id.index) else {
                return false;
            };
            if slot.generation != id.generation || !slot.is_signal || slot.leased {
                return false;
            }
            let Some(current) = slot
                .value
                .as_deref_mut()
                .and_then(|v| v.downcast_mut::<T>())
            else {
                return false;
            };
            if *current == value {
                (true, false)
            } else {
                *current = value;
                (true, true)
            }
        };
        if valid_slot && matches!(origin, WriteOrigin::User) {
            self.animations.cancel_slot(id);
        }
        if changed {
            self.dirty_signals.insert(id);
            self.needs_redraw = true;
            self.source_changed(DependencySource::Signal(id));
        }
        changed
    }

    pub(crate) fn update_entity<T: 'static, R>(
        &mut self,
        id: SlotId,
        f: impl FnOnce(&mut T, &mut EntityContext<'_, T>) -> R,
    ) -> Option<R> {
        if id.app_id != self.app_id {
            return None;
        }
        let slot = self.slots.get_mut(id.index)?;
        if slot.generation != id.generation {
            return None;
        }
        if slot.leased
            && let Some(returned) = slot.returned.as_mut()
            && let Some(cell) = Rc::get_mut(returned)
            && let Some(value) = cell.take()
        {
            slot.value = Some(value);
            slot.returned = None;
            slot.leased = false;
        }
        if slot.is_signal || slot.leased || !slot.value.as_ref()?.is::<T>() {
            return None;
        }
        let typed = slot.value.take()?.downcast::<T>().ok()?;
        let returned = Rc::new(OnceCell::new());
        slot.returned = Some(returned.clone());
        slot.leased = true;
        self.lease_depth.set(self.lease_depth.get() + 1);
        let mut lease = Lease {
            depth: self.lease_depth.clone(),
            returned,
            app: self,
            id,
            value: Some(typed),
        };
        let result = f(
            lease.value.as_deref_mut()?,
            &mut EntityContext {
                id,
                app: lease.app,
                _marker: PhantomData,
            },
        );
        drop(lease);
        if self.lease_depth.get() == 0 && self.batch.depth.get() == 0 {
            // An unnotified, imperative model edit schedules no redraw. An
            // explicit headless render must nevertheless observe that edit.
            if self.building.is_empty() && self.changes.changed_sources.is_empty() {
                for target in self
                    .graph
                    .consumers
                    .get(&DependencySource::Entity(id))
                    .into_iter()
                    .flatten()
                {
                    if let Some(c) = target.consumer()
                        && let Some(state) = self.windows.get_mut(&c.window)
                    {
                        state.manual_update = true;
                    }
                }
            }
            self.flush_effects();
            self.drain_deferred_completions();
        }
        Some(result)
    }

    /// Number of currently live entity/signal slots (useful for tests & diagnostics).
    pub fn live_slot_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| {
                s.value.is_some() || s.returned.as_deref().and_then(OnceCell::get).is_some()
            })
            .count()
    }

    /// Subscribes to typed events emitted by `entity` directly from `AppContext`.
    pub fn subscribe<U, E>(
        &mut self,
        entity: &Entity<U>,
        mut callback: impl FnMut(&E, &mut AppContext) + 'static,
    ) -> Option<Subscription>
    where
        U: EventEmitter<E>,
        E: 'static,
    {
        if !self.is_live(entity.id()) {
            return None;
        }
        let active = Arc::new(AtomicBool::new(true));
        let weak = entity.downgrade();
        let entry = EventEntry {
            owner: entity.id(),
            event_type: TypeId::of::<E>(),
            active: Arc::clone(&active),
            callback: Box::new(move |raw, app| {
                if weak.upgrade(app).is_none() {
                    return false;
                }
                if let Some(ev) = raw.downcast_ref::<E>() {
                    callback(ev, app);
                }
                true
            }),
        };
        self.subscribers.entry(entity.id()).or_default().push(entry);
        Some(Subscription::new(entity.id(), active, &self.candidates))
    }
}
