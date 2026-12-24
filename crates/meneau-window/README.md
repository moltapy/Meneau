# `meneau-window`

**0.3.1** · Rust 1.89+.

Cross-platform `winit` windowing, `wgpu` surface management, AccessKit accessibility integration, system clipboard, native dialogs, desktop open/reveal, locale detection, and Chrome Trace frame telemetry for [Meneau](https://github.com/moltapy/Meneau).

- **UI- and theme-agnostic**: Has no dependency on `meneau-ui` or `meneau-theme`, while retaining `meneau-render` (`wgpu`) for synchronized Windows DWM resize (`DxgiFromVisual`).
- `asset-reload` forwards shader reload support to the renderer. Default features are empty. Windows x64 and macOS arm64 are hardware-verified Tier 1 targets; Linux X11 and Linux Wayland are Tier 2 experimental ([verification](https://github.com/moltapy/Meneau/blob/main/docs/verification.md)).
- **Audited `unsafe`**: The only crate in the Meneau workspace containing platform FFI; every `unsafe` block is guarded by an enforced `// SAFETY:` note.

## Usage

Most application authors should start from the top-level `meneau` crate (`Application` + `View`) rather than implementing `WindowView` directly.

```toml
[dependencies]
meneau-window = "0.3.1"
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
