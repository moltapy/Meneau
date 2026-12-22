# Getting Started

Use a local checkout of the 0.3.0 candidate. You need Rust 1.89 or newer with Edition 2024 support. For the first window use a desktop session with a working GPU backend. If you only have CI, start with [headless tests](../advanced/testing.md).

<!-- anchor: install -->
## Create a sibling project

From the directory containing the `Meneau` checkout, create a binary crate. Keep it outside the framework workspace so Cargo resolves your chosen features independently.

```bash
cargo new --edition 2024 notes
cd notes
```

Replace the empty dependencies section in `notes/Cargo.toml` with this one. Cargo resolves the path relative to this manifest.

```toml
[dependencies]
meneau = { path = "../Meneau/crates/meneau" }
```

<!-- anchor: hello -->
## Open the first window

Replace `src/main.rs` with [hello.rs](../../../crates/meneau/examples/hello.rs). The default `window` feature brings `Application` into `meneau::prelude`. The host creates an entity for the root and asks its view for a node.

<!-- example: guide-hello; profile: desktop -->
```rust
use meneau::prelude::*;

struct Hello;

impl View for Hello {
    fn view(&self, _: &Ui<Self>) -> Node {
        div()
            .size_full()
            .flex_col()
            .items_center()
            .justify_center()
            .p(24.0)
            .child(text("Hello, Meneau!"))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .title("Meneau")
        .size(480, 240)
        .run_view(|_, app| app.new_entity(|_| Hello))
}
```

Run `cargo run` from `notes`. Look for a centered greeting, then resize the window. The root fills the new space and keeps its child centered. Try removing `size_full()` to see why centering needs free space.

<!-- anchor: features -->
## Choose features per target

| Feature | Default | Capability |
| --- | --- | --- |
| `theme-config` | Yes | Parse TOML themes |
| `ui-editing` | Yes | Editing widgets and controlled projections |
| `render` | Yes | GPU renderer |
| `window` | Yes | Native host with `render` |
| `software` | No | CPU renderer |
| `ui-testing` | No | Test sessions with `software` |
| `devtools` | No | Incremental Inspector |
| `automation` | No | Local automation with `software` |
| `asset-reload` | No | Reload assets with `theme-config` |

For a separate CPU test binary, use the following dependency and the [test example](../advanced/testing.md). Compare with the [facade manifest](../../../crates/meneau/Cargo.toml) when upgrading.

```toml
[dependencies]
meneau = { path = "../Meneau/crates/meneau", default-features = false, features = ["ui-testing"] }
```

> [!WARNING]
> Adding `software` alone leaves defaults enabled. If `Application` disappears after disabling defaults, restore `window` for the desktop binary. Inspect the resolved graph with `cargo tree -e features`.
