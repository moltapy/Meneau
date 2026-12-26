# `meneau`

**0.4.0** · Rust 1.92+

Build native Rust applications with retained layout, incremental painting and application-owned state.
Use `SingleWindow` for a small application or `DesktopProgram` for a multi-window host.

Default features are `window`, `render`, `theme-config` and `software`.
Add `devtools` for diagnostics, `ui-testing` for headless sessions or `asset-reload` for development.
For CPU-only desktop builds, disable defaults and enable `window` and `software`.

## Usage

```toml
[dependencies]
meneau = "0.4.0"
```

```rust
use meneau::{desktop::SingleWindow, prelude::*};

struct Counter;
#[derive(Clone)]
enum Action {
    Add,
    Reset,
}

impl AppProjection for Counter {
    type State = u32;
    type Action = Action;

    fn view(&self, count: &u32, ui: &mut ViewBuilder<'_, Action>) -> Node {
        ui.row([
            ui.button("Add")
                .icon(Icon::Add)
                .primary()
                .on_click(Action::Add),
            ui.text(*count).font_size(22).build(),
            ui.button("Reset")
                .disabled(*count == 0)
                .on_click(Action::Reset),
        ])
        .gap(16)
        .padding(24)
        .align_center()
        .build()
    }

    fn apply(&mut self, count: &mut u32, action: Action, _: &mut CommandQueue<Action>) {
        *count = match action {
            Action::Add => count.saturating_add(1),
            Action::Reset => 0,
        };
    }
}

fn main() -> Result<(), String> {
    SingleWindow::new("Counter", (360, 112), Counter, 0).run()
}
```

[API reference](https://docs.rs/meneau/0.4.0/) · [Migration from 0.3](https://github.com/moltapy/Meneau/blob/v0.4.0/docs/implementation/0.4.0-migration.en.md)

Licensed under MIT or Apache-2.0 at your option.
