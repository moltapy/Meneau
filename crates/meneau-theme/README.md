# `meneau-theme`

**0.4.0** · Rust 1.92+.

Semantic color palettes, WCAG AA/AAA contrast checking, color-vision deficiency simulation (`ColorVision`), system color scheme resolution, and optional TOML theme configuration for [Meneau](https://github.com/moltapy/Meneau).

- **Feature flags**: `config` (enabled by default) provides `ThemeConfig` and contrast-checked `ThemePatch` TOML overrides.
- **Zero `unsafe`**: Enforces `#![forbid(unsafe_code)]`.

## Usage

```toml
[dependencies]
meneau-theme = "0.4.0"
```

```rust
fn main() {
    let theme = meneau_theme::Theme::dark();
    assert_ne!(theme.text, theme.background);
}
```

Build local API docs with `cargo doc --locked -p meneau-theme --all-features --no-deps` in the workspace.

## License

Licensed under either of [Apache-2.0](https://github.com/moltapy/Meneau/blob/main/LICENSE-APACHE) or [MIT](https://github.com/moltapy/Meneau/blob/main/LICENSE-MIT) at your option.
