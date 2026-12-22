# `meneau-render`

**0.3.0 unreleased candidate** · Rust 1.89+. The example assumes a sibling Meneau checkout.

Dual-backend `Scene` and shaped-text renderer for [Meneau](https://github.com/moltapy/Meneau): a hardware-accelerated `wgpu` GPU backend (`GpuRenderer`) and a deterministic CPU reference rasterizer (`CpuRenderer`) with a 1 LSB per-channel comparison for selected golden scenes.

- **Feature flags**:
  - `gpu` *(default)*: `wgpu` surface & headless offscreen renderer with WGSL shaders, scissored damage repaints, MSAA, isolated blend groups, and LRU glyph atlas.
  - `software` *(opt-in)*: Zero-GPU CPU rasterizer for deterministic headless snapshot testing.
  - `asset-reload` enables custom WGSL reload with `gpu`. The software renderer cannot install shaders.
- **Zero `unsafe`**: Enforces `#![forbid(unsafe_code)]`.

## Usage

```toml
[dependencies]
# GPU renderer (default)
# meneau-render = { path = "../Meneau/crates/meneau-render" }

# Or CPU-only snapshot renderer without wgpu
meneau-render = { path = "../Meneau/crates/meneau-render", default-features = false, features = ["software"] }
```

```rust
fn main() {
    let renderer = meneau_render::CpuRenderer::new(64, 32).unwrap();
    assert_eq!(renderer.image().width(), 64);
}
```

Build local API docs with `cargo doc --locked -p meneau-render --all-features --no-deps` in the workspace.

## License

Licensed under either of [Apache-2.0](https://github.com/moltapy/Meneau/blob/main/LICENSE-APACHE) or [MIT](https://github.com/moltapy/Meneau/blob/main/LICENSE-MIT) at your option.
