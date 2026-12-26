# `meneau-devtools`

**0.4.0** · Rust 1.92+

Observe frame timings and region activity with a bounded Timeline. Records omit widget content and input payloads.

## Usage

```toml
[dependencies]
meneau-devtools = "0.4.0"
```

```rust
fn main() {
    let timeline = meneau_devtools::Timeline::new(120);
    assert_eq!(timeline.records().len(), 0);
    assert_eq!(timeline.dropped(), 0);
}
```

[API reference](https://docs.rs/meneau-devtools/0.4.0/) · [Migration from 0.3](https://github.com/moltapy/Meneau/blob/v0.4.0/docs/implementation/0.4.0-migration.en.md)

Licensed under MIT or Apache-2.0 at your option.
