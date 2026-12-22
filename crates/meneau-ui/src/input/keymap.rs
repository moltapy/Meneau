//! Keyboard shortcuts with context-aware resolution.

mod chord;
mod when;

use std::fmt;
use std::time::Instant;

pub use chord::{KeyChord, KeyChordParseError, KeySequence, KeySequenceState};
pub use when::{KeyConditions, WhenExpr, WhenExprParseError};

/// The result of resolving one chord through [`Keymap::resolve_sequence`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeySequenceResult<'a, A> {
    /// The chord completed a binding.
    Action(&'a A),
    /// The chord matched a longer sequence; wait for more chords.
    Pending,
    /// The chord did not continue a pending sequence and the prefix was
    /// discarded.
    Cancelled,
    /// The chord matched nothing and no sequence was pending.
    Ignored,
}

impl<'a, A> KeySequenceResult<'a, A> {
    /// Returns the action, if the sequence completed.
    pub fn action(self) -> Option<&'a A> {
        match self {
            Self::Action(action) => Some(action),
            Self::Pending | Self::Cancelled | Self::Ignored => None,
        }
    }

    /// Returns `true` when the chord matched a longer sequence.
    pub fn is_pending(&self) -> bool {
        matches!(self, Self::Pending)
    }
}

/// One shortcut-to-action registration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding<A> {
    context: Option<String>,
    sequence: KeySequence,
    when: Option<WhenExpr>,
    action: A,
}

impl<A> Binding<A> {
    /// The context required to activate this binding, or `None` for global.
    pub fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }

    /// The full chord sequence that triggers this binding.
    pub fn sequence(&self) -> &[KeyChord] {
        self.sequence.as_slice()
    }

    /// The condition expression required to activate this binding.
    pub fn when(&self) -> Option<&WhenExpr> {
        self.when.as_ref()
    }

    fn is_active(&self, contexts: &KeyContextStack, conditions: Option<&KeyConditions>) -> bool {
        let context_active = match self.context.as_deref() {
            Some(context) => contexts.contains(context),
            None => true,
        };
        if !context_active {
            return false;
        }
        let Some(when) = &self.when else {
            return true;
        };
        match conditions {
            Some(conditions) => when.evaluate(conditions),
            // The expression is always evaluated. Without a condition set no
            // condition is active, so an expression that refers to one cannot
            // hold; an expression that needs no condition still governs the
            // binding.
            None => !when.references_condition() && when.evaluate(&KeyConditions::default()),
        }
    }

    /// The first chord of the sequence.
    ///
    /// Bindings created through [`Keymap`] always contain at least one chord.
    pub fn chord(&self) -> KeyChord {
        self.sequence
            .first()
            .expect("keymap bindings always contain at least one chord")
    }

    /// The action produced when the sequence resolves to this binding.
    pub fn action(&self) -> &A {
        &self.action
    }
}

/// A stack of active key contexts, ordered from outermost to innermost.
///
/// Context names are application-defined, such as `shell` and `modal`. A
/// binding scoped to any active context takes precedence over a global
/// binding. When more than one active context has a binding for the same
/// chord, the binding in the innermost (deepest) context wins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyContextStack {
    stack: Vec<String>,
}

impl KeyContextStack {
    /// Creates an empty context stack.
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes a context and returns the stack for chaining.
    pub fn push(&mut self, context: impl Into<String>) -> &mut Self {
        self.stack.push(context.into());
        self
    }

    /// Pops the innermost context.
    pub fn pop(&mut self) -> Option<String> {
        self.stack.pop()
    }

    /// Replaces all active contexts.
    pub fn replace<I, S>(&mut self, contexts: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.stack.clear();
        self.stack.extend(contexts.into_iter().map(Into::into));
        self
    }

    /// Returns `true` when `context` is active.
    pub fn contains(&self, context: &str) -> bool {
        self.stack.iter().any(|active| active == context)
    }

    /// Returns the depth of `context` in the stack, if it is active.
    ///
    /// The stack is ordered from outermost to innermost, so the innermost
    /// occurrence of a repeated context has the greatest depth. A deeper
    /// context is the more specific one and takes precedence over a
    /// shallower context.
    pub fn depth(&self, context: &str) -> Option<usize> {
        self.stack.iter().rposition(|active| active == context)
    }

    /// Returns the active contexts from outermost to innermost.
    pub fn as_slice(&self) -> &[String] {
        &self.stack
    }

    /// Returns the number of active contexts.
    pub fn len(&self) -> usize {
        self.stack.len()
    }

    /// Returns `true` when no context is active.
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }
}

impl<S: Into<String>> FromIterator<S> for KeyContextStack {
    fn from_iter<I: IntoIterator<Item = S>>(iter: I) -> Self {
        let mut stack = Self::new();
        stack.replace(iter);
        stack
    }
}

/// A duplicate or prefix conflict between two bindings in the same scope.
///
/// Because an exact match wins over a longer prefix, the longer binding in a
/// prefix conflict can never complete: the shorter binding fires first and
/// clears the pending state. [`Keymap::validate`] reports the pair so a loader
/// can reject the unreachable binding instead of silently accepting it.
/// Bindings in different contexts, or one global and one contextual binding,
/// are allowed to share a prefix because context precedence resolves them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeymapConflict {
    context: Option<String>,
    kind: KeymapConflictKind,
}

impl KeymapConflict {
    /// The shared context, or `None` for a global conflict.
    pub fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }

    /// The conflict details.
    pub fn kind(&self) -> &KeymapConflictKind {
        &self.kind
    }
}

/// The kind of a [`KeymapConflict`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeymapConflictKind {
    /// Two bindings use the same full sequence.
    Duplicate {
        /// Index of the first binding in registration order.
        first: usize,
        /// Index of the second binding in registration order.
        second: usize,
        /// The shared sequence.
        sequence: KeySequence,
    },
    /// One binding's sequence is a strict prefix of another's.
    Prefix {
        /// Index of the shorter binding.
        prefix_binding: usize,
        /// Index of the longer binding.
        longer_binding: usize,
        /// The shorter sequence.
        prefix: KeySequence,
        /// The longer sequence.
        longer: KeySequence,
    },
}

impl fmt::Display for KeymapConflictKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Duplicate {
                first,
                second,
                sequence,
            } => write!(
                formatter,
                "binding {}: `{sequence}` duplicates binding {}",
                second + 1,
                first + 1
            ),
            Self::Prefix {
                prefix_binding,
                longer_binding,
                prefix,
                longer,
            } => write!(
                formatter,
                "binding {}: `{prefix}` is a prefix of binding {}'s `{longer}`",
                prefix_binding + 1,
                longer_binding + 1
            ),
        }
    }
}

impl fmt::Display for KeymapConflict {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.context {
            Some(context) => write!(formatter, "{} in context `{context}`", self.kind),
            None => write!(formatter, "{} in global scope", self.kind),
        }
    }
}

/// Maps key chords to application-defined actions.
///
/// The keymap stores actions but does not execute them. Single-chord
/// resolution is allocation-free; sequence resolution appends to the
/// caller-owned [`KeySequenceState`], which may allocate until its capacity
/// grows. The application passes its active [`KeyContextStack`] and handles
/// the returned action.
///
/// Eligibility and precedence:
/// 1. The binding's `when` expression must evaluate to `true`, when present.
/// 2. A binding in an active context beats a global binding.
/// 3. Within the same scope, the most recently registered binding wins.
///
/// For multi-chord sequences, an exact match at the current chord wins over a
/// longer prefix. A prefix in an active context still beats an exact global
/// binding, because contextual bindings shadow global ones.
///
/// [`Keymap::resolve`] handles exact single-chord bindings only.
/// [`Keymap::resolve_sequence`] handles both single chords and sequences and
/// updates a [`KeySequenceState`]. Both skip bindings with a `when`
/// expression; [`Keymap::resolve_with_conditions`] and
/// [`Keymap::resolve_sequence_with_conditions`] evaluate conditions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap<A> {
    bindings: Vec<Binding<A>>,
}

impl<A> Default for Keymap<A> {
    fn default() -> Self {
        Self {
            bindings: Vec::new(),
        }
    }
}

impl<A> Keymap<A> {
    /// Creates an empty keymap.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a global single-chord binding.
    ///
    /// Returns the keymap for chaining. A later registration for the same
    /// chord and scope overrides earlier ones during resolution.
    pub fn bind(&mut self, chord: impl Into<KeyChord>, action: A) -> &mut Self {
        self.bind_sequence(KeySequence::from(chord.into()), action)
    }

    /// Registers a global chord-sequence binding.
    ///
    /// An empty sequence is ignored because it can never complete. A later
    /// registration for the same chord and scope overrides earlier ones during
    /// resolution.
    pub fn bind_sequence(&mut self, sequence: impl Into<KeySequence>, action: A) -> &mut Self {
        self.bind_sequence_conditioned(sequence, None, action)
    }

    /// Registers a global single-chord binding gated by `when`.
    ///
    /// The binding is considered only by the condition-aware resolution
    /// methods, and only while `when` evaluates to `true`.
    pub fn bind_when(
        &mut self,
        chord: impl Into<KeyChord>,
        when: WhenExpr,
        action: A,
    ) -> &mut Self {
        self.bind_sequence_conditioned(KeySequence::from(chord.into()), Some(when), action)
    }

    /// Registers a global chord-sequence binding gated by `when`.
    ///
    /// An empty sequence is ignored because it can never complete.
    pub fn bind_sequence_when(
        &mut self,
        sequence: impl Into<KeySequence>,
        when: WhenExpr,
        action: A,
    ) -> &mut Self {
        self.bind_sequence_conditioned(sequence, Some(when), action)
    }

    fn bind_sequence_conditioned(
        &mut self,
        sequence: impl Into<KeySequence>,
        when: Option<WhenExpr>,
        action: A,
    ) -> &mut Self {
        let sequence = sequence.into();
        if sequence.is_empty() {
            return self;
        }
        self.bindings.push(Binding {
            context: None,
            sequence,
            when,
            action,
        });
        self
    }

    /// Registers a single-chord binding active only while `context` is in the
    /// context stack.
    pub fn bind_in(
        &mut self,
        context: impl Into<String>,
        chord: impl Into<KeyChord>,
        action: A,
    ) -> &mut Self {
        self.bind_sequence_in(context, KeySequence::from(chord.into()), action)
    }

    /// Registers a contextual single-chord binding gated by `when`.
    pub fn bind_in_when(
        &mut self,
        context: impl Into<String>,
        chord: impl Into<KeyChord>,
        when: WhenExpr,
        action: A,
    ) -> &mut Self {
        self.bind_sequence_conditioned_in(
            context,
            KeySequence::from(chord.into()),
            Some(when),
            action,
        )
    }

    /// Registers a chord-sequence binding active only while `context` is in
    /// the context stack.
    ///
    /// An empty sequence is ignored because it can never complete.
    pub fn bind_sequence_in(
        &mut self,
        context: impl Into<String>,
        sequence: impl Into<KeySequence>,
        action: A,
    ) -> &mut Self {
        self.bind_sequence_conditioned_in(context, sequence, None, action)
    }

    /// Registers a contextual chord-sequence binding gated by `when`.
    ///
    /// An empty sequence is ignored because it can never complete.
    pub fn bind_sequence_in_when(
        &mut self,
        context: impl Into<String>,
        sequence: impl Into<KeySequence>,
        when: WhenExpr,
        action: A,
    ) -> &mut Self {
        self.bind_sequence_conditioned_in(context, sequence, Some(when), action)
    }

    fn bind_sequence_conditioned_in(
        &mut self,
        context: impl Into<String>,
        sequence: impl Into<KeySequence>,
        when: Option<WhenExpr>,
        action: A,
    ) -> &mut Self {
        let sequence = sequence.into();
        if sequence.is_empty() {
            return self;
        }
        self.bindings.push(Binding {
            context: Some(context.into()),
            sequence,
            when,
            action,
        });
        self
    }

    /// Removes all bindings.
    pub fn clear(&mut self) {
        self.bindings.clear();
    }

    /// Maps every binding's action into a new action type while preserving
    /// registration order, contexts, chord sequences, and `when` expressions.
    ///
    /// This lets applications load a parsed [`Keymap<String>`] (for example
    /// from TOML) and convert action identifiers into boxed
    /// [`crate::runtime::KeyAction`]s or typed commands in one pass, failing
    /// cleanly on any unknown action name.
    pub fn try_map_actions<B, E>(
        &self,
        mut map: impl FnMut(&A) -> Result<B, E>,
    ) -> Result<Keymap<B>, E> {
        let mut bindings = Vec::with_capacity(self.bindings.len());
        for binding in &self.bindings {
            bindings.push(Binding {
                context: binding.context.clone(),
                sequence: binding.sequence.clone(),
                when: binding.when.clone(),
                action: map(&binding.action)?,
            });
        }
        Ok(Keymap { bindings })
    }

    /// Merges `layer` on top of this keymap.
    ///
    /// A layer binding replaces every existing binding with the same context,
    /// sequence, and [`Binding::when`] expression. Bindings with a different
    /// context or condition remain, so a conditional user binding can layer
    /// over an unconditional default and win only while its condition holds.
    /// Later merges therefore take precedence over earlier ones.
    ///
    /// Overlay duplicates are collapsed in layer order. This method does not
    /// reject prefix conflicts across layers; call [`Keymap::validate`] after
    /// merging when a loader must enforce that rule.
    pub fn merge(&mut self, layer: Keymap<A>) -> &mut Self {
        for binding in layer.bindings {
            self.overlay_binding(
                binding.context,
                binding.sequence,
                binding.when,
                binding.action,
            );
        }
        self
    }

    /// Appends a binding after replacing the exact context/sequence/condition
    /// triple, if present.
    ///
    /// This is the shared implementation behind [`Keymap::merge`] and the TOML
    /// overlay loader. The sequence must be non-empty.
    pub(crate) fn overlay_binding(
        &mut self,
        context: Option<String>,
        sequence: KeySequence,
        when: Option<WhenExpr>,
        action: A,
    ) -> &mut Self {
        if sequence.is_empty() {
            return self;
        }
        self.bindings.retain(|existing| {
            existing.context.as_deref() != context.as_deref()
                || existing.sequence != sequence
                || existing.when != when
        });
        self.bindings.push(Binding {
            context,
            sequence,
            when,
            action,
        });
        self
    }

    /// Merges `layers` in order, with later layers taking precedence.
    ///
    /// See [`Keymap::merge`] for the replacement rule.
    pub fn merge_layers<I>(&mut self, layers: I) -> &mut Self
    where
        I: IntoIterator<Item = Keymap<A>>,
    {
        for layer in layers {
            self.merge(layer);
        }
        self
    }

    /// Removes every global binding for `chord`, regardless of its `when`
    /// expression.
    ///
    /// Contextual bindings are untouched. Use [`Keymap::unbind_in`] to remove
    /// a contextual chord, or [`Keymap::unbind_when`] to remove only a binding
    /// with one exact condition. Rebinding after unbinding appends at the end,
    /// so it wins over any remaining binding in the same scope.
    pub fn unbind(&mut self, chord: impl Into<KeyChord>) -> &mut Self {
        self.unbind_sequence(KeySequence::from(chord.into()))
    }

    /// Removes every global binding for `sequence`, regardless of its `when`
    /// expression.
    ///
    /// Contextual bindings are untouched. An empty or unregistered sequence is
    /// a no-op. This is a local removal: when layering a user override, merge
    /// first and then unbind so a default cannot be re-added by the merge.
    pub fn unbind_sequence(&mut self, sequence: impl Into<KeySequence>) -> &mut Self {
        let sequence = sequence.into();
        self.bindings
            .retain(|binding| binding.context.is_some() || binding.sequence != sequence);
        self
    }

    /// Removes every binding for `chord` in `context`, regardless of its
    /// `when` expression.
    ///
    /// Global bindings are untouched. Use [`Keymap::unbind`] for the global
    /// scope.
    pub fn unbind_in(
        &mut self,
        context: impl Into<String>,
        chord: impl Into<KeyChord>,
    ) -> &mut Self {
        self.unbind_sequence_in(context, KeySequence::from(chord.into()))
    }

    /// Removes every binding for `sequence` in `context`, regardless of its
    /// `when` expression.
    ///
    /// Global bindings are untouched. An empty or unregistered sequence is a
    /// no-op.
    pub fn unbind_sequence_in(
        &mut self,
        context: impl Into<String>,
        sequence: impl Into<KeySequence>,
    ) -> &mut Self {
        let context = context.into();
        let sequence = sequence.into();
        self.bindings.retain(|binding| {
            binding.context.as_deref() != Some(context.as_str()) || binding.sequence != sequence
        });
        self
    }

    /// Removes the global binding for `chord` whose `when` expression equals
    /// `when`.
    ///
    /// Unconditional bindings and bindings with a different condition are
    /// kept, as are all contextual bindings. Unlike [`Keymap::unbind`], this
    /// method does not remove conditional variants that the caller did not
    /// name.
    pub fn unbind_when(&mut self, chord: impl Into<KeyChord>, when: &WhenExpr) -> &mut Self {
        self.unbind_sequence_when(KeySequence::from(chord.into()), when)
    }

    /// Removes the global binding for `sequence` whose `when` expression
    /// equals `when`.
    ///
    /// Unconditional bindings and bindings with a different condition are
    /// kept. Contextual bindings are untouched.
    pub fn unbind_sequence_when(
        &mut self,
        sequence: impl Into<KeySequence>,
        when: &WhenExpr,
    ) -> &mut Self {
        let sequence = sequence.into();
        self.bindings.retain(|binding| {
            binding.context.is_some()
                || binding.sequence != sequence
                || binding.when.as_ref() != Some(when)
        });
        self
    }

    /// Removes the binding for `chord` in `context` whose `when` expression
    /// equals `when`.
    ///
    /// Global bindings, unconditional contextual bindings, and bindings with a
    /// different condition are kept.
    pub fn unbind_in_when(
        &mut self,
        context: impl Into<String>,
        chord: impl Into<KeyChord>,
        when: &WhenExpr,
    ) -> &mut Self {
        self.unbind_sequence_in_when(context, KeySequence::from(chord.into()), when)
    }

    /// Removes the binding for `sequence` in `context` whose `when` expression
    /// equals `when`.
    ///
    /// Global bindings, unconditional contextual bindings, and bindings with a
    /// different condition are kept.
    pub fn unbind_sequence_in_when(
        &mut self,
        context: impl Into<String>,
        sequence: impl Into<KeySequence>,
        when: &WhenExpr,
    ) -> &mut Self {
        let context = context.into();
        let sequence = sequence.into();
        self.bindings.retain(|binding| {
            binding.context.as_deref() != Some(context.as_str())
                || binding.sequence != sequence
                || binding.when.as_ref() != Some(when)
        });
        self
    }

    /// Returns the registered bindings in registration order.
    pub fn bindings(&self) -> &[Binding<A>] {
        &self.bindings
    }

    /// Returns a display hint for the shortcut that currently reaches `action`.
    ///
    /// This is a projection for menus and command palettes, not a second
    /// resolver. A binding is considered only when its context is active and
    /// its `when` expression is true under `conditions`. Active-context
    /// bindings beat global bindings; within the same scope the shortest
    /// reachable sequence wins, and later registrations win among equal
    /// lengths. Returned hints use [`KeySequence`]'s `Display` form, for
    /// example `Ctrl+S` or `Ctrl+K Ctrl+S`.
    ///
    /// A candidate is accepted only if replaying its full sequence from a
    /// fresh [`KeySequenceState`] with the supplied contexts and conditions
    /// returns this exact action. This rejects hints shadowed by an exact
    /// binding or a prefix that dispatches another action. Live editor state
    /// is not modeled: an already-pending prefix and sequence timeouts are
    /// intentionally ignored, so the application should recompute after
    /// keymap, context, or condition changes.
    ///
    /// Returns `None` when `action` has no eligible, reachable binding.
    pub fn shortcut_hint(
        &self,
        action: &A,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
    ) -> Option<String>
    where
        A: PartialEq,
    {
        for contextual in [true, false] {
            let mut candidate: Option<&Binding<A>> = None;
            for binding in self.bindings.iter().rev() {
                if binding.context.is_some() != contextual
                    || binding.action() != action
                    || !binding.is_active(contexts, Some(conditions))
                {
                    continue;
                }
                if candidate.is_some_and(|best| binding.sequence.len() >= best.sequence.len()) {
                    continue;
                }
                if self.sequence_resolves_to(
                    binding.sequence.as_slice(),
                    action,
                    contexts,
                    conditions,
                ) {
                    candidate = Some(binding);
                }
            }
            if let Some(binding) = candidate {
                return Some(binding.sequence.to_string());
            }
        }
        None
    }

    fn sequence_resolves_to(
        &self,
        sequence: &[KeyChord],
        action: &A,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
    ) -> bool
    where
        A: PartialEq,
    {
        let mut state = KeySequenceState::new();
        let last = sequence.len().saturating_sub(1);
        for (index, chord) in sequence.iter().copied().enumerate() {
            match self.resolve_sequence_with_conditions(contexts, conditions, chord, &mut state) {
                KeySequenceResult::Pending if index < last => {}
                KeySequenceResult::Action(resolved) if index == last => return resolved == action,
                _ => return false,
            }
        }
        false
    }

    /// Returns `true` when no bindings are registered.
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    /// Returns the number of registered bindings.
    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    /// Returns duplicate and prefix conflicts in each scope.
    ///
    /// Bindings in different contexts, or one global and one contextual
    /// binding, may share a sequence or prefix. Bindings with different
    /// [`Binding::when`] expressions are also allowed to overlap because they
    /// may be mutually exclusive at runtime; when both are active, the later
    /// registration wins. The returned conflicts are ordered by registration
    /// index.
    pub fn conflicts(&self) -> Vec<KeymapConflict> {
        let mut conflicts = Vec::new();
        for first in 0..self.bindings.len() {
            for second in (first + 1)..self.bindings.len() {
                let first_binding = &self.bindings[first];
                let second_binding = &self.bindings[second];
                if first_binding.context != second_binding.context
                    || first_binding.when != second_binding.when
                {
                    continue;
                }
                let context = first_binding.context.clone();
                if first_binding.sequence == second_binding.sequence {
                    conflicts.push(KeymapConflict {
                        context,
                        kind: KeymapConflictKind::Duplicate {
                            first,
                            second,
                            sequence: first_binding.sequence.clone(),
                        },
                    });
                } else if first_binding
                    .sequence
                    .starts_with(second_binding.sequence.as_slice())
                {
                    conflicts.push(KeymapConflict {
                        context,
                        kind: KeymapConflictKind::Prefix {
                            prefix_binding: second,
                            longer_binding: first,
                            prefix: second_binding.sequence.clone(),
                            longer: first_binding.sequence.clone(),
                        },
                    });
                } else if second_binding
                    .sequence
                    .starts_with(first_binding.sequence.as_slice())
                {
                    conflicts.push(KeymapConflict {
                        context,
                        kind: KeymapConflictKind::Prefix {
                            prefix_binding: first,
                            longer_binding: second,
                            prefix: first_binding.sequence.clone(),
                            longer: second_binding.sequence.clone(),
                        },
                    });
                }
            }
        }
        conflicts
    }

    /// Returns the first duplicate or prefix conflict, if any.
    pub fn validate(&self) -> Option<KeymapConflict> {
        self.conflicts().into_iter().next()
    }

    /// Resolves `chord` as an exact single-chord binding against the active
    /// contexts.
    ///
    /// Multi-chord bindings are ignored; use [`Keymap::resolve_sequence`] for
    /// those. A [`Binding::when`] expression is evaluated against an empty
    /// condition set: an expression that refers to a condition cannot hold
    /// without one, while an expression that needs no condition still
    /// governs the binding. Use [`Keymap::resolve_with_conditions`] to
    /// evaluate conditions against the application's condition set.
    ///
    /// Active-context bindings take precedence over global bindings, and a
    /// binding in a deeper active context takes precedence over one in a
    /// shallower context. With no matching binding, returns `None`.
    pub fn resolve<'a>(
        &'a self,
        contexts: &KeyContextStack,
        chord: impl Into<KeyChord>,
    ) -> Option<&'a A> {
        self.resolve_internal(contexts, None, chord.into())
    }

    /// Resolves an exact single-chord binding against active contexts and
    /// conditions.
    ///
    /// A binding is eligible only when its context is active and its `when`
    /// expression evaluates to `true` against `conditions`. Unconditional
    /// bindings remain eligible. Contextual eligibility still takes
    /// precedence over global eligibility, and a binding in a deeper active
    /// context takes precedence over one in a shallower context.
    pub fn resolve_with_conditions<'a>(
        &'a self,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
        chord: impl Into<KeyChord>,
    ) -> Option<&'a A> {
        self.resolve_internal(contexts, Some(conditions), chord.into())
    }

    /// Resolves an exact single-chord binding unless an IME composition owns
    /// the keyboard.
    ///
    /// While `ime_composing` is true this returns `None` without consulting
    /// the keymap, so an application can route the key to its text editor or
    /// leave it to the platform IME instead of running a shortcut. Pending
    /// sequence state is unaffected; use
    /// [`Keymap::resolve_sequence_with_composition`] when sequences are in
    /// use.
    pub fn resolve_with_composition<'a>(
        &'a self,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
        ime_composing: bool,
        chord: impl Into<KeyChord>,
    ) -> Option<&'a A> {
        if ime_composing {
            return None;
        }
        self.resolve_with_conditions(contexts, conditions, chord)
    }

    fn resolve_internal<'a>(
        &'a self,
        contexts: &KeyContextStack,
        conditions: Option<&KeyConditions>,
        chord: KeyChord,
    ) -> Option<&'a A> {
        let mut global = None;
        let mut scoped: Option<(usize, &A)> = None;
        for binding in self.bindings.iter().rev() {
            if binding.sequence.len() != 1 || binding.sequence.as_slice()[0] != chord {
                continue;
            }
            if !binding.is_active(contexts, conditions) {
                continue;
            }
            match binding.context.as_deref() {
                Some(context) => {
                    // The innermost active context wins: a binding in a
                    // deeper context shadows one in a shallower context.
                    // Equal depths keep the later registration, which is
                    // what the reverse scan finds first.
                    let depth = contexts.depth(context).unwrap_or(0);
                    if scoped.is_none_or(|(best, _)| depth > best) {
                        scoped = Some((depth, &binding.action));
                    }
                }
                None => {
                    if global.is_none() {
                        global = Some(&binding.action);
                    }
                }
            }
        }
        scoped.map(|(_, action)| action).or(global)
    }

    /// Resolves one chord through a possibly multi-chord binding sequence.
    ///
    /// The state records chords already consumed. On [`KeySequenceResult::Action`]
    /// or [`KeySequenceResult::Cancelled`], the pending prefix is cleared. On
    /// [`KeySequenceResult::Pending`], the chord is consumed and the state
    /// waits for more. On [`KeySequenceResult::Ignored`], nothing matched.
    ///
    /// The candidates are ranked in this order: an exact match in an active
    /// context, then a contextual prefix, then a global exact match, then a
    /// global prefix. Among exact contextual matches the deepest active
    /// context wins. An exact match always beats a prefix, whatever the depth,
    /// so a shallow context can answer a chord while a deeper context waits to
    /// extend the same chords into a longer sequence. After `Cancelled`, the
    /// application may call this method again with the same chord to treat it
    /// as the start of a fresh sequence.
    ///
    /// If `state` has a timeout, it is checked against the sequence clock before
    /// `chord` is consumed. An expired prefix is discarded, so this chord
    /// starts a fresh sequence instead of extending the stale one.
    ///
    /// A [`Binding::when`] expression is evaluated against an empty condition
    /// set, like [`Keymap::resolve`]: an expression that refers to a
    /// condition cannot hold without one. Use
    /// [`Keymap::resolve_sequence_with_conditions`] to evaluate conditions.
    pub fn resolve_sequence<'a>(
        &'a self,
        contexts: &KeyContextStack,
        chord: impl Into<KeyChord>,
        state: &mut KeySequenceState,
    ) -> KeySequenceResult<'a, A> {
        self.resolve_sequence_at(contexts, chord, state, state.now())
    }

    /// Resolves one chord through a sequence using `now` for timeout checks.
    ///
    /// This is the clock-injected counterpart to
    /// [`Keymap::resolve_sequence`]. It does not read the wall clock, so
    /// deterministic harnesses can advance time explicitly. All other rules,
    /// including context precedence and pending-state clearing, are identical.
    pub fn resolve_sequence_at<'a>(
        &'a self,
        contexts: &KeyContextStack,
        chord: impl Into<KeyChord>,
        state: &mut KeySequenceState,
        now: Instant,
    ) -> KeySequenceResult<'a, A> {
        self.resolve_sequence_internal_at(contexts, None, chord.into(), state, now)
    }

    /// Resolves one chord through a possibly multi-chord binding sequence,
    /// evaluating each binding's [`Binding::when`] expression.
    ///
    /// Pending state is kept between calls; conditions are evaluated afresh
    /// for each chord, so a prefix that becomes ineligible cancels the
    /// sequence. The timeout behavior and other sequence rules are identical
    /// to [`Keymap::resolve_sequence`]. Among exact matches, a binding in a
    /// deeper active context takes precedence over one in a shallower context;
    /// an exact match beats a longer prefix at any depth.
    pub fn resolve_sequence_with_conditions<'a>(
        &'a self,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
        chord: impl Into<KeyChord>,
        state: &mut KeySequenceState,
    ) -> KeySequenceResult<'a, A> {
        self.resolve_sequence_with_conditions_at(contexts, conditions, chord, state, state.now())
    }

    /// Resolves one conditional chord using `now` for timeout checks.
    ///
    /// This is the clock-injected counterpart to
    /// [`Keymap::resolve_sequence_with_conditions`]. It does not read the wall
    /// clock, so deterministic harnesses can advance time explicitly.
    pub fn resolve_sequence_with_conditions_at<'a>(
        &'a self,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
        chord: impl Into<KeyChord>,
        state: &mut KeySequenceState,
        now: Instant,
    ) -> KeySequenceResult<'a, A> {
        self.resolve_sequence_internal_at(contexts, Some(conditions), chord.into(), state, now)
    }

    /// Resolves one chord through a sequence unless an IME composition owns
    /// the keyboard.
    ///
    /// While `ime_composing` is true this clears any pending sequence and
    /// returns [`KeySequenceResult::Ignored`] without consulting the keymap.
    /// Clearing prevents a chord typed before composition from combining with
    /// a chord typed after it. The caller is expected to route the key to its
    /// text editor or IME.
    pub fn resolve_sequence_with_composition<'a>(
        &'a self,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
        ime_composing: bool,
        chord: impl Into<KeyChord>,
        state: &mut KeySequenceState,
    ) -> KeySequenceResult<'a, A> {
        self.resolve_sequence_with_composition_at(
            contexts,
            conditions,
            ime_composing,
            chord,
            state,
            state.now(),
        )
    }

    /// Resolve composition and prefix timeout against the application's monotonic clock.
    pub fn resolve_sequence_with_composition_at<'a>(
        &'a self,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
        ime_composing: bool,
        chord: impl Into<KeyChord>,
        state: &mut KeySequenceState,
        now: Instant,
    ) -> KeySequenceResult<'a, A> {
        if ime_composing {
            state.clear();
            return KeySequenceResult::Ignored;
        }
        self.resolve_sequence_with_conditions_at(contexts, conditions, chord, state, now)
    }

    /// Resolves one chord through the sequence rules.
    ///
    /// The scan keeps four independent candidates: an exact contextual match
    /// (with the depth of its context), whether any contextual prefix matches,
    /// a global exact match, and whether any global prefix matches. The result
    /// is chosen in that order, so depth only breaks ties between exact
    /// contextual matches and never promotes a prefix over an exact match.
    fn resolve_sequence_internal_at<'a>(
        &'a self,
        contexts: &KeyContextStack,
        conditions: Option<&KeyConditions>,
        chord: KeyChord,
        state: &mut KeySequenceState,
        now: Instant,
    ) -> KeySequenceResult<'a, A> {
        state.expire_at(now);
        let previous_len = state.pending.len();
        state.pending.push(chord);
        let pending = state.pending.as_slice();

        let mut active_exact: Option<(usize, &A)> = None;
        let mut active_prefix = false;
        let mut global_exact = None;
        let mut global_prefix = false;

        for binding in self.bindings.iter().rev() {
            if !binding.sequence.starts_with(pending) {
                continue;
            }
            if !binding.is_active(contexts, conditions) {
                continue;
            }
            let exact = binding.sequence.len() == pending.len();
            match binding.context.as_deref() {
                Some(context) => {
                    if exact {
                        // The innermost active context wins, so the scan
                        // continues instead of stopping at the first match.
                        let depth = contexts.depth(context).unwrap_or(0);
                        if active_exact.is_none_or(|(best, _)| depth > best) {
                            active_exact = Some((depth, &binding.action));
                        }
                    } else {
                        active_prefix = true;
                    }
                }
                None => {
                    if exact {
                        if global_exact.is_none() {
                            global_exact = Some(&binding.action);
                        }
                    } else {
                        global_prefix = true;
                    }
                }
            }
        }

        if let Some((_, action)) = active_exact {
            state.clear();
            return KeySequenceResult::Action(action);
        }
        if active_prefix {
            state.last_chord_at = Some(now);
            return KeySequenceResult::Pending;
        }
        if let Some(action) = global_exact {
            state.clear();
            return KeySequenceResult::Action(action);
        }
        if global_prefix {
            state.last_chord_at = Some(now);
            return KeySequenceResult::Pending;
        }

        state.clear();
        if previous_len == 0 {
            KeySequenceResult::Ignored
        } else {
            KeySequenceResult::Cancelled
        }
    }
}
