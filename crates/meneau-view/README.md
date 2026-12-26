# `meneau-view`

**0.4.0** · Rust 1.92+

Build projections with AppProjection and ViewBuilder. Use Store for named change scopes, and check a StateTicket before accepting delayed results.

## Usage

```toml
[dependencies]
meneau-view = "0.4.0"
```

```rust
fn main() {
    let mut state = meneau_view::Store::new(0u32);
    state.update(["counter"], |count| *count += 1);
    assert_eq!(*state.read(), 1);
}
```

[API reference](https://docs.rs/meneau-view/0.4.0/) · [Migration from 0.3](https://github.com/moltapy/Meneau/blob/v0.4.0/docs/implementation/0.4.0-migration.en.md)

Licensed under MIT or Apache-2.0 at your option.
