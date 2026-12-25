# Meneau

**0.4.0 development branch** · Rust 1.92+

Meneau is a retained desktop UI framework for Rust. The application owns its state.
Use `AppProjection` to build controls and handle actions. The default features
include the native host, software and GPU presentation, and theme configuration.

```toml
[dependencies]
meneau = { path = "../Meneau/crates/meneau" }
```

```rust
use meneau::{desktop::SingleWindow, prelude::*};

struct Counter;

impl AppProjection for Counter {
    type State = u64;
    type Action = ();

    fn view(&self, count: &u64, ui: &mut ViewBuilder<'_, ()>) -> Node {
        ui.button(format!("Count {count}")).primary().on_click(())
    }

    fn apply(&mut self, count: &mut u64, _: (), _: &mut CommandQueue<()>) {
        *count += 1;
    }
}

fn main() -> Result<(), String> {
    SingleWindow::new("Counter", (400, 240), Counter, 0).run()
}
```

## Desktop workspaces

- Use `view::Store` to version independent regions and guard asynchronous completions.
- Use `editor::ControlledEditor` for each view of a document. The owner approves each pending transaction. `widgets::ControlledTextArea` provides bounded text windows.
- Use `SingleWindow::on_close` or `desktop::DesktopProgram::close_requested` for cancellation, native confirmation and asynchronous saving. A managed tray is available on Windows.

Run `cargo run --locked -p meneau --example guarded_editor` from the workspace
to try editing and close confirmation. The scratch pad never writes to disk.

[Application guide](../../docs/implementation/0.4.0-authoring.en.md) · [Migration notes](../../docs/implementation/0.4.0-migration.en.md) · [MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)
