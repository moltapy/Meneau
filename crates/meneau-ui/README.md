# `meneau-ui`

**0.3.0 unreleased candidate** · Rust 1.89+. The example assumes a sibling Meneau checkout.

Hybrid reactive UI runtime (`Entity<T>` + fine-grained `Signal<T>` / `Memo<T>`), three-phase `UiElement` pipeline, interactive widgets, context-aware keymaps, command routing, animations, and foreground/background task execution for [Meneau](https://github.com/moltapy/Meneau).

- **Feature flags**: Default features are empty. Enable `editing` for text input/editor widgets (`TextField`, `TextArea`, `ControlledTextArea`) and `testing` for headless test helpers. Both `automation` and `testing` enable `semantic-driver`. Both `devtools` and `testing` enable `diagnostics`. The facade owns transport and PNG output.
- **Zero `unsafe`**: Enforces `#![forbid(unsafe_code)]`.

## Usage

Most desktop applications should depend on the top-level `meneau` facade crate instead of `meneau-ui` directly.

```toml
[dependencies]
meneau-ui = { path = "../Meneau/crates/meneau-ui", features = ["editing"] }
```

```rust
fn main() {
    let mut cx = meneau_ui::runtime::AppContext::new();
    let value = cx.signal(1);
    let double = cx.memo(move |cx| value.get(cx).unwrap_or_default() * 2);
    assert_eq!(double.signal().get(&cx), Some(2));
}
```

Build local API docs with `cargo doc --locked -p meneau-ui --all-features --no-deps` in the workspace.

## License

Licensed under either of [Apache-2.0](https://github.com/moltapy/Meneau/blob/main/LICENSE-APACHE) or [MIT](https://github.com/moltapy/Meneau/blob/main/LICENSE-MIT) at your option.
