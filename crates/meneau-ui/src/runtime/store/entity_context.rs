//! Scoped [`EntityContext`] passed during entity construction and mutation.

use std::any::TypeId;
use std::marker::PhantomData;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use meneau_theme::Theme;

use crate::runtime::dependency::DependencySource;

use super::handles::{Entity, EventEmitter, Memo, Signal, SlotId, Subscription, WeakEntity};
use super::{AppContext, EventEntry, ObserverEntry};

/// Scoped context passed when constructing or updating an [`Entity<T>`].
pub struct EntityContext<'a, T: 'static> {
    pub(super) id: SlotId,
    pub(super) app: &'a mut AppContext,
    pub(super) _marker: PhantomData<fn() -> T>,
}

impl<'a, T: 'static> EntityContext<'a, T> {
    pub(crate) fn app_ref(&self) -> &AppContext {
        self.app
    }

    pub(crate) fn reborrow(&mut self) -> EntityContext<'_, T> {
        EntityContext {
            id: self.id,
            app: self.app,
            _marker: PhantomData,
        }
    }

    /// Returns the entity's slot id.
    pub const fn entity_id(&self) -> SlotId {
        self.id
    }

    /// Returns a weak handle to the current entity.
    pub fn weak_entity(&self) -> Option<WeakEntity<T>> {
        if !self.app.is_live(self.id) {
            return None;
        }
        let slot = self.app.slots.get(self.id.index)?;
        Some(WeakEntity {
            id: self.id,
            ref_count: slot.ref_count.clone(),
            _marker: PhantomData,
        })
    }

    /// Marks this entity as changed, triggering observers and dependent views.
    pub fn notify(&mut self) {
        if !self.app.is_live(self.id) {
            return;
        }
        if self.app.batch.depth.get() != 0 && !self.app.batch.notified.borrow_mut().insert(self.id)
        {
            return;
        }
        self.app.pending_notifications.push_back(self.id);
        self.app.dirty_views.insert(self.id);
        self.app.source_changed(DependencySource::Entity(self.id));
        self.app.needs_redraw = true;
    }

    /// Emits a typed event to subscribers registered via [`Self::subscribe`].
    pub fn emit<E: 'static>(&mut self, event: E)
    where
        T: EventEmitter<E>,
    {
        if !self.app.is_live(self.id) {
            return;
        }
        self.app
            .pending_events
            .push_back((self.id, TypeId::of::<E>(), Box::new(event)));
    }

    /// Observes `other`: whenever `other` calls `notify()`, invokes `callback`
    /// with `&mut Self`, `Entity<U>`, and `&mut EntityContext<Self>`.
    ///
    /// # Re-entrancy
    ///
    /// A flush drains a source's observers while the source's list is out of
    /// the map, so work created during a callback cannot be handled by the
    /// round that is already running. Both directions are therefore deferred to
    /// a later round of the same flush rather than dropped: a `notify()` issued
    /// during the callback (including from a nested `Entity::update`, which
    /// flushes) is delivered again afterwards, and an observer registered during
    /// the callback takes part from that later round on. The number of rounds a
    /// flush may take is bounded, so a callback that always notifies cannot loop
    /// forever.
    pub fn observe<U: 'static>(
        &mut self,
        other: &Entity<U>,
        mut callback: impl FnMut(&mut T, Entity<U>, &mut EntityContext<'_, T>) + 'static,
    ) -> Option<Subscription> {
        if !self.app.is_live(other.id()) {
            return None;
        }
        let weak_self = self.weak_entity()?;
        let active = Arc::new(AtomicBool::new(true));
        let weak_other = other.downgrade();
        let entry = ObserverEntry {
            owner: self.id,
            active: Arc::clone(&active),
            callback: Box::new(move |app| {
                let (Some(this), Some(other)) = (weak_self.upgrade(app), weak_other.upgrade(app))
                else {
                    return false;
                };
                this.update(app, |state, cx| callback(state, other, cx));
                true
            }),
        };
        self.app
            .observers
            .entry(other.id())
            .or_default()
            .push(entry);
        Some(Subscription::new(other.id(), active, &self.app.candidates))
    }

    /// Subscribes to typed events emitted by `other`.
    pub fn subscribe<U, E>(
        &mut self,
        other: &Entity<U>,
        mut callback: impl FnMut(&mut T, Entity<U>, &E, &mut EntityContext<'_, T>) + 'static,
    ) -> Option<Subscription>
    where
        U: EventEmitter<E>,
        E: 'static,
    {
        if !self.app.is_live(other.id()) {
            return None;
        }
        let weak_self = self.weak_entity()?;
        let active = Arc::new(AtomicBool::new(true));
        let weak_other = other.downgrade();
        let entry = EventEntry {
            owner: self.id,
            active: Arc::clone(&active),
            event_type: TypeId::of::<E>(),
            callback: Box::new(move |any_event, app| {
                let (Some(this), Some(other)) = (weak_self.upgrade(app), weak_other.upgrade(app))
                else {
                    return false;
                };
                if let Some(event) = any_event.downcast_ref::<E>() {
                    this.update(app, |state, cx| callback(state, other, event, cx));
                }
                true
            }),
        };
        self.app
            .subscribers
            .entry(other.id())
            .or_default()
            .push(entry);
        Some(Subscription::new(other.id(), active, &self.app.candidates))
    }

    /// Creates a new child [`Entity<U>`].
    pub fn new_entity<U: 'static>(
        &mut self,
        build: impl FnOnce(&mut EntityContext<'_, U>) -> U,
    ) -> Entity<U> {
        self.app.new_entity(build)
    }

    /// Creates a new fine-grained leaf [`Signal<U>`].
    pub fn signal<U: 'static>(&mut self, initial: U) -> Signal<U> {
        self.app.signal(initial)
    }

    /// Creates a derived [`Memo<U>`].
    pub fn memo<U: PartialEq + Clone + 'static>(
        &mut self,
        compute: impl FnMut(&AppContext) -> U + 'static,
    ) -> Memo<U> {
        self.app.memo(compute)
    }

    /// Reads the active global [`Theme`].
    pub fn theme(&self) -> Theme {
        self.app.theme()
    }

    /// Reads a global singleton from [`AppContext`].
    pub fn global<G: 'static>(&self) -> Option<&G> {
        self.app.global::<G>()
    }

    /// Sets a global singleton on [`AppContext`].
    pub fn set_global<G: 'static>(&mut self, value: G) {
        self.app.set_global(value);
    }

    /// Provides mutable access to the underlying [`AppContext`].
    pub fn app(&mut self) -> &mut AppContext {
        self.app
    }
}

impl<T: 'static> Deref for EntityContext<'_, T> {
    type Target = AppContext;

    fn deref(&self) -> &Self::Target {
        self.app
    }
}
