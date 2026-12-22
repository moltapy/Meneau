//! Each frame borrows a single window's pending work until a matching receipt.
use super::{SlotId, dependency::*, element::ViewMountId};
use meneau_core::{FallbackReason, PaintSlotId};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct ChangeSet {
    pub changed_sources: HashSet<DependencySource>,
    pub changed_memos: HashSet<SlotId>,
    pub windows: HashMap<WindowKey, WindowChanges>,
}

#[derive(Default, Clone)]
pub(super) struct WindowChanges {
    pub structure: HashSet<ViewMountId>,
    pub layout: HashSet<ViewMountId>,
    pub semantics: HashSet<ViewMountId>,
    pub paint: HashSet<PaintSlotId>,
    pub fallback: Option<FallbackReason>,
    #[cfg(feature = "devtools")]
    pub trace: Vec<super::devtools::InvalidationTrace>,
}
impl WindowChanges {
    pub fn merge(&mut self, other: Self) {
        self.structure.extend(other.structure);
        self.layout.extend(other.layout);
        self.semantics.extend(other.semantics);
        self.paint.extend(other.paint);
        if let Some(reason) = other.fallback {
            self.require(reason);
        }
        #[cfg(feature = "devtools")]
        {
            if self.trace.is_empty() {
                self.trace = other.trace;
            } else if !other.trace.is_empty() {
                let known: HashSet<_> = self
                    .trace
                    .iter()
                    .map(|event| (&event.source, event.slot, &event.memos))
                    .collect();
                let fresh = other
                    .trace
                    .into_iter()
                    .filter(|event| !known.contains(&(&event.source, event.slot, &event.memos)))
                    .collect::<Vec<_>>();
                self.trace.extend(fresh);
            }
        }
    }
    pub fn require(&mut self, reason: FallbackReason) {
        if self
            .fallback
            .is_none_or(|old| priority(old) > priority(reason))
        {
            self.fallback = Some(reason);
        }
    }
    pub fn is_dirty(&self) -> bool {
        self.fallback.is_some() || !self.paint.is_empty()
    }
}
fn priority(reason: FallbackReason) -> u8 {
    use FallbackReason::*;
    match reason {
        InvalidDependency => 0,
        StalePaintSlot => 1,
        InvalidPatch => 2,
        DeferredOverflow => 3,
        InitialMount => 4,
        StructureChanged => 5,
        LayoutChanged => 6,
        TextChanged => 7,
        SemanticsChanged => 8,
        UnsupportedBinding => 9,
        EnvironmentChanged => 10,
        InteractionChanged => 11,
        ExplicitInvalidation => 12,
        _ => 0,
    }
}
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameToken {
    pub(super) window: WindowKey,
    pub(super) serial: u64,
}
#[derive(Default)]
pub(super) struct WindowInvalidation {
    pub pending: WindowChanges,
    pub in_flight: Option<(FrameToken, WindowChanges)>,
    pub layout_reasons: HashMap<SlotId, FallbackReason>,
    pub presentation_retry: bool,
    pub manual_update: bool,
}
impl WindowInvalidation {
    pub fn retry(&mut self) {
        if let Some((_, changes)) = self.in_flight.take() {
            self.pending.merge(changes);
            self.presentation_retry = true;
        }
    }
    pub fn take(&mut self, token: FrameToken) -> WindowChanges {
        self.retry();
        self.presentation_retry = false;
        let changes = std::mem::take(&mut self.pending);
        self.in_flight = Some((token, changes.clone()));
        changes
    }
}
