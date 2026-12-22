//! Loading keymaps from TOML files.
//!
//! The file format is an ordered list of bindings and unbind entries:
//!
//! ```toml
//! [[bindings]]
//! key = "ctrl+k"
//! action = "open-actions"
//! context = "shell"
//!
//! [[bindings]]
//! keys = ["ctrl+k", "ctrl+s"]
//! action = "save-all"
//! when = "editorFocus && !modalOpen"
//!
//! [[bindings]]
//! key = "ctrl+k"
//! unbind = true
//!
//! [[bindings]]
//! key = "tab"
//! action = "focus-next"
//! ```
//!
//! Use `key` for one chord or `keys` for a chord sequence. Exactly one of the
//! two must be present. `context` is optional; omitting it creates a global
//! binding. `when` is an optional boolean expression over named conditions;
//! conditional bindings are only considered by the condition-aware resolution
//! methods. Action names are application-defined strings passed to the
//! loader's action parser; the keymap library does not reserve any action
//! names.
//!
//! `unbind = true` removes matching bindings instead of adding one, and must
//! not be combined with `action`. Without `when` it removes every condition
//! variant of the sequence in the scope; with `when` it removes only that
//! exact condition. Entries apply in file order, so a later binding can add
//! the shortcut back. [`Keymap::apply_toml`] applies a file to an existing
//! keymap, which lets a user layer remove or replace defaults; a binding
//! replaces an existing exact context/sequence/condition triple.
//!
//! Unknown fields, duplicate modifiers, unknown keys, empty actions, empty
//! sequences, malformed `when` expressions, duplicate effective bindings with
//! the same condition in one scope, and prefix conflicts with the same
//! condition are rejected instead of being silently ignored.
//!
//! [`Keymap::to_toml`] writes the effective bindings back, using a
//! caller-supplied action-name mapper and preserving binding order, contexts,
//! sequences, and conditions. It does not emit an unbind history; the output
//! is a standalone keymap that produces the same resolution.

use serde::{Deserialize, Serialize};

use crate::{
    KeyChord, KeySequence, Keymap, KeymapConflict, KeymapConflictKind, WhenExpr, WhenExprParseError,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeymapFile {
    #[serde(default)]
    bindings: Vec<BindingFile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BindingFile {
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    keys: Option<Vec<String>>,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    unbind: bool,
    #[serde(default)]
    context: Option<String>,
    #[serde(default)]
    when: Option<String>,
}

enum KeymapEntry<A> {
    Bind {
        context: Option<String>,
        sequence: KeySequence,
        when: Option<WhenExpr>,
        action: A,
    },
    Unbind {
        context: Option<String>,
        sequence: KeySequence,
        when: Option<WhenExpr>,
    },
}

/// An error from loading a TOML keymap.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum KeymapConfigError {
    /// The input was not valid TOML for the keymap schema.
    #[error("invalid keymap TOML: {0}")]
    Toml(#[from] toml::de::Error),
    /// A binding contained an invalid chord.
    #[error("binding {}: invalid chord `{chord}`: {source}", .binding + 1)]
    Chord {
        /// Zero-based binding index.
        binding: usize,
        /// The original chord text.
        chord: String,
        /// The parsing failure.
        #[source]
        source: crate::KeyChordParseError,
    },
    /// A binding's `when` expression failed to parse.
    #[error("binding {}: invalid when expression: {source}", .binding + 1)]
    When {
        /// Zero-based binding index.
        binding: usize,
        /// The parsing failure.
        #[source]
        source: WhenExprParseError,
    },
    /// A binding's action was empty or only whitespace.
    #[error("binding {}: action must not be empty", .binding + 1)]
    EmptyAction {
        /// Zero-based binding index.
        binding: usize,
    },
    /// A binding entry had no `action`.
    #[error("binding {}: expected `action`", .binding + 1)]
    MissingAction {
        /// Zero-based binding index.
        binding: usize,
    },
    /// An unbind entry also set `action`.
    #[error("binding {}: `action` cannot be combined with `unbind`", .binding + 1)]
    ActionOnUnbind {
        /// Zero-based binding index.
        binding: usize,
    },
    /// A binding's context was empty or only whitespace.
    #[error("binding {}: context must not be empty", .binding + 1)]
    EmptyContext {
        /// Zero-based binding index.
        binding: usize,
    },
    /// The action parser rejected a binding's action.
    #[error("binding {}: unknown action `{action}`", .binding + 1)]
    UnknownAction {
        /// Zero-based binding index.
        binding: usize,
        /// The action text passed to the parser.
        action: String,
    },
    /// A binding had neither `key` nor `keys`.
    #[error("binding {}: expected `key` or `keys`", .binding + 1)]
    MissingKey {
        /// Zero-based binding index.
        binding: usize,
    },
    /// A binding had both `key` and `keys`.
    #[error("binding {}: `key` and `keys` cannot both be set", .binding + 1)]
    BothKeyAndKeys {
        /// Zero-based binding index.
        binding: usize,
    },
    /// A `keys` array contained no chords.
    #[error("binding {}: `keys` must contain at least one chord", .binding + 1)]
    EmptyKeys {
        /// Zero-based binding index.
        binding: usize,
    },
    /// Two bindings used the same sequence in the same context.
    #[error(
        "binding {}: `{sequence}` duplicates binding {} in {}",
        .second + 1,
        .first + 1,
        conflict_scope(.context)
    )]
    DuplicateBinding {
        /// Zero-based index of the first binding.
        first: usize,
        /// Zero-based index of the repeated binding.
        second: usize,
        /// The shared sequence.
        sequence: KeySequence,
        /// The shared context, or `None` for global bindings.
        context: Option<String>,
    },
    /// One binding's sequence is a strict prefix of another's in the same
    /// context.
    #[error(
        "binding {}: `{prefix}` is a prefix of binding {}'s `{longer}` in {}",
        .prefix_binding + 1,
        .longer_binding + 1,
        conflict_scope(.context)
    )]
    PrefixBinding {
        /// Zero-based index of the shorter binding.
        prefix_binding: usize,
        /// Zero-based index of the longer binding.
        longer_binding: usize,
        /// The shorter sequence.
        prefix: KeySequence,
        /// The longer sequence.
        longer: KeySequence,
        /// The shared context, or `None` for global bindings.
        context: Option<String>,
    },
}

/// Describes the scope a binding conflict happened in.
///
/// A conflict inside a context names the context, and a conflict between
/// global bindings names the global scope.
fn conflict_scope(context: &Option<String>) -> String {
    match context {
        Some(context) => format!("context `{context}`"),
        None => "global scope".to_owned(),
    }
}

/// An error from serializing a [`Keymap`] to TOML.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum KeymapSerializeError {
    /// The action-name mapper returned `None` for a binding.
    #[error("binding {}: action mapper returned no name", .binding + 1)]
    UnmappedAction {
        /// Zero-based binding index.
        binding: usize,
    },
    /// The action-name mapper returned an empty or whitespace-only name.
    #[error("binding {}: action name must not be empty", .binding + 1)]
    EmptyAction {
        /// Zero-based binding index.
        binding: usize,
    },
    /// A binding's context was empty or had surrounding whitespace, so the
    /// loader would not preserve it.
    #[error(
        "binding {}: context must be non-empty without surrounding whitespace",
        .binding + 1
    )]
    InvalidContext {
        /// Zero-based binding index.
        binding: usize,
    },
    /// A binding's condition expression could not be represented as text that
    /// parses back to the same expression.
    #[error("binding {}: when expression cannot be represented as text", .binding + 1)]
    InvalidWhen {
        /// Zero-based binding index.
        binding: usize,
    },
    /// A chord could not be written as text that parses back to the same
    /// chord.
    #[error("binding {}: chord `{chord}` cannot be represented in TOML", .binding + 1)]
    UnrepresentableChord {
        /// Zero-based binding index.
        binding: usize,
        /// The chord that failed round-trip validation.
        chord: KeyChord,
    },
    /// The keymap contains a duplicate or prefix conflict in one scope with
    /// the same condition.
    #[error("cannot serialize conflicting bindings: {0}")]
    Conflict(KeymapConflict),
    /// The generated document could not be serialized.
    #[error("failed to serialize keymap TOML: {0}")]
    Toml(#[from] toml::ser::Error),
}

#[derive(Serialize)]
struct KeymapWrite {
    bindings: Vec<BindingWrite>,
}

#[derive(Serialize)]
struct BindingWrite {
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    keys: Option<Vec<String>>,
    action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    when: Option<String>,
}

impl<A> Keymap<A> {
    /// Loads a standalone keymap from a TOML file.
    ///
    /// `parse_action` maps each action string to an application action.
    /// Returning `None` reports [`KeymapConfigError::UnknownAction`].
    ///
    /// Binding and `unbind = true` entries are applied in file order. An
    /// unbind without `when` removes every condition variant in its scope;
    /// one with `when` removes only that exact variant, so a later binding can
    /// add a shortcut back. Two effective bindings for the same
    /// context/sequence/`when` are rejected rather than resolved by
    /// last-binding-wins. Prefix conflicts after all entries are applied are
    /// rejected too. Bindings with different `when` expressions may overlap.
    ///
    /// To overlay a user file on an existing keymap and remove or replace
    /// defaults, use [`Keymap::apply_toml`] instead.
    ///
    /// ```
    /// use meneau_core::InputKey;
    /// use meneau_ui::{KeyContextStack, Keymap};
    ///
    /// #[derive(Debug, PartialEq, Eq)]
    /// enum Action {
    ///     FocusNext,
    ///     OpenActions,
    /// }
    ///
    /// let source = r#"
    /// [[bindings]]
    /// key = "tab"
    /// action = "focus-next"
    ///
    /// [[bindings]]
    /// key = "ctrl+k"
    /// action = "open-actions"
    /// context = "shell"
    /// "#;
    ///
    /// let keymap = Keymap::from_toml(source, |action| match action {
    ///     "focus-next" => Some(Action::FocusNext),
    ///     "open-actions" => Some(Action::OpenActions),
    ///     _ => None,
    /// })
    /// .unwrap();
    ///
    /// let mut contexts = KeyContextStack::from_iter(["shell"]);
    /// assert_eq!(
    ///     keymap.resolve(&contexts, InputKey::Tab),
    ///     Some(&Action::FocusNext)
    /// );
    /// contexts.replace(std::iter::empty::<&str>());
    /// assert_eq!(
    ///     keymap.resolve(
    ///         &contexts,
    ///         meneau_ui::KeyChord::new(
    ///             InputKey::Character('k'),
    ///             meneau_core::Modifiers::CONTROL
    ///         )
    ///     ),
    ///     None
    /// );
    /// ```
    pub fn from_toml(
        source: &str,
        parse_action: impl FnMut(&str) -> Option<A>,
    ) -> Result<Self, KeymapConfigError> {
        let mut keymap = Self::new();
        keymap.apply_toml_in_place(source, parse_action)?;
        Ok(keymap)
    }

    /// Applies a TOML overlay to this keymap.
    ///
    /// Unlike [`Keymap::from_toml`], this starts from the current bindings.
    /// Entries apply in file order: a binding replaces the existing exact
    /// context/sequence/condition triple, and `unbind = true` removes matching
    /// bindings. This is the configuration-level counterpart to
    /// [`Keymap::merge`] plus [`Keymap::unbind`], and it lets a user layer
    /// remove defaults without the application rewriting the file.
    ///
    /// The update is atomic: on any parse or validation error, this keymap is
    /// unchanged. Applying an overlay clones the keymap, so `A` must be
    /// [`Clone`]. Duplicate effective bindings within one file are rejected
    /// with file entry indices; a binding may intentionally replace a binding
    /// from an earlier layer. Prefix conflicts are validated after all entries
    /// are applied, so their indices refer to the resulting keymap and may
    /// include bindings from earlier layers.
    ///
    /// ```
    /// use meneau_core::{InputKey, Modifiers};
    /// use meneau_ui::{KeyChord, KeyContextStack, Keymap};
    ///
    /// #[derive(Clone, Debug, PartialEq, Eq)]
    /// enum Action {
    ///     Save,
    ///     SaveAll,
    /// }
    ///
    /// let mut keymap = Keymap::from_toml(
    ///     r#"
    /// [[bindings]]
    /// key = "ctrl+s"
    /// action = "save"
    /// "#,
    /// |action| (action == "save").then_some(Action::Save),
    /// )
    /// .unwrap();
    ///
    /// keymap
    ///     .apply_toml(
    ///         r#"
    /// [[bindings]]
    /// key = "ctrl+s"
    /// unbind = true
    ///
    /// [[bindings]]
    /// key = "ctrl+s"
    /// action = "save-all"
    /// "#,
    ///         |action| (action == "save-all").then_some(Action::SaveAll),
    ///     )
    ///     .unwrap();
    ///
    /// let chord = KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL);
    /// assert_eq!(
    ///     keymap.resolve(&KeyContextStack::new(), chord),
    ///     Some(&Action::SaveAll)
    /// );
    /// ```
    pub fn apply_toml(
        &mut self,
        source: &str,
        parse_action: impl FnMut(&str) -> Option<A>,
    ) -> Result<&mut Self, KeymapConfigError>
    where
        A: Clone,
    {
        let mut next = self.clone();
        next.apply_toml_in_place(source, parse_action)?;
        *self = next;
        Ok(self)
    }

    fn apply_toml_in_place(
        &mut self,
        source: &str,
        parse_action: impl FnMut(&str) -> Option<A>,
    ) -> Result<(), KeymapConfigError> {
        let entries = parse_entries(source, parse_action)?;
        reject_duplicate_entries(&entries)?;
        apply_entries(self, entries);
        validate_loaded(self)
    }

    /// Serializes the keymap to TOML.
    ///
    /// `action_name` maps each application action to its configuration name.
    /// Returning `None` reports [`KeymapSerializeError::UnmappedAction`].
    /// Bindings are written in registration order. A one-chord binding uses
    /// `key`; a longer binding uses `keys`. Contexts and `when` expressions
    /// are preserved. The output contains only effective bindings; it does not
    /// emit `unbind` entries, so reloading it reproduces the same resolution
    /// rather than the original layer history.
    ///
    /// The method rejects keymaps that its own loader would reject, including
    /// duplicate/prefix conflicts in one scope with the same condition and
    /// values that cannot round-trip through text. Use [`Keymap::validate`]
    /// to inspect conflicts before serializing.
    ///
    /// ```
    /// use meneau_core::{InputKey, Modifiers};
    /// use meneau_ui::{KeyChord, Keymap, WhenExpr};
    ///
    /// #[derive(Debug, PartialEq, Eq)]
    /// enum Action {
    ///     Save,
    /// }
    ///
    /// let mut keymap = Keymap::new();
    /// keymap.bind_when(
    ///     KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL),
    ///     WhenExpr::parse("editorFocus").unwrap(),
    ///     Action::Save,
    /// );
    ///
    /// let source = keymap
    ///     .to_toml(|action| match action {
    ///         Action::Save => Some("save".to_owned()),
    ///     })
    ///     .unwrap();
    /// assert!(source.contains("key = \"Ctrl+S\""));
    /// assert!(source.contains("when = \"editorFocus\""));
    /// ```
    pub fn to_toml(
        &self,
        mut action_name: impl FnMut(&A) -> Option<String>,
    ) -> Result<String, KeymapSerializeError> {
        if let Some(conflict) = self.validate() {
            return Err(KeymapSerializeError::Conflict(conflict));
        }

        let mut bindings = Vec::with_capacity(self.len());
        for (index, binding) in self.bindings().iter().enumerate() {
            let action = action_name(binding.action())
                .ok_or(KeymapSerializeError::UnmappedAction { binding: index })?;
            let action = action.trim();
            if action.is_empty() {
                return Err(KeymapSerializeError::EmptyAction { binding: index });
            }

            let context = match binding.context() {
                Some(context) if context.is_empty() || context.trim() != context => {
                    return Err(KeymapSerializeError::InvalidContext { binding: index });
                }
                Some(context) => Some(context.to_owned()),
                None => None,
            };

            let when = match binding.when() {
                Some(when) => {
                    let text = when.to_string();
                    match WhenExpr::parse(&text) {
                        Ok(parsed) if &parsed == when => Some(text),
                        _ => return Err(KeymapSerializeError::InvalidWhen { binding: index }),
                    }
                }
                None => None,
            };

            let mut chords = Vec::with_capacity(binding.sequence().len());
            for chord in binding.sequence() {
                let text = chord.to_string();
                match text.parse::<KeyChord>() {
                    Ok(parsed) if parsed.same_key(chord) => chords.push(text),
                    _ => {
                        return Err(KeymapSerializeError::UnrepresentableChord {
                            binding: index,
                            chord: *chord,
                        });
                    }
                }
            }

            let (key, keys) = if chords.len() == 1 {
                let key = chords.pop().expect("binding sequences are non-empty");
                (Some(key), None)
            } else {
                (None, Some(chords))
            };

            bindings.push(BindingWrite {
                key,
                keys,
                action: action.to_owned(),
                context,
                when,
            });
        }

        toml::to_string(&KeymapWrite { bindings }).map_err(KeymapSerializeError::Toml)
    }
}

fn parse_entries<A>(
    source: &str,
    mut parse_action: impl FnMut(&str) -> Option<A>,
) -> Result<Vec<KeymapEntry<A>>, KeymapConfigError> {
    let file: KeymapFile = toml::from_str(source).map_err(KeymapConfigError::Toml)?;
    let mut entries = Vec::with_capacity(file.bindings.len());

    for (index, binding) in file.bindings.into_iter().enumerate() {
        let sequence = parse_binding_sequence(binding.key, binding.keys, index)?;
        let when = match binding.when {
            Some(source) => {
                Some(
                    WhenExpr::parse(&source).map_err(|source| KeymapConfigError::When {
                        binding: index,
                        source,
                    })?,
                )
            }
            None => None,
        };

        if binding.unbind {
            if binding.action.is_some() {
                return Err(KeymapConfigError::ActionOnUnbind { binding: index });
            }
            let context = parse_binding_context(binding.context, index)?;
            entries.push(KeymapEntry::Unbind {
                context,
                sequence,
                when,
            });
        } else {
            let action = binding
                .action
                .ok_or(KeymapConfigError::MissingAction { binding: index })?;
            let action_name = action.trim();
            if action_name.is_empty() {
                return Err(KeymapConfigError::EmptyAction { binding: index });
            }
            let action =
                parse_action(action_name).ok_or_else(|| KeymapConfigError::UnknownAction {
                    binding: index,
                    action: action_name.to_owned(),
                })?;
            let context = parse_binding_context(binding.context, index)?;
            entries.push(KeymapEntry::Bind {
                context,
                sequence,
                when,
                action,
            });
        }
    }

    Ok(entries)
}

fn parse_binding_sequence(
    key: Option<String>,
    keys: Option<Vec<String>>,
    index: usize,
) -> Result<KeySequence, KeymapConfigError> {
    match (key, keys) {
        (Some(_), Some(_)) => Err(KeymapConfigError::BothKeyAndKeys { binding: index }),
        (None, None) => Err(KeymapConfigError::MissingKey { binding: index }),
        (Some(key), None) => {
            let chord = key
                .parse::<KeyChord>()
                .map_err(|source| KeymapConfigError::Chord {
                    binding: index,
                    chord: key,
                    source,
                })?;
            Ok(KeySequence::from(chord))
        }
        (None, Some(keys)) => {
            if keys.is_empty() {
                return Err(KeymapConfigError::EmptyKeys { binding: index });
            }
            let mut chords = Vec::with_capacity(keys.len());
            for key in keys {
                let chord = key
                    .parse::<KeyChord>()
                    .map_err(|source| KeymapConfigError::Chord {
                        binding: index,
                        chord: key,
                        source,
                    })?;
                chords.push(chord);
            }
            Ok(KeySequence::new(chords))
        }
    }
}

fn parse_binding_context(
    context: Option<String>,
    index: usize,
) -> Result<Option<String>, KeymapConfigError> {
    match context {
        Some(context) => {
            let context = context.trim();
            if context.is_empty() {
                return Err(KeymapConfigError::EmptyContext { binding: index });
            }
            Ok(Some(context.to_owned()))
        }
        None => Ok(None),
    }
}

fn reject_duplicate_entries<A>(entries: &[KeymapEntry<A>]) -> Result<(), KeymapConfigError> {
    let mut active: Vec<usize> = Vec::new();

    for (index, entry) in entries.iter().enumerate() {
        match entry {
            KeymapEntry::Bind {
                context,
                sequence,
                when,
                ..
            } => {
                let duplicate = active.iter().copied().find(|&first| match &entries[first] {
                    KeymapEntry::Bind {
                        context: first_context,
                        sequence: first_sequence,
                        when: first_when,
                        ..
                    } => {
                        first_context.as_deref() == context.as_deref()
                            && first_sequence == sequence
                            && first_when == when
                    }
                    KeymapEntry::Unbind { .. } => false,
                });
                if let Some(first) = duplicate {
                    return Err(KeymapConfigError::DuplicateBinding {
                        first,
                        second: index,
                        sequence: sequence.clone(),
                        context: context.clone(),
                    });
                }
                active.push(index);
            }
            KeymapEntry::Unbind {
                context,
                sequence,
                when,
            } => {
                active.retain(|&first| {
                    let KeymapEntry::Bind {
                        context: first_context,
                        sequence: first_sequence,
                        when: first_when,
                        ..
                    } = &entries[first]
                    else {
                        return false;
                    };
                    if first_context.as_deref() != context.as_deref() || first_sequence != sequence
                    {
                        return true;
                    }
                    match when {
                        Some(when) => first_when.as_ref() != Some(when),
                        None => false,
                    }
                });
            }
        }
    }

    Ok(())
}

fn apply_entries<A>(keymap: &mut Keymap<A>, entries: Vec<KeymapEntry<A>>) {
    for entry in entries {
        match entry {
            KeymapEntry::Bind {
                context,
                sequence,
                when,
                action,
            } => {
                keymap.overlay_binding(context, sequence, when, action);
            }
            KeymapEntry::Unbind {
                context,
                sequence,
                when,
            } => match (context, when) {
                (Some(context), Some(when)) => {
                    keymap.unbind_sequence_in_when(context, sequence, &when);
                }
                (Some(context), None) => {
                    keymap.unbind_sequence_in(context, sequence);
                }
                (None, Some(when)) => {
                    keymap.unbind_sequence_when(sequence, &when);
                }
                (None, None) => {
                    keymap.unbind_sequence(sequence);
                }
            },
        }
    }
}

fn validate_loaded<A>(keymap: &Keymap<A>) -> Result<(), KeymapConfigError> {
    if let Some(conflict) = keymap.validate() {
        let context = conflict.context().map(str::to_owned);
        match conflict.kind() {
            KeymapConflictKind::Duplicate {
                first,
                second,
                sequence,
            } => {
                return Err(KeymapConfigError::DuplicateBinding {
                    first: *first,
                    second: *second,
                    sequence: sequence.clone(),
                    context,
                });
            }
            KeymapConflictKind::Prefix {
                prefix_binding,
                longer_binding,
                prefix,
                longer,
            } => {
                return Err(KeymapConfigError::PrefixBinding {
                    prefix_binding: *prefix_binding,
                    longer_binding: *longer_binding,
                    prefix: prefix.clone(),
                    longer: longer.clone(),
                    context,
                });
            }
        }
    }
    Ok(())
}
