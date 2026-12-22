use meneau_core::{InputKey, Modifiers};
use meneau_ui::{
    KeyChord, KeyChordParseError, KeyConditions, KeyContextStack, KeySequenceResult,
    KeySequenceState, Keymap, KeymapConfigError, KeymapSerializeError, WhenExpr,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    FocusNext,
    FocusPrevious,
    OpenActions,
    ToggleTheme,
    Quit,
    CloseModal,
}

fn parse_action(name: &str) -> Option<Action> {
    match name {
        "focus-next" => Some(Action::FocusNext),
        "focus-previous" => Some(Action::FocusPrevious),
        "open-actions" => Some(Action::OpenActions),
        "toggle-theme" => Some(Action::ToggleTheme),
        "quit" => Some(Action::Quit),
        "close-modal" => Some(Action::CloseModal),
        _ => None,
    }
}

fn load(source: &str) -> Result<Keymap<Action>, KeymapConfigError> {
    Keymap::from_toml(source, parse_action)
}

fn ctrl(key: InputKey) -> KeyChord {
    KeyChord::new(key, Modifiers::CONTROL)
}

fn action_name(action: &Action) -> Option<String> {
    Some(
        match action {
            Action::FocusNext => "focus-next",
            Action::FocusPrevious => "focus-previous",
            Action::OpenActions => "open-actions",
            Action::ToggleTheme => "toggle-theme",
            Action::Quit => "quit",
            Action::CloseModal => "close-modal",
        }
        .to_owned(),
    )
}

#[test]
fn loads_global_and_context_bindings() {
    let keymap = load(
        r#"
        [[bindings]]
        key = "tab"
        action = "focus-next"

        [[bindings]]
        key = "shift+tab"
        action = "focus-previous"

        [[bindings]]
        key = "ctrl+k"
        action = "open-actions"
        context = "shell"

        [[bindings]]
        key = "escape"
        action = "close-modal"
        context = "modal"
        "#,
    )
    .unwrap();

    assert_eq!(keymap.len(), 4);
    assert_eq!(keymap.bindings()[2].context(), Some("shell"));
    assert_eq!(
        keymap.resolve(&KeyContextStack::from_iter(["shell"]), InputKey::Tab),
        Some(&Action::FocusNext)
    );
    assert_eq!(
        keymap.resolve(
            &KeyContextStack::from_iter(["shell"]),
            KeyChord::new(InputKey::Tab, Modifiers::SHIFT)
        ),
        Some(&Action::FocusPrevious)
    );
    assert_eq!(
        keymap.resolve(
            &KeyContextStack::from_iter(["shell"]),
            KeyChord::new(InputKey::Character('k'), Modifiers::CONTROL)
        ),
        Some(&Action::OpenActions)
    );
    assert_eq!(
        keymap.resolve(&KeyContextStack::from_iter(["shell"]), InputKey::Escape),
        None
    );
    assert_eq!(
        keymap.resolve(&KeyContextStack::from_iter(["modal"]), InputKey::Escape),
        Some(&Action::CloseModal)
    );
}

#[test]
fn active_context_binding_wins_over_global_binding() {
    let keymap = load(
        r#"
        [[bindings]]
        key = "escape"
        action = "quit"

        [[bindings]]
        key = "escape"
        action = "close-modal"
        context = "modal"
        "#,
    )
    .unwrap();

    assert_eq!(
        keymap.resolve(&KeyContextStack::from_iter(["shell"]), InputKey::Escape),
        Some(&Action::Quit)
    );
    assert_eq!(
        keymap.resolve(&KeyContextStack::from_iter(["modal"]), InputKey::Escape),
        Some(&Action::CloseModal)
    );
}

#[test]
fn rejects_unknown_or_empty_actions() {
    let unknown = load(
        r#"
        [[bindings]]
        key = "tab"
        action = "nope"
        "#,
    )
    .unwrap_err();
    assert!(matches!(
        &unknown,
        KeymapConfigError::UnknownAction { binding: 0, action } if action == "nope"
    ));
    assert_eq!(unknown.to_string(), "binding 1: unknown action `nope`");

    let empty = load(
        r#"
        [[bindings]]
        key = "tab"
        action = " "
        "#,
    )
    .unwrap_err();
    assert!(matches!(
        empty,
        KeymapConfigError::EmptyAction { binding: 0 }
    ));
}

#[test]
fn rejects_empty_context_and_invalid_chords() {
    let empty_context = load(
        r#"
        [[bindings]]
        key = "tab"
        action = "focus-next"
        context = " "
        "#,
    )
    .unwrap_err();
    assert!(matches!(
        empty_context,
        KeymapConfigError::EmptyContext { binding: 0 }
    ));

    let invalid_chord = load(
        r#"
        [[bindings]]
        key = "tab"
        action = "focus-next"

        [[bindings]]
        key = "ctrl++k"
        action = "open-actions"
        "#,
    )
    .unwrap_err();
    assert!(matches!(
        invalid_chord,
        KeymapConfigError::Chord {
            binding: 1,
            source: KeyChordParseError::EmptyModifier,
            ..
        }
    ));
}

#[test]
fn rejects_duplicate_chords_in_the_same_scope() {
    let error = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "open-actions"
        context = "shell"

        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        context = "shell"
        "#,
    )
    .unwrap_err();

    match error {
        KeymapConfigError::DuplicateBinding {
            first,
            second,
            sequence,
            context,
        } => {
            assert_eq!(first, 0);
            assert_eq!(second, 1);
            assert_eq!(
                sequence.as_slice(),
                &[KeyChord::new(InputKey::Character('k'), Modifiers::CONTROL)]
            );
            assert_eq!(context.as_deref(), Some("shell"));
        }
        other => panic!("expected duplicate binding error, got {other:?}"),
    }
}

#[test]
fn allows_the_same_chord_in_different_scopes() {
    let keymap = load(
        r#"
        [[bindings]]
        key = "escape"
        action = "quit"

        [[bindings]]
        key = "escape"
        action = "close-modal"
        context = "modal"
        "#,
    )
    .unwrap();

    assert_eq!(keymap.len(), 2);
}

#[test]
fn rejects_unknown_fields_and_accepts_an_empty_file() {
    let unknown_field = load(
        r#"
        [[bindings]]
        keyx = "tab"
        action = "focus-next"
        "#,
    )
    .unwrap_err();
    assert!(matches!(&unknown_field, KeymapConfigError::Toml(_)));
    assert!(unknown_field.to_string().contains("unknown field"));

    let empty = load("").unwrap();
    assert!(empty.is_empty());
}

#[test]
fn loads_chord_sequences_from_keys_arrays() {
    let keymap = load(
        r#"
        [[bindings]]
        keys = ["ctrl+k", "ctrl+s"]
        action = "toggle-theme"

        [[bindings]]
        keys = ["escape", "escape"]
        action = "close-modal"
        context = "modal"
        "#,
    )
    .unwrap();

    assert_eq!(keymap.len(), 2);
    assert_eq!(
        keymap.bindings()[0].sequence(),
        &[
            KeyChord::new(InputKey::Character('k'), Modifiers::CONTROL),
            KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL),
        ]
    );
    assert_eq!(keymap.bindings()[1].context(), Some("modal"));

    let contexts = KeyContextStack::new();
    let mut state = KeySequenceState::new();
    assert_eq!(
        keymap.resolve_sequence(
            &contexts,
            KeyChord::new(InputKey::Character('k'), Modifiers::CONTROL),
            &mut state,
        ),
        KeySequenceResult::Pending
    );
    assert_eq!(
        keymap.resolve_sequence(
            &contexts,
            KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL),
            &mut state,
        ),
        KeySequenceResult::Action(&Action::ToggleTheme)
    );
}

#[test]
fn rejects_bindings_without_exactly_one_of_key_or_keys() {
    let missing = load(
        r#"
        [[bindings]]
        action = "focus-next"
        "#,
    )
    .unwrap_err();
    assert!(matches!(
        missing,
        KeymapConfigError::MissingKey { binding: 0 }
    ));

    let both = load(
        r#"
        [[bindings]]
        key = "tab"
        keys = ["tab"]
        action = "focus-next"
        "#,
    )
    .unwrap_err();
    assert!(matches!(
        both,
        KeymapConfigError::BothKeyAndKeys { binding: 0 }
    ));

    let empty = load(
        r#"
        [[bindings]]
        keys = []
        action = "focus-next"
        "#,
    )
    .unwrap_err();
    assert!(matches!(empty, KeymapConfigError::EmptyKeys { binding: 0 }));
}

#[test]
fn rejects_invalid_chords_inside_keys_arrays() {
    let error = load(
        r#"
        [[bindings]]
        keys = ["ctrl+k", "ctrl+nope"]
        action = "toggle-theme"
        "#,
    )
    .unwrap_err();

    match error {
        KeymapConfigError::Chord {
            binding,
            chord,
            source,
        } => {
            assert_eq!(binding, 0);
            assert_eq!(chord, "ctrl+nope");
            assert_eq!(
                source,
                KeyChordParseError::UnknownKey {
                    name: "nope".to_owned()
                }
            );
        }
        other => panic!("expected chord error, got {other:?}"),
    }
}

#[test]
fn rejects_duplicate_sequences_from_toml() {
    let error = load(
        r#"
        [[bindings]]
        keys = ["ctrl+k", "ctrl+s"]
        action = "toggle-theme"

        [[bindings]]
        keys = ["ctrl+k", "ctrl+s"]
        action = "quit"
        "#,
    )
    .unwrap_err();

    match error {
        KeymapConfigError::DuplicateBinding {
            first,
            second,
            sequence,
            context,
        } => {
            assert_eq!((first, second), (0, 1));
            assert_eq!(sequence.len(), 2);
            assert_eq!(context, None);
        }
        other => panic!("expected duplicate binding error, got {other:?}"),
    }
}

#[test]
fn rejects_prefix_conflicts_from_toml() {
    let error = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"

        [[bindings]]
        keys = ["ctrl+k", "ctrl+s"]
        action = "focus-next"
        "#,
    )
    .unwrap_err();

    match error {
        KeymapConfigError::PrefixBinding {
            prefix_binding,
            longer_binding,
            prefix,
            longer,
            context,
        } => {
            assert_eq!((prefix_binding, longer_binding), (0, 1));
            assert_eq!(
                prefix.as_slice(),
                &[KeyChord::new(InputKey::Character('k'), Modifiers::CONTROL)]
            );
            assert_eq!(longer.len(), 2);
            assert_eq!(context, None);
        }
        other => panic!("expected prefix binding error, got {other:?}"),
    }
}

#[test]
fn allows_prefix_sharing_across_scopes() {
    let keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"

        [[bindings]]
        keys = ["ctrl+k", "ctrl+s"]
        action = "focus-next"
        context = "modal"
        "#,
    )
    .unwrap();

    assert_eq!(keymap.len(), 2);
}

#[test]
fn loads_when_expressions_and_resolves_with_conditions() {
    let keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        when = "editorFocus && !modalOpen"

        [[bindings]]
        key = "ctrl+k"
        action = "focus-next"
        when = "!editorFocus"

        [[bindings]]
        key = "escape"
        action = "close-modal"
        context = "modal"
        when = "modalOpen"
        "#,
    )
    .unwrap();

    assert_eq!(keymap.len(), 3);
    assert_eq!(
        keymap.bindings()[0].when(),
        Some(&WhenExpr::parse("editorFocus && !modalOpen").unwrap())
    );
    assert_eq!(keymap.bindings()[2].context(), Some("modal"));

    let contexts = KeyContextStack::new();
    let mut conditions = KeyConditions::new(["editorFocus"]);
    assert_eq!(
        keymap.resolve_with_conditions(
            &contexts,
            &conditions,
            KeyChord::new(InputKey::Character('k'), Modifiers::CONTROL)
        ),
        Some(&Action::ToggleTheme)
    );

    conditions.clear();
    assert_eq!(
        keymap.resolve_with_conditions(
            &contexts,
            &conditions,
            KeyChord::new(InputKey::Character('k'), Modifiers::CONTROL)
        ),
        Some(&Action::FocusNext)
    );
    assert_eq!(
        keymap.resolve(
            &contexts,
            KeyChord::new(InputKey::Character('k'), Modifiers::CONTROL)
        ),
        None
    );

    let modal = KeyContextStack::from_iter(["modal"]);
    conditions.insert("modalOpen");
    assert_eq!(
        keymap.resolve_with_conditions(&modal, &conditions, InputKey::Escape),
        Some(&Action::CloseModal)
    );
}

#[test]
fn rejects_invalid_when_expressions() {
    let error = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        when = "editorFocus &&"
        "#,
    )
    .unwrap_err();

    match error {
        KeymapConfigError::When { binding, source } => {
            assert_eq!(binding, 0);
            assert!(source.message().contains("expected a condition"));
        }
        other => panic!("expected when expression error, got {other:?}"),
    }

    let error = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        when = "   "
        "#,
    )
    .unwrap_err();
    assert!(matches!(error, KeymapConfigError::When { binding: 0, .. }));
}

#[test]
fn allows_duplicate_and_prefix_overlaps_with_different_when_expressions() {
    let keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        when = "editorFocus"

        [[bindings]]
        key = "ctrl+k"
        action = "focus-next"
        when = "!editorFocus"

        [[bindings]]
        keys = ["ctrl+j", "ctrl+s"]
        action = "quit"
        when = "editorFocus"

        [[bindings]]
        key = "ctrl+j"
        action = "focus-previous"
        when = "!editorFocus"
        "#,
    )
    .unwrap();

    assert_eq!(keymap.len(), 4);
    assert!(keymap.conflicts().is_empty());
}

#[test]
fn rejects_duplicate_sequences_with_identical_when_expressions() {
    let error = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        when = "editorFocus"

        [[bindings]]
        key = "ctrl+k"
        action = "focus-next"
        when = "editorFocus"
        "#,
    )
    .unwrap_err();

    match error {
        KeymapConfigError::DuplicateBinding {
            first,
            second,
            sequence,
            context,
        } => {
            assert_eq!((first, second), (0, 1));
            assert_eq!(sequence.len(), 1);
            assert_eq!(context, None);
        }
        other => panic!("expected duplicate binding error, got {other:?}"),
    }
}

#[test]
fn rejects_prefix_conflicts_with_identical_when_expressions() {
    let error = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        when = "editorFocus"

        [[bindings]]
        keys = ["ctrl+k", "ctrl+s"]
        action = "focus-next"
        when = "editorFocus"
        "#,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        KeymapConfigError::PrefixBinding {
            prefix_binding: 0,
            longer_binding: 1,
            ..
        }
    ));
}

#[test]
fn serializes_and_reloads_contexts_sequences_and_when() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::OpenActions)
        .bind_sequence_in_when(
            "shell",
            [
                ctrl(InputKey::Character('k')),
                ctrl(InputKey::Character('s')),
            ],
            WhenExpr::parse("editorFocus && !modalOpen").unwrap(),
            Action::ToggleTheme,
        )
        .bind_in("modal", InputKey::Escape, Action::CloseModal);

    let source = keymap.to_toml(action_name).unwrap();
    assert!(source.contains("[[bindings]]"));
    assert!(source.contains("key = \"Ctrl+K\""));
    assert!(source.contains("keys = ["));
    assert!(source.contains("context = \"shell\""));
    assert!(source.contains("when = \"editorFocus && !modalOpen\""));

    let reloaded = load(&source).unwrap();
    assert_eq!(reloaded, keymap);
    assert_eq!(reloaded.bindings()[1].context(), Some("shell"));
    assert_eq!(reloaded.bindings()[1].sequence().len(), 2);
    assert_eq!(
        reloaded.bindings()[1].when(),
        Some(&WhenExpr::parse("editorFocus && !modalOpen").unwrap())
    );
}

#[test]
fn serializes_a_non_ascii_key_that_parses_back() {
    let mut keymap = Keymap::new();
    keymap.bind(InputKey::Character('ß'), Action::Quit);

    let source = keymap.to_toml(action_name).unwrap();
    assert!(source.contains("key = \"ß\""));
    assert_eq!(load(&source).unwrap(), keymap);
}

#[test]
fn serializes_an_empty_keymap_to_a_reloadable_document() {
    let keymap = Keymap::<Action>::new();
    let source = keymap.to_toml(|_| unreachable!("no bindings")).unwrap();
    let reloaded = load(&source).unwrap();
    assert!(reloaded.is_empty());
}

#[test]
fn serialization_reports_action_mapping_failures() {
    let mut keymap = Keymap::new();
    keymap.bind(ctrl(InputKey::Character('q')), Action::Quit);

    let error = keymap.to_toml(|_| None).unwrap_err();
    assert!(matches!(
        error,
        KeymapSerializeError::UnmappedAction { binding: 0 }
    ));

    let error = keymap.to_toml(|_| Some("   ".to_owned())).unwrap_err();
    assert!(matches!(
        error,
        KeymapSerializeError::EmptyAction { binding: 0 }
    ));
}

#[test]
fn serialization_rejects_values_that_do_not_round_trip() {
    let mut context = Keymap::new();
    context.bind_in(
        " shell ",
        ctrl(InputKey::Character('k')),
        Action::ToggleTheme,
    );
    let error = context.to_toml(action_name).unwrap_err();
    assert!(matches!(
        error,
        KeymapSerializeError::InvalidContext { binding: 0 }
    ));

    let mut when = Keymap::new();
    when.bind_when(
        ctrl(InputKey::Character('k')),
        WhenExpr::condition("bad name"),
        Action::ToggleTheme,
    );
    let error = when.to_toml(action_name).unwrap_err();
    assert!(matches!(
        error,
        KeymapSerializeError::InvalidWhen { binding: 0 }
    ));

    let mut chord = Keymap::new();
    chord.bind(
        KeyChord::new(InputKey::Character('A'), Modifiers::NONE),
        Action::ToggleTheme,
    );
    let error = chord.to_toml(action_name).unwrap_err();
    match error {
        KeymapSerializeError::UnrepresentableChord { binding, chord } => {
            assert_eq!(binding, 0);
            assert_eq!(
                chord,
                KeyChord::new(InputKey::Character('A'), Modifiers::NONE)
            );
        }
        other => panic!("expected unrepresentable chord error, got {other:?}"),
    }
}

#[test]
fn serialization_rejects_conflicting_bindings() {
    let mut keymap = Keymap::new();
    keymap
        .bind(ctrl(InputKey::Character('k')), Action::ToggleTheme)
        .bind(ctrl(InputKey::Character('k')), Action::Quit);

    let error = keymap.to_toml(action_name).unwrap_err();
    match error {
        KeymapSerializeError::Conflict(conflict) => {
            assert_eq!(conflict.context(), None);
            assert!(conflict.to_string().contains("duplicates binding"));
        }
        other => panic!("expected conflict error, got {other:?}"),
    }
}

#[test]
fn serialization_allows_conditional_overlaps() {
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

    let source = keymap.to_toml(action_name).unwrap();
    let reloaded = load(&source).unwrap();
    assert_eq!(reloaded, keymap);
}

#[test]
fn merged_layers_replace_defaults_and_serialize_once() {
    let mut keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        "#,
    )
    .unwrap();
    let user = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "focus-next"
        "#,
    )
    .unwrap();

    keymap.merge(user);
    assert_eq!(keymap.len(), 1);
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('k'))),
        Some(&Action::FocusNext)
    );

    let source = keymap.to_toml(action_name).unwrap();
    assert_eq!(source.matches("[[bindings]]").count(), 1);
    let reloaded = load(&source).unwrap();
    assert_eq!(reloaded, keymap);
}

#[test]
fn toml_unbind_removes_global_bindings_but_keeps_contextual_ones() {
    let mut keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"

        [[bindings]]
        key = "ctrl+k"
        action = "open-actions"
        context = "shell"
        "#,
    )
    .unwrap();

    keymap
        .apply_toml(
            r#"
            [[bindings]]
            key = "ctrl+k"
            unbind = true
            "#,
            parse_action,
        )
        .unwrap();

    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('k'))),
        None
    );
    assert_eq!(
        keymap.resolve(
            &KeyContextStack::from_iter(["shell"]),
            ctrl(InputKey::Character('k'))
        ),
        Some(&Action::OpenActions)
    );
}

#[test]
fn toml_unbind_with_a_condition_removes_only_that_variant() {
    let mut keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "focus-next"
        when = "editorFocus"

        [[bindings]]
        key = "ctrl+k"
        action = "open-actions"
        when = "modalOpen"
        "#,
    )
    .unwrap();

    keymap
        .apply_toml(
            r#"
            [[bindings]]
            key = "ctrl+k"
            unbind = true
            when = "editorFocus"
            "#,
            parse_action,
        )
        .unwrap();

    assert_eq!(keymap.len(), 1);
    let chord = ctrl(InputKey::Character('k'));
    assert_eq!(
        keymap.resolve_with_conditions(
            &KeyContextStack::new(),
            &KeyConditions::new(["editorFocus"]),
            chord,
        ),
        None
    );
    assert_eq!(
        keymap.resolve_with_conditions(
            &KeyContextStack::new(),
            &KeyConditions::new(["modalOpen"]),
            chord,
        ),
        Some(&Action::OpenActions)
    );
}

#[test]
fn toml_unbind_removes_a_multi_chord_sequence() {
    let mut keymap = load(
        r#"
        [[bindings]]
        keys = ["ctrl+k", "ctrl+s"]
        action = "focus-next"

        [[bindings]]
        key = "tab"
        action = "focus-next"
        "#,
    )
    .unwrap();

    keymap
        .apply_toml(
            r#"
            [[bindings]]
            keys = ["ctrl+k", "ctrl+s"]
            unbind = true
            "#,
            parse_action,
        )
        .unwrap();

    assert_eq!(keymap.len(), 1);
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), InputKey::Tab),
        Some(&Action::FocusNext)
    );
}

#[test]
fn toml_overlay_replaces_a_default_binding_without_unbinding() {
    let mut keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        "#,
    )
    .unwrap();

    keymap
        .apply_toml(
            r#"
            [[bindings]]
            key = "ctrl+k"
            action = "focus-next"
            "#,
            parse_action,
        )
        .unwrap();

    assert_eq!(keymap.len(), 1);
    let chord = ctrl(InputKey::Character('k'));
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), chord),
        Some(&Action::FocusNext)
    );

    let source = keymap.to_toml(action_name).unwrap();
    assert!(!source.contains("unbind"));
    assert_eq!(load(&source).unwrap(), keymap);
}

#[test]
fn toml_unbind_then_rebind_in_one_file_uses_file_order() {
    let keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"

        [[bindings]]
        key = "ctrl+k"
        unbind = true

        [[bindings]]
        key = "ctrl+k"
        action = "focus-next"
        "#,
    )
    .unwrap();

    assert_eq!(keymap.len(), 1);
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('k'))),
        Some(&Action::FocusNext)
    );
}

#[test]
fn toml_overlay_is_atomic_when_validation_fails() {
    let mut keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"
        "#,
    )
    .unwrap();
    let before = keymap.clone();

    let error = keymap
        .apply_toml(
            r#"
            [[bindings]]
            keys = ["ctrl+k", "ctrl+s"]
            action = "focus-next"
            "#,
            parse_action,
        )
        .unwrap_err();

    assert!(matches!(
        error,
        KeymapConfigError::PrefixBinding {
            prefix_binding: 0,
            longer_binding: 1,
            ..
        }
    ));
    assert_eq!(keymap, before);
}

#[test]
fn rejects_actions_on_unbind_and_missing_binding_actions() {
    let action_on_unbind = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "focus-next"
        unbind = true
        "#,
    )
    .unwrap_err();
    assert!(matches!(
        action_on_unbind,
        KeymapConfigError::ActionOnUnbind { binding: 0 }
    ));

    let missing_action = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        "#,
    )
    .unwrap_err();
    assert!(matches!(
        missing_action,
        KeymapConfigError::MissingAction { binding: 0 }
    ));
}

#[test]
fn toml_unbind_without_a_condition_removes_every_variant() {
    let mut keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "focus-next"
        when = "editorFocus"

        [[bindings]]
        key = "ctrl+k"
        action = "open-actions"
        when = "modalOpen"
        "#,
    )
    .unwrap();

    keymap
        .apply_toml(
            r#"
            [[bindings]]
            key = "ctrl+k"
            unbind = true
            "#,
            parse_action,
        )
        .unwrap();

    assert!(keymap.is_empty());
}

#[test]
fn toml_unbind_in_a_context_leaves_the_global_binding() {
    let mut keymap = load(
        r#"
        [[bindings]]
        key = "ctrl+k"
        action = "toggle-theme"

        [[bindings]]
        key = "ctrl+k"
        action = "open-actions"
        context = "shell"
        "#,
    )
    .unwrap();

    keymap
        .apply_toml(
            r#"
            [[bindings]]
            key = "ctrl+k"
            unbind = true
            context = "shell"
            "#,
            parse_action,
        )
        .unwrap();

    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('k'))),
        Some(&Action::ToggleTheme)
    );
    assert_eq!(
        keymap.resolve(
            &KeyContextStack::from_iter(["shell"]),
            ctrl(InputKey::Character('k'))
        ),
        Some(&Action::ToggleTheme)
    );
}
