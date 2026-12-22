# `meneau-core`

**0.3.0 unreleased candidate** · Rust 1.89+. The example assumes a sibling Meneau checkout. This crate has no optional features.

Pure-Rust geometry, retained CSS Flexbox/Grid layout (`taffy`), display-list `Scene`, incremental scene patching, and semantic accessibility primitives for [Meneau](https://github.com/moltapy/Meneau).

- **No windowing, GPU, or text-shaping dependencies**: Ideal for headless layout, testing, or embedding in a custom renderer.
- **Zero `unsafe`**: Enforces `#![forbid(unsafe_code)]`.

## Usage

```toml
[dependencies]
meneau-core = { path = "../Meneau/crates/meneau-core" }
```

```rust
fn main() {
    use meneau_core::{Color, Rect, Scene, SceneCommand};
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 32.0),
        color: Color::BLACK,
        radius: [0.0; 2],
    });
    assert_eq!(scene.len(), 1);
}
```

Build local API docs with `cargo doc --locked -p meneau-core --all-features --no-deps` in the workspace.

## License

Licensed under either of [Apache-2.0](https://github.com/moltapy/Meneau/blob/main/LICENSE-APACHE) or [MIT](https://github.com/moltapy/Meneau/blob/main/LICENSE-MIT) at your option.
