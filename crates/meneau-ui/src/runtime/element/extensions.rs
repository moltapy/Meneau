//! Per-window state shared by read-only views and extension prepaint.
use super::*;
use crate::runtime::{HitRegion, Surface, SurfaceError, SurfaceEvent, UiAction, bounds};
use std::collections::HashSet;

/// Globally unique generations also distinguish the same entity in two windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ViewMountId {
    pub(crate) owner: SlotId,
    generation: u64,
}

type ResourceKey = (ViewMountId, InteractKey, TypeId);

#[derive(Default)]
pub(super) struct ExtensionFrameState {
    pub(super) owner: Option<ViewMountId>,
    occurrences: HashMap<SlotId, usize>,
    mounted: HashMap<(SlotId, usize), ViewMountId>,
    pending: HashMap<(SlotId, usize), ViewMountId>,
    leases: HashMap<ViewMountId, crate::runtime::store::MountLease>,
    observations: bounds::Observations,
    states: HashMap<ResourceKey, Box<dyn Any>>,
    visible: HashSet<ResourceKey>,
    added: HashSet<ResourceKey>,
    errors: Vec<(InteractKey, SurfaceError)>,
}

impl WindowContext {
    pub(crate) fn mount_view(&mut self, owner: SlotId) -> ViewMountId {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ext = &mut self.extensions;
        // Allocate once in layout order. Later phases carry the same mount
        // even when prepaint or paint is deferred and visitation order changes.
        let occurrence = ext.occurrences.entry(owner).or_default();
        let key = (owner, *occurrence);
        *occurrence += 1;
        let mount = ext
            .mounted
            .get(&key)
            .copied()
            .unwrap_or_else(|| ViewMountId {
                owner,
                generation: NEXT.fetch_add(1, Ordering::Relaxed),
            });
        ext.pending.insert(key, mount);
        mount
    }

    pub(crate) fn is_mounted(&self, id: ViewMountId) -> bool {
        self.extensions.leases.contains_key(&id)
    }

    pub(super) fn enter_view(&mut self, mount: ViewMountId) -> Option<ViewMountId> {
        self.extensions.owner.replace(mount)
    }

    pub(super) fn restore_view(&mut self, prev: Option<ViewMountId>) {
        self.extensions.owner = prev;
    }

    pub(super) fn begin_extension_frame(&mut self) {
        self.extensions.occurrences.clear();
        self.extensions.errors.clear();
    }

    pub(super) fn commit_extension_frame(&mut self, cx: &mut AppContext) {
        let ext = &mut self.extensions;
        ext.owner = None;
        std::mem::swap(&mut ext.mounted, &mut ext.pending);
        for (slot, id) in ext.pending.drain() {
            if !ext.mounted.contains_key(&slot) {
                ext.leases.remove(&id);
                cx.unmount_view(id);
            }
        }
        // Headless users can drop a WindowContext without an explicit
        // unmount. The store's GC queue then unlinks the remaining reads.
        for id in ext.mounted.values() {
            ext.leases.entry(*id).or_insert_with(|| cx.mount_lease(*id));
        }
        ext.states.retain(|k, _| ext.visible.contains(k));
        ext.visible.clear();
        ext.added.clear();
        bounds::commit(self, cx);
    }

    pub(super) fn discard_extension_frame(&mut self, cx: &mut AppContext) {
        let ext = &mut self.extensions;
        ext.owner = None;
        for (slot, id) in ext.pending.drain() {
            if !ext.mounted.contains_key(&slot) {
                cx.unmount_view(id);
            }
        }
        for key in ext.added.drain() {
            ext.states.remove(&key);
        }
        ext.visible.clear();
        ext.observations.discard();
    }

    pub(super) fn unmount_extensions(&mut self, cx: &mut AppContext) {
        self.discard_extension_frame(cx);
        for (_, id) in self.extensions.mounted.drain() {
            cx.unmount_view(id);
        }
        self.extensions = Default::default();
    }

    pub(crate) fn observations(&mut self) -> &mut bounds::Observations {
        &mut self.extensions.observations
    }

    pub(crate) fn valid_focus(&self, id: FocusId) -> bool {
        self.focus_order.contains(&id) || self.scopes.root() == Some(id)
    }

    pub(crate) fn take_surface_state<S: Surface>(&mut self, key: &InteractKey) -> Option<S::State> {
        let ext = &mut self.extensions;
        let identity = (ext.owner?, key.clone(), TypeId::of::<S>());
        if !ext.visible.insert(identity.clone()) {
            return None;
        }
        if let Some(state) = ext.states.remove(&identity) {
            state.downcast::<S::State>().ok().map(|s| *s)
        } else {
            ext.added.insert(identity);
            Some(Default::default())
        }
    }

    pub(crate) fn put_surface_state<S: Surface>(&mut self, key: &InteractKey, state: S::State) {
        if let Some(owner) = self.extensions.owner {
            self.extensions
                .states
                .insert((owner, key.clone(), TypeId::of::<S>()), Box::new(state));
        }
    }

    pub(crate) fn report_surface_error(&mut self, key: &InteractKey, error: SurfaceError) {
        self.extensions.errors.push((key.clone(), error));
    }

    /// Recoverable failures from the most recent full layout, in prepaint order.
    pub fn surface_errors(&self) -> &[(InteractKey, SurfaceError)] {
        &self.extensions.errors
    }

    // Validate all owners before publishing any part of a recorded surface.
    pub(crate) fn publish_surface<S: Surface>(
        &mut self,
        _cx: &mut AppContext,
        regions: Vec<HitRegion>,
        ime: Option<(FocusId, TextInputClient)>,
        semantic: Option<Accessibility>,
        bounds: Rect,
        key: &InteractKey,
    ) -> Result<(), SurfaceError> {
        let mut focus = HashSet::new();
        for id in regions.iter().filter_map(|region| region.focus) {
            if !focus.insert(id) || self.hit_nodes.iter().any(|n| n.focus_id == Some(id)) {
                return Err(SurfaceError::InvalidFocusOwner);
            }
        }
        if ime.is_some_and(|(id, _)| !focus.contains(&id)) {
            return Err(SurfaceError::InvalidFocusOwner);
        }
        let clip = self.current_clip().intersect(bounds);
        let model = self.extensions.owner.map(|mount| mount.owner);
        let group = semantic.is_some();
        if let Some(semantic) = semantic {
            self.push_hit_node(HitNode {
                meta: NodeMeta {
                    model,
                    key: Some(key.clone()),
                    semantic,
                    passive: true,
                    ..Default::default()
                },
                parent: self.hit_parent(),
                bounds,
                clip,
                ..Default::default()
            });
        }
        for region in regions {
            let id = region.focus;
            let client = ime.filter(|(owner, _)| Some(*owner) == id);
            let mut node = HitNode {
                parent: self.hit_parent(),
                bounds: region.bounds,
                clip,
                focus_id: id,
                cursor: region.cursor,
                meta: NodeMeta {
                    surface: Some((key.clone(), TypeId::of::<S>())),
                    key: Some(region.key.clone()),
                    model,
                    semantic: region.semantic.unwrap_or_default(),
                    ..Default::default()
                },
                ..Default::default()
            };
            if let Some(action) = region.action {
                wire_region(&mut node, action, region.key, client.is_some());
            }
            let i = self.push_hit_node(node);
            self.pop_hit_node();
            let registered = &mut self.hit_nodes[i];
            if registered.meta.semantic.hidden
                || registered.meta.semantic.disabled
                || registered.bounds.intersect(clip).is_empty()
            {
                registered.focus_id = None;
                registered.meta.passive = true;
            } else if let Some((id, client)) = client {
                self.set_ime_client(id, client);
            }
        }
        if group {
            self.pop_hit_node();
        }
        Ok(())
    }
}

fn wire_region(
    node: &mut HitNode,
    action: UiAction<SurfaceEvent>,
    key: InteractKey,
    editable: bool,
) {
    fn listener<T: Clone + 'static>(
        action: &UiAction<SurfaceEvent>,
        key: &InteractKey,
        wrap: fn(T) -> SurfaceEvent,
    ) -> Listener<T> {
        let action = action.clone();
        let key = key.clone();
        Box::new(move |ev, control, w, cx| {
            let _ = action.surface_input(&wrap(ev.clone()), &key, control, w, cx);
        })
    }

    node.on_mouse_down = Some(listener(&action, &key, SurfaceEvent::PointerDown));
    node.on_mouse_move = Some(listener(&action, &key, SurfaceEvent::PointerMove));
    node.on_mouse_up = Some(listener(&action, &key, SurfaceEvent::PointerUp));
    node.on_click = Some(listener(&action, &key, SurfaceEvent::Click));
    node.on_scroll = Some(listener(&action, &key, SurfaceEvent::Scroll));
    if node.focus_id.is_some() {
        node.on_key_down = Some(listener(&action, &key, SurfaceEvent::KeyDown));
        node.meta.up = Some(listener(&action, &key, SurfaceEvent::KeyUp));
        node.on_text_input = Some(listener(&action, &key, SurfaceEvent::TextInput));
    }
    if editable {
        node.on_ime = Some(listener(&action, &key, SurfaceEvent::Ime));
    }
    node.meta.editable = editable;
    node.meta.action = Some(Box::new(move |ev, w, cx| {
        action
            .surface_input(
                &SurfaceEvent::Accessibility(ev.clone()),
                &key,
                &mut EventControl::default(),
                w,
                cx,
            )
            .is_ok()
    }));
}
