//! Key chords, key sequences, chord parsing, and multi-chord sequence state.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;
use std::time::{Duration, Instant};

use meneau_core::{InputKey, Modifiers};

#[cfg(doc)]
use super::Keymap;

/// A key plus the exact modifier state required to trigger it.
///
/// A letter chord matches regardless of the case of the letter. The keyboard
/// layout reports Shift both as a modifier and as the case of the character,
/// so `Ctrl+Shift+S` and `Ctrl+Shift+s` name the same chord. The modifiers
/// still have to match exactly, so `Ctrl+S` and `Ctrl+Shift+S` remain
/// different chords.
#[derive(Clone, Copy, Debug)]
pub struct KeyChord {
    /// The logical key.
    pub key: InputKey,
    /// Modifiers that must be held exactly.
    pub modifiers: Modifiers,
}

impl PartialEq for KeyChord {
    fn eq(&self, other: &Self) -> bool {
        self.modifiers == other.modifiers && keys_match(self.key, other.key)
    }
}

impl Eq for KeyChord {}

impl Hash for KeyChord {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.modifiers.hash(state);
        match self.key {
            InputKey::Character(character) => {
                state.write_u8(0);
                character.to_ascii_lowercase().hash(state);
            }
            key => {
                state.write_u8(1);
                key.hash(state);
            }
        }
    }
}

/// Compares two keys, folding the case of ASCII letters.
fn keys_match(left: InputKey, right: InputKey) -> bool {
    match (left, right) {
        (InputKey::Character(left), InputKey::Character(right)) => {
            left.eq_ignore_ascii_case(&right)
        }
        (left, right) => left == right,
    }
}

impl KeyChord {
    /// Creates a chord from a key and exact modifiers.
    pub const fn new(key: InputKey, modifiers: Modifiers) -> Self {
        Self { key, modifiers }
    }

    /// Creates a chord with no modifiers.
    pub const fn unmodified(key: InputKey) -> Self {
        Self::new(key, Modifiers::NONE)
    }

    /// Returns whether two chords name the same key with the same modifiers,
    /// comparing the character exactly.
    ///
    /// Equality folds the case of a letter, because the keyboard layout
    /// reports Shift both as a modifier and as the case of the character. A
    /// serializer that writes a chord as text and reads it back needs the
    /// stricter comparison: the text has to parse back to the very same
    /// chord, down to the case of the letter.
    pub fn same_key(&self, other: &Self) -> bool {
        self.modifiers == other.modifiers && self.key == other.key
    }
}

impl From<InputKey> for KeyChord {
    fn from(key: InputKey) -> Self {
        Self::unmodified(key)
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (held, name) in [
            (self.modifiers.control, "Ctrl"),
            (self.modifiers.alt, "Alt"),
            (self.modifiers.shift, "Shift"),
            (self.modifiers.meta, "Meta"),
        ] {
            if !held {
                continue;
            }
            if !first {
                formatter.write_str("+")?;
            }
            formatter.write_str(name)?;
            first = false;
        }
        if !first {
            formatter.write_str("+")?;
        }
        match self.key {
            InputKey::ArrowUp => formatter.write_str("Up"),
            InputKey::ArrowDown => formatter.write_str("Down"),
            InputKey::ArrowLeft => formatter.write_str("Left"),
            InputKey::ArrowRight => formatter.write_str("Right"),
            InputKey::PageUp => formatter.write_str("PageUp"),
            InputKey::PageDown => formatter.write_str("PageDown"),
            InputKey::Home => formatter.write_str("Home"),
            InputKey::End => formatter.write_str("End"),
            InputKey::Backspace => formatter.write_str("Backspace"),
            InputKey::Delete => formatter.write_str("Delete"),
            InputKey::Escape => formatter.write_str("Escape"),
            InputKey::Tab => formatter.write_str("Tab"),
            InputKey::Enter => formatter.write_str("Enter"),
            InputKey::Space => formatter.write_str("Space"),
            InputKey::Function(number) => write!(formatter, "F{number}"),
            InputKey::Character('+') => formatter.write_str("Plus"),
            InputKey::Character(character) => {
                // The parser folds one character back to its lowercase form,
                // so the uppercase form is only usable when it stays a single
                // character. 'ß' uppercases to "SS", which would name no key,
                // so it is emitted as it is.
                let mut uppercase = character.to_uppercase();
                match (uppercase.next(), uppercase.next()) {
                    (Some(upper), None) => write!(formatter, "{upper}"),
                    _ => write!(formatter, "{character}"),
                }
            }
            // A key this crate does not know about has no printable name.
            _ => formatter.write_str("Unknown"),
        }
    }
}

impl FromStr for KeyChord {
    type Err = KeyChordParseError;

    /// Parses a chord such as `Ctrl+Shift+K`, `Tab`, or `Escape`.
    ///
    /// Modifier names are case-insensitive and accept `Ctrl`/`Control`,
    /// `Shift`, `Alt`/`Option`, and `Meta`/`Cmd`/`Command`/`Super`/`Win`/`Windows`.
    /// The final `+`-separated part is the key. Named keys are `Tab`, `Enter`
    /// (or `Return`), `Space`, `Escape` (or `Esc`), `Up`/`ArrowUp`,
    /// `Down`/`ArrowDown`, `Left`/`ArrowLeft`, `Right`/`ArrowRight`,
    /// `PageUp`/`Page-Up`, `PageDown`/`Page-Down`, `Home`, `End`,
    /// `Backspace`, `Delete` (or `Del`), and `Plus`. Key names are
    /// case-insensitive too. Other
    /// single-character keys are accepted; a character whose lowercase form is
    /// one character is folded to it, so ASCII letters and most accented
    /// letters are normalized to lowercase and `Display` parses back to the
    /// same chord.
    ///
    /// A literal `+` key must be written as `Plus` because `+` separates
    /// modifiers.
    ///
    /// ```
    /// use std::str::FromStr;
    ///
    /// use meneau_core::{InputKey, Modifiers};
    /// use meneau_ui::KeyChord;
    ///
    /// let chord = KeyChord::from_str("Ctrl+Shift+k").unwrap();
    /// assert_eq!(chord.key, InputKey::Character('k'));
    /// assert!(chord.modifiers.control);
    /// assert!(chord.modifiers.shift);
    /// assert!(!chord.modifiers.alt);
    /// ```
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        if value.is_empty() {
            return Err(KeyChordParseError::Empty);
        }

        let (modifier_source, key_name) = match value.rsplit_once('+') {
            Some((modifiers, key)) => (Some(modifiers), key.trim()),
            None => (None, value),
        };
        if key_name.is_empty() {
            return Err(KeyChordParseError::EmptyKey);
        }

        let mut modifiers = Modifiers::NONE;
        if let Some(source) = modifier_source {
            for name in source.split('+').map(str::trim) {
                if name.is_empty() {
                    return Err(KeyChordParseError::EmptyModifier);
                }
                set_modifier(&mut modifiers, name)?;
            }
        }

        Ok(Self {
            key: parse_key(key_name)?,
            modifiers,
        })
    }
}

/// An error from parsing a [`KeyChord`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum KeyChordParseError {
    /// The chord string was empty or only whitespace.
    #[error("chord must not be empty")]
    Empty,
    /// The key after the final `+` was empty.
    #[error("chord is missing a key after `+`")]
    EmptyKey,
    /// A modifier was empty, as in `Ctrl++K`.
    #[error("chord contains an empty modifier")]
    EmptyModifier,
    /// A modifier name was not recognized.
    #[error("unknown modifier `{name}`")]
    UnknownModifier {
        /// The unrecognized modifier text.
        name: String,
    },
    /// The same modifier appeared more than once.
    #[error("modifier `{modifier}` appears more than once")]
    DuplicateModifier {
        /// The canonical modifier name, such as `Ctrl`.
        modifier: &'static str,
    },
    /// The key name was not recognized.
    #[error("unknown key `{name}`")]
    UnknownKey {
        /// The unrecognized key text.
        name: String,
    },
}

/// Folds one key character to its lowercase form.
///
/// A character whose lowercase form is more than one character is kept as it
/// is, so the fold is always reversible through the `Display` implementation.
fn fold_case(character: char) -> char {
    let mut lower = character.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(single), None) => single,
        _ => character,
    }
}

fn set_modifier(modifiers: &mut Modifiers, name: &str) -> Result<(), KeyChordParseError> {
    let lower = name.to_ascii_lowercase();
    let (held, canonical) = match lower.as_str() {
        "ctrl" | "control" => (&mut modifiers.control, "Ctrl"),
        "shift" => (&mut modifiers.shift, "Shift"),
        "alt" | "option" => (&mut modifiers.alt, "Alt"),
        "meta" | "cmd" | "command" | "super" | "win" | "windows" => (&mut modifiers.meta, "Meta"),
        _ => {
            return Err(KeyChordParseError::UnknownModifier {
                name: name.to_owned(),
            });
        }
    };
    if *held {
        return Err(KeyChordParseError::DuplicateModifier {
            modifier: canonical,
        });
    }
    *held = true;
    Ok(())
}

fn parse_key(name: &str) -> Result<InputKey, KeyChordParseError> {
    let lower = name.to_ascii_lowercase();
    if let Some(number) = lower
        .strip_prefix('f')
        .and_then(|number| number.parse::<u8>().ok())
        .filter(|number| (1..=35).contains(number))
    {
        return Ok(InputKey::Function(number));
    }
    let key = match lower.as_str() {
        "up" | "arrowup" => InputKey::ArrowUp,
        "down" | "arrowdown" => InputKey::ArrowDown,
        "left" | "arrowleft" => InputKey::ArrowLeft,
        "right" | "arrowright" => InputKey::ArrowRight,
        "pageup" | "page-up" => InputKey::PageUp,
        "pagedown" | "page-down" => InputKey::PageDown,
        "home" => InputKey::Home,
        "end" => InputKey::End,
        "backspace" | "back-space" => InputKey::Backspace,
        "delete" | "del" => InputKey::Delete,
        "escape" | "esc" => InputKey::Escape,
        "tab" => InputKey::Tab,
        "enter" | "return" => InputKey::Enter,
        "space" => InputKey::Space,
        "plus" => InputKey::Character('+'),
        _ => {
            let mut characters = name.chars();
            match (characters.next(), characters.next()) {
                (Some(character), None) => InputKey::Character(fold_case(character)),
                _ => {
                    return Err(KeyChordParseError::UnknownKey {
                        name: name.to_owned(),
                    });
                }
            }
        }
    };
    Ok(key)
}

/// A sequence of one or more key chords that triggers a binding.
///
/// Most bindings use a single chord. A sequence such as `Ctrl+K`, `Ctrl+S`
/// waits for every chord in order. The application feeds chords through
/// [`Keymap::resolve_sequence`] and keeps a [`KeySequenceState`] between
/// them; the keymap itself remains stateless.
///
/// Empty sequences can be constructed as containers, but
/// [`Keymap::bind_sequence`] ignores them and [`Keymap::from_toml`] rejects
/// them. Sequence equality and prefix checks compare chords exactly,
/// including their modifiers; a letter chord matches regardless of case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeySequence {
    chords: Vec<KeyChord>,
}

impl KeySequence {
    /// Creates a sequence from `chords` in order.
    pub fn new<I>(chords: I) -> Self
    where
        I: IntoIterator<Item = KeyChord>,
    {
        Self {
            chords: chords.into_iter().collect(),
        }
    }

    /// Returns the chords in order.
    pub fn as_slice(&self) -> &[KeyChord] {
        &self.chords
    }

    /// Returns the number of chords.
    pub fn len(&self) -> usize {
        self.chords.len()
    }

    /// Returns `true` when the sequence contains no chords.
    pub fn is_empty(&self) -> bool {
        self.chords.is_empty()
    }

    /// Returns the first chord, or `None` for an empty sequence.
    pub fn first(&self) -> Option<KeyChord> {
        self.chords.first().copied()
    }

    /// Returns `true` when this sequence begins with `prefix`.
    pub fn starts_with(&self, prefix: &[KeyChord]) -> bool {
        self.chords.starts_with(prefix)
    }
}

impl From<KeyChord> for KeySequence {
    fn from(chord: KeyChord) -> Self {
        Self {
            chords: vec![chord],
        }
    }
}

impl<const N: usize> From<[KeyChord; N]> for KeySequence {
    fn from(chords: [KeyChord; N]) -> Self {
        Self::new(chords)
    }
}

impl From<Vec<KeyChord>> for KeySequence {
    fn from(chords: Vec<KeyChord>) -> Self {
        Self { chords }
    }
}

impl From<&[KeyChord]> for KeySequence {
    fn from(chords: &[KeyChord]) -> Self {
        Self::new(chords.iter().copied())
    }
}

impl fmt::Display for KeySequence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, chord) in self.chords.iter().enumerate() {
            if index > 0 {
                formatter.write_str(" ")?;
            }
            write!(formatter, "{chord}")?;
        }
        Ok(())
    }
}

/// The chords consumed so far by a pending key sequence.
///
/// The state optionally carries a timeout. When it is set, the sequence
/// resolvers check it before consuming the next chord: an expired prefix is
/// cleared, and the new chord starts a fresh sequence. The convenience
/// resolvers read the configured clock; the `*_at` variants take an explicit
/// timestamp for deterministic harnesses. There is no background timer and no
/// frame request; a prefix that is never followed by another chord stays
/// pending until the application clears it.
///
/// Call [`KeySequenceState::clear`] when focus moves or a modal opens.
/// [`KeySequenceState::expire`] and [`KeySequenceState::expire_at`] let an
/// application clear a stale prefix between chords. A zero timeout expires
/// the prefix before every subsequent chord, so multi-chord bindings never
/// complete.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeySequenceState {
    pub(super) pending: Vec<KeyChord>,
    timeout: Option<Duration>,
    pub(super) last_chord_at: Option<Instant>,
    clock: Option<crate::runtime::VirtualClock>,
}

impl KeySequenceState {
    /// Creates a state with no pending chord and no timeout.
    pub const fn new() -> Self {
        Self {
            pending: Vec::new(),
            timeout: None,
            last_chord_at: None,
            clock: None,
        }
    }

    /// Creates a state that expires a pending prefix `timeout` after its most
    /// recent chord.
    pub const fn with_timeout(timeout: Duration) -> Self {
        Self {
            pending: Vec::new(),
            timeout: Some(timeout),
            last_chord_at: None,
            clock: None,
        }
    }

    /// Supply a virtual clock to all convenience resolvers using this state.
    /// Changing time domains discards an incomplete prefix.
    pub fn set_clock(&mut self, clock: Option<crate::runtime::VirtualClock>) {
        self.clear();
        self.clock = clock;
    }
    pub(crate) fn now(&self) -> Instant {
        self.clock.as_ref().map_or_else(
            || crate::runtime::Clock::now(&crate::runtime::SystemClock),
            crate::runtime::VirtualClock::now,
        )
    }
    /// Returns the configured sequence timeout.
    pub const fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    /// Replaces the sequence timeout.
    ///
    /// `None` disables expiry. Passing a timeout does not immediately expire
    /// an existing prefix; the next resolver call or
    /// [`KeySequenceState::expire`] applies it.
    pub fn set_timeout(&mut self, timeout: Option<Duration>) {
        self.timeout = timeout;
    }

    /// Returns the chords already consumed for the current sequence.
    pub fn pending(&self) -> &[KeyChord] {
        &self.pending
    }

    /// Returns `true` when a sequence prefix is waiting for more chords.
    pub fn is_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Returns the number of consumed chords.
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// Returns `true` when no chord has been consumed.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Discards the pending prefix.
    pub fn clear(&mut self) {
        self.pending.clear();
        self.last_chord_at = None;
    }

    /// Discards the pending prefix if `timeout` has elapsed since its most
    /// recent chord at `now`.
    ///
    /// Returns `true` when a pending prefix was cleared. This is useful for
    /// applications that want to drop a stale prefix without waiting for
    /// another chord.
    pub fn expire_at(&mut self, now: Instant) -> bool {
        let Some(timeout) = self.timeout else {
            return false;
        };
        let Some(last_chord_at) = self.last_chord_at else {
            return false;
        };
        if now.saturating_duration_since(last_chord_at) >= timeout {
            self.clear();
            true
        } else {
            false
        }
    }

    /// Discards the pending prefix if its timeout has elapsed now.
    ///
    /// Returns `true` when a pending prefix was cleared.
    pub fn expire(&mut self) -> bool {
        self.expire_at(self.now())
    }
}
