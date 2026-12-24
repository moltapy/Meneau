use super::*;

/// Stable sibling identity. Supply a domain key for reorderable or replaceable content.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InteractKey(String);
impl InteractKey {
    /// Original application key, without hashing or lossy conversion.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}
impl From<String> for InteractKey {
    fn from(s: String) -> Self {
        Self(s)
    }
}
impl From<&str> for InteractKey {
    fn from(s: &str) -> Self {
        Self(s.into())
    }
}
impl From<u64> for InteractKey {
    fn from(n: u64) -> Self {
        Self(n.to_string())
    }
}

/// Ownership token for one pointer drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerCaptureLease {
    /// Unique generation.
    pub id: u64,
    /// Captured contact.
    pub pointer_id: PointerId,
    /// Initiating button, if the capture began during a press.
    pub button: Option<PointerButton>,
}

/// Terminal transition of a pointer lease.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureEndReason {
    /// Matching button up or explicit release.
    Released,
    /// The platform cancelled this contact.
    Cancelled,
    /// The window lost focus.
    FocusLost,
    /// Owner removed or made inert.
    Unmounted,
    /// A newer capture superseded the lease.
    Replaced,
}

type End = Box<dyn FnOnce(CaptureEndReason, &mut WindowContext, &mut AppContext)>;
struct Capture {
    lease: PointerCaptureLease,
    owner: Option<u64>,
    tracks_node_end: bool,
    on_move: Option<CaptureMoveFn>,
    on_up: Option<CaptureUpFn>,
    end: Option<End>,
}

#[derive(Default)]
pub(super) struct CaptureSlot {
    active: Option<Capture>,
    // End handlers need the app, which explicit release does not borrow.
    pending: Vec<(End, CaptureEndReason)>,
    pub(super) source: Option<(PointerId, Option<PointerButton>, Option<u64>)>,
}

impl CaptureSlot {
    pub(super) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
    fn finish(&mut self, reason: CaptureEndReason) {
        if let Some(old) = self.active.take()
            && let Some(end) = old.end
        {
            self.pending.push((end, reason));
        }
    }
}

impl WindowContext {
    pub(super) fn flush_capture(&mut self, cx: &mut AppContext) {
        for (end, reason) in std::mem::take(&mut self.capture.pending) {
            end(reason, self, cx);
            self.invalidate_interaction(cx);
        }
    }
}

#[derive(Clone)]
pub(super) struct PressTarget {
    pub(super) pointer_id: PointerId,
    pub(super) button: PointerButton,
    key: Option<InteractKey>,
    node_gen: u64,
    bounds: Rect,
}
impl PressTarget {
    pub(super) fn of(n: &HitNode, pointer_id: PointerId, button: PointerButton) -> Self {
        Self {
            pointer_id,
            button,
            key: n.meta.key.clone(),
            node_gen: n.meta.generation,
            bounds: n.bounds,
        }
    }
    pub(super) fn matches(&self, n: &HitNode) -> bool {
        self.node_gen == n.meta.generation
            && self.key == n.meta.key
            && (self.key.is_some() || self.bounds == n.bounds)
    }
}

impl WindowContext {
    /// Captures moves and the matching release. The initiating handler owns the lease.
    ///
    /// When called outside a routed element press handler, captured events use
    /// the unrouted window-origin coordinate frame (`bounds == Rect::ZERO`).
    pub fn capture_pointer(
        &mut self,
        on_move: impl FnMut(&MouseMoveEvent, &mut Self, &mut AppContext) + 'static,
        on_up: impl FnMut(&MouseUpEvent, &mut Self, &mut AppContext) + 'static,
    ) -> PointerCaptureLease {
        self.install_capture(Box::new(on_move), Some(Box::new(on_up)), None, false)
    }

    /// Captures a drag and reports every terminal transition exactly once at
    /// the end of dispatch, reconciliation or window teardown.
    ///
    /// When called outside a routed element press handler, captured events use
    /// the unrouted window-origin coordinate frame (`bounds == Rect::ZERO`).
    pub fn capture_drag(
        &mut self,
        on_move: impl FnMut(&MouseMoveEvent, &mut Self, &mut AppContext) + 'static,
        end: impl FnOnce(CaptureEndReason, &mut AppContext) + 'static,
    ) -> PointerCaptureLease {
        self.install_capture(
            Box::new(on_move),
            None,
            Some(Box::new(move |reason, _, cx| end(reason, cx))),
            false,
        )
    }

    pub(crate) fn capture_div(
        &mut self,
        owner_gen: u64,
        on_move: crate::runtime::UiAction<MouseMoveEvent>,
        on_up: crate::runtime::UiAction<MouseUpEvent>,
    ) -> PointerCaptureLease {
        let end_rc = self
            .hit_nodes
            .iter()
            .find(|n| n.meta.generation == owner_gen)
            .and_then(|n| n.meta.capture_end.clone());
        let end: Option<End> = end_rc.map(|cb| -> End {
            Box::new(move |reason, w, cx| {
                cb(reason, w, cx);
            })
        });
        self.install_capture(
            Box::new(move |ev, w, cx| {
                on_move.dispatch_captured(ev, w, cx);
            }),
            Some(Box::new(move |ev, w, cx| {
                on_up.dispatch_captured(ev, w, cx);
            })),
            end,
            true,
        )
    }

    pub(crate) fn capture_surface(
        &mut self,
        action: crate::runtime::UiAction<crate::runtime::SurfaceEvent>,
        key: InteractKey,
    ) -> PointerCaptureLease {
        use crate::runtime::SurfaceEvent;
        let moved = action.clone();
        let released = action.clone();
        let move_key = key.clone();
        let up_key = key.clone();
        self.install_capture(
            Box::new(move |ev, w, cx| {
                let _ = moved.surface_input(
                    &SurfaceEvent::PointerMove(*ev),
                    &move_key,
                    &mut EventControl::default(),
                    w,
                    cx,
                );
            }),
            Some(Box::new(move |ev, w, cx| {
                let _ = released.surface_input(
                    &SurfaceEvent::PointerUp(*ev),
                    &up_key,
                    &mut EventControl::default(),
                    w,
                    cx,
                );
            })),
            Some(Box::new(move |reason, w, cx| {
                let _ = action.surface_input(
                    &SurfaceEvent::CaptureEnded(reason),
                    &key,
                    &mut EventControl::default(),
                    w,
                    cx,
                );
            })),
            false,
        )
    }
    fn install_capture(
        &mut self,
        on_move: CaptureMoveFn,
        on_up: Option<CaptureUpFn>,
        end: Option<End>,
        tracks_node_end: bool,
    ) -> PointerCaptureLease {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let (pointer_id, button, owner) =
            self.capture
                .source
                .unwrap_or((PointerId::MOUSE, None, None));
        let lease = PointerCaptureLease {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            pointer_id,
            button,
        };
        self.capture.finish(CaptureEndReason::Replaced);
        // Once a drag owns the press, explicit release must not turn its
        // eventual pointer up into a second activation.
        if self
            .pressed_target
            .as_ref()
            .is_some_and(|p| p.pointer_id == pointer_id && button.is_none_or(|b| b == p.button))
        {
            self.pressed_target = None;
            self.overlay_presses.clear();
        }
        self.capture.active = Some(Capture {
            lease,
            owner,
            tracks_node_end,
            on_move: Some(on_move),
            on_up,
            end,
        });
        lease
    }
    /// Releases the current lease.
    pub fn release_pointer_capture(&mut self) {
        self.interactive_resizing = false;
        self.capture.finish(CaptureEndReason::Released);
    }
    /// Releases only if the supplied token still owns the capture.
    pub fn release_capture(&mut self, lease: PointerCaptureLease) -> bool {
        if self
            .capture
            .active
            .as_ref()
            .is_some_and(|a| a.lease == lease)
        {
            self.release_pointer_capture();
            true
        } else {
            false
        }
    }
    /// Whether a drag lease is active, including during move callbacks.
    pub const fn has_pointer_capture(&self) -> bool {
        self.capture.active.is_some()
    }

    pub(crate) fn active_press_owner(&self) -> Option<u64> {
        let (_, Some(_), Some(owner_gen)) = self.capture.source? else {
            return None;
        };
        Some(owner_gen)
    }

    fn resolve_capture_owner_bounds(&self, owner_gen: u64) -> Option<Rect> {
        self.hit_nodes
            .iter()
            .find(|n| {
                self.in_scope(n)
                    && !n.meta.passive
                    && !n.meta.semantic.disabled
                    && n.meta.generation == owner_gen
            })
            .map(|n| n.bounds)
    }

    pub(super) fn capture_move(
        &mut self,
        id: PointerId,
        ev: &MouseMoveEvent,
        cx: &mut AppContext,
    ) -> bool {
        let Some((lease, owner)) = self
            .capture
            .active
            .as_ref()
            .filter(|a| a.lease.pointer_id == id)
            .map(|a| (a.lease, a.owner))
        else {
            return false;
        };
        let localized = if let Some(owner_gen) = owner {
            let Some(bounds) = self.resolve_capture_owner_bounds(owner_gen) else {
                self.capture.finish(CaptureEndReason::Unmounted);
                self.interactive_resizing = false;
                return true;
            };
            ev.with_bounds(bounds)
        } else {
            *ev
        };
        let Some(handler) = self
            .capture
            .active
            .as_mut()
            .filter(|a| a.lease == lease)
            .and_then(|a| a.on_move.take())
        else {
            return true;
        };
        let previous = self.capture.source.replace((id, lease.button, owner));
        self.with_restore(
            handler,
            |w, h| {
                w.capture.source = previous;
                if let Some(current) = w.capture.active.as_mut().filter(|a| a.lease == lease) {
                    current.on_move = Some(h);
                }
            },
            |w, h| h(&localized, w, cx),
        );
        true
    }
    pub(super) fn capture_up(
        &mut self,
        id: PointerId,
        ev: &MouseUpEvent,
        cx: &mut AppContext,
    ) -> bool {
        let Some(owner) = self
            .capture
            .active
            .as_ref()
            .filter(|a| a.lease.pointer_id == id && a.lease.button.is_none_or(|b| b == ev.button))
            .map(|a| a.owner)
        else {
            return false;
        };
        let localized = if let Some(owner_gen) = owner {
            let Some(bounds) = self.resolve_capture_owner_bounds(owner_gen) else {
                self.capture.finish(CaptureEndReason::Unmounted);
                self.interactive_resizing = false;
                return true;
            };
            ev.with_bounds(bounds)
        } else {
            *ev
        };
        let up = self.capture.active.as_mut().and_then(|a| a.on_up.take());
        let previous = self.capture.source.replace((id, Some(ev.button), owner));
        self.release_pointer_capture();
        self.with_restore(
            previous,
            |w, p| w.capture.source = p,
            |w, _| {
                if let Some(mut handler) = up {
                    handler(&localized, w, cx);
                }
            },
        );
        true
    }
    pub(super) fn cancel_contact(&mut self, id: PointerId) -> bool {
        let pressed = self
            .pressed_target
            .as_ref()
            .is_some_and(|p| p.pointer_id == id);
        if pressed {
            self.pressed_target = None;
            self.overlay_presses.clear();
        }
        let captured = self
            .capture
            .active
            .as_ref()
            .is_some_and(|a| a.lease.pointer_id == id);
        if captured {
            self.capture.finish(CaptureEndReason::Cancelled);
            self.interactive_resizing = false;
        }
        pressed || captured
    }
    pub(super) fn reconcile_gestures(&mut self, cx: &mut AppContext) {
        if self.pressed_target.as_ref().is_some_and(|p| {
            !self
                .hit_nodes
                .iter()
                .any(|n| self.in_scope(n) && p.matches(n))
        }) {
            self.pressed_target = None;
            self.overlay_presses.clear();
        }
        if let Some(active) = &self.capture.active
            && !self.hit_nodes.iter().any(|n| {
                self.in_scope(n)
                    && !n.meta.passive
                    && !n.meta.semantic.disabled
                    && Some(n.meta.generation) == active.owner
            })
            && (active.owner.is_some() || self.scopes.top().is_some())
        {
            self.capture.finish(CaptureEndReason::Unmounted);
            self.interactive_resizing = false;
        } else if let Some(active) = self.capture.active.as_mut()
            && active.tracks_node_end
            && let Some(owner_gen) = active.owner
        {
            let refreshed = self
                .hit_nodes
                .iter()
                .find(|n| n.meta.generation == owner_gen)
                .and_then(|n| n.meta.capture_end.clone());
            active.end = refreshed.map(|cb| -> End {
                Box::new(move |reason, w, cx| {
                    cb(reason, w, cx);
                })
            });
        }
        self.flush_capture(cx);
    }
    pub(super) fn reset_input(&mut self, reason: CaptureEndReason, cx: &mut AppContext) {
        self.pressed_target = None;
        self.overlay_presses.clear();
        self.capture.finish(reason);
        self.flush_capture(cx);
        self.interactive_resizing = false;
        self.sequence.clear();
        self.suppressed = None;
        self.modifiers = Modifiers::NONE;
        cx.flush_effects();
    }
    /// Cancels window-owned input before the platform sends per-contact cancels.
    pub fn focus_lost(&mut self, cx: &mut AppContext) {
        self.dispatch_ime(super::ImeUpdate::Disabled, cx);
        self.reset_input(CaptureEndReason::FocusLost, cx);
    }
    /// Tears down all interaction and semantic state on root removal.
    pub fn unmount(&mut self, cx: &mut AppContext) {
        self.retained = None;
        self.paint_slots.clear();
        self.path_cache = Default::default();
        self.change_focus(None);
        self.flush_cancelled_surface(cx);
        self.reset_input(CaptureEndReason::Unmounted, cx);
        self.pending_focus = None;
        self.unmount_extensions(cx);
        if let Some(lease) = self.lease.take() {
            cx.remove_window(lease.key);
        }
        self.last_report = None;
        self.staged = Default::default();
        #[cfg(feature = "devtools")]
        {
            self.history = Default::default();
        }
        self.hit_nodes.clear();
        self.hit_tree_generation = self.hit_tree_generation.wrapping_add(1);
        self.focus_order.clear();
        self.focused = None;
        self.scopes = Default::default();
        self.clients.clear();
        self.tree = None;
        self.identities.clear();
    }
}
