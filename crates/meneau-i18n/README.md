# `meneau-i18n`

**0.3.0 unreleased candidate** · Rust 1.89+. The example assumes a sibling Meneau checkout. This crate has no optional features.

Locale tag parsing, fallback chains, parameterized message catalogs, selected CLDR integer cardinal families without regional overrides, and `TextDirection` support for [Meneau](https://github.com/moltapy/Meneau).

- **Standalone**: No windowing, GPU, or text-shaping dependencies.
- **Zero `unsafe`**: Enforces `#![forbid(unsafe_code)]`.

## Usage

```toml
[dependencies]
meneau-i18n = { path = "../Meneau/crates/meneau-i18n" }
```

```rust
fn main() {
    let locale = meneau_i18n::Locale::parse("zh_Hant_TW").unwrap();
    assert_eq!(locale.to_string(), "zh-Hant-TW");
}
```

Build local API docs with `cargo doc --locked -p meneau-i18n --all-features --no-deps` in the workspace.

## License

Licensed under either of [Apache-2.0](https://github.com/moltapy/Meneau/blob/main/LICENSE-APACHE) or [MIT](https://github.com/moltapy/Meneau/blob/main/LICENSE-MIT) at your option.
