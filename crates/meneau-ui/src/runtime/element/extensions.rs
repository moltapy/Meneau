//! Per-window state shared by read-only views and extension prepaint.
use super::*;
use crate::runtime::{
    Entity, EventEmitter, HitRegion, Subscription, Surface, SurfaceError, SurfaceEvent, UiAction,
    WindowScope, bounds,
};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// Globally unique generations also distinguish the same entity in two windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ViewMountId {
    pub(crate) owner: SlotId,
    generation: u64,
}

type ResourceKey = (ViewMountId, InteractKey, TypeId);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ModelBindingKey {
    mount: ViewMountId,
    key: Option<InteractKey>,
    model: SlotId,
    event_type: TypeId,
}

struct ModelBindingSlot {
    alive: Rc<Cell<bool>>,
    action: Rc<RefCell<Box<dyn Any>>>,
    previous_action: Option<Box<dyn Any>>,
    _subscription: Subscription,
}

impl Drop for ModelBindingSlot {
    fn drop(&mut self) {
        self.alive.set(false);
    }
}

type StagedModelEvent = Box<
    dyn FnOnce(
        &HashMap<ModelBindingKey, ModelBindingSlot>,
        &HashSet<ViewMountId>,
        Option<WindowScope>,
        &mut AppContext,
    ),
>;

#[derive(Default)]
pub(super) struct ExtensionFrameState {
    pub(super) owner: Option<ViewMountId>,
    window_scope: Rc<Cell<Option<WindowScope>>>,
    in_frame: Rc<Cell<bool>>,
    live_mounts: Rc<RefCell<HashSet<ViewMountId>>>,
    staged_model_events: Rc<RefCell<Vec<StagedModelEvent>>>,
    occurrences: HashMap<SlotId, usize>,
    mounted: HashMap<(SlotId, usize), ViewMountId>,
    pending: HashMap<(SlotId, usize), ViewMountId>,
    leases: HashMap<ViewMountId, crate::runtime::store::MountLease>,
    observations: bounds::Observations,
    pub(super) transitions: crate::runtime::animation::TransitionRegistry,
    model_bindings: HashMap<ModelBindingKey, ModelBindingSlot>,
    visible_model_bindings: HashSet<ModelBindingKey>,
    added_model_bindings: HashSet<ModelBindingKey>,
    states: HashMap<ResourceKey, Box<dyn Any>>,
    visible: HashSet<ResourceKey>,
    added: HashSet<ResourceKey>,
    errors: Vec<(InteractKey, SurfaceError)>,
}

impl ExtensionFrameState {
    pub(super) fn set_window_scope(&mut self, scope: Option<WindowScope>) {
        self.window_scope.set(scope);
    }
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
        ext.live_mounts.borrow_mut().insert(mount);
        mount
    }

    pub(super) fn register_pending_mounts(&self, cx: &AppContext) {
        for &mount in self.extensions.pending.values() {
            cx.register_mount(mount);
        }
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
        self.extensions.in_frame.set(true);
        self.extensions.staged_model_events.borrow_mut().clear();
        self.extensions.live_mounts.borrow_mut().clear();
        self.extensions.occurrences.clear();
        self.extensions.errors.clear();
        self.extensions.transitions.begin_frame();
        self.extensions.visible_model_bindings.clear();
        self.extensions.added_model_bindings.clear();
    }

    pub(super) fn commit_extension_frame(
        &mut self,
        token: crate::runtime::change_set::FrameToken,
        cx: &mut AppContext,
    ) {
        self.sync_window_env(cx);
        let win_scope = self.task_scope();
        let win_scope_raw = self.extensions.window_scope.get();
        let ext = &mut self.extensions;
        ext.in_frame.set(false);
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
        let mut live = HashSet::with_capacity(ext.mounted.len());
        for id in ext.mounted.values() {
            cx.register_mount(*id);
            ext.leases.entry(*id).or_insert_with(|| cx.mount_lease(*id));
            live.insert(*id);
        }
        *ext.live_mounts.borrow_mut() = live.clone();
        ext.states.retain(|k, _| ext.visible.contains(k));
        ext.visible.clear();
        ext.added.clear();
        ext.model_bindings.retain(|k, slot| {
            let keep = ext.visible_model_bindings.contains(k) && ext.leases.contains_key(&k.mount);
            if keep {
                slot.previous_action = None;
            }
            keep
        });
        ext.visible_model_bindings.clear();
        ext.added_model_bindings.clear();
        ext.transitions.stage_for_receipt(token, win_scope);
        let staged_events = std::mem::take(&mut *ext.staged_model_events.borrow_mut());
        if !staged_events.is_empty() {
            let bindings_ref = &self.extensions.model_bindings;
            cx.action_batch(|cx| {
                for deliver in staged_events {
                    deliver(bindings_ref, &live, win_scope_raw, cx);
                }
            });
        }
        bounds::commit(self, cx);
    }

    pub(super) fn discard_extension_frame(&mut self, cx: &mut AppContext) {
        let ext = &mut self.extensions;
        ext.in_frame.set(false);
        ext.staged_model_events.borrow_mut().clear();
        ext.owner = None;
        for (slot, id) in ext.pending.drain() {
            if !ext.mounted.contains_key(&slot) {
                cx.unmount_view(id);
            }
        }
        let mut restored = HashSet::with_capacity(ext.mounted.len());
        for id in ext.mounted.values() {
            cx.register_mount(*id);
            restored.insert(*id);
        }
        *ext.live_mounts.borrow_mut() = restored;
        for key in ext.added.drain() {
            ext.states.remove(&key);
        }
        ext.visible.clear();
        for key in ext.added_model_bindings.drain() {
            ext.model_bindings.remove(&key);
        }
        for slot in ext.model_bindings.values_mut() {
            if let Some(prev) = slot.previous_action.take() {
                *slot.action.borrow_mut() = prev;
            }
        }
        ext.visible_model_bindings.clear();
        ext.transitions.discard();
        ext.observations.discard();
    }

    pub(super) fn unmount_extensions(&mut self, cx: &mut AppContext) {
        let scope = self.extensions.window_scope.get();
        self.discard_extension_frame(cx);
        self.extensions.live_mounts.borrow_mut().clear();
        self.extensions.transitions.unmount(cx);
        self.extensions.model_bindings.clear();
        for (_, id) in self.extensions.mounted.drain() {
            cx.unmount_view(id);
        }
        self.extensions = Default::default();
        self.extensions.set_window_scope(scope);
    }

    pub(crate) fn transitions(&self) -> &crate::runtime::animation::TransitionRegistry {
        &self.extensions.transitions
    }

    pub(crate) fn transitions_mut(&mut self) -> &mut crate::runtime::animation::TransitionRegistry {
        &mut self.extensions.transitions
    }

    /// Binds a mount-scoped typed model event listener deduplicated across frame rebuilds
    /// by `(action.mount, key, model.id(), TypeId::of::<E>())` and automatically pruned when
    /// the owning view mount leaves this window.
    pub fn bind_model_event<M: EventEmitter<E> + 'static, E: Clone + 'static>(
        &mut self,
        model: &Entity<M>,
        key: Option<InteractKey>,
        action: UiAction<E>,
        cx: &mut AppContext,
    ) {
        self.sync_window_env(cx);
        if action.mount.owner.app_id() != cx.app_id()
            || !cx.is_live(action.mount.owner)
            || !self.extensions.live_mounts.borrow().contains(&action.mount)
        {
            return;
        }
        cx.register_mount(action.mount);
        let binding_key = ModelBindingKey {
            mount: action.mount,
            key,
            model: model.id(),
            event_type: TypeId::of::<E>(),
        };
        self.extensions
            .visible_model_bindings
            .insert(binding_key.clone());
        if let Some(existing) = self.extensions.model_bindings.get_mut(&binding_key) {
            let prev = std::mem::replace(&mut *existing.action.borrow_mut(), Box::new(action));
            if existing.previous_action.is_none() {
                existing.previous_action = Some(prev);
            }
            return;
        }
        let alive = Rc::new(Cell::new(true));
        let action_cell: Rc<RefCell<Box<dyn Any>>> = Rc::new(RefCell::new(Box::new(action)));
        let alive_cb = alive.clone();
        let action_cb = action_cell.clone();
        let win_scope_cb = self.extensions.window_scope.clone();
        let live_mounts_cb = self.extensions.live_mounts.clone();
        let in_frame_cb = self.extensions.in_frame.clone();
        let staged_cb = self.extensions.staged_model_events.clone();
        let key_cb = binding_key.clone();
        let Some(sub) = cx.subscribe(model, move |ev: &E, app: &mut AppContext| {
            if !alive_cb.get() {
                return;
            }
            if in_frame_cb.get() {
                let key_for_stage = key_cb.clone();
                let ev_owned = ev.clone();
                staged_cb.borrow_mut().push(Box::new(
                    move |bindings, live_mounts, win_scope, app| {
                        let Some(slot) = bindings.get(&key_for_stage) else {
                            return;
                        };
                        if !slot.alive.get() {
                            return;
                        }
                        let cloned = slot.action.borrow().downcast_ref::<UiAction<E>>().cloned();
                        if let Some(act) = cloned {
                            if !live_mounts.contains(&act.mount) {
                                return;
                            }
                            let _ = act.invoke_scoped(&ev_owned, win_scope, app);
                        }
                    },
                ));
                return;
            }
            let cloned = action_cb.borrow().downcast_ref::<UiAction<E>>().cloned();
            if let Some(act) = cloned {
                if !live_mounts_cb.borrow().contains(&act.mount) {
                    return;
                }
                let _ = act.invoke_scoped(ev, win_scope_cb.get(), app);
            }
        }) else {
            return;
        };
        self.extensions
            .added_model_bindings
            .insert(binding_key.clone());
        self.extensions.model_bindings.insert(
            binding_key,
            ModelBindingSlot {
                alive,
                action: action_cell,
                previous_action: None,
                _subscription: sub,
            },
        );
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
