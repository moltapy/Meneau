# Input and Commands

A shortcut needs three decisions. Who has focus? Is the command available here? Who executes it? Keep the answer to the last question in one registry so menus and keyboard bindings invoke the same behavior.

<!-- anchor: focus -->
## Follow the focused path

Allocate a stable `FocusId::new()` in the model, associate it with `div().track_focus(id).key_context("editor")` and use `window.focus(id)` when opening the editor. Capture runs from ancestors toward the target. Bubbling runs back toward ancestors. Use `on_key_down_capture` for a shortcut that must run before the field handles the key.

Call `tx.request_focus(id)` when opening a modal. The window checks a new target after the next layout reconciles the focus scopes. A disabled or blocked target fails immediately. If a requested target never mounts, `window.take_last_action_error()` reports `InvalidFocusOwner`. Use `modal(...).restore_focus(id)` to update the return destination while the modal is open.

`on_activate` accepts the primary button, keyboard activation and accessibility clicks. Use `on_click` to inspect other buttons. The stop helpers work on either side of a listener. Use `tx.prevent_default()` for focus transfer on press, pending keyboard defaults or scrolling in an ancestor. Text, IME, file drops and resolved commands have no subsequent default and return `InvalidPhase`. Use `tx.stop_propagation()` to stop bubbling.

Bind custom accessibility actions with `div().on_accessibility_action(editable, ui.action_with(...))`. The callback receives the model, an `&A11yActionKind` and the transaction. Enable `editable` for text replacement with `SetValue`. Successful dispatch counts as handled.

<!-- anchor: router -->
## Route Ctrl+S with a condition

This unit-sized example needs no default features. Import routing types from `meneau::ui` and key types from the prelude. Supply context and condition data separately. Here the context stack is empty and the caller explicitly enables the `editor` condition.

<!-- example: guide-router; profile: minimal -->
```rust
use meneau::prelude::*;
use meneau::ui::{Command, CommandId, CommandRegistry, CommandRouter};

fn main() {
    let mut commands = CommandRegistry::new();
    commands.register(Command::new("file.save", "Save", |count: &mut u32| {
        *count += 1;
    })).unwrap();
    let chord = KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL);
    let mut keys = Keymap::new();
    keys.bind_when(chord, WhenExpr::parse("editor && !readonly").unwrap(),
        CommandId::new("file.save"));
    let mut router = CommandRouter::new(commands, keys);
    let mut count = 0;
    for conditions in [KeyConditions::new(["editor", "readonly"]),
                       KeyConditions::new(["editor"])] {
        let _ = router.handle_chord_with_conditions(
            &mut count, &KeyContextStack::new(), &conditions, chord);
    }
    assert_eq!(count, 1);
}
```

The first chord is ignored. For multi-key sequences pass `tx.now()` to `handle_chord_with_conditions_at` so timeouts follow the app clock. Check `is_handled()` before suppressing a pending default with `tx.prevent_default()`. Notify readers if state changed.

> [!WARNING]
> While the text field is composing, leave Enter and arrows to the IME. See the guard and typed event binding in [command_palette.rs](../../../crates/meneau/examples/command_palette.rs), which uses the default desktop and editing features.
