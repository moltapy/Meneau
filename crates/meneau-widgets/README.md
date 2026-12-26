# `meneau-widgets`

**0.4.0** · Rust 1.92+

Import WidgetExt on a ViewBuilder to create buttons, text, sliders and containers. Virtual lists can request a small range around the viewport.

## Usage

```toml
[dependencies]
meneau-widgets = "0.4.0"
```

```rust
fn main() {
    let rows = meneau_widgets::visible_rows(100_000, 500, 20, 4);
    assert_eq!(rows, 496..524);
}
```

[API reference](https://docs.rs/meneau-widgets/0.4.0/) · [Migration from 0.3](https://github.com/moltapy/Meneau/blob/v0.4.0/docs/implementation/0.4.0-migration.en.md)

Licensed under MIT or Apache-2.0 at your option.
