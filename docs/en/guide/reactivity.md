# Reactivity and Transactions

Follow one click to the next frame. The button shows an owned snapshot of the count. Updating the integer does not change that string. The runtime needs to know when to call the view again.

<!-- anchor: counter -->
## Bind an action during the build

Use the default desktop features. `button`, `View` and `Application` are in `meneau::prelude`. Paste this into the [starter project](getting-started.md) and click twice.

<!-- example: guide-counter; profile: desktop -->
```rust
use meneau::prelude::*;

struct Counter {
    count: u32,
}

impl View for Counter {
    fn view(&self, ui: &Ui<Self>) -> Node {
        button(format!("Count: {}", self.count), ui.theme())
            .on_activate(ui.action(|model, tx| {
                model.count += 1;
                tx.notify();
            }))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .title("Counter")
        .run_view(|_, app| app.new_entity(|_| Counter { count: 0 }))
}
```

Expect `Count: 2`. `ui.action` creates a weak binding scoped to this mount. Only activation borrows the model mutably. Use `ui.action_with` for an event such as `&KeyDownEvent`. The closure receives the event between the model and the transaction.

<!-- anchor: transaction -->
## Choose the right Transaction operation

| Operation | What happens |
| --- | --- |
| `model.count += 1` | Changes a field without announcing it |
| `tx.notify()` | Notifies observers and structural readers once per entity in the batch |
| `tx.set(&signal, value)` | Returns `Ok(false)` for an equal value on a valid signal |
| `tx.request_redraw()` | Requests a frame without notifying model observers |
| `tx.update(&other, f)` | Leases another entity in the same batch. Notify its readers inside `f` |

> [!WARNING]
> Nested updates share the batch. Recursively leasing the current model returns `ActionError::ReentrantUpdate`. Validate the edit before mutating fields. Panics release leases without rolling back writes.

<!-- anchor: signals -->
## Decide where a value is read

For a count shared by two windows, use a `Signal`. Reading it with `ui.get` tracks a structural dependency. Use `ui.memo` to track a cached result, like the [dirty flag](why-meneau.md). Handle unavailable values explicitly. If the only output is a color, try [binding it directly](../cookbook/paint-only.md).

> [!TIP]
> Remove `tx.notify()` and observe the stale label before any unrelated rebuild. Restore it and compare. See [transaction.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/transaction.rs) for validation and event capabilities.
