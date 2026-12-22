//! Bidirectional edges. Replacement, rather than append, handles branch changes.
use super::{AppId, SlotId, WindowScope, element::ViewMountId};
use meneau_core::PaintSlotId;
use std::{
    any::TypeId,
    collections::{HashMap, HashSet},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WindowKey {
    pub(crate) app: AppId,
    pub(crate) serial: u64,
}
impl From<WindowScope> for WindowKey {
    fn from(scope: WindowScope) -> Self {
        Self {
            app: scope.0,
            serial: scope.1,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ConsumerId {
    pub(crate) window: WindowKey,
    pub(crate) mount: ViewMountId,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DependencyTarget {
    Structure(ConsumerId),
    Layout(ConsumerId),
    Paint {
        consumer: ConsumerId,
        slot: PaintSlotId,
    },
    Semantics(ConsumerId),
    Derived(SlotId),
}
impl DependencyTarget {
    pub(super) fn consumer(self) -> Option<ConsumerId> {
        match self {
            Self::Structure(c)
            | Self::Layout(c)
            | Self::Paint { consumer: c, .. }
            | Self::Semantics(c) => Some(c),
            Self::Derived(_) => None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DependencySource {
    Signal(SlotId),
    Entity(SlotId),
    Global(TypeId),
}
#[derive(Default)]
pub(crate) struct DependencyGraph {
    pub(super) consumers: HashMap<DependencySource, HashSet<DependencyTarget>>,
    pub(super) sources: HashMap<DependencyTarget, HashSet<DependencySource>>,
    mounts: HashMap<ViewMountId, HashSet<DependencyTarget>>,
    windows: HashMap<WindowKey, HashSet<ViewMountId>>,
}
impl DependencyGraph {
    pub(super) fn replace_reads(
        &mut self,
        target: DependencyTarget,
        next: HashSet<DependencySource>,
    ) {
        self.remove_target(target);
        if next.is_empty() {
            return;
        }
        for &id in &next {
            self.consumers.entry(id).or_default().insert(target);
        }
        if let Some(c) = target.consumer() {
            self.mounts.entry(c.mount).or_default().insert(target);
            self.windows.entry(c.window).or_default().insert(c.mount);
        }
        self.sources.insert(target, next);
    }
    pub(super) fn remove_target(&mut self, target: DependencyTarget) {
        if let Some(old) = self.sources.remove(&target) {
            for source in old {
                unlink(&mut self.consumers, source, target);
            }
        }
        if let Some(c) = target.consumer() {
            unlink(&mut self.mounts, c.mount, target);
            if !self.mounts.contains_key(&c.mount) {
                unlink(&mut self.windows, c.window, c.mount);
            }
        }
    }
    pub(super) fn remove_source(&mut self, source: DependencySource) {
        for target in self.consumers.remove(&source).into_iter().flatten() {
            unlink(&mut self.sources, target, source);
            if !self.sources.contains_key(&target) {
                self.remove_target(target);
            }
        }
    }
    pub(super) fn remove_mount(&mut self, mount: ViewMountId) {
        for target in self.mounts.remove(&mount).into_iter().flatten() {
            self.remove_target(target);
        }
    }
    pub(super) fn remove_window(&mut self, window: WindowKey) {
        for mount in self.windows.remove(&window).into_iter().flatten() {
            self.remove_mount(mount);
        }
    }
}
fn unlink<K: Eq + std::hash::Hash, V: Eq + std::hash::Hash>(
    map: &mut HashMap<K, HashSet<V>>,
    key: K,
    value: V,
) {
    if let Some(entries) = map.get_mut(&key) {
        entries.remove(&value);
        if entries.is_empty() {
            map.remove(&key);
        }
    }
}
