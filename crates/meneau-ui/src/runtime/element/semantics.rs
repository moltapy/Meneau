use super::*;

#[derive(Hash, PartialEq, Eq)]
struct Identity {
    surface: Option<(InteractKey, TypeId)>,
    parent: u64,
    key: Option<InteractKey>,
    model: Option<SlotId>,
    focus: Option<FocusId>,
    role: AccessibilityRole,
    site: Option<&'static std::panic::Location<'static>>,
    context: Option<String>,
}

#[derive(Default)]
pub(super) struct IdentityMap {
    #[cfg(feature = "semantic-driver")]
    keyed_hits: HashMap<u64, usize>,
    previous: HashMap<Identity, Vec<u64>>,
    current: HashMap<Identity, Vec<u64>>,
    next: u64,
    auto_focus: HashMap<u64, FocusId>,
    previous_focus: HashMap<u64, FocusId>,
}
impl IdentityMap {
    pub(super) fn clear(&mut self) {
        #[cfg(feature = "semantic-driver")]
        self.keyed_hits.clear();
        self.previous.clear();
        self.current.clear();
        self.auto_focus.clear();
        self.previous_focus.clear();
    }
    pub(super) fn begin(&mut self) {
        #[cfg(feature = "semantic-driver")]
        self.keyed_hits.clear();
        self.previous_focus = std::mem::take(&mut self.auto_focus);
        self.previous = std::mem::take(&mut self.current);
        for ids in self.previous.values_mut() {
            ids.reverse();
        }
    }
    fn resolve(&mut self, key: Identity) -> u64 {
        let generation = self
            .previous
            .get_mut(&key)
            .and_then(Vec::pop)
            .unwrap_or_else(|| {
                self.next += 1;
                self.next
            });
        self.current.entry(key).or_default().push(generation);
        generation
    }
}

struct Scope {
    generation: u64,
    root: FocusId,
    initial: Option<FocusId>,
    restore: Option<FocusId>,
}

/// Active layers are reconciled after deferred overlays have registered.
#[derive(Default)]
pub(super) struct FocusScopeStack(Vec<Scope>);
impl FocusScopeStack {
    pub(super) fn top(&self) -> Option<u64> {
        self.0.last().map(|s| s.generation)
    }
    pub(super) fn root(&self) -> Option<FocusId> {
        self.0.last().map(|s| s.root)
    }
}

impl WindowContext {
    pub(super) fn in_scope(&self, n: &HitNode) -> bool {
        n.meta.scope == self.scopes.top()
    }

    pub(super) fn prepare_node(&mut self, node: &mut HitNode) {
        let parent = node.parent.and_then(|i| self.hit_nodes.get(i));
        let m = &mut node.meta;
        m.clips.clone_from(&self.rounded);
        let has_click = node.on_click.is_some() && !m.click_barrier_only;
        if m.semantic.role == AccessibilityRole::Generic && has_click {
            m.semantic.role = AccessibilityRole::Button;
        }
        m.generation = self.identities.resolve(Identity {
            surface: m.surface.clone(),
            parent: parent.map_or(0, |p| p.meta.generation),
            site: if m.key.is_none() && node.focus_id.is_none() {
                m.site
            } else {
                None
            },
            key: m.key.clone(),
            model: m.model,
            focus: node.focus_id,
            role: m.semantic.role,
            context: node.key_context.clone(),
        });
        if m.semantic.modal {
            m.scope = Some(m.generation);
            if node.focus_id.is_none() {
                node.focus_id = Some(
                    self.scopes
                        .0
                        .iter()
                        .find(|s| s.generation == m.generation)
                        .map(|s| s.root)
                        .unwrap_or_default(),
                );
            }
        } else {
            m.scope = parent.and_then(|p| p.meta.scope);
            if let Some(p) = parent {
                m.semantic.hidden |= p.meta.semantic.hidden;
                m.semantic.disabled |= p.meta.semantic.disabled;
            }
        }
        m.declared_focus = node.focus_id;
        if m.semantic.disabled {
            node.focus_id = None;
        } else if node.focus_id.is_none() && m.tab_stop && has_click {
            let id = self
                .identities
                .previous_focus
                .remove(&m.generation)
                .unwrap_or_default();
            self.identities.auto_focus.insert(m.generation, id);
            node.focus_id = Some(id);
        }
    }

    pub(crate) fn request_action_focus(
        &mut self,
        owner: super::SlotId,
        id: FocusId,
    ) -> Result<(), crate::runtime::ActionError> {
        if self.valid_focus(id) {
            self.focus(id);
            self.pending_focus = None;
            return Ok(());
        } else if self
            .hit_nodes
            .iter()
            .any(|n| n.focus_id == Some(id) || n.meta.declared_focus == Some(id))
        {
            return Err(crate::runtime::ActionError::InvalidFocusOwner);
        }
        self.pending_focus = Some((owner, id));
        Ok(())
    }

    pub(super) fn resolve_scopes(&mut self, cx: &mut AppContext) {
        let layers: Vec<_> = self
            .hit_nodes
            .iter()
            .filter(|n| n.meta.semantic.modal)
            .filter_map(|n| Some((n.meta.generation, n.focus_id?, n.meta.restore_focus)))
            .collect();
        let common = layers
            .iter()
            .zip(&self.scopes.0)
            .take_while(|((id, _, _), s)| *id == s.generation)
            .count();
        let before = self.focused;
        for (scope, &(_, root, restore)) in self.scopes.0.iter_mut().zip(&layers).take(common) {
            scope.root = root;
            scope.restore = restore.or(scope.initial);
        }
        let popped = self.scopes.0.len() > common;
        while self.scopes.0.len() > common {
            self.focused = self.scopes.0.pop().and_then(|s| s.restore);
        }
        for &(generation, root, restore_override) in &layers[common..] {
            self.scopes.0.push(Scope {
                generation,
                root,
                initial: self.focused,
                restore: restore_override.or(self.focused),
            });
            self.focused = self
                .hit_nodes
                .iter()
                .filter(|n| self.in_scope(n) && !n.meta.semantic.modal)
                .find_map(|n| n.focus_id)
                .or(Some(root));
        }
        self.focus_order = self
            .hit_nodes
            .iter()
            .filter(|n| self.in_scope(n) && !n.meta.semantic.modal)
            .filter_map(|n| n.focus_id)
            .collect();
        if let Some(root) = self.scopes.root()
            && self.focus_order.is_empty()
        {
            self.focus_order.push(root);
        }
        if self
            .focused
            .is_some_and(|id| !self.focus_order.contains(&id) && Some(id) != self.scopes.root())
            || (self.focused.is_none() && (popped || self.scopes.top().is_some()))
        {
            self.focused = self.focus_order.first().copied();
        }
        if let Some((owner, id)) = self.pending_focus.take() {
            if self.valid_focus(id) {
                self.focused = Some(id);
            } else {
                self.last_action_error =
                    Some((owner, crate::runtime::ActionError::InvalidFocusOwner));
            }
        }
        if before != self.focused {
            self.palette_preedit = None;
            self.sequence.clear();
            self.invalidate_interaction(cx);
        }
    }

    /// Registers a non-interactive label from a custom element's prepaint.
    pub fn semantic_label(&mut self, bounds: Rect, label: &str) {
        self.keyed_label(bounds, label, None);
    }

    pub(crate) fn keyed_label(&mut self, bounds: Rect, label: &str, key: Option<InteractKey>) {
        let meta = NodeMeta {
            key,
            semantic: Accessibility::new(AccessibilityRole::Label).label(label),
            passive: true,
            ..Default::default()
        };
        self.push_hit_node(HitNode {
            meta,
            parent: self.hit_parent(),
            bounds,
            clip: self.current_clip(),
            ..Default::default()
        });
        self.pop_hit_node();
    }

    pub(super) fn build_semantics(&mut self) {
        let mut root = semantic_node(
            ElementId::ROOT,
            Rect::new(0., 0., self.viewport.width, self.viewport.height),
            &Accessibility::new(AccessibilityRole::Window),
        );
        let mut focus = root.id;
        // Assemble leaves first so a parent can derive its name from its label.
        let mut children: HashMap<usize, Vec<A11yNode>> = HashMap::new();
        for (i, n) in self.hit_nodes.iter().enumerate().rev() {
            if !self.in_scope(n) || n.meta.semantic.hidden {
                continue;
            }
            let rect = n
                .meta
                .clips
                .iter()
                .fold(n.bounds.intersect(n.clip), |rect, clip| {
                    clip.visible_bounds(rect)
                });
            let mut descendants = children.remove(&i).unwrap_or_default();
            let dest = if let Some(parent) = n.parent.filter(|&p| {
                self.hit_nodes
                    .get(p)
                    .is_some_and(|node| self.in_scope(node))
            }) {
                children.entry(parent).or_default()
            } else {
                &mut root.children
            };
            if rect.is_empty() {
                dest.append(&mut descendants);
                continue;
            }
            descendants.reverse();
            let mut node = semantic_node(
                ElementId::from_raw(n.meta.generation),
                rect,
                &n.meta.semantic,
            );
            node.children = descendants;
            // The hit generation is a collision-free window-local key. Resolve
            // authored strings against the live hit, never by unchecked hash.
            node.key = n
                .meta
                .key
                .as_ref()
                .map(|_| meneau_core::ElementKey::new(n.meta.generation));
            #[cfg(feature = "semantic-driver")]
            if node.key.is_some() {
                self.identities.keyed_hits.insert(n.meta.generation, i);
            }
            node.focusable = n.focus_id.is_some();
            node.focused = node.focusable && n.focus_id == self.focused;
            node.clickable = n.on_click.is_some()
                && !n.meta.click_barrier_only
                && !node.disabled
                && !matches!(
                    node.role,
                    AccessibilityRole::Group | AccessibilityRole::Dialog
                );
            node.editable = n.meta.editable && !n.meta.value_is_excerpt && !node.disabled;
            if node.focused {
                focus = node.id;
            }
            if node.label.is_none()
                && matches!(
                    node.role,
                    AccessibilityRole::Button
                        | AccessibilityRole::CheckBox
                        | AccessibilityRole::Tab
                        | AccessibilityRole::ListItem
                        | AccessibilityRole::Link
                )
            {
                node.label = node
                    .children
                    .iter()
                    .flat_map(A11yNode::iter)
                    .find(|n| n.role == AccessibilityRole::Label)
                    .and_then(|n| n.label.clone());
            }
            dest.push(node);
        }
        root.children.reverse();
        root.focused = focus == root.id;
        self.tree = Some(A11yTree { root, focus });
    }
    /// Latest semantic snapshot. Its IDs are also live dispatch capabilities.
    pub fn accessibility(&self) -> Option<&A11yTree> {
        self.tree.as_ref()
    }

    /// Resolve a semantic node ID to its authored key for this window.
    #[cfg(feature = "semantic-driver")]
    pub fn semantic_key(&self, id: ElementId) -> Option<&str> {
        self.hit_nodes
            .get(*self.identities.keyed_hits.get(&id.get())?)
            .filter(|n| n.meta.generation == id.get() && self.in_scope(n))?
            .meta
            .key
            .as_ref()
            .map(InteractKey::as_str)
    }

    #[cfg(feature = "semantic-driver")]
    pub(crate) fn semantic_target(
        &self,
        generation: u64,
        point: Point,
        action: &crate::runtime::SemanticAction,
    ) -> Result<Option<FocusId>, crate::runtime::DriveError> {
        use crate::runtime::{DriveError::*, SemanticAction::*};
        let index = self
            .hit_nodes
            .iter()
            .position(|n| n.meta.generation == generation && self.in_scope(n))
            .ok_or(StaleNode)?;
        let node = self.hit_nodes.get(index).ok_or(StaleNode)?;
        let chain = self.hit_chain_at(point);
        let Some(position) = chain.iter().position(|&i| i == index) else {
            return Err(NotActionable);
        };
        if self.has_pointer_capture()
            || chain.iter().any(|&i| {
                self.hit_nodes
                    .get(i)
                    .is_none_or(|n| n.meta.semantic.disabled || n.meta.semantic.hidden)
            })
        {
            return Err(NotActionable);
        }
        let actionable = |n: &HitNode| match action {
            Click(_) => {
                !n.meta.click_barrier_only
                    && (n.on_click.is_some()
                        || n.on_mouse_down.is_some()
                        || n.on_mouse_up.is_some())
            }
            Scroll { .. } => n.on_scroll.is_some(),
            TypeIme { .. } => n.on_ime.is_some() && n.focus_id.is_some() && n.meta.editable,
            KeyChord(_) => false,
        };
        let intercepts = |n: &HitNode| match action {
            Click(_) => {
                n.on_click.is_some() || n.on_mouse_down.is_some() || n.on_mouse_up.is_some()
            }
            Scroll { .. } => n.on_scroll.is_some(),
            TypeIme { .. } => n.on_ime.is_some() && n.focus_id.is_some() && n.meta.editable,
            KeyChord(_) => false,
        };
        if !actionable(node)
            || chain[position + 1..]
                .iter()
                .any(|&i| self.hit_nodes.get(i).is_some_and(intercepts))
        {
            return Err(NotActionable);
        }
        Ok(node.focus_id)
    }

    /// Routes only to visible nodes of the current generation and scope.
    pub fn accessibility_action(&mut self, request: A11yAction, cx: &mut AppContext) -> bool {
        self.dispatch_boundary(cx, |w, cx| w.accessibility_action_inner(request, cx))
    }
    fn accessibility_action_inner(&mut self, request: A11yAction, cx: &mut AppContext) -> bool {
        let Some(node) = self
            .tree
            .as_ref()
            .and_then(|t| t.find(request.target))
            .filter(|n| !n.disabled)
        else {
            return false;
        };
        let Some(idx) = self.hit_nodes.iter().position(|n| {
            self.in_scope(n)
                && !n.meta.semantic.disabled
                && n.meta.generation == request.target.get()
        }) else {
            return false;
        };
        let handled = match &request.kind {
            A11yActionKind::Focus if node.focusable => {
                let focus_id = self.hit_nodes.get(idx).and_then(|n| n.focus_id);
                self.change_focus(focus_id);
                true
            }
            A11yActionKind::Click if node.clickable => {
                let r = node.rect;
                let listener_bounds = self.hit_nodes.get(idx).map_or(r, |n| n.bounds);
                let ev = ClickEvent::new(
                    Point::new(r.x + r.width * 0.5, r.y + r.height * 0.5),
                    PointerButton::Left,
                    ClickCount::SINGLE,
                    Modifiers::NONE,
                )
                .with_bounds(listener_bounds);
                let Some(f) = self.hit_nodes.get_mut(idx).and_then(|n| n.on_click.take()) else {
                    return false;
                };
                self.with_node_handler(
                    idx,
                    f,
                    |n, h| n.on_click = Some(h),
                    |h, w| h(&ev, &mut EventControl::default(), w, cx),
                );
                true
            }
            A11yActionKind::SetValue(_)
                if !(node.editable
                    || node.value_range.is_some()
                        && node.role != AccessibilityRole::ProgressIndicator) =>
            {
                false
            }
            kind => {
                let Some(f) = self
                    .hit_nodes
                    .get_mut(idx)
                    .and_then(|n| n.meta.action.take())
                else {
                    return false;
                };
                self.with_node_handler(
                    idx,
                    f,
                    |n, h| n.meta.action = Some(h),
                    |h, w| h(kind, w, cx),
                )
            }
        };

        if handled {
            self.invalidate_interaction(cx);
        }
        handled
    }
}

fn semantic_node(id: ElementId, rect: Rect, s: &Accessibility) -> A11yNode {
    let mut node = A11yNode::new(id, s.role, rect);
    node.label = s.label.clone();
    node.value = s.value.clone();
    node.numeric_value = s.numeric_value;
    node.description = s.description.clone();
    node.value_range = s.value_range;
    node.disabled = s.disabled;
    node.selected = s.selected;
    node.checked = s.checked;
    node.expanded = s.expanded;
    node.scroll = s.scroll;
    node.live = s.live;
    node.modal = s.modal;
    node
}
