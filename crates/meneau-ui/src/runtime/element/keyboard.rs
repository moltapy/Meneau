use super::*;

/// Key release routed along the focused path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyUpEvent {
    /// Released logical key.
    pub key: InputKey,
    /// Modifier state at release.
    pub modifiers: Modifiers,
}

impl KeyUpEvent {
    /// Creates a keyboard release event.
    #[must_use]
    pub const fn new(key: InputKey, modifiers: Modifiers) -> Self {
        Self { key, modifiers }
    }
}

/// Frame-local platform input requirements for a focus owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextInputClient {
    /// Candidate anchor in logical window coordinates.
    pub caret: Option<Rect>,
    /// Whether the platform should enable its input method.
    pub allowed: bool,
    /// Whether the editor holds uncommitted preedit text.
    pub composing: bool,
}

impl Div {
    /// Internal bubble-phase key release listener for built-in widgets.
    pub(crate) fn on_raw_key_up(
        mut self,
        handler: impl FnMut(&KeyUpEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.meta.up = Some(Box::new(handler));
        self
    }
    /// Internal file drop listener for built-in widgets.
    pub(crate) fn on_raw_file_drop(
        mut self,
        handler: impl FnMut(&FileDropEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.meta.drop_file = Some(Box::new(handler));
        self
    }
    /// Internal listener-localized file drop listener.
    pub(crate) fn on_raw_file_drop_local(
        mut self,
        handler: impl FnMut(&LocalFileDropEvent, &mut EventControl, &mut WindowContext, &mut AppContext)
        + 'static,
    ) -> Self {
        self.meta.drop_file_local = Some(Box::new(handler));
        self
    }
}
impl WindowContext {
    /// Mutable bindings for context, sequence and conditional shortcuts.
    pub fn keymap(&mut self) -> &mut Keymap<Box<dyn KeyAction>> {
        &mut self.keybindings
    }
    /// Replaces all registered keybindings atomically and discards any
    /// in-progress multi-chord sequence prefix.
    ///
    /// Prefer this over mutating [`WindowContext::keymap`] directly when hot-
    /// reloading keymaps so stale prefixes cannot combine with the new bindings.
    pub fn replace_keymap(&mut self, keymap: Keymap<Box<dyn KeyAction>>) {
        self.keybindings = keymap;
        self.sequence.clear();
    }
    /// Configures the timeout applied to pending multi-chord key sequences.
    ///
    /// `None` disables sequence expiry (the default). When a timeout is set,
    /// any pending prefix older than `timeout` expires on the next key event
    /// against the [`AppContext`] clock.
    pub fn set_key_sequence_timeout(&mut self, timeout: Option<std::time::Duration>) {
        self.sequence.set_timeout(timeout);
    }
    /// Returns the configured multi-chord key sequence timeout, if any.
    pub fn key_sequence_timeout(&self) -> Option<std::time::Duration> {
        self.sequence.timeout()
    }
    /// Sets conditions used by the next shortcut lookup.
    pub fn set_key_conditions(&mut self, conditions: KeyConditions) {
        self.conditions = conditions;
        self.sequence.clear();
    }

    /// Registers an editor during prepaint. Only the active focus owner is exposed.
    pub fn set_ime_client(&mut self, id: FocusId, client: TextInputClient) {
        self.clients.insert(id, client);
    }
    /// Registers the focused editor's candidate area.
    pub fn set_ime(&mut self, allowed: bool, cursor_rect: Option<Rect>) {
        if let Some(id) = self.focused {
            self.set_ime_client(
                id,
                TextInputClient {
                    caret: cursor_rect,
                    allowed,
                    composing: false,
                },
            );
        }
    }
    /// Active editor metadata.
    pub fn ime_client(&self) -> Option<TextInputClient> {
        self.clients.get(&self.focused?).copied()
    }
    /// Whether platform IME is enabled.
    pub fn ime_allowed(&self) -> bool {
        self.ime_client().is_some_and(|c| c.allowed)
    }
    /// Logical candidate anchor.
    pub fn ime_cursor_rect(&self) -> Option<Rect> {
        self.ime_client().filter(|c| c.allowed)?.caret
    }
    pub(super) fn bubble_up(&mut self, ev: KeyUpEvent, cx: &mut AppContext) -> bool {
        let mut control = EventControl::default();
        let mut handled = false;
        let generation = self.hit_tree_generation;
        for idx in self.focused_chain().into_iter().rev() {
            if self.hit_tree_generation != generation {
                break;
            }
            if self.is_disabled_node(idx) {
                continue;
            }
            if let Some(f) = self.hit_nodes.get_mut(idx).and_then(|n| n.meta.up.take()) {
                handled = true;
                self.with_node_handler(
                    idx,
                    f,
                    |node, handler| {
                        node.meta.up = Some(handler);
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
    pub(super) fn file_drop(&mut self, ev: FileDropEvent, cx: &mut AppContext) -> bool {
        let cursor_pos = self.cursor_position;
        let mut path = cursor_pos.map(|p| self.hit_chain_at(p)).unwrap_or_default();
        if path.last().is_some_and(|&idx| self.is_disabled_node(idx)) {
            return false;
        }
        if !path.iter().any(|&i| {
            self.hit_nodes.get(i).is_some_and(|n| {
                !n.meta.semantic.disabled
                    && (n.meta.drop_file.is_some() || n.meta.drop_file_local.is_some())
            })
        }) {
            path = self.focused_chain();
        }
        let mut control = EventControl::default();
        let mut handled = false;
        let generation = self.hit_tree_generation;
        for idx in path.into_iter().rev() {
            if self.hit_tree_generation != generation {
                break;
            }
            if self.is_disabled_node(idx) {
                continue;
            }
            let bounds = self.hit_nodes.get(idx).map_or(Rect::ZERO, |n| n.bounds);
            if let Some(f) = self
                .hit_nodes
                .get_mut(idx)
                .and_then(|n| n.meta.drop_file_local.take())
            {
                handled = true;
                let local_ev = LocalFileDropEvent::new(ev.clone(), cursor_pos, bounds);
                self.with_node_handler(
                    idx,
                    f,
                    |node, handler| {
                        node.meta.drop_file_local = Some(handler);
                    },
                    |handler, w| handler(&local_ev, &mut control, w, cx),
                );
                if self.hit_tree_generation != generation || control.is_stopped() {
                    break;
                }
            }
            if let Some(f) = self
                .hit_nodes
                .get_mut(idx)
                .and_then(|n| n.meta.drop_file.take())
            {
                handled = true;
                self.with_node_handler(
                    idx,
                    f,
                    |node, handler| {
                        node.meta.drop_file = Some(handler);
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
}
