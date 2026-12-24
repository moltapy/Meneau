//! Generational slot handles, [`Entity`], [`Signal`], [`Memo`], [`Reactive`], and [`Subscription`].

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use crate::runtime::dependency::{DependencySource, WindowKey};
use crate::runtime::element::ViewMountId;

use super::{AppContext, EntityContext};

/// Cheaply cloneable UTF-8 string for UI text and reactive bindings.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SharedString(Arc<str>);

impl SharedString {
    /// Creates an empty shared string.
    pub fn empty() -> Self {
        Self(Arc::from(""))
    }

    /// Returns the string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Deref for SharedString {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<&str> for SharedString {
    fn from(value: &str) -> Self {
        Self(Arc::from(value))
    }
}

impl From<String> for SharedString {
    fn from(value: String) -> Self {
        Self(Arc::from(value))
    }
}

impl From<Arc<str>> for SharedString {
    fn from(value: Arc<str>) -> Self {
        Self(value)
    }
}

impl fmt::Display for SharedString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Process-unique identity. Exhaustion fails before wrapping or reusing an ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AppId(pub(super) u64);

impl AppId {
    pub(super) fn allocate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        // Keep the Rust 1.89 spelling.
        #[allow(deprecated)]
        Self(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .unwrap_or_else(|_| std::process::abort()),
        )
    }
}

/// Unique generational slot identifier inside an [`AppContext`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlotId {
    pub(super) app_id: AppId,
    pub(super) index: usize,
    pub(super) generation: u64,
}

impl SlotId {
    /// Owning application.
    pub const fn app_id(self) -> AppId {
        self.app_id
    }
    /// Generations are unique across all slots within an application.
    pub const fn raw_key(self) -> u128 {
        ((self.app_id.0 as u128) << 64) | self.generation as u128
    }
}

// The slot holds only a Weak. Arc arbitrates racing drops/upgrades and
// enqueues exactly once, even when the last handle dies off-thread.
pub(super) enum Candidate {
    Slot(SlotId),
    Mount(ViewMountId),
    Window(WindowKey, u64),
    Listeners(SlotId),
}
pub(super) type Candidates = Mutex<Vec<Candidate>>;
// A window can be dropped without an AppContext borrow. Reuse the arena's
// deferred cleanup queue, keyed by the mount generation rather than the slot.
pub(crate) struct MountLease {
    pub(super) id: ViewMountId,
    pub(super) queue: Weak<Candidates>,
}
impl Drop for MountLease {
    fn drop(&mut self) {
        if let Some(queue) = self.queue.upgrade() {
            queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(Candidate::Mount(self.id));
        }
    }
}

pub(crate) struct WindowLease {
    pub key: WindowKey,
    pub(super) generation: u64,
    pub(super) queue: Weak<Candidates>,
}
impl Drop for WindowLease {
    fn drop(&mut self) {
        if let Some(queue) = self.queue.upgrade() {
            queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(Candidate::Window(self.key, self.generation));
        }
    }
}

pub(super) struct Lifetime {
    pub(super) id: SlotId,
    pub(super) queue: Weak<Candidates>,
    pub(super) wake: crate::runtime::AppWakeHandle,
}
impl Drop for Lifetime {
    fn drop(&mut self) {
        if let Some(q) = self.queue.upgrade() {
            let mut queue = q.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            queue.push(Candidate::Slot(self.id));
            drop(queue);
            self.wake.wake();
        }
    }
}

/// Marker trait declaring that an entity type `Self` can emit events of type `E`.
///
/// Only [`Entity<T>`] types can implement `EventEmitter`; [`Signal<T>`]
/// intentionally cannot emit events.
pub trait EventEmitter<E: 'static>: 'static {}

/// RAII handle that unregisters an observer or event subscription when dropped.
///
/// Call [`Subscription::detach`] to keep the subscription active for the
/// lifetime of the observed entity.
#[must_use]
pub struct Subscription {
    pub(super) source: SlotId,
    pub(super) queue: Weak<Candidates>,
    pub(super) active: Arc<AtomicBool>,
    pub(super) detached: bool,
}

// Two registrations on the same source have independent cancellation flags.
impl PartialEq for Subscription {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && Arc::ptr_eq(&self.active, &other.active)
    }
}
impl Eq for Subscription {}
impl Hash for Subscription {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.source.hash(state);
        Arc::as_ptr(&self.active).hash(state);
    }
}

impl Subscription {
    /// The source, including the application identity.
    pub const fn source(&self) -> SlotId {
        self.source
    }
    pub(super) fn new(source: SlotId, active: Arc<AtomicBool>, queue: &Arc<Candidates>) -> Self {
        Self {
            source,
            queue: Arc::downgrade(queue),
            active,
            detached: false,
        }
    }

    /// Detaches this subscription so dropping the handle does not cancel it.
    pub fn detach(mut self) {
        self.detached = true;
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if !self.detached {
            self.active.store(false, Ordering::Release);
            if let Some(q) = self.queue.upgrade() {
                q.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(Candidate::Listeners(self.source));
            }
        }
    }
}

/// Strong reference-counted handle to a structural entity (view or model) owned
/// by [`AppContext`].
///
/// # Ownership
///
/// An `Entity` is a strong handle: the slot is reclaimed once the last strong
/// handle is dropped and [`AppContext::flush_effects`] has run. Storage that
/// outlives the entity must use [`WeakEntity<T>`] instead. A cycle made of
/// strong handles -- a parent owning its child while the child owns a back-link
/// to the parent -- is never reclaimed, and neither are the observers,
/// subscriptions, and callbacks it holds. See the
/// [module documentation](crate::runtime) for the rule.
pub struct Entity<T: 'static> {
    pub(super) id: SlotId,
    pub(super) ref_count: Arc<Lifetime>,
    pub(super) _marker: PhantomData<fn() -> T>,
}

impl<T: 'static> Entity<T> {
    /// Returns the entity's stable slot identifier.
    pub const fn id(&self) -> SlotId {
        self.id
    }

    /// Downgrades to a non-owning [`WeakEntity<T>`].
    pub fn downgrade(&self) -> WeakEntity<T> {
        WeakEntity {
            id: self.id,
            ref_count: Arc::downgrade(&self.ref_count),
            _marker: PhantomData,
        }
    }

    /// Reads the entity immutably from `cx`.
    ///
    /// Returns `None` if the entity is currently leased out in an active
    /// re-entrant `update` call or belongs to another [`AppContext`].
    pub fn read<'a>(&self, cx: &'a AppContext) -> Option<&'a T> {
        let value = cx.read_slot::<T>(self.id)?;
        cx.record_read(DependencySource::Entity(self.id));
        Some(value)
    }

    /// Mutates the entity through a scoped [`EntityContext<T>`].
    ///
    /// While `f` runs, the entity value is leased out of [`AppContext`], so `f`
    /// can freely read and update *other* entities or signals through `cx`
    /// without borrow conflicts. Returns `None` on self-reentrancy.
    pub fn update<R>(
        &self,
        cx: &mut AppContext,
        f: impl FnOnce(&mut T, &mut EntityContext<'_, T>) -> R,
    ) -> Option<R> {
        cx.update_entity(self.id, f)
    }
}

impl<T: 'static> Clone for Entity<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            ref_count: Arc::clone(&self.ref_count),
            _marker: PhantomData,
        }
    }
}

impl<T: 'static> PartialEq for Entity<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: 'static> Eq for Entity<T> {}

impl<T: 'static> Hash for Entity<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<T: 'static> fmt::Debug for Entity<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entity").field("id", &self.id).finish()
    }
}

/// Weak (non-owning) handle to an [`Entity<T>`].
///
/// A weak handle is how a back-edge avoids a reference cycle: the owner keeps
/// the entity alive, the entity only points at the owner.
///
/// # Example
///
/// A parent owns its child; the child refers back weakly, so dropping the
/// parent releases both.
///
/// ```
/// use meneau_ui::runtime::{AppContext, Entity, WeakEntity};
///
/// struct Child {
///     parent: WeakEntity<Parent>,
/// }
///
/// struct Parent {
///     child: Entity<Child>,
/// }
///
/// let mut cx = AppContext::new();
/// let parent = cx.new_entity(|ecx| {
///     let weak_parent = ecx.weak_entity().expect("the slot is live while it is built");
///     let child = ecx.new_entity(|_| Child { parent: weak_parent });
///     Parent { child }
/// });
///
/// let child = parent.read(&cx).expect("parent").child.clone();
/// assert!(child.read(&cx).expect("child").parent.upgrade(&cx).is_some());
///
/// drop(child);
/// drop(parent);
/// cx.collect_garbage();
/// cx.collect_garbage();
/// assert_eq!(cx.live_slot_count(), 0, "the pair is reclaimed together");
/// ```
pub struct WeakEntity<T: 'static> {
    pub(super) id: SlotId,
    pub(super) ref_count: Weak<Lifetime>,
    pub(super) _marker: PhantomData<fn() -> T>,
}

impl<T: 'static> WeakEntity<T> {
    /// Returns the slot identifier.
    pub const fn id(&self) -> SlotId {
        self.id
    }

    /// Attempts to upgrade to a strong [`Entity<T>`].
    pub fn upgrade(&self, cx: &AppContext) -> Option<Entity<T>> {
        if !cx.is_live(self.id) {
            return None;
        }
        Some(Entity {
            id: self.id,
            ref_count: self.ref_count.upgrade()?,
            _marker: PhantomData,
        })
    }
}

impl<T> PartialEq for WeakEntity<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl<T> Eq for WeakEntity<T> {}
impl<T> Hash for WeakEntity<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<T: 'static> Clone for WeakEntity<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            ref_count: self.ref_count.clone(),
            _marker: PhantomData,
        }
    }
}

impl<T: 'static> fmt::Debug for WeakEntity<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WeakEntity").field("id", &self.id).finish()
    }
}

/// Strong reference-counted handle to a fine-grained leaf reactive value.
///
/// [`Signal<T>`] is strictly a leaf value container:
/// - It automatically short-circuits unchanged updates via `PartialEq`.
/// - It can bind directly to element properties via [`Reactive<T>`] for
///   paint-only updates on cached background, border color and opacity slots.
///   Text content and dimensions rebuild the view and layout.
/// - It intentionally cannot implement `View` or [`EventEmitter`].
pub struct Signal<T: 'static> {
    pub(super) id: SlotId,
    pub(super) ref_count: Arc<Lifetime>,
    pub(super) _marker: PhantomData<fn() -> T>,
}

impl<T: 'static> Signal<T> {
    /// Returns the signal's slot identifier.
    pub const fn id(&self) -> SlotId {
        self.id
    }

    /// Downgrades to a [`WeakSignal<T>`].
    pub fn downgrade(&self) -> WeakSignal<T> {
        WeakSignal {
            id: self.id,
            ref_count: Arc::downgrade(&self.ref_count),
            _marker: PhantomData,
        }
    }

    /// Returns a read-only handle to this signal without write access.
    #[must_use]
    pub fn read_only(&self) -> ReadSignal<T> {
        ReadSignal(self.clone())
    }

    /// Reads the current value without cloning.
    ///
    /// When called inside a tracked view render or [`Memo`] evaluation,
    /// registers a reactive dependency on this signal.
    pub fn read<'a>(&self, cx: &'a AppContext) -> Option<&'a T> {
        cx.record_signal_read(self.id);
        cx.read_slot::<T>(self.id)
    }

    /// Reads the current value without recording a reactive dependency.
    pub fn peek<'a>(&self, cx: &'a AppContext) -> Option<&'a T> {
        cx.read_slot::<T>(self.id)
    }

    /// Clones the current value (recording a tracked read when active).
    pub fn get(&self, cx: &AppContext) -> Option<T>
    where
        T: Clone,
    {
        self.read(cx).cloned()
    }

    /// Sets a new value, short-circuiting if `new_value == current`.
    ///
    /// Returns `true` when the value actually changed and dependents were
    /// marked dirty.
    pub fn set(&self, value: T, cx: &mut AppContext) -> bool
    where
        T: PartialEq,
    {
        cx.set_signal(self.id, value)
    }

    /// Clones the value, applies the closure to the clone, then commits and
    /// notifies dependents only if the result differs by `PartialEq`.
    pub fn update(&self, cx: &mut AppContext, f: impl FnOnce(&mut T)) -> bool
    where
        T: Clone + PartialEq,
    {
        let Some(mut next) = cx.read_slot::<T>(self.id).cloned() else {
            return false;
        };
        f(&mut next);
        cx.set_signal(self.id, next)
    }
}

impl<T: 'static> Clone for Signal<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            ref_count: Arc::clone(&self.ref_count),
            _marker: PhantomData,
        }
    }
}

impl<T: 'static> PartialEq for Signal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: 'static> Eq for Signal<T> {}

impl<T: 'static> Hash for Signal<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<T: 'static> fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Signal").field("id", &self.id).finish()
    }
}

/// Weak (non-owning) handle to a [`Signal<T>`].
pub struct WeakSignal<T: 'static> {
    pub(super) id: SlotId,
    pub(super) ref_count: Weak<Lifetime>,
    pub(super) _marker: PhantomData<fn() -> T>,
}

impl<T: 'static> WeakSignal<T> {
    /// Returns the full generational signal identity.
    pub const fn id(&self) -> SlotId {
        self.id
    }
    /// Attempts to upgrade to a strong [`Signal<T>`].
    pub fn upgrade(&self, cx: &AppContext) -> Option<Signal<T>> {
        if !cx.is_live(self.id) {
            return None;
        }
        Some(Signal {
            id: self.id,
            ref_count: self.ref_count.upgrade()?,
            _marker: PhantomData,
        })
    }
}

impl<T> PartialEq for WeakSignal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl<T> Eq for WeakSignal<T> {}
impl<T> Hash for WeakSignal<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<T: 'static> Clone for WeakSignal<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            ref_count: self.ref_count.clone(),
            _marker: PhantomData,
        }
    }
}

/// A derived reactive value computed from one or more [`Signal<T>`] inputs.
///
/// Automatically short-circuits downstream propagation whenever recomputation
/// yields a value equal to the cached output (`T: PartialEq`).
#[derive(Clone)]
pub struct Memo<T: PartialEq + Clone + 'static> {
    pub(super) output: Signal<T>,
}

impl<T: PartialEq + Clone> PartialEq for Memo<T> {
    fn eq(&self, other: &Self) -> bool {
        self.output == other.output
    }
}
impl<T: PartialEq + Clone> Eq for Memo<T> {}
impl<T: PartialEq + Clone> Hash for Memo<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.output.hash(state);
    }
}

impl<T: PartialEq + Clone + 'static> Memo<T> {
    /// Identity of the cached output.
    pub const fn id(&self) -> SlotId {
        self.output.id()
    }
    /// Reads the cached derived value.
    pub fn get(&self, cx: &AppContext) -> Option<T> {
        self.output.get(cx)
    }

    /// Exposes the underlying read-only signal handle for element binding.
    pub fn signal(&self) -> ReadSignal<T> {
        ReadSignal(self.output.clone())
    }
}

/// A tracked read handle without write access to the source slot.
///
/// ```compile_fail,E0599
/// use meneau_ui::runtime::AppContext;
/// let mut cx = AppContext::new();
/// let output = cx.memo(|_| 1).signal();
/// output.set(2, &mut cx);
/// ```
#[derive(Debug)]
pub struct ReadSignal<T: 'static>(Signal<T>);

impl<T> From<Signal<T>> for ReadSignal<T> {
    fn from(signal: Signal<T>) -> Self {
        Self(signal)
    }
}

impl<T: PartialEq + Clone> From<Memo<T>> for ReadSignal<T> {
    fn from(value: Memo<T>) -> Self {
        value.signal()
    }
}

impl<T> Clone for ReadSignal<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> ReadSignal<T> {
    /// Identity of the source slot.
    pub const fn id(&self) -> SlotId {
        self.0.id()
    }
    /// Borrows the value and records a dependency.
    pub fn read<'a>(&self, cx: &'a AppContext) -> Option<&'a T> {
        self.0.read(cx)
    }
    /// Borrows without tracking.
    pub fn peek<'a>(&self, cx: &'a AppContext) -> Option<&'a T> {
        self.0.peek(cx)
    }
    /// Clones the value and records a dependency.
    pub fn get(&self, cx: &AppContext) -> Option<T>
    where
        T: Clone,
    {
        self.0.get(cx)
    }
}

impl<T> From<ReadSignal<T>> for Reactive<T> {
    fn from(value: ReadSignal<T>) -> Self {
        Self::ReadOnly(value)
    }
}

impl<T: PartialEq + Clone> From<Memo<T>> for Reactive<T> {
    fn from(value: Memo<T>) -> Self {
        Self::ReadOnly(value.signal())
    }
}

impl<T> Reactive<T> {
    pub(crate) fn binding(&self) -> Option<ReadSignal<T>> {
        match self {
            Self::Static(_) => None,
            Self::Signal(signal) => Some(ReadSignal(signal.clone())),
            Self::ReadOnly(signal) => Some(signal.clone()),
        }
    }
}

/// Either a static value or a fine-grained [`Signal<T>`] binding for element
/// properties.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Reactive<T: 'static> {
    /// A static value captured when the element was built.
    Static(T),
    /// A live [`Signal<T>`] resolved during layout/paint with fine-grained
    /// invalidation.
    Signal(Signal<T>),
    /// A binding that cannot expose a writable handle, even by pattern matching.
    ReadOnly(ReadSignal<T>),
}

impl<T: Clone + 'static> Reactive<T> {
    /// Resolves the current value from `cx`, returning `fallback` if a signal
    /// slot is no longer present.
    pub fn resolve(&self, cx: &AppContext, fallback: T) -> T {
        match self {
            Self::Static(value) => value.clone(),
            Self::ReadOnly(signal) => signal.peek(cx).cloned().unwrap_or(fallback),
            Self::Signal(signal) => signal.peek(cx).cloned().unwrap_or(fallback),
        }
    }

    /// Returns the underlying signal id if this binding is reactive.
    pub fn signal_id(&self) -> Option<SlotId> {
        match self {
            Self::Static(_) => None,
            Self::Signal(signal) => Some(signal.id()),
            Self::ReadOnly(signal) => Some(signal.id()),
        }
    }
}

impl<T: 'static> From<T> for Reactive<T> {
    fn from(value: T) -> Self {
        Self::Static(value)
    }
}

impl<T: 'static> From<Signal<T>> for Reactive<T> {
    fn from(signal: Signal<T>) -> Self {
        Self::Signal(signal)
    }
}

impl From<&str> for Reactive<SharedString> {
    fn from(value: &str) -> Self {
        Self::Static(SharedString::from(value))
    }
}

impl From<String> for Reactive<SharedString> {
    fn from(value: String) -> Self {
        Self::Static(SharedString::from(value))
    }
}

impl From<f32> for Reactive<meneau_core::Pixels> {
    fn from(value: f32) -> Self {
        Self::Static(meneau_core::px(value))
    }
}
