//! Reads are private to a candidate build until both deferred queues settle.
use super::*;
use crate::runtime::dependency::{
    ConsumerId, DependencySource as Source, DependencyTarget as Target, WindowKey,
};
use meneau_core::{CommittedScene, PaintSlotId};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct StagedReads {
    structure: HashMap<ViewMountId, HashSet<Source>>,
    layout: HashMap<ViewMountId, HashSet<Source>>,
    reasons: HashMap<SlotId, FallbackReason>,
    pub(super) layout_reads: HashSet<Source>,
    pub(super) semantics: HashSet<Source>,
}
impl WindowContext {
    pub(crate) fn stage_structure(&mut self, mount: ViewMountId, reads: HashSet<Source>) {
        let deps = self.staged.structure.entry(mount).or_default();
        deps.insert(Source::Entity(mount.owner));
        deps.extend(reads);
    }
    pub(super) fn bind_layout(&mut self, id: SlotId, reason: FallbackReason) {
        if let Some(mount) = self.extensions.owner {
            self.staged
                .layout
                .entry(mount)
                .or_default()
                .insert(Source::Signal(id));
        } else {
            self.staged.layout_reads.insert(Source::Signal(id));
        }
        self.layout_bindings.insert(id);
        self.staged
            .reasons
            .entry(id)
            .and_modify(|old| {
                if reason == FallbackReason::LayoutChanged
                    || *old == FallbackReason::UnsupportedBinding
                {
                    *old = reason;
                }
            })
            .or_insert(reason);
    }

    pub(super) fn install_reads(
        &mut self,
        cx: &mut AppContext,
        window: WindowKey,
        root: ViewMountId,
        scene: &CommittedScene,
    ) -> HashMap<PaintSlotId, PaintBinding> {
        let mut stage = std::mem::take(&mut self.staged);
        // A full frame issues a fresh namespace. Drop every old paint edge,
        // including slots removed from a still-mounted view.
        cx.graph.remove_window(window);
        let consumer = |mount| ConsumerId { window, mount };
        stage
            .structure
            .entry(root)
            .or_default()
            .insert(Source::Global(TypeId::of::<Theme>()));
        for (mount, reads) in stage.structure {
            cx.graph
                .replace_reads(Target::Structure(consumer(mount)), reads);
        }
        stage
            .layout
            .entry(root)
            .or_default()
            .extend(stage.layout_reads);
        for (mount, reads) in stage.layout {
            cx.graph
                .replace_reads(Target::Layout(consumer(mount)), reads);
        }
        cx.graph
            .replace_reads(Target::Semantics(consumer(root)), stage.semantics);
        let mut bindings = HashMap::new();
        for (index, mount, binding) in self.paint_slots.drain(..) {
            let Some(slot) = scene.slot(index) else {
                if let Some(w) = cx.windows.get_mut(&window) {
                    w.pending.require(FallbackReason::StalePaintSlot);
                }
                continue;
            };
            if !cx.is_live(binding.id()) {
                continue;
            }
            let target = Target::Paint {
                consumer: consumer(mount.unwrap_or(root)),
                slot,
            };
            cx.graph
                .replace_reads(target, HashSet::from([Source::Signal(binding.id())]));
            bindings.insert(slot, binding);
        }
        if let Some(w) = cx.windows.get_mut(&window) {
            w.layout_reasons = stage.reasons;
        }
        bindings
    }
}
