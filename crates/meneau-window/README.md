# `meneau-window`

**0.4.0** · Rust 1.92+.

Native windows, accessibility, clipboard, dialogs, IME and desktop lifecycle management.
The application supplies the presenter. Enable `asset-reload` for development reload support.
For a desktop application, start with `meneau::desktop::SingleWindow`.

## Usage

```toml
[dependencies]
meneau-window = "0.4.0"
```

```rust
fn main() {
    if meneau_window::SystemTray::is_supported() {
        println!("Tray backend available");
    }
}
```

Build local API docs with `cargo doc --locked -p meneau-window --all-features --no-deps` in the workspace.

## License

Licensed under either of [Apache-2.0](https://github.com/moltapy/Meneau/blob/main/LICENSE-APACHE) or [MIT](https://github.com/moltapy/Meneau/blob/main/LICENSE-MIT) at your option.
