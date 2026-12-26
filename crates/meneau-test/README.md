# `meneau-test`

**0.4.0** · Rust 1.92+

Drive a real kernel through a headless Session. Advance a VirtualClock to test time-dependent updates without sleeping.

## Usage

```toml
[dependencies]
meneau-test = "0.4.0"
```

```rust
fn main() {
    use meneau_test::{VirtualClock, kernel::KernelClock};
    use std::time::Duration;
    let mut clock = VirtualClock::default();
    clock.advance(Duration::from_millis(16));
    assert_eq!(clock.elapsed(), Duration::from_millis(16));
}
```

[API reference](https://docs.rs/meneau-test/0.4.0/) · [Migration from 0.3](https://github.com/moltapy/Meneau/blob/v0.4.0/docs/implementation/0.4.0-migration.en.md)

Licensed under MIT or Apache-2.0 at your option.
