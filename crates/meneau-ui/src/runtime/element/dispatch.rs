//! Input, pointer, scroll, keyboard, IME, action, and hit-chain dispatch for [`WindowContext`].

use meneau_core::{
    A11yAction, A11yActionKind, AccessibilityRole, CursorIcon, ElementId, InputBatchId, InputEvent,
    InputKey, KeyState, Modifiers, Point, PointerEvent, Rect, ScrollDelta,
};

use crate::input::keymap::{KeyChord, KeyContextStack, KeySequenceResult};
use crate::runtime::store::AppContext;

use super::events::{
    ClickEvent, EventControl, ImeUpdate, KeyAction, KeyDownEvent, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ScrollEvent, TextInputEvent,
};
use super::interaction::PressTarget;
use super::keyboard::KeyUpEvent;
use super::{HitNode, WindowContext};

// Callbacks can rebuild the tree or replace a capture. Restore only to
// the original slot, both on normal return and on unwind.
struct Restore<'a, T, F: FnOnce(&mut WindowContext, T)> {
    window: &'a mut WindowContext,
    state: Option<(T, F)>,
}
impl<T, F: FnOnce(&mut WindowContext, T)> Drop for Restore<'_, T, F> {
    fn drop(&mut self) {
        if let Some((value, put)) = self.state.take() {
            put(self.window, value);
        }
    }
}

impl WindowContext {
    pub(super) fn with_restore<T, R>(
        &mut self,
        value: T,
        put: impl FnOnce(&mut Self, T),
        run: impl FnOnce(&mut Self, &mut T) -> R,
    ) -> R {
        let mut guard = Restore {
            window: self,
            state: None,
        };
        let (value, _) = guard.state.insert((value, put));
        run(guard.window, value)
    }
    pub(super) fn with_node_handler<T, R>(
        &mut self,
        idx: usize,
        handler: T,
        put: impl FnOnce(&mut HitNode, T),
        run: impl FnOnce(&mut T, &mut Self) -> R,
    ) -> R {
        let generation = self.hit_tree_generation;
        self.with_restore(
            handler,
            |w, h| {
                if w.hit_tree_generation == generation
                    && let Some(node) = w.hit_nodes.get_mut(idx)
                {
                    put(node, h);
                }
            },
            |w, h| run(h, w),
        )
    }
    pub(super) fn dispatch_boundary(
        &mut self,
        cx: &mut AppContext,
        run: impl FnOnce(&mut Self, &mut AppContext) -> bool,
    ) -> bool {
        if self.dispatching {
            return run(self, cx);
        }
        self.dispatching = true;
        self.with_restore(
            (),
            |w, ()| w.dispatching = false,
            |w, _| {
                let handled = run(w, cx);
                loop {
                    w.flush_cancelled_surface(cx);
                    w.flush_capture(cx);
                    cx.flush_effects();
                    if w.cancelled_surface.is_none() && !w.capture.has_pending() {
                        break;
                    }
                }
                handled
            },
        )
    }

    /// Returns the last known keyboard modifier state for this window.
    pub const fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    /// Dispatches a logical-pixel [`InputEvent`] through capture/bubble hit
    /// testing and focus-chain [`KeyAction`] routing.
    ///
    /// Returns `true` if any listener handled the event or updated state.
    pub fn dispatch_input(&mut self, event: InputEvent, cx: &mut AppContext) -> bool {
        self.dispatch_part(None, event, cx)
    }
    /// Dispatches a native key or its associated direct text.
    pub fn dispatch_input_batch(
        &mut self,
        batch: InputBatchId,
        event: InputEvent,
        cx: &mut AppContext,
    ) -> bool {
        self.dispatch_part(Some(batch), event, cx)
    }
    pub(super) fn dispatch_part(
        &mut self,
        batch: Option<InputBatchId>,
        event: InputEvent,
        cx: &mut AppContext,
    ) -> bool {
        self.dispatch_boundary(cx, |w, cx| w.dispatch_part_inner(batch, event, cx))
    }
    fn dispatch_part_inner(
        &mut self,
        batch: Option<InputBatchId>,
        event: InputEvent,
        cx: &mut AppContext,
    ) -> bool {
        match event {
            InputEvent::Pointer(pointer) => self.dispatch_pointer(pointer, cx),
            InputEvent::Scroll(delta) => self.dispatch_scroll(delta, cx),
            InputEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers;
                false
            }
            InputEvent::Key {
                key,
                state: KeyState::Pressed,
                modifiers,
                repeat,
            } => {
                self.modifiers = modifiers;
                let (handled, prevented) = self.dispatch_key_down(
                    KeyDownEvent {
                        key,
                        modifiers,
                        repeat,
                    },
                    cx,
                );
                self.suppressed = batch.filter(|_| prevented);
                handled
            }
            InputEvent::Key {
                key,
                state: KeyState::Released,
                modifiers,
                ..
            } => {
                self.modifiers = modifiers;
                self.bubble_up(KeyUpEvent { key, modifiers }, cx)
            }
            InputEvent::Text(text) => {
                if batch.is_some() && batch == self.suppressed {
                    self.suppressed = None;
                    true
                } else {
                    self.dispatch_text_input(text, cx)
                }
            }
            InputEvent::FileDrop(ev) => self.file_drop(ev, cx),
            _ => false,
        }
    }

    pub(super) fn active_ime_generation(&self) -> Option<u64> {
        self.focused
            .and_then(|id| {
                self.hit_nodes
                    .iter()
                    .find(|n| n.focus_id == Some(id) && self.in_scope(n))
            })
            .map(|n| n.meta.generation)
    }

    // Programmatic focus changes do not borrow the application. Cancel a
    // surface or editor preedit at the next dispatch boundary, before any new commit.
    pub(super) fn flush_cancelled_surface(&mut self, cx: &mut AppContext) {
        let Some(generation) = self.cancelled_surface.take() else {
            return;
        };
        if let Some(i) = self
            .hit_nodes
            .iter()
            .position(|n| n.meta.generation == generation && n.on_ime.is_some())
            && let Some(handler) = self.hit_nodes.get_mut(i).and_then(|n| n.on_ime.take())
        {
            self.with_node_handler(
                i,
                handler,
                |n, h| n.on_ime = Some(h),
                |h, w| h(&ImeUpdate::Disabled, &mut EventControl::default(), w, cx),
            );
        }
    }

    /// Dispatches an IME composition update along the focused ancestor chain.
    ///
    /// Returns `true` if any listener handled the update.
    pub fn dispatch_ime(&mut self, update: ImeUpdate, cx: &mut AppContext) -> bool {
        self.dispatch_boundary(cx, |w, cx| w.dispatch_ime_inner(update, cx))
    }
    fn dispatch_ime_inner(&mut self, update: ImeUpdate, cx: &mut AppContext) -> bool {
        // A focus ID may be reused by a replacement editor. Bind each preedit
        // to the actual hit generation, including across a frame rebuild.
        self.flush_cancelled_surface(cx);
        let owner = self.active_ime_generation();
        match &update {
            ImeUpdate::Commit(text) => {
                if self.composition_owner == Some(0) {
                    // Keep the cancelled sentinel active across empty cancel-flush
                    // commits (`Commit("")`) so a late non-empty commit arriving
                    // right afterwards is still rejected.
                    if !text.is_empty() {
                        self.composition_owner = None;
                    }
                    return false;
                }
                if let Some(old) = self.composition_owner.take()
                    && Some(old) != owner
                {
                    return false;
                }
            }
            ImeUpdate::Preedit { text, .. } if !text.is_empty() => {
                self.composition_owner = Some(owner.unwrap_or(0));
            }
            ImeUpdate::Enabled => self.composition_owner = None,
            ImeUpdate::Disabled if self.composition_owner.is_some() => {
                // Zero is reserved, so a delayed commit after cancellation
                // cannot be delivered even if the same client regains focus.
                self.composition_owner = Some(0);
            }
            _ => {}
        }
        if let Some(client) = self.focused.and_then(|id| self.clients.get_mut(&id)) {
            if !client.allowed {
                return false;
            }
            client.composing = matches!(&update,ImeUpdate::Preedit{text,..} if !text.is_empty());
        }
        if matches!(update, ImeUpdate::Preedit { .. }) {
            self.sequence.clear();
        }
        let path = self.focused_chain();
        if path.is_empty() {
            return false;
        }
        let mut control = EventControl::default();
        let mut handled = false;
        let generation = self.hit_tree_generation;
        for &idx in path.iter().rev() {
            if self.hit_tree_generation != generation {
                break;
            }
            if self.is_disabled_node(idx) {
                continue;
            }
            if let Some(handler) = self.hit_nodes.get_mut(idx).and_then(|n| n.on_ime.take()) {
                handled = true;
                self.with_node_handler(
                    idx,
                    handler,
                    |node, handler| {
                        node.on_ime = Some(handler);
                    },
                    |handler, w| handler(&update, &mut control, w, cx),
                );
                if self.hit_tree_generation != generation {
                    break;
                }
                if control.is_stopped() {
                    break;
                }
            }
        }

        handled
    }

    pub(super) fn dispatch_text_input(&mut self, text: String, cx: &mut AppContext) -> bool {
        if text.is_empty() {
            return false;
        }
        let path = self.focused_chain();
        if path.is_empty() {
            return false;
        }
        let ev = TextInputEvent { text };
        let mut control = EventControl::default();
        let mut handled = false;
        let generation = self.hit_tree_generation;
        for &idx in path.iter().rev() {
            if self.hit_tree_generation != generation {
                break;
            }
            if self.is_disabled_node(idx) {
                continue;
            }
            if let Some(handler) = self
                .hit_nodes
                .get_mut(idx)
                .and_then(|n| n.on_text_input.take())
            {
                handled = true;
                self.with_node_handler(
                    idx,
                    handler,
                    |node, handler| {
                        node.on_text_input = Some(handler);
                    },
                    |handler, w| handler(&ev, &mut control, w, cx),
                );
                if self.hit_tree_generation != generation {
                    break;
                }
                if control.is_stopped() {
                    break;
                }
            }
        }

        handled
    }

    /// Dispatches a typed [`KeyAction`] directly along the focused ancestor chain
    /// (bubble from focused node up to root).
    pub fn dispatch_action(&mut self, action: &dyn KeyAction, cx: &mut AppContext) -> bool {
        self.dispatch_boundary(cx, |w, cx| w.dispatch_action_inner(action, cx))
    }
    fn dispatch_action_inner(&mut self, action: &dyn KeyAction, cx: &mut AppContext) -> bool {
        let path = self.focused_chain();
        if path.is_empty() {
            return false;
        }
        let action_type = (*action).type_id();
        let mut control = EventControl::default();
        let mut handled = false;
        let generation = self.hit_tree_generation;
        for &idx in path.iter().rev() {
            if self.hit_tree_generation != generation {
                break;
            }
            if self.is_disabled_node(idx) {
                continue;
            }
            let handler = self
                .hit_nodes
                .get_mut(idx)
                .and_then(|n| n.action_handlers.remove(&action_type));
            if let Some(handler) = handler {
                handled = true;
                self.with_node_handler(
                    idx,
                    handler,
                    |node, handler| {
                        node.action_handlers.insert(action_type, handler);
                    },
                    |handler, w| handler(action, &mut control, w, cx),
                );
                if self.hit_tree_generation != generation {
                    break;
                }
                if control.is_stopped() {
                    break;
                }
            }
        }

        handled
    }

    pub(super) fn dispatch_pointer(&mut self, event: PointerEvent, cx: &mut AppContext) -> bool {
        let pointer_id = event.pointer_id();
        match event {
            PointerEvent::Moved { position, .. } => {
                self.cursor_position = Some(position);
                let ev = MouseMoveEvent::new(position, self.modifiers);
                if self.capture_move(pointer_id, &ev, cx) {
                    return true;
                }
                let prev_hover = self.hovered_chain.clone();
                self.refresh_hover();
                let mut handled = prev_hover != self.hovered_chain;
                if handled {
                    self.invalidate_interaction(cx);
                }
                let path = self.hovered_chain.clone();
                let mut control = EventControl::default();
                let generation = self.hit_tree_generation;
                if !path.last().is_some_and(|&idx| self.is_disabled_node(idx)) {
                    for &idx in path.iter().rev() {
                        if self.hit_tree_generation != generation {
                            break;
                        }
                        if self.is_disabled_node(idx) {
                            continue;
                        }
                        let bounds = self.hit_nodes.get(idx).map_or(Rect::ZERO, |n| n.bounds);
                        if let Some(handler) = self
                            .hit_nodes
                            .get_mut(idx)
                            .and_then(|n| n.on_mouse_move.take())
                        {
                            handled = true;
                            let local_ev = ev.with_bounds(bounds);
                            self.with_node_handler(
                                idx,
                                handler,
                                |node, handler| {
                                    node.on_mouse_move = Some(handler);
                                },
                                |handler, w| handler(&local_ev, &mut control, w, cx),
                            );
                            if self.hit_tree_generation != generation {
                                break;
                            }
                            if control.is_stopped() {
                                break;
                            }
                        }
                    }
                }

                handled
            }
            PointerEvent::Left { .. } => {
                self.cursor_position = None;
                let changed = !self.hovered_chain.is_empty();
                self.hovered_chain.clear();
                self.cursor_icon = CursorIcon::Default;
                // Leaving the client area changes hover only. A captured
                // drag can cross the edge and return before its matching up.
                if changed {
                    self.invalidate_interaction(cx);
                }
                changed
            }
            PointerEvent::Pressed {
                position,
                button,
                click_count,
                ..
            } => {
                self.cursor_position = Some(position);
                self.refresh_hover();
                let path = self.hit_chain_at(position);
                self.overlay_presses.clear();
                if path.last().is_some_and(|&idx| self.is_disabled_node(idx)) {
                    self.pressed_target = None;
                    return false;
                }
                self.pressed_target = path.last().and_then(|&idx| {
                    self.hit_nodes
                        .get(idx)
                        .map(|n| PressTarget::of(n, pointer_id, button))
                });
                let ev = MouseDownEvent::new(position, button, click_count, self.modifiers);
                let mut control = EventControl::default();
                let mut handled = false;
                let generation = self.hit_tree_generation;

                // Capture phase (root -> target)
                for &idx in &path {
                    if self.hit_tree_generation != generation {
                        break;
                    }
                    if self.is_disabled_node(idx) {
                        continue;
                    }
                    let (node_gen, bounds) = self
                        .hit_nodes
                        .get(idx)
                        .map_or((None, Rect::ZERO), |n| (Some(n.meta.generation), n.bounds));
                    if let Some(handler) = self
                        .hit_nodes
                        .get_mut(idx)
                        .and_then(|n| n.on_mouse_down_capture.take())
                    {
                        handled = true;
                        let local_ev = ev.with_bounds(bounds);
                        let old = self
                            .capture
                            .source
                            .replace((pointer_id, Some(button), node_gen));
                        self.with_restore(
                            old,
                            |w, old| w.capture.source = old,
                            |w, _| {
                                w.with_node_handler(
                                    idx,
                                    handler,
                                    |node, h| node.on_mouse_down_capture = Some(h),
                                    |h, w| h(&local_ev, &mut control, w, cx),
                                )
                            },
                        );
                        if self.hit_tree_generation != generation {
                            break;
                        }
                        if control.is_stopped() {
                            break;
                        }
                    }
                }
                // Bubble phase (target -> root)
                if !control.is_stopped() && self.hit_tree_generation == generation {
                    for &idx in path.iter().rev() {
                        if self.hit_tree_generation != generation {
                            break;
                        }
                        if self.is_disabled_node(idx) {
                            continue;
                        }
                        let (node_gen, bounds) = self
                            .hit_nodes
                            .get(idx)
                            .map_or((None, Rect::ZERO), |n| (Some(n.meta.generation), n.bounds));
                        if let Some(handler) = self
                            .hit_nodes
                            .get_mut(idx)
                            .and_then(|n| n.on_mouse_down.take())
                        {
                            handled = true;
                            let local_ev = ev.with_bounds(bounds);
                            let old =
                                self.capture
                                    .source
                                    .replace((pointer_id, Some(button), node_gen));
                            self.with_restore(
                                old,
                                |w, old| w.capture.source = old,
                                |w, _| {
                                    w.with_node_handler(
                                        idx,
                                        handler,
                                        |node, h| node.on_mouse_down = Some(h),
                                        |h, w| h(&local_ev, &mut control, w, cx),
                                    )
                                },
                            );
                            if self.hit_tree_generation != generation {
                                break;
                            }
                            if control.is_stopped() {
                                break;
                            }
                        }
                    }
                }
                // Default focus transfer to nearest focusable hit ancestor
                if !control.is_default_prevented() && self.hit_tree_generation == generation {
                    let target_focus = path.iter().rev().find_map(|&idx| {
                        self.hit_nodes
                            .get(idx)
                            .filter(|n| !n.meta.semantic.disabled)
                            .and_then(|n| n.focus_id)
                    });
                    let target_focus = target_focus.or_else(|| self.scopes.root());
                    if self.focused != target_focus {
                        self.change_focus(target_focus);
                        self.invalidate_interaction(cx);
                        handled = true;
                    }
                }

                handled
            }
            PointerEvent::Released {
                position,
                button,
                click_count,
                ..
            } => {
                self.cursor_position = Some(position);
                let pressed = self
                    .pressed_target
                    .take_if(|p| p.pointer_id == pointer_id && p.button == button);
                let up_ev = MouseUpEvent::new(position, button, self.modifiers);
                if self.capture_up(pointer_id, &up_ev, cx) {
                    self.interactive_resizing = false;
                    self.refresh_hover();

                    return true;
                }
                let path = self.hit_chain_at(position);
                if path.last().is_some_and(|&idx| self.is_disabled_node(idx)) {
                    return false;
                }
                let mut control = EventControl::default();
                let mut handled = false;
                let generation = self.hit_tree_generation;
                for &idx in path.iter().rev() {
                    if self.hit_tree_generation != generation {
                        break;
                    }
                    if self.is_disabled_node(idx) {
                        continue;
                    }
                    let bounds = self.hit_nodes.get(idx).map_or(Rect::ZERO, |n| n.bounds);
                    if let Some(handler) = self
                        .hit_nodes
                        .get_mut(idx)
                        .and_then(|n| n.on_mouse_up.take())
                    {
                        handled = true;
                        let local_up = up_ev.with_bounds(bounds);
                        self.with_node_handler(
                            idx,
                            handler,
                            |node, handler| {
                                node.on_mouse_up = Some(handler);
                            },
                            |handler, w| handler(&local_up, &mut control, w, cx),
                        );
                        if self.hit_tree_generation != generation {
                            break;
                        }
                        if control.is_stopped() {
                            break;
                        }
                    }
                }
                if !control.is_stopped()
                    && self.hit_tree_generation == generation
                    && let Some(target) = pressed
                {
                    let ev = ClickEvent::new(position, button, click_count, self.modifiers);
                    // Resolve the press by identity: the hit tree was rebuilt
                    // since the press, so an index would name whatever moved into
                    // that slot. Walk the release chain from the target outward to
                    // the innermost node the press started on, then bubble from
                    // there through its current ancestors. No match means the press
                    // target is gone, and the release fires no click at all
                    // instead of clicking an element the press never touched.
                    let pressed_pos = path.iter().rposition(|&idx| {
                        self.hit_nodes
                            .get(idx)
                            .is_some_and(|n| !n.meta.semantic.disabled && target.matches(n))
                    });
                    if let Some(pos) = pressed_pos {
                        for &idx in path[..=pos].iter().rev() {
                            if self.hit_tree_generation != generation {
                                break;
                            }
                            if self.is_disabled_node(idx) {
                                continue;
                            }
                            let bounds = self.hit_nodes.get(idx).map_or(Rect::ZERO, |n| n.bounds);
                            if let Some(handler) =
                                self.hit_nodes.get_mut(idx).and_then(|n| n.on_click.take())
                            {
                                handled = true;
                                let local_click = ev.with_bounds(bounds);
                                self.with_node_handler(
                                    idx,
                                    handler,
                                    |node, handler| {
                                        node.on_click = Some(handler);
                                    },
                                    |handler, w| handler(&local_click, &mut control, w, cx),
                                );
                                if self.hit_tree_generation != generation {
                                    break;
                                }
                                if control.is_stopped() {
                                    break;
                                }
                            }
                        }
                    }
                }

                handled
            }
            PointerEvent::Cancelled { .. } => self.cancel_contact(pointer_id),
            _ => false,
        }
    }

    pub(super) fn dispatch_scroll(&mut self, delta: ScrollDelta, cx: &mut AppContext) -> bool {
        let Some(position) = self.cursor_position else {
            return false;
        };
        let path = self.hit_chain_at(position);
        let ev = ScrollEvent::new(position, delta, self.modifiers);
        let mut control = EventControl::default();
        // Only ancestor widgets still ahead on the bubble route have a
        // scroll default. User listeners continue to receive prevented events.
        let mut defaults = path
            .iter()
            .filter(|&&idx| self.hit_nodes[idx].meta.scroll_default)
            .count();
        let mut handled = false;
        let generation = self.hit_tree_generation;
        for &idx in path.iter().rev() {
            if self.hit_tree_generation != generation {
                break;
            }
            if self.hit_nodes[idx].meta.scroll_default {
                defaults -= 1;
            }
            control.scroll_pending = defaults > 0;
            if self.is_disabled_node(idx) {
                continue;
            }
            let bounds = self.hit_nodes.get(idx).map_or(Rect::ZERO, |n| n.bounds);
            if let Some(handler) = self.hit_nodes.get_mut(idx).and_then(|n| n.on_scroll.take()) {
                handled = true;
                let local_ev = ev.with_bounds(bounds);
                self.with_node_handler(
                    idx,
                    handler,
                    |node, handler| {
                        node.on_scroll = Some(handler);
                    },
                    |handler, w| handler(&local_ev, &mut control, w, cx),
                );
                if self.hit_tree_generation != generation {
                    break;
                }
                if control.is_stopped() {
                    break;
                }
            }
        }

        handled
    }

    pub(crate) fn key_default_pending(&self, ev: &KeyDownEvent) -> bool {
        // Focused editors can still suppress an associated text/IME delivery
        // after shortcut resolution, including for Escape.
        self.ime_allowed()
            || (ev.key == InputKey::Tab
                && !ev.modifiers.control
                && !ev.modifiers.alt
                && !ev.modifiers.meta)
            || (matches!(ev.key, InputKey::Space | InputKey::Enter)
                && ev.modifiers == Modifiers::NONE
                && self.focused_chain().last().is_some_and(|&idx| {
                    self.hit_nodes.get(idx).is_some_and(|n| {
                        !n.meta.semantic.disabled
                            && n.meta.tab_stop
                            && self.focused.is_some()
                            && self.focused == n.focus_id
                            && !(ev.key == InputKey::Space
                                && is_text_input_role(n.meta.semantic.role))
                    })
                }))
    }
    pub(super) fn dispatch_key_down(
        &mut self,
        ev: KeyDownEvent,
        cx: &mut AppContext,
    ) -> (bool, bool) {
        let path = self.focused_chain();
        let mut control = EventControl::default();
        let mut handled = false;
        let generation = self.hit_tree_generation;

        // 1. Capture key listeners (root -> focused)
        for &idx in &path {
            if self.hit_tree_generation != generation {
                return (handled, control.is_default_prevented());
            }
            if self.is_disabled_node(idx) {
                continue;
            }
            if let Some(handler) = self
                .hit_nodes
                .get_mut(idx)
                .and_then(|n| n.on_key_down_capture.take())
            {
                handled = true;
                self.with_node_handler(
                    idx,
                    handler,
                    |node, h| node.on_key_down_capture = Some(h),
                    |h, w| h(&ev, &mut control, w, cx),
                );
                if self.hit_tree_generation != generation {
                    return (true, control.is_default_prevented());
                }
                if control.is_stopped() {
                    return (true, control.is_default_prevented());
                }
            }
        }

        // 2. Match keybindings against collected focus-chain `key_context`s
        let chord = KeyChord::new(ev.key, ev.modifiers);
        let mut contexts = KeyContextStack::new();
        for &idx in &path {
            if let Some(ctx) = self
                .hit_nodes
                .get(idx)
                .filter(|n| !n.meta.semantic.disabled)
                .and_then(|n| n.key_context.as_deref())
            {
                contexts.push(ctx);
            }
        }
        if self.sequence_focus != self.focused {
            self.sequence.clear();
            self.sequence_focus = self.focused;
        }
        let composing = self.ime_client().is_some_and(|c| c.composing);
        if !control.is_default_prevented() {
            match self.keybindings.resolve_sequence_with_composition_at(
                &contexts,
                &self.conditions,
                composing,
                chord,
                &mut self.sequence,
                cx.now(),
            ) {
                KeySequenceResult::Pending => return (true, true),
                KeySequenceResult::Action(action) => {
                    let action = action.boxed_clone();
                    if self.dispatch_action(action.as_ref(), cx) {
                        return (true, true);
                    }
                    if self.hit_tree_generation != generation {
                        return (handled, control.is_default_prevented());
                    }
                }
                _ => {}
            }
        }

        // 3. Bubble key listeners (focused -> root)
        for &idx in path.iter().rev() {
            if self.hit_tree_generation != generation {
                break;
            }
            if self.is_disabled_node(idx) {
                continue;
            }
            if let Some(handler) = self
                .hit_nodes
                .get_mut(idx)
                .and_then(|n| n.on_key_down.take())
            {
                handled = true;
                self.with_node_handler(
                    idx,
                    handler,
                    |node, h| node.on_key_down = Some(h),
                    |h, w| h(&ev, &mut control, w, cx),
                );
                if self.hit_tree_generation != generation {
                    break;
                }
                if control.is_stopped() {
                    break;
                }
            }
        }

        if !control.is_default_prevented()
            && !control.is_stopped()
            && self.hit_tree_generation == generation
            && matches!(ev.key, InputKey::Space | InputKey::Enter)
            && ev.modifiers == Modifiers::NONE
            && let Some(&idx) = path.last()
            && let Some(target_gen) = self.hit_nodes.get(idx).and_then(|n| {
                (!n.meta.semantic.disabled
                    && n.meta.tab_stop
                    && self.focused.is_some()
                    && self.focused == n.focus_id
                    && !(ev.key == InputKey::Space && is_text_input_role(n.meta.semantic.role)))
                .then_some(n.meta.generation)
            })
            && self.accessibility_action(
                A11yAction {
                    target: ElementId::from_raw(target_gen),
                    kind: A11yActionKind::Click,
                },
                cx,
            )
        {
            return (true, true);
        }

        // 4. Built-in Tab / Shift+Tab focus traversal when not prevented
        if !control.is_default_prevented()
            && !control.is_stopped()
            && self.hit_tree_generation == generation
            && ev.key == InputKey::Tab
            && !ev.modifiers.control
            && !ev.modifiers.alt
            && !ev.modifiers.meta
        {
            if ev.modifiers.shift {
                self.focus_previous();
            } else {
                self.focus_next();
            }
            self.invalidate_interaction(cx);
            handled = true;
        }

        (handled, control.is_default_prevented())
    }

    pub(super) fn refresh_hover(&mut self) {
        let Some(pos) = self.cursor_position else {
            self.hovered_chain.clear();
            self.cursor_icon = CursorIcon::Default;
            return;
        };
        let chain = self.hit_chain_at(pos);
        self.cursor_icon = chain
            .iter()
            .rev()
            .find_map(|&idx| self.hit_nodes.get(idx).and_then(|n| n.cursor))
            .unwrap_or(CursorIcon::Default);
        self.hovered_chain = chain;
    }

    pub(super) fn is_disabled_node(&self, idx: usize) -> bool {
        self.hit_nodes
            .get(idx)
            .is_some_and(|n| n.meta.semantic.disabled)
    }

    pub(super) fn hit_chain_at(&self, point: Point) -> Vec<usize> {
        let target = self.hit_nodes.iter().enumerate().rev().find_map(|(i, n)| {
            let visible = n.bounds.intersect(n.clip);
            if self.in_scope(n)
                && !n.meta.passive
                && !visible.is_empty()
                && visible.contains(point.x, point.y)
                && n.meta.clips.iter().all(|c| c.contains(point))
            {
                Some(i)
            } else {
                None
            }
        });
        match target {
            Some(idx) => self.ancestor_chain(idx),
            None => Vec::new(),
        }
    }

    pub(super) fn focused_chain(&self) -> Vec<usize> {
        if let Some(focus_id) = self.focused
            && let Some(idx) = self
                .hit_nodes
                .iter()
                .position(|n| self.in_scope(n) && n.focus_id == Some(focus_id))
        {
            return self.ancestor_chain(idx);
        }
        // If nothing is specifically focused, still allow root-level key/action handlers.
        self.hit_nodes
            .iter()
            .position(|n| {
                self.in_scope(n) && !n.meta.passive && n.parent.is_none() && n.focus_id.is_none()
            })
            .into_iter()
            .collect()
    }

    pub(super) fn ancestor_chain(&self, leaf: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut cursor = Some(leaf);
        while let Some(idx) = cursor {
            let Some(node) = self.hit_nodes.get(idx) else {
                break;
            };
            if !self.in_scope(node) {
                break;
            }
            chain.push(idx);
            cursor = node.parent;
        }
        chain.reverse();
        chain
    }

    pub(crate) fn frame_id(&self) -> u64 {
        self.frame_id
    }

    // Only frame-driven fault injection schedules another manual frame.
    // Reading a selection/measurement epoch is otherwise passive.
    #[cfg(test)]
    pub(super) fn observe_frame_id(&mut self) -> u64 {
        self.frame_observed = true;
        self.frame_id
    }

    pub(crate) fn current_clip(&self) -> Rect {
        self.clip_stack
            .last()
            .copied()
            .unwrap_or_else(|| Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height))
    }

    pub(crate) fn push_clip(&mut self, rect: Rect) {
        let clipped = self.current_clip().intersect(rect);
        self.clip_stack.push(clipped);
    }

    pub(crate) fn pop_clip(&mut self) {
        self.clip_stack.pop();
    }

    pub(crate) fn hit_parent(&self) -> Option<usize> {
        self.hit_parent_stack.last().copied()
    }

    pub(crate) fn is_node_hovered(&self, hit_index: usize) -> bool {
        self.hovered_chain.contains(&hit_index) && !self.is_disabled_node(hit_index)
    }

    pub(crate) fn push_hit_node(&mut self, mut node: HitNode) -> usize {
        let idx = self.hit_nodes.len();
        self.prepare_node(&mut node);
        self.hit_nodes.push(node);
        self.hit_parent_stack.push(idx);
        idx
    }

    pub(crate) fn pop_hit_node(&mut self) {
        self.hit_parent_stack.pop();
    }
}

fn is_text_input_role(role: AccessibilityRole) -> bool {
    matches!(
        role,
        AccessibilityRole::TextInput
            | AccessibilityRole::MultilineTextInput
            | AccessibilityRole::ComboBox
    )
}
