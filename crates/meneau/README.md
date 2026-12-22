# Meneau

**0.3.0 unreleased candidate** · Rust 1.89+. The example assumes a sibling Meneau checkout.

The application facade for a modular Rust desktop UI. Import `meneau::prelude::*` for runtime entities, views and declarative elements. Default features include `window`, `render`, `ui-editing` and `theme-config`. For CPU-only work, turn defaults off and enable `software`. `TestSession` runs headlessly with `ui-testing`.

Enable `devtools` for the F12 frame history and `asset-reload` for declarative asset updates. The `automation` feature requires explicit local binding. Both `automation` and `ui-testing` enable software rendering.

```toml
[dependencies]
meneau = { path = "../Meneau/crates/meneau" }
```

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

Direct background, border color and opacity bindings can reuse cached paint slots. Text and size bindings rebuild layout.

[Guide](https://github.com/moltapy/Meneau/blob/main/docs/getting-started.md) · [MIT](https://github.com/moltapy/Meneau/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/moltapy/Meneau/blob/main/LICENSE-APACHE)
