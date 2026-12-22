# `meneau-text`

**0.3.0 unreleased candidate** · Rust 1.89+. The example assumes a sibling Meneau checkout.

Line-oriented Unicode text shaping (`cosmic-text`), soft wrapping, visible-window caching, glyph rasterization (`swash`), and optional text editing state for [Meneau](https://github.com/moltapy/Meneau).

- **Feature flags**: Default features are empty; enable `editing` for selection, IME composition, bounded undo history, and line diffs.
- **Zero `unsafe`**: Enforces `#![forbid(unsafe_code)]`.

## Usage

```toml
[dependencies]
meneau-text = { path = "../Meneau/crates/meneau-text", features = ["editing"] }
```

```rust
fn main() {
    use meneau_text::{CosmicTextEngine, TextEngine, TextStyle};
    let mut fonts = CosmicTextEngine::new();
    let _line = fonts.shape_line("Hello", &TextStyle::default()).unwrap();
}
```

Build local API docs with `cargo doc --locked -p meneau-text --all-features --no-deps` in the workspace.

## License

Licensed under either of [Apache-2.0](https://github.com/moltapy/Meneau/blob/main/LICENSE-APACHE) or [MIT](https://github.com/moltapy/Meneau/blob/main/LICENSE-MIT) at your option.
