use std::str::FromStr;

use meneau_core::{InputKey, Modifiers};
use meneau_ui::{KeyChord, KeyContextStack, Keymap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Save,
    SaveAs,
}

fn ctrl(character: char) -> KeyChord {
    KeyChord::new(InputKey::Character(character), Modifiers::CONTROL)
}

fn ctrl_shift(character: char) -> KeyChord {
    KeyChord::new(
        InputKey::Character(character),
        Modifiers {
            control: true,
            shift: true,
            ..Modifiers::NONE
        },
    )
}

#[test]
fn a_letter_chord_matches_the_character_the_layout_produced() {
    let mut keymap = Keymap::new();
    keymap.bind(ctrl_shift('s'), Action::SaveAs);
    let contexts = KeyContextStack::new();

    // The keyboard layout reports Ctrl+Shift+S as 'S' with Shift held.
    assert_eq!(
        keymap.resolve(&contexts, ctrl_shift('S')),
        Some(&Action::SaveAs)
    );

    // Ctrl+S stays a different chord: the modifiers have to match exactly.
    assert_eq!(keymap.resolve(&contexts, ctrl('S')), None);
    assert_eq!(keymap.resolve(&contexts, ctrl('s')), None);
}

#[test]
fn a_binding_written_in_either_case_reaches_the_same_chord() {
    let mut keymap = Keymap::new();
    keymap.bind(
        KeyChord::from_str("Ctrl+Shift+S").expect("the chord parses"),
        Action::SaveAs,
    );
    let contexts = KeyContextStack::new();

    assert_eq!(
        keymap.resolve(&contexts, ctrl_shift('S')),
        Some(&Action::SaveAs)
    );
}

#[test]
fn a_binding_written_in_lowercase_still_reaches_the_typed_key() {
    let mut keymap = Keymap::new();
    keymap.bind(ctrl('s'), Action::Save);
    let contexts = KeyContextStack::new();

    assert_eq!(keymap.resolve(&contexts, ctrl('s')), Some(&Action::Save));
    assert_eq!(keymap.resolve(&contexts, ctrl_shift('S')), None);
}
