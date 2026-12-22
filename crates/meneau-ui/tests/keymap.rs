use std::time::{Duration, Instant};

use meneau_core::{InputKey, Modifiers};
use meneau_ui::{
    KeyChord, KeyConditions, KeyContextStack, KeySequence, KeySequenceResult, KeySequenceState,
    Keymap, KeymapConflictKind, WhenExpr,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Quit,
    CloseModal,
    FocusNext,
    FocusPrevious,
    ToggleTheme,
}

fn chord(key: InputKey) -> KeyChord {
    KeyChord::unmodified(key)
}

fn ctrl(key: InputKey) -> KeyChord {
    KeyChord::new(key, Modifiers::CONTROL)
}

#[test]
fn the_display_form_of_a_chord_parses_back_to_the_same_chord() {
    use std::str::FromStr;

    // 'ß' uppercases to "SS", 'é' uppercases to "É", and an ASCII letter is
    // folded to lowercase by the parser. All three have to survive a
    // Display/parse round trip, because the string is what a shortcut hint and
    // a keymap config file carry.
    for character in ['ß', 'é', 'a'] {
        let chord = chord(InputKey::Character(character));
        let text = chord.to_string();
        assert_eq!(
            KeyChord::from_str(&text),
            Ok(chord),
            "round trip for {character:?} through {text:?}"
        );
    }

    assert_eq!(chord(InputKey::Character('ß')).to_string(), "ß");
    assert_eq!(chord(InputKey::Character('é')).to_string(), "É");
    assert_eq!(chord(InputKey::Character('a')).to_string(), "A");
}

#[test]
fn global_binding_requires_exact_modifiers() {
    let mut keymap = Keymap::new();
    keymap.bind(ctrl(InputKey::Character('s')), Action::ToggleTheme);
    let contexts = KeyContextStack::new();

    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('s'))),
        Some(&Action::ToggleTheme)
    );
    assert_eq!(
        keymap.resolve(
            &contexts,
            KeyChord::new(
                InputKey::Character('s'),
                Modifiers {
                    control: true,
                    shift: true,
                    ..Modifiers::NONE
                }
            )
        ),
        None
    );
    assert_eq!(keymap.resolve(&contexts, InputKey::Character('s')), None);
}

#[test]
fn active_context_overrides_global() {
    let mut keymap = Keymap::new();
    keymap.bind(InputKey::Escape, Action::Quit).bind_in(
        "modal",
        InputKey::Escape,
        Action::CloseModal,
    );
    let mut contexts = KeyContextStack::from_iter(["shell"]);

    assert_eq!(
        keymap.resolve(&contexts, InputKey::Escape),
        Some(&Action::Quit)
    );

    contexts.push("modal");
    assert_eq!(
        keymap.resolve(&contexts, InputKey::Escape),
        Some(&Action::CloseModal)
    );

    contexts.pop();
    assert_eq!(
        keymap.resolve(&contexts, InputKey::Escape),
        Some(&Action::Quit)
    );
}

#[test]
fn context_binding_beats_global_registered_later() {
    let mut keymap = Keymap::new();
    keymap
        .bind_in("modal", InputKey::Tab, Action::CloseModal)
        .bind(InputKey::Tab, Action::FocusNext);
    let contexts = KeyContextStack::from_iter(["modal"]);

    assert_eq!(
        keymap.resolve(&contexts, InputKey::Tab),
        Some(&Action::CloseModal)
    );
}

#[test]
fn inactive_context_falls_back_to_global() {
    let mut keymap = Keymap::new();
    keymap.bind(InputKey::Tab, Action::FocusNext).bind_in(
        "modal",
        InputKey::Tab,
        Action::CloseModal,
    );
    let contexts = KeyContextStack::from_iter(["shell"]);

    assert_eq!(
        keymap.resolve(&contexts, InputKey::Tab),
        Some(&Action::FocusNext)
    );
}

#[test]
fn later_binding_wins_within_same_scope() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('t')), Action::ToggleTheme)
        .bind(ctrl(InputKey::Character('t')), Action::Quit)
        .bind_in("modal", InputKey::Escape, Action::CloseModal)
        .bind_in("modal", InputKey::Escape, Action::Quit);
    let contexts = KeyContextStack::from_iter(["shell", "modal"]);

    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('t'))),
        Some(&Action::Quit)
    );
    assert_eq!(
        keymap.resolve(&contexts, InputKey::Escape),
        Some(&Action::Quit)
    );
}

#[test]
fn the_letter_folds_but_the_modifier_separates_the_chord() {
    let mut keymap = Keymap::new();
    let ctrl_shift = Modifiers {
        control: true,
        shift: true,
        ..Modifiers::NONE
    };
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind(
            KeyChord::new(InputKey::Character('k'), ctrl_shift),
            Action::FocusPrevious,
        );
    let contexts = KeyContextStack::new();

    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
    // The keyboard layout reports Ctrl+K as 'K'. The letter folds, because
    // the layout also reports Shift as a modifier: the modifier is what
    // separates Ctrl+K from Ctrl+Shift+K.
    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('K'))),
        Some(&Action::ToggleTheme)
    );
    assert_eq!(
        keymap.resolve(
            &contexts,
            KeyChord::new(InputKey::Character('k'), ctrl_shift)
        ),
        Some(&Action::FocusPrevious)
    );
    assert_eq!(
        keymap.resolve(
            &contexts,
            KeyChord::new(InputKey::Character('K'), ctrl_shift)
        ),
        Some(&Action::FocusPrevious)
    );
}

#[test]
fn unregistered_chord_returns_none() {
    let mut keymap = Keymap::new();
    keymap.bind(InputKey::Tab, Action::FocusNext);
    let contexts = KeyContextStack::from_iter(["shell"]);

    assert_eq!(keymap.resolve(&contexts, InputKey::Enter), None);
}

#[test]
fn context_stack_push_pop_and_replace() {
    let mut contexts = KeyContextStack::new();
    assert!(contexts.is_empty());

    contexts.push("shell").push("modal");
    assert_eq!(contexts.as_slice(), ["shell", "modal"]);
    assert!(contexts.contains("shell"));
    assert!(contexts.contains("modal"));
    assert_eq!(contexts.len(), 2);

    assert_eq!(contexts.pop().as_deref(), Some("modal"));
    assert!(!contexts.contains("modal"));
    assert_eq!(contexts.len(), 1);

    contexts.replace(["modal", "dialog"]);
    assert_eq!(contexts.as_slice(), ["modal", "dialog"]);
    assert!(!contexts.contains("shell"));
}

#[test]
fn chords_are_hashable_and_display_their_modifiers() {
    use std::collections::HashSet;

    let save = ctrl(InputKey::Character('s'));
    let quit = KeyChord::new(
        InputKey::Character('q'),
        Modifiers {
            control: true,
            shift: true,
            ..Modifiers::NONE
        },
    );
    let mut chords = HashSet::new();
    chords.insert(save);
    chords.insert(quit);

    assert!(chords.contains(&ctrl(InputKey::Character('s'))));
    assert_eq!(save.to_string(), "Ctrl+S");
    assert_eq!(quit.to_string(), "Ctrl+Shift+Q");
    assert_eq!(chord(InputKey::Escape).to_string(), "Escape");
}

#[test]
fn chord_parser_accepts_aliases_and_round_trips() {
    use std::str::FromStr;

    let parsed = KeyChord::from_str("Control+Option+Shift+Command+p").unwrap();
    assert_eq!(parsed.key, InputKey::Character('p'));
    assert!(parsed.modifiers.control);
    assert!(parsed.modifiers.alt);
    assert!(parsed.modifiers.shift);
    assert!(parsed.modifiers.meta);
    assert_eq!(parsed.to_string(), "Ctrl+Alt+Shift+Meta+P");

    assert_eq!(
        KeyChord::from_str("PAGE-DOWN").unwrap(),
        chord(InputKey::PageDown)
    );
    assert_eq!(
        KeyChord::from_str("Return").unwrap(),
        chord(InputKey::Enter)
    );
    assert_eq!(
        KeyChord::from_str("plus").unwrap(),
        chord(InputKey::Character('+'))
    );
    assert_eq!(KeyChord::from_str("Plus").unwrap().to_string(), "Plus");
    assert_eq!(
        KeyChord::from_str("Ctrl+Tab").unwrap(),
        KeyChord::new(InputKey::Tab, Modifiers::CONTROL)
    );
    assert_eq!(
        KeyChord::from_str("Ctrl+ArrowLeft").unwrap(),
        KeyChord::new(InputKey::ArrowLeft, Modifiers::CONTROL)
    );
    assert_eq!(
        KeyChord::from_str("Ctrl+Left").unwrap().to_string(),
        "Ctrl+Left"
    );
    assert_eq!(
        KeyChord::from_str("right").unwrap(),
        chord(InputKey::ArrowRight)
    );
    assert_eq!(
        KeyChord::from_str("Backspace").unwrap(),
        chord(InputKey::Backspace)
    );
    assert_eq!(KeyChord::from_str("del").unwrap(), chord(InputKey::Delete));
    assert_eq!(
        KeyChord::from_str("ctrl+f12").unwrap(),
        KeyChord::new(InputKey::Function(12), Modifiers::CONTROL)
    );
    assert_eq!(KeyChord::from_str("F12").unwrap().to_string(), "F12");
    assert_eq!(
        KeyChord::from_str("F1").unwrap(),
        chord(InputKey::Function(1))
    );
    assert_eq!(
        KeyChord::from_str("F35").unwrap(),
        chord(InputKey::Function(35))
    );
}

#[test]
fn chord_parser_rejects_malformed_input() {
    use std::str::FromStr;

    use meneau_ui::KeyChordParseError;

    assert_eq!(
        KeyChord::from_str("  ").unwrap_err(),
        KeyChordParseError::Empty
    );
    assert_eq!(
        KeyChord::from_str("Ctrl+").unwrap_err(),
        KeyChordParseError::EmptyKey
    );
    assert_eq!(
        KeyChord::from_str("Ctrl++K").unwrap_err(),
        KeyChordParseError::EmptyModifier
    );
    assert_eq!(
        KeyChord::from_str("Hyper+K").unwrap_err(),
        KeyChordParseError::UnknownModifier {
            name: "Hyper".to_owned()
        }
    );
    assert_eq!(
        KeyChord::from_str("Ctrl+Control+K").unwrap_err(),
        KeyChordParseError::DuplicateModifier { modifier: "Ctrl" }
    );
    assert_eq!(
        KeyChord::from_str("Ctrl+Nope").unwrap_err(),
        KeyChordParseError::UnknownKey {
            name: "Nope".to_owned()
        }
    );
    for source in ["F0", "F36"] {
        assert_eq!(
            KeyChord::from_str(source).unwrap_err(),
            KeyChordParseError::UnknownKey {
                name: source.to_owned()
            }
        );
    }
}

#[test]
fn sequences_require_every_chord_and_clear_state() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(
        KeySequence::new([
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ]),
        Action::ToggleTheme,
    );
    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::new();

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert!(state.is_pending());
    assert_eq!(state.pending(), &[ctrl(InputKey::Character('k'))]);

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('s')), &mut state),
        KeySequenceResult::Action(&Action::ToggleTheme)
    );
    assert!(state.is_empty());
}

#[test]
fn sequence_mismatch_cancels_and_clears_the_prefix() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(
        KeySequence::new([
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ]),
        Action::ToggleTheme,
    );
    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::new();

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, InputKey::Escape, &mut state),
        KeySequenceResult::Cancelled
    );
    assert!(state.is_empty());

    assert_eq!(
        keymap.resolve_sequence(&contexts, InputKey::Escape, &mut state),
        KeySequenceResult::Ignored
    );
}

#[test]
fn exact_single_chord_resolution_ignores_sequences() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(
        KeySequence::new([
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ]),
        Action::ToggleTheme,
    );
    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::new();

    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('k'))),
        None
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('k'))),
        None
    );
    assert!(state.is_pending());
}

#[test]
fn sequences_can_share_a_prefix_and_branch() {
    let mut keymap = Keymap::new();
    keymap
        .bind_sequence(
            KeySequence::new([
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('s')),
            ]),
            Action::ToggleTheme,
        )
        .bind_sequence(
            KeySequence::new([
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('o')),
            ]),
            Action::FocusPrevious,
        );
    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::new();

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('o')), &mut state),
        KeySequenceResult::Action(&Action::FocusPrevious)
    );

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('s')), &mut state),
        KeySequenceResult::Action(&Action::ToggleTheme)
    );
}

#[test]
fn contextual_prefix_shadows_a_global_exact_binding() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind_sequence_in(
            "modal",
            KeySequence::new([
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('s')),
            ]),
            Action::FocusNext,
        );
    let contexts = KeyContextStack::from_iter(["modal"]);
    let mut state = KeySequenceState::new();

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('s')), &mut state),
        KeySequenceResult::Action(&Action::FocusNext)
    );
}

#[test]
fn contextual_exact_binding_wins_over_a_global_prefix() {
    let mut keymap = Keymap::new();
    keymap
        .bind_sequence(
            KeySequence::new([
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('s')),
            ]),
            Action::ToggleTheme,
        )
        .bind_in(
            "modal",
            ctrl(InputKey::Character('k')),
            Action::FocusPrevious,
        );
    let contexts = KeyContextStack::from_iter(["modal"]);
    let mut state = KeySequenceState::new();

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Action(&Action::FocusPrevious)
    );
    assert!(state.is_empty());
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('s')), &mut state),
        KeySequenceResult::Ignored
    );
}

#[test]
fn global_sequence_resolves_only_when_no_context_matches() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(
        KeySequence::new([
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ]),
        Action::ToggleTheme,
    );
    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::new();

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('s')), &mut state),
        KeySequenceResult::Action(&Action::ToggleTheme)
    );
}

#[test]
fn empty_sequences_are_ignored_and_bindings_expose_their_sequence() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(KeySequence::default(), Action::Quit);
    assert!(keymap.is_empty());

    keymap.bind_sequence(
        KeySequence::new([
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ]),
        Action::ToggleTheme,
    );
    let binding = &keymap.bindings()[0];
    assert_eq!(binding.chord(), ctrl(InputKey::Character('k')));
    assert_eq!(
        binding.sequence(),
        &[
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s'))
        ]
    );
    assert_eq!(binding.action(), &Action::ToggleTheme);
}

#[test]
fn conflicts_report_duplicates_and_prefixes_in_one_scope() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind(ctrl(InputKey::Character('k')), Action::Quit);
    let conflicts = keymap.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].context(), None);
    match conflicts[0].kind() {
        KeymapConflictKind::Duplicate {
            first,
            second,
            sequence,
        } => {
            assert_eq!((*first, *second), (0, 1));
            assert_eq!(sequence.as_slice(), &[ctrl(InputKey::Character('k'))]);
        }
        other => panic!("expected duplicate conflict, got {other:?}"),
    }

    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind_sequence(
            KeySequence::new([
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('s')),
            ]),
            Action::FocusNext,
        );
    let conflict = keymap.validate().expect("prefix conflict");
    match conflict.kind() {
        KeymapConflictKind::Prefix {
            prefix_binding,
            longer_binding,
            prefix,
            longer,
        } => {
            assert_eq!((*prefix_binding, *longer_binding), (0, 1));
            assert_eq!(prefix.as_slice(), &[ctrl(InputKey::Character('k'))]);
            assert_eq!(
                longer.as_slice(),
                &[
                    ctrl(InputKey::Character('k')),
                    ctrl(InputKey::Character('s'))
                ]
            );
        }
        other => panic!("expected prefix conflict, got {other:?}"),
    }
}

#[test]
fn prefix_conflicts_are_scoped_by_context() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind_sequence_in(
            "modal",
            KeySequence::new([
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('s')),
            ]),
            Action::FocusNext,
        );
    assert!(keymap.conflicts().is_empty());
}

#[test]
fn an_exact_binding_shadows_a_longer_sequence() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind_sequence(
            KeySequence::new([
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('s')),
            ]),
            Action::FocusNext,
        );
    assert_eq!(keymap.conflicts().len(), 1);

    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::new();
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Action(&Action::ToggleTheme)
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('s')), &mut state),
        KeySequenceResult::Ignored
    );
}

#[test]
fn when_expressions_evaluate_with_boolean_precedence() {
    let expression = WhenExpr::parse("editorFocus && !modalOpen || debugMode").unwrap();
    let mut conditions = KeyConditions::new(["editorFocus"]);
    assert!(expression.evaluate(&conditions));

    conditions.insert("modalOpen");
    assert!(!expression.evaluate(&conditions));
    conditions.insert("debugMode");
    assert!(expression.evaluate(&conditions));

    let expression = WhenExpr::parse("a || b && c").unwrap();
    let mut conditions = KeyConditions::new(["a"]);
    assert!(expression.evaluate(&conditions));
    conditions.clear();
    conditions.insert("b");
    assert!(!expression.evaluate(&conditions));
    conditions.insert("c");
    assert!(expression.evaluate(&conditions));
}

#[test]
fn when_expressions_support_parentheses_literals_and_round_trip() {
    let source = "(editorFocus || terminalFocus) && !modalOpen";
    let expression = WhenExpr::parse(source).unwrap();
    assert_eq!(expression.to_string(), source);
    assert_eq!(
        WhenExpr::parse(&expression.to_string()).unwrap(),
        expression
    );

    for source in [
        "a && b && c",
        "a && (b && c)",
        "a || b || c",
        "a || (b || c)",
        "(a || b) && c",
        "a && (b || c)",
        "a || b && c",
    ] {
        let expression = WhenExpr::parse(source).unwrap();
        assert_eq!(
            WhenExpr::parse(&expression.to_string()).unwrap(),
            expression,
            "source: {source}"
        );
    }

    let empty = KeyConditions::new(Vec::<String>::new());
    assert!(WhenExpr::literal(true).evaluate(&empty));
    assert!(!WhenExpr::literal(false).evaluate(&empty));
    assert!(WhenExpr::parse("true").unwrap().evaluate(&empty));
    assert!(!WhenExpr::parse("false").unwrap().evaluate(&empty));
    assert!(WhenExpr::parse("!false").unwrap().evaluate(&empty));

    let conditions = KeyConditions::new(["editorFocus"]);
    let built = WhenExpr::condition("editorFocus")
        .and(WhenExpr::condition("modalOpen").negate())
        .or(WhenExpr::literal(false));
    assert!(built.evaluate(&conditions));
    assert_eq!(built.to_string(), "editorFocus && !modalOpen || false");
}

#[test]
fn when_expression_parser_rejects_invalid_input() {
    for source in [
        "",
        "   ",
        "a &&",
        "(a",
        "a b",
        "a & b",
        "1a",
        "and",
        "a || || b",
        "!",
    ] {
        let error = WhenExpr::parse(source).unwrap_err();
        assert!(!error.message().is_empty(), "source: {source:?}");
    }

    let error = WhenExpr::parse("").unwrap_err();
    assert_eq!(error.position(), 0);
    assert!(error.to_string().contains("expected a condition"));

    let error = WhenExpr::parse("(a").unwrap_err();
    assert_eq!(error.position(), 2);
    assert_eq!(error.message(), "expected `)`");

    let error = WhenExpr::parse("a b").unwrap_err();
    assert_eq!(error.position(), 2);

    let error = WhenExpr::parse("1a").unwrap_err();
    assert!(error.message().contains("must start with a letter or `_`"));

    let error = WhenExpr::parse("and").unwrap_err();
    assert!(error.message().contains("unexpected keyword"));

    let error = WhenExpr::parse("a & b").unwrap_err();
    assert!(error.message().contains("unexpected character `&`"));
    assert_eq!(
        error.to_string().split(':').next(),
        Some("invalid when expression at byte 2")
    );
}

#[test]
fn conditional_bindings_require_the_condition_aware_resolver() {
    let mut keymap = Keymap::new();
    keymap.bind_when(
        ctrl(InputKey::Character('k')),
        WhenExpr::parse("editorFocus").unwrap(),
        Action::ToggleTheme,
    );
    assert_eq!(
        keymap.bindings()[0].when(),
        Some(&WhenExpr::parse("editorFocus").unwrap())
    );

    let contexts = KeyContextStack::new();
    let mut conditions = KeyConditions::new(["editorFocus"]);
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
    conditions.clear();
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        None
    );
    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('k'))),
        None
    );
}

#[test]
fn conditional_prefixes_recheck_conditions_on_each_chord() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence_when(
        KeySequence::new([
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ]),
        WhenExpr::parse("editorFocus").unwrap(),
        Action::ToggleTheme,
    );
    let contexts = KeyContextStack::new();
    let mut conditions = KeyConditions::new(["editorFocus"]);
    let mut state = KeySequenceState::new();

    assert_eq!(
        keymap.resolve_sequence_with_conditions(
            &contexts,
            &conditions,
            ctrl(InputKey::Character('k')),
            &mut state,
        ),
        KeySequenceResult::Pending
    );
    conditions.clear();
    assert_eq!(
        keymap.resolve_sequence_with_conditions(
            &contexts,
            &conditions,
            ctrl(InputKey::Character('s')),
            &mut state,
        ),
        KeySequenceResult::Cancelled
    );
    assert!(state.is_empty());

    conditions.insert("editorFocus");
    assert_eq!(
        keymap.resolve_sequence_with_conditions(
            &contexts,
            &conditions,
            ctrl(InputKey::Character('k')),
            &mut state,
        ),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence_with_conditions(
            &contexts,
            &conditions,
            ctrl(InputKey::Character('s')),
            &mut state,
        ),
        KeySequenceResult::Action(&Action::ToggleTheme)
    );
}

#[test]
fn inactive_conditional_context_does_not_shadow_a_global_binding() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind_in_when(
            "modal",
            ctrl(InputKey::Character('k')),
            WhenExpr::parse("modalOpen").unwrap(),
            Action::CloseModal,
        );
    let contexts = KeyContextStack::from_iter(["modal"]);

    let mut conditions = KeyConditions::new(Vec::<String>::new());
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
    conditions.insert("modalOpen");
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::CloseModal)
    );
    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
}

#[test]
fn different_when_expressions_may_share_a_sequence() {
    let mut keymap = Keymap::new();
    keymap
        .bind_when(
            ctrl(InputKey::Character('k')),
            WhenExpr::parse("editorFocus").unwrap(),
            Action::ToggleTheme,
        )
        .bind_when(
            ctrl(InputKey::Character('k')),
            WhenExpr::parse("!editorFocus").unwrap(),
            Action::FocusNext,
        );
    assert!(keymap.conflicts().is_empty());

    let contexts = KeyContextStack::new();
    let mut conditions = KeyConditions::new(["editorFocus"]);
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
    conditions.clear();
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::FocusNext)
    );
}

#[test]
fn identical_when_expressions_still_conflict() {
    let mut keymap = Keymap::new();
    let when = WhenExpr::parse("editorFocus").unwrap();
    keymap
        .bind_when(
            ctrl(InputKey::Character('k')),
            when.clone(),
            Action::ToggleTheme,
        )
        .bind_when(ctrl(InputKey::Character('k')), when, Action::FocusNext);
    let conflicts = keymap.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert!(matches!(
        conflicts[0].kind(),
        KeymapConflictKind::Duplicate { .. }
    ));
}

#[test]
fn condition_sets_track_active_membership() {
    let mut conditions = KeyConditions::new(["editorFocus", "debugMode"]);
    assert_eq!(conditions.len(), 2);
    assert!(conditions.contains("editorFocus"));
    assert!(!conditions.contains("terminalFocus"));

    assert!(!conditions.insert("editorFocus"));
    assert!(conditions.insert("terminalFocus"));
    assert_eq!(conditions.len(), 3);
    assert!(conditions.remove("debugMode"));
    assert!(!conditions.remove("debugMode"));
    assert!(!conditions.contains("debugMode"));

    conditions.clear();
    assert!(conditions.is_empty());

    let parsed: WhenExpr = "editorFocus && !modalOpen".parse().unwrap();
    assert_eq!(
        parsed,
        WhenExpr::parse("editorFocus && !modalOpen").unwrap()
    );
}

#[test]
fn merge_replaces_exact_bindings_and_later_layers_win() {
    let mut keymap = Keymap::new();
    keymap.bind(ctrl(InputKey::Character('k')), Action::ToggleTheme);

    let mut user = Keymap::new();
    user.bind(ctrl(InputKey::Character('k')), Action::FocusNext);

    keymap.merge(user);
    assert_eq!(keymap.len(), 1);
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('k'))),
        Some(&Action::FocusNext)
    );
}

#[test]
fn merge_keeps_contexts_and_conditions_as_separate_bindings() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind_in(
            "shell",
            ctrl(InputKey::Character('k')),
            Action::FocusPrevious,
        )
        .bind_when(
            ctrl(InputKey::Character('j')),
            WhenExpr::parse("editorFocus").unwrap(),
            Action::FocusNext,
        );

    let mut user = Keymap::new();
    user.bind_in("shell", ctrl(InputKey::Character('k')), Action::Quit);
    keymap.merge(user);

    assert_eq!(keymap.len(), 3);
    assert_eq!(
        keymap.resolve(
            &KeyContextStack::from_iter(["shell"]),
            ctrl(InputKey::Character('k'))
        ),
        Some(&Action::Quit)
    );
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
}

#[test]
fn merged_conditional_binding_layers_over_an_unconditional_default() {
    let mut keymap = Keymap::new();
    keymap.bind(ctrl(InputKey::Character('k')), Action::ToggleTheme);

    let mut user = Keymap::new();
    user.bind_when(
        ctrl(InputKey::Character('k')),
        WhenExpr::parse("editorFocus").unwrap(),
        Action::FocusNext,
    );
    keymap.merge(user);
    assert_eq!(keymap.len(), 2);
    assert!(keymap.conflicts().is_empty());

    let contexts = KeyContextStack::new();
    let mut conditions = KeyConditions::new(["editorFocus"]);
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::FocusNext)
    );
    conditions.clear();
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
}

#[test]
fn merge_layers_collapses_duplicates_in_order() {
    let mut keymap = Keymap::new();
    let mut first = Keymap::new();
    first.bind(ctrl(InputKey::Character('k')), Action::ToggleTheme);
    let mut second = Keymap::new();
    second
        .bind(ctrl(InputKey::Character('k')), Action::FocusNext)
        .bind(ctrl(InputKey::Character('k')), Action::Quit);

    keymap.merge_layers([first, second, Keymap::new()]);
    assert_eq!(keymap.len(), 1);
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('k'))),
        Some(&Action::Quit)
    );
}

#[test]
fn ime_composition_blocks_shortcuts_and_clears_pending_sequences() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('o')), Action::ToggleTheme)
        .bind_sequence(
            KeySequence::new([
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('s')),
            ]),
            Action::Quit,
        );

    let contexts = KeyContextStack::new();
    let conditions = KeyConditions::new(Vec::<String>::new());
    let mut state = KeySequenceState::new();

    assert_eq!(
        keymap.resolve_with_composition(
            &contexts,
            &conditions,
            true,
            ctrl(InputKey::Character('o'))
        ),
        None
    );
    assert_eq!(
        keymap.resolve_with_composition(
            &contexts,
            &conditions,
            false,
            ctrl(InputKey::Character('o'))
        ),
        Some(&Action::ToggleTheme)
    );

    assert_eq!(
        keymap.resolve_sequence_with_composition(
            &contexts,
            &conditions,
            false,
            ctrl(InputKey::Character('k')),
            &mut state
        ),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence_with_composition(
            &contexts,
            &conditions,
            true,
            ctrl(InputKey::Character('s')),
            &mut state
        ),
        KeySequenceResult::Ignored
    );
    assert!(!state.is_pending());

    assert_eq!(
        keymap.resolve_sequence_with_composition(
            &contexts,
            &conditions,
            false,
            ctrl(InputKey::Character('k')),
            &mut state
        ),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence_with_composition(
            &contexts,
            &conditions,
            false,
            ctrl(InputKey::Character('s')),
            &mut state
        ),
        KeySequenceResult::Action(&Action::Quit)
    );
}

#[test]
fn unbind_removes_global_bindings_but_keeps_contextual_ones() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind_when(
            ctrl(InputKey::Character('k')),
            WhenExpr::parse("editorFocus").unwrap(),
            Action::FocusNext,
        )
        .bind_in("shell", ctrl(InputKey::Character('k')), Action::Quit);

    keymap.unbind(ctrl(InputKey::Character('k')));

    assert_eq!(keymap.len(), 1);
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('k'))),
        None
    );
    assert_eq!(
        keymap.resolve_with_conditions(
            &KeyContextStack::new(),
            &KeyConditions::new(["editorFocus"]),
            ctrl(InputKey::Character('k'))
        ),
        None
    );
    assert_eq!(
        keymap.resolve(
            &KeyContextStack::from_iter(["shell"]),
            ctrl(InputKey::Character('k'))
        ),
        Some(&Action::Quit)
    );
}

#[test]
fn unbind_sequence_removes_all_chords_of_a_binding() {
    let sequence = KeySequence::new([
        ctrl(InputKey::Character('k')),
        ctrl(InputKey::Character('s')),
    ]);
    let mut keymap = Keymap::new();
    keymap.bind_sequence(sequence.clone(), Action::ToggleTheme);

    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::new();
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );

    keymap.unbind_sequence(sequence.clone());
    assert!(keymap.is_empty());
    keymap.unbind_sequence(sequence);

    let mut state = KeySequenceState::new();
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Ignored
    );
}

#[test]
fn unbind_in_removes_only_the_named_context() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind_in("shell", ctrl(InputKey::Character('k')), Action::FocusNext);

    keymap.unbind_in("shell", ctrl(InputKey::Character('k')));

    assert_eq!(keymap.len(), 1);
    assert_eq!(
        keymap.resolve(
            &KeyContextStack::from_iter(["shell"]),
            ctrl(InputKey::Character('k'))
        ),
        Some(&Action::ToggleTheme)
    );
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
}

#[test]
fn unbind_when_removes_only_the_named_condition() {
    let editor = WhenExpr::parse("editorFocus").unwrap();
    let terminal = WhenExpr::parse("terminalFocus").unwrap();
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::Quit)
        .bind_when(
            ctrl(InputKey::Character('k')),
            editor.clone(),
            Action::ToggleTheme,
        )
        .bind_when(ctrl(InputKey::Character('k')), terminal, Action::FocusNext);

    keymap.unbind_when(ctrl(InputKey::Character('k')), &editor);

    assert_eq!(keymap.len(), 2);
    let contexts = KeyContextStack::new();
    let mut conditions = KeyConditions::new(["editorFocus"]);
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::Quit)
    );
    conditions.clear();
    conditions.insert("terminalFocus");
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::FocusNext)
    );
}

#[test]
fn unbind_sequence_in_when_removes_the_exact_contextual_binding() {
    let editor = WhenExpr::parse("editorFocus").unwrap();
    let terminal = WhenExpr::parse("terminalFocus").unwrap();
    let mut keymap = Keymap::new();
    keymap
        .bind_in_when(
            "editor",
            ctrl(InputKey::Character('k')),
            editor.clone(),
            Action::FocusNext,
        )
        .bind_in(
            "editor",
            ctrl(InputKey::Character('k')),
            Action::ToggleTheme,
        )
        .bind_in_when(
            "editor",
            ctrl(InputKey::Character('k')),
            terminal,
            Action::Quit,
        );

    keymap.unbind_in_when("editor", ctrl(InputKey::Character('k')), &editor);

    assert_eq!(keymap.len(), 2);
    let contexts = KeyContextStack::from_iter(["editor"]);
    let mut conditions = KeyConditions::new(["editorFocus"]);
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
    conditions.clear();
    conditions.insert("terminalFocus");
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('k'))),
        Some(&Action::Quit)
    );
}

#[test]
fn unbind_after_merge_removes_a_default_binding() {
    let mut defaults = Keymap::new();
    defaults.bind(ctrl(InputKey::Character('s')), Action::ToggleTheme);

    let mut user = Keymap::new();
    user.bind(ctrl(InputKey::Character('s')), Action::FocusNext);
    defaults.merge(user);
    assert_eq!(
        defaults.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('s'))),
        Some(&Action::FocusNext)
    );

    defaults.unbind(ctrl(InputKey::Character('s')));
    assert!(defaults.is_empty());
    assert_eq!(
        defaults.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('s'))),
        None
    );
}
#[test]
fn a_timed_out_prefix_does_not_extend_into_the_next_chord() {
    let mut keymap = Keymap::new();
    keymap
        .bind_sequence(
            [
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('s')),
            ],
            Action::ToggleTheme,
        )
        .bind(ctrl(InputKey::Character('s')), Action::FocusNext);
    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::with_timeout(Duration::ZERO);

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('s')), &mut state),
        KeySequenceResult::Action(&Action::FocusNext)
    );
    assert!(state.pending().is_empty());
}

#[test]
fn expire_at_clears_a_pending_prefix() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(
        [
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ],
        Action::ToggleTheme,
    );
    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::with_timeout(Duration::from_secs(1));

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert!(state.expire_at(Instant::now() + Duration::from_secs(2)));
    assert!(state.pending().is_empty());
    assert!(!state.expire_at(Instant::now() + Duration::from_secs(4)));

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('s')), &mut state),
        KeySequenceResult::Ignored
    );
}

#[test]
fn clearing_the_timeout_keeps_an_existing_prefix_alive() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(
        [
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ],
        Action::ToggleTheme,
    );
    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::with_timeout(Duration::from_secs(1));

    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    state.set_timeout(None);
    assert_eq!(state.timeout(), None);
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('s')), &mut state),
        KeySequenceResult::Action(&Action::ToggleTheme)
    );
}
#[test]
fn a_pending_sequence_expires_at_the_timeout_boundary() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(
        [
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ],
        Action::ToggleTheme,
    );
    let contexts = KeyContextStack::new();
    let start = Instant::now();
    let timeout = Duration::from_millis(500);
    let mut state = KeySequenceState::with_timeout(timeout);

    assert_eq!(
        keymap.resolve_sequence_at(&contexts, ctrl(InputKey::Character('k')), &mut state, start,),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence_at(
            &contexts,
            ctrl(InputKey::Character('s')),
            &mut state,
            start + timeout,
        ),
        KeySequenceResult::Ignored
    );
    assert!(!state.is_pending());
}

#[test]
fn a_pending_sequence_survives_before_the_timeout_boundary() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(
        [
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ],
        Action::ToggleTheme,
    );
    let contexts = KeyContextStack::new();
    let start = Instant::now();
    let timeout = Duration::from_millis(500);
    let mut state = KeySequenceState::with_timeout(timeout);

    assert_eq!(
        keymap.resolve_sequence_at(&contexts, ctrl(InputKey::Character('k')), &mut state, start,),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence_at(
            &contexts,
            ctrl(InputKey::Character('s')),
            &mut state,
            start + timeout - Duration::from_millis(1),
        ),
        KeySequenceResult::Action(&Action::ToggleTheme)
    );
}

#[test]
fn shortcut_hint_prefers_active_context_and_filters_conditions() {
    let mut keymap = Keymap::new();
    keymap.bind(ctrl(InputKey::Character('s')), Action::ToggleTheme);
    keymap.bind_in(
        "modal",
        KeyChord::new(
            InputKey::Character('s'),
            Modifiers {
                control: true,
                shift: true,
                ..Modifiers::NONE
            },
        ),
        Action::ToggleTheme,
    );
    keymap.bind_in_when(
        "modal",
        KeyChord::new(
            InputKey::Character('s'),
            Modifiers {
                alt: true,
                ..Modifiers::NONE
            },
        ),
        WhenExpr::parse("modalFocus").unwrap(),
        Action::ToggleTheme,
    );

    let contexts = KeyContextStack::new();
    let no_conditions = KeyConditions::new(Vec::<String>::new());
    assert_eq!(
        keymap.shortcut_hint(&Action::ToggleTheme, &contexts, &no_conditions),
        Some("Ctrl+S".to_owned())
    );

    let contexts = KeyContextStack::from_iter(["modal"]);
    assert_eq!(
        keymap.shortcut_hint(&Action::ToggleTheme, &contexts, &no_conditions),
        Some("Ctrl+Shift+S".to_owned())
    );

    let conditions = KeyConditions::new(["modalFocus"]);
    assert_eq!(
        keymap.shortcut_hint(&Action::ToggleTheme, &contexts, &conditions),
        Some("Alt+S".to_owned())
    );
    assert_eq!(
        keymap.shortcut_hint(&Action::CloseModal, &contexts, &conditions),
        None
    );
}

#[test]
fn a_binding_in_a_deeper_context_shadows_one_in_a_shallower_context() {
    let mut keymap = Keymap::new();
    // The shallower context is registered last, so registration order on
    // its own would pick `Quit`.
    keymap
        .bind_in("modal", InputKey::Escape, Action::CloseModal)
        .bind_in("shell", InputKey::Escape, Action::Quit);

    let contexts = KeyContextStack::from_iter(["shell", "modal"]);
    assert_eq!(
        keymap.resolve(&contexts, InputKey::Escape),
        Some(&Action::CloseModal)
    );
}

#[test]
fn a_sequence_in_a_deeper_context_shadows_one_in_a_shallower_context() {
    let mut keymap = Keymap::new();
    keymap
        .bind_in("modal", ctrl(InputKey::Character('k')), Action::CloseModal)
        .bind_in("shell", ctrl(InputKey::Character('k')), Action::Quit);

    let contexts = KeyContextStack::from_iter(["shell", "modal"]);
    let mut state = KeySequenceState::new();
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Action(&Action::CloseModal)
    );
}

#[test]
fn a_deeper_context_wins_among_exact_multi_chord_sequences() {
    let mut keymap = Keymap::new();
    keymap
        .bind_sequence_in(
            "shell",
            [
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('c')),
            ],
            Action::Quit,
        )
        .bind_sequence_in(
            "modal",
            [
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('c')),
            ],
            Action::CloseModal,
        );

    let contexts = KeyContextStack::from_iter(["shell", "modal"]);
    let mut state = KeySequenceState::new();
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('c')), &mut state),
        KeySequenceResult::Action(&Action::CloseModal)
    );
}

#[test]
fn an_exact_sequence_match_beats_a_prefix_in_a_deeper_context() {
    // The shallower context holds the complete two-chord binding. The deeper
    // context could extend the same two chords into a third one. The rule is
    // documented: an exact match wins over any prefix, so the sequence fires
    // instead of waiting.
    let mut keymap = Keymap::new();
    keymap
        .bind_sequence_in(
            "shell",
            [
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('c')),
            ],
            Action::Quit,
        )
        .bind_sequence_in(
            "modal",
            [
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('c')),
                ctrl(InputKey::Character('x')),
            ],
            Action::CloseModal,
        );

    let contexts = KeyContextStack::from_iter(["shell", "modal"]);
    let mut state = KeySequenceState::new();
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('k')), &mut state),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence(&contexts, ctrl(InputKey::Character('c')), &mut state),
        KeySequenceResult::Action(&Action::Quit)
    );
}

#[test]
fn a_condition_free_when_expression_governs_a_binding_without_conditions() {
    let mut keymap = Keymap::new();
    keymap.bind_when(
        ctrl(InputKey::Character('s')),
        WhenExpr::literal(true),
        Action::ToggleTheme,
    );

    let contexts = KeyContextStack::new();
    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('s'))),
        Some(&Action::ToggleTheme)
    );
}

#[test]
fn a_when_expression_that_needs_a_condition_does_not_fire_without_one() {
    let mut keymap = Keymap::new();
    keymap.bind_when(
        ctrl(InputKey::Character('s')),
        WhenExpr::condition("editorFocus"),
        Action::ToggleTheme,
    );
    let mut negated = Keymap::new();
    negated.bind_when(
        ctrl(InputKey::Character('s')),
        WhenExpr::condition("editorFocus").negate(),
        Action::ToggleTheme,
    );

    let contexts = KeyContextStack::new();
    // Neither a named condition nor its negation can be decided without a
    // condition set, so neither binding fires.
    assert_eq!(
        keymap.resolve(&contexts, ctrl(InputKey::Character('s'))),
        None
    );
    assert_eq!(
        negated.resolve(&contexts, ctrl(InputKey::Character('s'))),
        None
    );

    // With the condition supplied the binding fires.
    let conditions = KeyConditions::new(["editorFocus"]);
    assert_eq!(
        keymap.resolve_with_conditions(&contexts, &conditions, ctrl(InputKey::Character('s'))),
        Some(&Action::ToggleTheme)
    );
}

#[test]
fn shortcut_hint_rejects_shadowed_sequences_and_prefers_shorter_ones() {
    let mut keymap = Keymap::new();
    keymap.bind_sequence(
        [
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ],
        Action::ToggleTheme,
    );
    keymap.bind(ctrl(InputKey::Character('s')), Action::ToggleTheme);

    let contexts = KeyContextStack::new();
    let conditions = KeyConditions::new(Vec::<String>::new());
    assert_eq!(
        keymap.shortcut_hint(&Action::ToggleTheme, &contexts, &conditions),
        Some("Ctrl+S".to_owned())
    );

    let mut blocked = Keymap::new();
    blocked.bind(ctrl(InputKey::Character('k')), Action::FocusNext);
    blocked.bind_sequence(
        [
            ctrl(InputKey::Character('k')),
            ctrl(InputKey::Character('s')),
        ],
        Action::ToggleTheme,
    );
    assert_eq!(
        blocked.shortcut_hint(&Action::ToggleTheme, &contexts, &conditions),
        None
    );

    let mut shadowed = Keymap::new();
    shadowed.bind(ctrl(InputKey::Character('s')), Action::ToggleTheme);
    shadowed.bind(ctrl(InputKey::Character('s')), Action::FocusNext);
    assert_eq!(
        shadowed.shortcut_hint(&Action::ToggleTheme, &contexts, &conditions),
        None
    );
    assert_eq!(
        shadowed.shortcut_hint(&Action::FocusNext, &contexts, &conditions),
        Some("Ctrl+S".to_owned())
    );
}
