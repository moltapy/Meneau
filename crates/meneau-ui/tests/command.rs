use meneau_core::{InputKey, Modifiers};
use meneau_ui::{
    Command, CommandId, CommandOutcome, CommandRegistry, CommandRegistryError, KeyChord,
    KeyConditions, KeyContextStack, Keymap, KeymapConflictKind,
};

#[derive(Default)]
struct State {
    runs: Vec<&'static str>,
    allowed: bool,
}

fn ctrl(key: InputKey) -> KeyChord {
    KeyChord::new(key, Modifiers::CONTROL)
}

#[test]
fn registers_commands_in_order_with_metadata() {
    let mut registry = CommandRegistry::new();
    registry
        .register(
            Command::new("file.save", "Save file", |state: &mut State| {
                state.runs.push("save")
            })
            .with_category("File")
            .with_description("Write the current document"),
        )
        .unwrap();
    registry
        .register(Command::new(
            "file.open",
            "Open file",
            |state: &mut State| state.runs.push("open"),
        ))
        .unwrap();

    assert_eq!(registry.len(), 2);
    assert!(!registry.is_empty());
    assert_eq!(
        registry
            .commands()
            .iter()
            .map(|command| command.title())
            .collect::<Vec<_>>(),
        ["Save file", "Open file"]
    );

    let save = registry.get("file.save").unwrap();
    assert_eq!(save.id(), &CommandId::new("file.save"));
    assert_eq!(save.category(), Some("File"));
    assert_eq!(save.description(), Some("Write the current document"));
    assert!(registry.contains("file.open"));
    assert!(!registry.contains("file.close"));
    assert!(registry.get("file.close").is_none());
}

#[test]
fn registration_rejects_empty_identifiers_titles_and_duplicates() {
    let mut registry: CommandRegistry<State> = CommandRegistry::new();

    assert_eq!(
        registry
            .register(Command::new("   ", "Title", |_: &mut State| {}))
            .unwrap_err(),
        CommandRegistryError::EmptyId
    );
    assert_eq!(
        registry
            .register(Command::new("empty.title", " \t ", |_: &mut State| {}))
            .unwrap_err(),
        CommandRegistryError::EmptyTitle {
            id: CommandId::new("empty.title")
        }
    );
    registry
        .register(Command::new("file.save", "Save", |_: &mut State| {}))
        .unwrap();
    assert_eq!(
        registry
            .register(Command::new("file.save", "Save again", |_: &mut State| {}))
            .unwrap_err(),
        CommandRegistryError::DuplicateId {
            id: CommandId::new("file.save")
        }
    );
    assert_eq!(registry.len(), 1);
    assert_eq!(registry.get("file.save").unwrap().title(), "Save");
}

#[test]
fn executes_only_enabled_and_registered_commands() {
    let mut registry = CommandRegistry::new();
    registry
        .register(
            Command::new("run", "Run", |state: &mut State| state.runs.push("run"))
                .enabled_when(|state| state.allowed),
        )
        .unwrap();

    let mut state = State::default();
    assert_eq!(registry.enabled(&state, "run"), Some(false));
    assert_eq!(
        registry.execute(&mut state, "run"),
        CommandOutcome::Disabled
    );
    assert!(state.runs.is_empty());
    assert_eq!(registry.enabled(&state, "missing"), None);
    assert_eq!(
        registry.execute(&mut state, "missing"),
        CommandOutcome::Unknown
    );

    state.allowed = true;
    assert_eq!(registry.enabled(&state, "run"), Some(true));
    assert_eq!(
        registry.execute(&mut state, "run"),
        CommandOutcome::Executed
    );
    assert_eq!(state.runs, ["run"]);
}

#[test]
fn removal_preserves_order_and_invalidates_old_indices() {
    let mut registry = CommandRegistry::new();
    for (id, title) in [("a", "A"), ("b", "B"), ("c", "C")] {
        registry
            .register(Command::new(id, title, |state: &mut State| {
                state.runs.push("run");
            }))
            .unwrap();
    }

    assert!(registry.remove("b").is_some());
    assert!(registry.remove("b").is_none());
    assert_eq!(
        registry
            .commands()
            .iter()
            .map(|command| command.title())
            .collect::<Vec<_>>(),
        ["A", "C"]
    );
    assert!(registry.get("b").is_none());
    assert_eq!(registry.get("a").unwrap().title(), "A");
    assert_eq!(registry.get("c").unwrap().title(), "C");

    registry
        .register(Command::new("b", "B again", |state: &mut State| {
            state.runs.push("b")
        }))
        .unwrap();
    assert_eq!(
        registry
            .commands()
            .iter()
            .map(|command| command.id().as_str())
            .collect::<Vec<_>>(),
        ["a", "c", "b"]
    );

    let mut state = State::default();
    assert_eq!(registry.execute(&mut state, "b"), CommandOutcome::Executed);
    assert_eq!(state.runs, ["b"]);
}

#[test]
fn keymap_resolves_command_ids_without_knowing_their_implementation() {
    let mut registry = CommandRegistry::new();
    registry
        .register(Command::new("file.save", "Save", |state: &mut State| {
            state.runs.push("save")
        }))
        .unwrap();
    registry
        .register(Command::new(
            "file.save-as",
            "Save as",
            |state: &mut State| state.runs.push("save-as"),
        ))
        .unwrap();

    let mut keymap: Keymap<CommandId> = Keymap::new();
    keymap.bind(ctrl(InputKey::Character('s')), CommandId::from("file.save"));
    keymap.bind_in(
        "editor",
        ctrl(InputKey::Character('s')),
        CommandId::from("file.save-as"),
    );

    let contexts = KeyContextStack::new();
    let conditions = KeyConditions::new(Vec::<String>::new());
    let resolved = keymap
        .resolve(&contexts, ctrl(InputKey::Character('s')))
        .unwrap()
        .clone();
    let mut state = State::default();
    assert_eq!(
        registry.execute(&mut state, resolved),
        CommandOutcome::Executed
    );
    assert_eq!(state.runs, ["save"]);

    let editor = KeyContextStack::from_iter(["editor"]);
    let resolved = keymap
        .resolve_with_conditions(&editor, &conditions, ctrl(InputKey::Character('s')))
        .unwrap()
        .clone();
    assert_eq!(
        registry.execute(&mut state, resolved),
        CommandOutcome::Executed
    );
    assert_eq!(state.runs, ["save", "save-as"]);
}

#[test]
fn conflicting_command_bindings_are_reported() {
    let mut keymap: Keymap<CommandId> = Keymap::new();
    keymap.bind(
        ctrl(InputKey::Character('k')),
        CommandId::from("palette.open"),
    );
    keymap.bind(
        ctrl(InputKey::Character('k')),
        CommandId::from("workspace.open"),
    );

    let conflicts = keymap.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert!(matches!(
        conflicts[0].kind(),
        KeymapConflictKind::Duplicate { .. }
    ));
    assert!(keymap.validate().is_some());
}

#[test]
fn unbinding_a_merged_command_binding_removes_the_default() {
    let mut defaults: Keymap<CommandId> = Keymap::new();
    defaults.bind(ctrl(InputKey::Character('s')), CommandId::from("file.save"));

    let mut user: Keymap<CommandId> = Keymap::new();
    user.bind(
        ctrl(InputKey::Character('s')),
        CommandId::from("workspace.save"),
    );
    defaults.merge(user).unbind(ctrl(InputKey::Character('s')));

    assert!(defaults.is_empty());
    assert_eq!(
        defaults.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('s'))),
        None
    );
}

#[test]
fn a_command_can_be_rebound_after_unbinding() {
    let mut keymap: Keymap<CommandId> = Keymap::new();
    keymap.bind(ctrl(InputKey::Character('s')), CommandId::from("file.save"));
    keymap.unbind(ctrl(InputKey::Character('s')));
    keymap.bind(
        ctrl(InputKey::Character('s')),
        CommandId::from("workspace.save"),
    );

    assert_eq!(keymap.len(), 1);
    let expected = CommandId::new("workspace.save");
    assert_eq!(
        keymap.resolve(&KeyContextStack::new(), ctrl(InputKey::Character('s'))),
        Some(&expected)
    );
}
