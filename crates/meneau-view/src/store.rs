//! Explicit, typed invalidation for application-owned state.
use super::{DataVersion, Kernel, Node, NodeId, ProjectionError, Region, ViewBuilder};
use std::{collections::BTreeMap, sync::Arc};

/// An application-owned state value with named change scopes. A scope can be a
/// document ID, a panel, or any other ordered application key.
pub struct Store<S, K> {
    state: S,
    owner: Arc<()>,
    clock: u64,
    base: DataVersion,
    changed: BTreeMap<K, DataVersion>,
}

/// A one-shot asynchronous result guard. Retains no application state.
#[derive(Debug, Clone)]
pub struct StateTicket<K> {
    owner: Arc<()>,
    scope: K,
    version: DataVersion,
}

impl<S, K: Ord> Store<S, K> {
    /// Start a new state lifetime. Tickets from other stores are rejected.
    pub fn new(state: S) -> Self {
        Self {
            state,
            owner: Arc::new(()),
            clock: 0,
            base: DataVersion(0),
            changed: BTreeMap::new(),
        }
    }
    /// Borrow the domain model without invalidating projections.
    pub fn read(&self) -> &S {
        &self.state
    }
    /// Return ownership to the application.
    pub fn into_inner(self) -> S {
        self.state
    }
    fn next(&mut self) -> DataVersion {
        self.clock = self.clock.checked_add(1).expect("state version exhausted");
        DataVersion(self.clock)
    }
    fn current(&self, key: &K) -> DataVersion {
        self.changed.get(key).copied().unwrap_or(self.base)
    }
    /// Change one or more scopes in one revision. An empty list means all
    /// scopes, including previously unseen keys. Invalidates before mutation.
    pub fn update<R>(
        &mut self,
        scopes: impl IntoIterator<Item = K>,
        change: impl FnOnce(&mut S) -> R,
    ) -> R {
        let version = self.next();
        let mut all = true;
        for key in scopes {
            all = false;
            self.changed.insert(key, version);
        }
        if all {
            self.changed.clear();
            self.base = version;
        }
        change(&mut self.state)
    }
    /// Read the latest revision of a fixed set of inputs. An empty set watches
    /// every change. Include a topology scope when switching documents.
    pub fn version(&self, scopes: impl IntoIterator<Item = K>) -> DataVersion {
        scopes
            .into_iter()
            .map(|k| self.current(&k))
            .max()
            .unwrap_or(DataVersion(self.clock))
    }
    /// Guard a completion against intervening edits, including closing a document.
    pub fn ticket(&self, scope: K) -> StateTicket<K> {
        StateTicket {
            owner: self.owner.clone(),
            version: self.current(&scope),
            scope,
        }
    }
    /// Apply a result only to the original unchanged scope. Additional scopes
    /// are invalidated atomically with the guarded scope.
    pub fn complete<R>(
        &mut self,
        ticket: StateTicket<K>,
        also: impl IntoIterator<Item = K>,
        change: impl FnOnce(&mut S) -> R,
    ) -> Option<R> {
        if !Arc::ptr_eq(&self.owner, &ticket.owner) || self.current(&ticket.scope) != ticket.version
        {
            return None;
        }
        Some(self.update(std::iter::once(ticket.scope).chain(also), change))
    }
    /// Project a region tied to this store and a fixed set of inputs.
    /// Invalidate the region when replacing the store or changing its inputs.
    pub fn project<A>(
        &self,
        region: &mut Region<A>,
        kernel: &mut Kernel,
        scopes: impl IntoIterator<Item = K>,
        build: impl FnOnce(&S, &mut ViewBuilder<'_, A>) -> Node,
    ) -> Result<NodeId, ProjectionError> {
        region.project(kernel, Some(self.version(scopes)), |ui| {
            build(&self.state, ui)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::{RegionId, Size, WindowKey};

    #[test]
    fn isolated_and_shared_updates_skip_clean_projections() {
        let mut k = Kernel::new(WindowKey(1), Size::new(300., 100.));
        let mut r = Region::<()>::new(RegionId(1), None);
        let mut state = Store::new(String::from("a"));
        state
            .project(&mut r, &mut k, [1, 2], |s, ui| ui.label(s))
            .unwrap();
        state.update([3], |_| ());
        state
            .project(&mut r, &mut k, [1, 2], |_, _| panic!("unrelated"))
            .unwrap();
        state.update([1, 3], |s| s.push('b'));
        let mut runs = 0;
        for _ in 0..2 {
            state
                .project(&mut r, &mut k, [1, 2], |s, ui| {
                    runs += 1;
                    ui.label(s)
                })
                .unwrap();
        }
        assert_eq!(runs, 1);
        assert_eq!(state.version([1]), state.version([3]));
        assert_eq!(state.version([]), state.version([1]));
    }

    #[test]
    fn stale_completions_do_not_touch_a_reused_document_or_another_workspace() {
        let mut s = Store::new(0);
        let other = Store::new(0);
        let first = s.ticket(4);
        let second = s.ticket(4);
        s.update([8], |_| ());
        assert_eq!(
            s.complete(first, [9], |n| {
                *n += 1;
                *n
            }),
            Some(1)
        );
        assert_eq!(s.version([4]), s.version([9]));
        assert_eq!(s.complete(second, [], |_| ()), None);
        assert_eq!(s.complete(other.ticket(5), [], |_| ()), None);
        let old = s.ticket(6);
        s.update([], |_| ());
        assert_eq!(s.complete(old, [], |_| ()), None);
    }
}
