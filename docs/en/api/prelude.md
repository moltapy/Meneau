# Prelude Reference

For most views, `use meneau::prelude::*` brings the node factories and conversion traits into scope together. Use explicit imports when a function spans layers. In particular, the facade prelude and the lower-level `meneau::ui::prelude` have different exports.

<!-- anchor: runtime-imports -->
## Signals and derived values

The runtime prelude supplies `Signal`, `Memo` and `AppWakeHandle` even with default features disabled. Create the signal and its derived value in the same `AppContext`. Clone the signal handle before moving it into the calculation if another owner must write to it.

<!-- example: api-runtime-imports; profile: minimal -->
```rust
use meneau::prelude::{AppContext, AppWakeHandle, Memo, Signal};

fn main() {
    let mut app = AppContext::new();
    let count: Signal<u32> = app.signal(3);
    let source = count.clone();
    let total: Memo<u32> = app.memo(move |cx| source.get(cx).unwrap_or(0) * 2);
    let _wake: AppWakeHandle = app.wake_handle();
    assert_eq!(total.get(&app), Some(6));
}
```

Source · [store.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/store.rs) · [executor.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/executor.rs)

<!-- anchor: explicit-imports -->
## When to import explicitly

| Need | Import | Facade feature |
| --- | --- | --- |
| Runtime button | `meneau::prelude::button` | None required |
| Software renderer | `meneau::render::CpuRenderer` | `software` |
| Command registry | `meneau::ui::CommandRegistry` | None required |
| Headless session | `meneau::testing::TestSession` | `ui-testing` or `automation` |
| Native application | `meneau::prelude::Application` | `window` |
| Local editor | `meneau::prelude::TextAreaModel` | `ui-editing` |

This minimal registry keeps the command identifier independent of its translated title. Dispatch by ID and inspect the outcome before updating the UI.

<!-- example: api-explicit-imports; profile: minimal -->
```rust
use meneau::ui::{Command, CommandOutcome, CommandRegistry};

fn main() {
    let mut commands = CommandRegistry::<bool>::new();
    commands.register(Command::new("wrap", "Wrap", |on: &mut bool| *on = !*on))
        .unwrap();
    let mut enabled = false;
    assert_eq!(commands.execute(&mut enabled, "wrap"), CommandOutcome::Executed);
    assert!(enabled);
}
```

Source · [command.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/input/command.rs)

<!-- anchor: allowlist -->
## Read the export index

The [allowlist](../../../scripts/prelude_allowlist.json) groups names by responsibility, defining module and required feature. The static documentation site renders it below. In the repository you can also inspect the [facade exports](../../../crates/meneau/src/lib.rs).

> [!TIP]
> A source module such as `meneau_ui::runtime` identifies where an item originates. Consumers depending only on `meneau` should use the facade import. For missing methods, check that the relevant trait, for example `IntoNode`, is in scope.
