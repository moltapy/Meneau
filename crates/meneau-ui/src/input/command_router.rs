//! Keymap-driven command execution.
//!
//! [`CommandRouter`] joins a [`CommandRegistry`] with a [`Keymap`] whose
//! actions are [`CommandId`] values. It owns only the pending sequence state
//! and the typed outcome of one routed chord; the application still owns
//! contexts, conditions, focus, IME mode, and the decision to mark its view
//! dirty after a command runs.
//!
//! This is the integration seam for menus, palettes, and real window input:
//! bind command ids in the keymap, register the same ids in the registry, and
//! route each chord through one place. Commands remain independent of
//! shortcuts, and the registry can still be projected into a palette.
//!
//! ```
//! use meneau_core::{InputKey, Modifiers};
//! use meneau_ui::{
//!     Command, CommandId, CommandRegistry, CommandRoute, CommandRouter, KeyChord,
//!     KeyConditions, KeyContextStack, Keymap,
//! };
//!
//! #[derive(Default)]
//! struct AppState {
//!     saves: u32,
//! }
//!
//! let mut registry = CommandRegistry::new();
//! registry
//!     .register(Command::new("file.save", "Save", |state: &mut AppState| {
//!         state.saves += 1;
//!     }))
//!     .unwrap();
//!
//! let save = CommandId::new("file.save");
//! let mut keymap = Keymap::new();
//! keymap.bind(KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL), save);
//!
//! let mut router = CommandRouter::new(registry, keymap);
//! let contexts = KeyContextStack::new();
//! let conditions = KeyConditions::new(["editor"]);
//! let mut state = AppState::default();
//! let route = router.handle_chord_with_conditions(
//!     &mut state,
//!     &contexts,
//!     &conditions,
//!     KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL),
//! );
//! assert!(route.is_handled());
//! assert_eq!(state.saves, 1);
//! ```

use std::time::{Duration, Instant};

use crate::{
    CommandId, CommandOutcome, CommandRegistry, KeyChord, KeyConditions, KeyContextStack,
    KeySequenceResult, KeySequenceState, Keymap,
};

/// The result of routing one chord through a [`CommandRouter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommandRoute {
    /// No binding matched and no prefix was pending.
    Ignored,
    /// The chord matched a longer binding; the router is waiting for the next
    /// chord.
    Pending,
    /// The chord did not continue a pending prefix and the prefix was
    /// discarded.
    Cancelled,
    /// The chord completed a binding and the command registry was asked to
    /// execute it.
    Command {
        /// The bound command identifier.
        id: CommandId,
        /// Whether the command executed, was disabled, or was not registered.
        outcome: CommandOutcome,
    },
}

impl CommandRoute {
    /// Returns `true` when the chord belonged to a binding or an active prefix.
    ///
    /// `Ignored` is the only unhandled outcome. A cancelled prefix still
    /// belonged to the shortcut system, so the caller should not pass the
    /// chord to text insertion after `Cancelled`.
    pub const fn is_handled(&self) -> bool {
        !matches!(self, Self::Ignored)
    }

    /// Returns the command outcome when a binding completed.
    pub const fn outcome(&self) -> Option<CommandOutcome> {
        match self {
            Self::Command { outcome, .. } => Some(*outcome),
            Self::Ignored | Self::Pending | Self::Cancelled => None,
        }
    }
}

/// Routes chords through a keymap and executes the resolved command.
///
/// The registry and keymap are owned so their lifetimes cannot drift apart
/// during input routing. Accessors expose both for palette projection,
/// runtime rebinding, and tests. The sequence state is also exposed so the
/// application can clear a pending prefix on focus loss, modal changes, or
/// timeout without replacing the router.
pub struct CommandRouter<S> {
    registry: CommandRegistry<S>,
    keymap: Keymap<CommandId>,
    sequence: KeySequenceState,
}

impl<S> CommandRouter<S> {
    /// Creates a router from a registry and a keymap of command ids.
    pub fn new(registry: CommandRegistry<S>, keymap: Keymap<CommandId>) -> Self {
        Self {
            registry,
            keymap,
            sequence: KeySequenceState::new(),
        }
    }

    /// Returns the command registry.
    pub const fn registry(&self) -> &CommandRegistry<S> {
        &self.registry
    }

    /// Returns the command registry mutably.
    pub const fn registry_mut(&mut self) -> &mut CommandRegistry<S> {
        &mut self.registry
    }

    /// Returns the keymap.
    pub const fn keymap(&self) -> &Keymap<CommandId> {
        &self.keymap
    }

    /// Returns the keymap mutably.
    pub const fn keymap_mut(&mut self) -> &mut Keymap<CommandId> {
        &mut self.keymap
    }

    /// Returns the pending sequence state.
    pub const fn sequence(&self) -> &KeySequenceState {
        &self.sequence
    }

    /// Returns the pending sequence state mutably.
    pub const fn sequence_mut(&mut self) -> &mut KeySequenceState {
        &mut self.sequence
    }

    /// Replaces the sequence timeout without changing the keymap or registry.
    pub fn set_sequence_timeout(&mut self, timeout: Option<Duration>) {
        self.sequence.set_timeout(timeout);
    }

    /// Resolves and executes a chord without a condition set.
    ///
    /// A `when` expression is evaluated against an empty condition set, so
    /// an expression that refers to a condition cannot hold. Use
    /// [`CommandRouter::handle_chord_with_conditions`] when the application
    /// tracks `when` conditions.
    pub fn handle_chord(
        &mut self,
        state: &mut S,
        contexts: &KeyContextStack,
        chord: impl Into<KeyChord>,
    ) -> CommandRoute {
        self.handle_chord_at(state, contexts, chord, self.sequence.now())
    }

    /// Resolves and executes a chord at an explicit time.
    ///
    /// This is the deterministic counterpart to [`CommandRouter::handle_chord`]
    /// for sequence-timeout tests and virtual clocks.
    pub fn handle_chord_at(
        &mut self,
        state: &mut S,
        contexts: &KeyContextStack,
        chord: impl Into<KeyChord>,
        now: Instant,
    ) -> CommandRoute {
        let Self {
            registry,
            keymap,
            sequence,
        } = self;
        let result = keymap.resolve_sequence_at(contexts, chord, sequence, now);
        Self::finish(registry, state, result)
    }

    /// Resolves and executes a chord, evaluating each binding's `when` gate.
    pub fn handle_chord_with_conditions(
        &mut self,
        state: &mut S,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
        chord: impl Into<KeyChord>,
    ) -> CommandRoute {
        self.handle_chord_with_conditions_at(
            state,
            contexts,
            conditions,
            chord,
            self.sequence.now(),
        )
    }

    /// Resolves and executes a chord at an explicit time with `when` gates.
    pub fn handle_chord_with_conditions_at(
        &mut self,
        state: &mut S,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
        chord: impl Into<KeyChord>,
        now: Instant,
    ) -> CommandRoute {
        let Self {
            registry,
            keymap,
            sequence,
        } = self;
        let result =
            keymap.resolve_sequence_with_conditions_at(contexts, conditions, chord, sequence, now);
        Self::finish(registry, state, result)
    }

    /// Resolves and executes a chord unless an IME composition owns the
    /// keyboard.
    ///
    /// While `ime_composing` is true the pending sequence is cleared and the
    /// chord is ignored. The caller should route the key to its text field or
    /// IME instead.
    pub fn handle_chord_with_composition(
        &mut self,
        state: &mut S,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
        ime_composing: bool,
        chord: impl Into<KeyChord>,
    ) -> CommandRoute {
        let Self {
            registry,
            keymap,
            sequence,
        } = self;
        let result = keymap.resolve_sequence_with_composition(
            contexts,
            conditions,
            ime_composing,
            chord,
            sequence,
        );
        Self::finish(registry, state, result)
    }

    /// Clears a pending prefix without changing the keymap or registry.
    pub fn clear_sequence(&mut self) {
        self.sequence.clear();
    }

    fn finish(
        registry: &CommandRegistry<S>,
        state: &mut S,
        result: KeySequenceResult<'_, CommandId>,
    ) -> CommandRoute {
        match result {
            KeySequenceResult::Ignored => CommandRoute::Ignored,
            KeySequenceResult::Pending => CommandRoute::Pending,
            KeySequenceResult::Cancelled => CommandRoute::Cancelled,
            KeySequenceResult::Action(id) => {
                let id = id.clone();
                let outcome = registry.execute(state, &id);
                CommandRoute::Command { id, outcome }
            }
        }
    }
}

impl<S> Default for CommandRouter<S> {
    fn default() -> Self {
        Self::new(CommandRegistry::new(), Keymap::new())
    }
}

#[cfg(test)]
mod tests {
    use meneau_core::{InputKey, Modifiers};

    use super::*;
    use crate::{Command, KeySequence, WhenExpr};

    #[derive(Default)]
    struct State {
        saves: u32,
        can_save: bool,
    }

    fn chord(key: InputKey) -> KeyChord {
        KeyChord::new(key, Modifiers::CONTROL)
    }

    fn router() -> CommandRouter<State> {
        let mut registry = CommandRegistry::new();
        registry
            .register(Command::new("file.save", "Save", |state: &mut State| {
                state.saves += 1;
            }))
            .unwrap();
        let mut keymap = Keymap::new();
        keymap.bind(chord(InputKey::Character('s')), CommandId::new("file.save"));
        CommandRouter::new(registry, keymap)
    }

    #[test]
    fn a_completed_binding_executes_the_registered_command() {
        let mut router = router();
        let contexts = KeyContextStack::new();
        let mut state = State::default();

        let route = router.handle_chord(&mut state, &contexts, chord(InputKey::Character('s')));

        assert_eq!(
            route,
            CommandRoute::Command {
                id: CommandId::new("file.save"),
                outcome: CommandOutcome::Executed,
            }
        );
        assert!(route.is_handled());
        assert_eq!(route.outcome(), Some(CommandOutcome::Executed));
        assert_eq!(state.saves, 1);
    }

    #[test]
    fn unbound_chords_are_ignored_and_sequences_remain_pending() {
        let mut router = router();
        let contexts = KeyContextStack::new();
        let mut state = State::default();
        assert_eq!(
            router.handle_chord(&mut state, &contexts, chord(InputKey::Character('x'))),
            CommandRoute::Ignored
        );

        router.keymap_mut().bind_sequence(
            KeySequence::new([
                chord(InputKey::Character('k')),
                chord(InputKey::Character('s')),
            ]),
            CommandId::new("file.save"),
        );
        assert_eq!(
            router.handle_chord(&mut state, &contexts, chord(InputKey::Character('k'))),
            CommandRoute::Pending
        );
        assert_eq!(
            router.handle_chord(&mut state, &contexts, chord(InputKey::Character('s'))),
            CommandRoute::Command {
                id: CommandId::new("file.save"),
                outcome: CommandOutcome::Executed,
            }
        );
        assert_eq!(state.saves, 1);

        assert_eq!(
            router.handle_chord(&mut state, &contexts, chord(InputKey::Character('k'))),
            CommandRoute::Pending
        );
        assert_eq!(
            router.handle_chord(&mut state, &contexts, chord(InputKey::Character('x'))),
            CommandRoute::Cancelled
        );
        assert!(router.sequence().pending().is_empty());
    }

    #[test]
    fn disabled_and_unknown_commands_report_their_registry_outcome() {
        let mut registry = CommandRegistry::new();
        registry
            .register(
                Command::new("file.save", "Save", |state: &mut State| {
                    state.saves += 1;
                })
                .enabled_when(|state| state.can_save),
            )
            .unwrap();
        let mut keymap = Keymap::new();
        keymap.bind(chord(InputKey::Character('s')), CommandId::new("file.save"));
        keymap.bind(
            chord(InputKey::Character('m')),
            CommandId::new("file.missing"),
        );
        let mut router = CommandRouter::new(registry, keymap);
        let contexts = KeyContextStack::new();
        let mut state = State::default();

        assert_eq!(
            router.handle_chord(&mut state, &contexts, chord(InputKey::Character('s'))),
            CommandRoute::Command {
                id: CommandId::new("file.save"),
                outcome: CommandOutcome::Disabled,
            }
        );
        assert_eq!(state.saves, 0);
        assert_eq!(
            router.handle_chord(&mut state, &contexts, chord(InputKey::Character('m'))),
            CommandRoute::Command {
                id: CommandId::new("file.missing"),
                outcome: CommandOutcome::Unknown,
            }
        );
    }

    #[test]
    fn conditions_are_evaluated_before_dispatch() {
        let mut registry = CommandRegistry::new();
        registry
            .register(Command::new("file.save", "Save", |state: &mut State| {
                state.saves += 1;
            }))
            .unwrap();
        let mut keymap = Keymap::new();
        keymap.bind_when(
            chord(InputKey::Character('s')),
            WhenExpr::parse("editor").unwrap(),
            CommandId::new("file.save"),
        );
        let mut router = CommandRouter::new(registry, keymap);
        let contexts = KeyContextStack::new();
        let mut state = State::default();

        assert_eq!(
            router.handle_chord_with_conditions(
                &mut state,
                &contexts,
                &KeyConditions::new(["inactive"]),
                chord(InputKey::Character('s')),
            ),
            CommandRoute::Ignored
        );
        assert_eq!(
            router.handle_chord_with_conditions(
                &mut state,
                &contexts,
                &KeyConditions::new(["editor"]),
                chord(InputKey::Character('s')),
            ),
            CommandRoute::Command {
                id: CommandId::new("file.save"),
                outcome: CommandOutcome::Executed,
            }
        );
        assert_eq!(state.saves, 1);
    }

    #[test]
    fn ime_composition_suppresses_and_clears_a_pending_prefix() {
        let mut router = router();
        router.keymap_mut().bind_sequence(
            KeySequence::new([
                chord(InputKey::Character('k')),
                chord(InputKey::Character('s')),
            ]),
            CommandId::new("file.save"),
        );
        let contexts = KeyContextStack::new();
        let conditions = KeyConditions::new(["editor"]);
        let mut state = State::default();

        assert_eq!(
            router.handle_chord_with_conditions(
                &mut state,
                &contexts,
                &conditions,
                chord(InputKey::Character('k')),
            ),
            CommandRoute::Pending
        );
        assert_eq!(
            router.handle_chord_with_composition(
                &mut state,
                &contexts,
                &conditions,
                true,
                chord(InputKey::Character('s')),
            ),
            CommandRoute::Ignored
        );
        assert!(router.sequence().pending().is_empty());

        assert_eq!(
            router.handle_chord_with_composition(
                &mut state,
                &contexts,
                &conditions,
                false,
                chord(InputKey::Character('s')),
            ),
            CommandRoute::Command {
                id: CommandId::new("file.save"),
                outcome: CommandOutcome::Executed,
            }
        );
        assert_eq!(state.saves, 1);
    }

    #[test]
    fn explicit_clock_and_timeout_control_prefix_lifetime() {
        let mut router = router();
        router.keymap_mut().bind_sequence(
            KeySequence::new([
                chord(InputKey::Character('k')),
                chord(InputKey::Character('j')),
            ]),
            CommandId::new("file.save"),
        );
        router.set_sequence_timeout(Some(Duration::from_millis(50)));
        let contexts = KeyContextStack::new();
        let start = Instant::now();
        let mut state = State::default();

        assert_eq!(
            router.handle_chord_at(
                &mut state,
                &contexts,
                chord(InputKey::Character('k')),
                start
            ),
            CommandRoute::Pending
        );
        assert_eq!(
            router.handle_chord_at(
                &mut state,
                &contexts,
                chord(InputKey::Character('j')),
                start + Duration::from_millis(51),
            ),
            CommandRoute::Ignored
        );
        assert_eq!(state.saves, 0);

        assert_eq!(
            router.handle_chord_at(
                &mut state,
                &contexts,
                chord(InputKey::Character('k')),
                start
            ),
            CommandRoute::Pending
        );
        assert_eq!(
            router.handle_chord_at(
                &mut state,
                &contexts,
                chord(InputKey::Character('j')),
                start + Duration::from_millis(49),
            ),
            CommandRoute::Command {
                id: CommandId::new("file.save"),
                outcome: CommandOutcome::Executed,
            }
        );
        assert_eq!(state.saves, 1);
    }
}
