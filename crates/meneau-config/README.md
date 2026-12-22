# `meneau-config`

**0.3.0 unreleased candidate** · Rust 1.89+. The example assumes a sibling Meneau checkout. This crate has no optional features.

Shared configuration defaults, standard application paths, and TOML validation for [Meneau](https://github.com/moltapy/Meneau).

- **Zero `unsafe`**: Enforces `#![forbid(unsafe_code)]`.
- **Single source of truth**: Holds shared defaults (`DEFAULT_FONT_SIZE`, `DEFAULT_CODE_FONT_SIZE`, `DEFAULT_LINE_HEIGHT`, `DEFAULT_TAB_WIDTH`), `TextConfig`, and platform-aware `app_data_dir` / `app_logs_dir`.

## Usage

```toml
[dependencies]
meneau-config = { path = "../Meneau/crates/meneau-config" }
```

```rust
fn main() {
    let config = meneau_config::TextConfig::default();
    println!("{config:?}");
}
```

Build local API docs with `cargo doc --locked -p meneau-config --all-features --no-deps` in the workspace.

## License

Licensed under either of [Apache-2.0](https://github.com/moltapy/Meneau/blob/main/LICENSE-APACHE) or [MIT](https://github.com/moltapy/Meneau/blob/main/LICENSE-MIT) at your option.
