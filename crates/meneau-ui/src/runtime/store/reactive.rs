//! Reactive dependency tracking, memo evaluation, change routing, and window invalidation.

use std::collections::HashSet;
use std::sync::Arc;

use meneau_core::FallbackReason;

use crate::runtime::WindowScope;
use crate::runtime::change_set::{ChangeSet, FrameToken};
#[cfg(test)]
use crate::runtime::dependency::ConsumerId;
use crate::runtime::dependency::{DependencySource, DependencyTarget, WindowKey};
use crate::runtime::element::ViewMountId;

use super::handles::{MountLease, SlotId, WindowLease};
use super::{AppContext, EvaluationGuard, MemoResult, ReadGuard};

impl AppContext {
    /// Unlink only edges incident on dead slots, using both graph directions.
    pub(super) fn prune_reactive_sets(&mut self, dead: &HashSet<SlotId>) {
        for id in dead {
            // Every structural mount includes its owner among its reads.
            let source = DependencySource::Entity(*id);
            let mounts: Vec<_> = self
                .graph
                .consumers
                .get(&source)
                .into_iter()
                .flatten()
                .filter_map(|target| target.consumer())
                .filter(|c| c.mount.owner == *id)
                .collect();
            for c in mounts {
                self.unmount_view(c.mount);
            }
            self.graph.remove_source(source);
            self.graph.remove_source(DependencySource::Signal(*id));
            self.graph.remove_target(DependencyTarget::Derived(*id));
            self.memos.remove(id);
            self.affected.remove(id);
        }
    }

    /// Executes `f` while recording every [`Signal::read`] made during `f`.
    pub(crate) fn track_reads<R>(
        &self,
        f: impl FnOnce(&Self) -> R,
    ) -> (R, HashSet<DependencySource>) {
        let guard = ReadGuard::push(&self.tracked_reads);
        let result = f(self);
        let reads = guard.finish();
        (result, reads)
    }

    /// Mutable variant of [`Self::track_reads`] for tracking signal reads during
    /// view rendering.
    pub(crate) fn track_reads_mut<R>(
        &mut self,
        f: impl FnOnce(&mut Self) -> R,
    ) -> (R, HashSet<DependencySource>) {
        let guard = ReadGuard::push(&self.tracked_reads);
        let result = f(self);
        let reads = guard.finish();
        (result, reads)
    }

    #[cfg(test)]
    pub(super) fn register_view_signal_deps(&mut self, owner: SlotId, signals: HashSet<SlotId>) {
        if !self.is_live(owner) || signals.iter().any(|s| !self.is_live(*s)) {
            return;
        }
        let window = WindowKey {
            app: self.app_id,
            serial: owner.generation,
        };
        self.windows.entry(window).or_default();
        let target = self
            .graph
            .consumers
            .get(&DependencySource::Entity(owner))
            .and_then(|set| set.iter().next())
            .copied()
            .unwrap_or_else(|| {
                let mut w = crate::runtime::WindowContext::new(meneau_core::Size::new(1., 1.), 1.);
                DependencyTarget::Structure(ConsumerId {
                    window,
                    mount: w.mount_view(owner),
                })
            });
        self.graph.replace_reads(
            target,
            signals
                .into_iter()
                .map(DependencySource::Signal)
                .chain([DependencySource::Entity(owner)])
                .collect(),
        );
    }
    pub(crate) fn mount_lease(&self, id: ViewMountId) -> MountLease {
        MountLease {
            id,
            queue: Arc::downgrade(&self.candidates),
        }
    }

    pub(crate) fn unmount_view(&mut self, mount: ViewMountId) {
        let ends = |s| matches!(s, crate::runtime::TaskScope::View(v) if v.mount() == mount);
        self.executor.unmount(mount);
        self.animations.revoke(ends);
        self.desktop.revoke(ends);
        self.graph.remove_mount(mount);
    }
    pub(super) fn record_signal_read(&self, id: SlotId) {
        if self.is_live(id) {
            self.record_read(DependencySource::Signal(id));
        }
    }
    pub(crate) fn record_read(&self, source: DependencySource) {
        if let Some(frame) = self.tracked_reads.borrow_mut().last_mut() {
            frame.insert(source);
        }
    }

    // During a batch reads can borrow a fresh memo value without mutating the
    // backing slot. Another write requires &mut self, so it can safely clear
    // these previews. Pulling parents first avoids transient diamond results.
    pub(super) fn preview(&self, id: SlotId) -> Option<&MemoResult> {
        if !self.affected.contains(&id) {
            return None;
        }
        let entry = self.memos.get(&id)?;
        if entry.evaluating.replace(true) {
            self.cyclic.set(true);
            return None;
        }
        let _guard = EvaluationGuard(&entry.evaluating);
        entry
            .preview
            .get_or_init(|| {
                let reads = self.graph.sources.get(&DependencyTarget::Derived(id))?;
                let dirty = reads.iter().any(|dep| {
                    if self.changes.changed_sources.contains(dep) {
                        return true;
                    }
                    if let DependencySource::Signal(s) = dep {
                        return self.preview(*s).is_some_and(|r| r.changed);
                    }
                    false
                });
                if !dirty {
                    return None;
                }
                let old = self.slots[id.index].value.as_deref()?;
                let ((value, changed), reads) =
                    self.track_reads(|cx| (entry.compute.borrow_mut())(cx, old));
                Some(MemoResult {
                    value,
                    changed,
                    reads,
                })
            })
            .as_ref()
    }

    pub(crate) fn source_changed(&mut self, source: DependencySource) {
        self.sources_changed(vec![source]);
    }

    pub(super) fn sources_changed(&mut self, mut queue: Vec<DependencySource>) {
        for id in &self.affected {
            if let Some(entry) = self.memos.get_mut(id) {
                entry.preview.take();
            }
        }
        self.changes.changed_sources.extend(queue.iter().copied());
        while let Some(dep) = queue.pop() {
            for &target in self.graph.consumers.get(&dep).into_iter().flatten() {
                if let DependencyTarget::Derived(output) = target
                    && self.affected.insert(output)
                {
                    queue.push(DependencySource::Signal(output));
                }
            }
        }
        if self.lease_depth.get() == 0 && self.batch.depth.get() == 0 {
            self.propagate();
        }
    }

    pub(super) fn propagate(&mut self) {
        if self.changes.changed_sources.is_empty() {
            return;
        }
        for &id in &self.affected {
            if self.is_live(id) {
                self.preview(id);
            }
        }
        for id in self.affected.drain() {
            let Some(result) = self
                .memos
                .get_mut(&id)
                .and_then(|entry| entry.preview.take())
                .flatten()
            else {
                continue;
            };
            self.graph
                .replace_reads(DependencyTarget::Derived(id), result.reads);
            if result.changed {
                self.slots[id.index].value = Some(result.value);
                self.dirty_signals.insert(id);
                self.changes.changed_memos.insert(id);
            }
        }
        if self.cyclic.replace(false) {
            self.invalidate_all(FallbackReason::InvalidDependency);
        }
        let mut changes = std::mem::take(&mut self.changes);
        // A source written while the window is installing a new namespace
        // must only reach its final targets. On failure we resolve against
        // the untouched previous graph instead.
        for collect in self.building.values_mut() {
            collect
                .changed_sources
                .extend(changes.changed_sources.iter().copied());
            collect
                .changed_memos
                .extend(changes.changed_memos.iter().copied());
        }
        self.route_changes(&mut changes, None);
    }
    pub(crate) fn finish_build(&mut self, key: WindowKey) {
        if let Some(mut changes) = self.building.remove(&key) {
            self.route_changes(&mut changes, Some(key));
        }
    }
    fn route_changes(&mut self, changes: &mut ChangeSet, limit: Option<WindowKey>) {
        use DependencySource::*;
        use DependencyTarget::*;
        for source in changes
            .changed_sources
            .iter()
            .copied()
            .chain(changes.changed_memos.iter().copied().map(Signal))
        {
            for &target in self.graph.consumers.get(&source).into_iter().flatten() {
                let Some(c) = target.consumer() else {
                    continue;
                };
                if limit.is_some_and(|w| w != c.window) || self.building.contains_key(&c.window) {
                    continue;
                }
                let Some(state) = self.windows.get(&c.window) else {
                    continue;
                };
                let change = changes.windows.entry(c.window).or_default();
                match target {
                    Structure(_) => {
                        self.dirty_views.insert(c.mount.owner);
                        change.structure.insert(c.mount);
                        change.require(match source {
                            Entity(_) => FallbackReason::ExplicitInvalidation,
                            Global(_) => FallbackReason::EnvironmentChanged,
                            Signal(_) => FallbackReason::StructureChanged,
                        });
                    }
                    Layout(_) => {
                        change.layout.insert(c.mount);
                        let reason = match source {
                            Signal(s) => state
                                .layout_reasons
                                .get(&s)
                                .copied()
                                .unwrap_or(FallbackReason::LayoutChanged),
                            Global(_) => FallbackReason::EnvironmentChanged,
                            Entity(_) => FallbackReason::ExplicitInvalidation,
                        };
                        change.require(reason);
                    }
                    Semantics(_) => {
                        change.semantics.insert(c.mount);
                        change.require(match source {
                            Global(_) => FallbackReason::EnvironmentChanged,
                            Entity(_) => FallbackReason::ExplicitInvalidation,
                            Signal(_) => FallbackReason::SemanticsChanged,
                        });
                    }
                    Paint { slot, .. } => {
                        change.paint.insert(slot);
                    }
                    Derived(_) => continue,
                }
                #[cfg(feature = "devtools")]
                self.trace(
                    source,
                    target,
                    &changes.changed_sources,
                    &changes.changed_memos,
                    &mut change.trace,
                );
            }
        }
        for (window, change) in changes.windows.drain() {
            if let Some(state) = self.windows.get_mut(&window) {
                state.pending.merge(change);
            }
        }
    }
    #[cfg(feature = "devtools")]
    fn trace(
        &self,
        source: DependencySource,
        target: DependencyTarget,
        roots: &HashSet<DependencySource>,
        memos: &HashSet<SlotId>,
        out: &mut Vec<crate::runtime::devtools::InvalidationTrace>,
    ) {
        let slot = if let DependencyTarget::Paint { slot, .. } = target {
            Some(slot)
        } else {
            None
        };
        // Each node's reads are already a set. Only reject cycles on the
        // active path: a common ancestor reached by a sibling is a new cause.
        // Cap both DFS work and retained path data for layered diamonds.
        const EDGE_LIMIT: usize = 4096;
        const ITEM_LIMIT: usize = 16384;
        let mut edges_left = EDGE_LIMIT;
        let mut items_left = ITEM_LIMIT;
        let mut stack = vec![Some(source)];
        let mut path: Vec<SlotId> = Vec::new();
        let mut active = HashSet::new();
        while let Some(step) = stack.pop() {
            let Some(current) = step else {
                if let Some(id) = path.pop() {
                    active.remove(&id);
                }
                continue;
            };
            if let DependencySource::Signal(id) = current
                && memos.contains(&id)
            {
                if !active.insert(id) {
                    continue;
                }
                path.push(id);
                stack.push(None);
                for &dep in self
                    .graph
                    .sources
                    .get(&DependencyTarget::Derived(id))
                    .into_iter()
                    .flatten()
                    .take(edges_left)
                {
                    edges_left -= 1;
                    if roots.contains(&dep)
                        || matches!(dep,DependencySource::Signal(s) if memos.contains(&s))
                    {
                        stack.push(Some(dep));
                    }
                }
            } else {
                let Some(remaining) = items_left.checked_sub(path.len() + 1) else {
                    break;
                };
                items_left = remaining;
                let source = match current {
                    DependencySource::Signal(s) => format!("Signal {}", s.raw_key()),
                    DependencySource::Entity(s) => format!("Entity {}", s.raw_key()),
                    DependencySource::Global(t) => format!("Global {t:?}"),
                };
                out.push(crate::runtime::devtools::InvalidationTrace {
                    source,
                    memos: path
                        .iter()
                        .rev()
                        .map(|id| format!("Memo {}", id.raw_key()))
                        .collect(),
                    slot,
                });
            }
        }
    }
    pub(crate) fn invalidate_window(&mut self, key: WindowKey, reason: FallbackReason) {
        if let Some(state) = self.windows.get_mut(&key) {
            self.needs_redraw = true;
            state.pending.require(reason);
        }
    }
    pub(super) fn invalidate_all(&mut self, reason: FallbackReason) {
        for window in self.windows.values_mut() {
            window.pending.require(reason);
        }
    }
    pub(crate) fn remove_window(&mut self, key: WindowKey) {
        let ws = WindowScope(key.app, key.serial);
        let ends = |s| {
            s == crate::runtime::TaskScope::Window(ws)
                || matches!(s, crate::runtime::TaskScope::View(v) if v.window() == Some(ws))
        };
        self.animations.revoke(ends);
        self.desktop.revoke(ends);
        self.desktop.detach_window(ws);
        self.graph.remove_window(key);
        self.windows.remove(&key);
        self.building.remove(&key);
        self.leases.remove(&key);
    }
    pub(crate) fn window_lease(&mut self, scope: Option<WindowScope>) -> WindowLease {
        let generation = self.next_window_serial();
        let key = scope.map(WindowKey::from).unwrap_or(WindowKey {
            app: self.app_id,
            serial: generation,
        });
        self.leases.insert(key, generation);
        self.windows.entry(key).or_default();
        WindowLease {
            key,
            generation,
            queue: Arc::downgrade(&self.candidates),
        }
    }
    pub(crate) fn frame_token(&mut self, key: WindowKey) -> FrameToken {
        self.frame_serial = self
            .frame_serial
            .checked_add(1)
            .unwrap_or_else(|| std::process::abort());
        FrameToken {
            window: key,
            serial: self.frame_serial,
        }
    }
    #[doc(hidden)]
    pub fn window_needs_redraw(&self, scope: WindowScope) -> bool {
        self.valid_scope(crate::runtime::TaskScope::Window(scope))
            && self
                .windows
                .get(&scope.into())
                .is_none_or(|w| w.presentation_retry || w.pending.is_dirty())
    }
}
