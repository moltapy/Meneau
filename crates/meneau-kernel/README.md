# `meneau-kernel`

**0.4.0** · Rust 1.92+

Use one Kernel per window to commit projections, route input and inspect frame records. WindowKey is independent of the platform handle.

## Usage

```toml
[dependencies]
meneau-kernel = "0.4.0"
```

```rust
fn main() {
    use meneau_kernel::{Kernel, Size, WindowKey};
    let kernel = Kernel::new(WindowKey(1), Size::new(640., 480.));
    assert_eq!(kernel.viewport().width, 640.);
}
```

[API reference](https://docs.rs/meneau-kernel/0.4.0/) · [Migration from 0.3](https://github.com/moltapy/Meneau/blob/v0.4.0/docs/implementation/0.4.0-migration.en.md)

Licensed under MIT or Apache-2.0 at your option.
