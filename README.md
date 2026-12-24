# Meneau

**A native, incrementally verifiable desktop UI runtime for Rust.**

[简体中文](README.zh-CN.md) · [Developer Docs](docs/en/index.md) · [中文文档](docs/zh-CN/index.md) · [Architecture](docs/architecture.md) · [Verification](docs/verification.md)

> **Status:** `v0.3.1` · MSRV **Rust 1.89** · **Tier 1** hardware-verified on Windows x64 (DX12) & macOS arm64 (Metal) · **Tier 2** CI-verified / experimental on Linux X11, Linux Wayland & ARM64.

---

## Why Meneau

Desktop UI frameworks in Rust often force a trade-off between ergonomics, predictable state ownership, and verifiable frame performance. Meneau is designed around four strict invariants:

- **Read-only views, transactional state**
  `View::view(&self, ui)` is strictly read-only—rendering can never mutate model state or trigger re-entrant borrow panics. Every user interaction runs inside an explicit `ui.action` transaction with coalesced notifications.
- **Verifiable incremental rendering**
  Fine-grained `Signal` and `Memo` bindings update cached paint slots (`bg`, `border_color`, `opacity`) in place without rebuilding the view tree, re-running layout, or cloning the scene. Every frame emits a structured `FrameReport`; opt in to `devtools` and press **F12** (tested at 10,000 nodes) to inspect live damage regions, paint-slot hits, and fallback reasons over a 30-frame history.
- **Three-tier custom graphics & viewport extensions**
  Go beyond standard form controls: use `canvas` for custom 2D vector and image drawing, `observe_bounds` for geometry-aware overlays and layout anchors, and `Surface` for full GPU/3D/image-plugin/terminal viewports with first-class hit-testing, focus, IME, and accessibility.
- **Application-owned document editing**
  Your application remains the single source of truth for text buffers, revisions, and undo history. Project a 100,000-line `TextSnapshot` across independent split views and validate every `EditRequest` by document, view, and revision—with native IME, CRLF, and stale-edit protection.
- **Deterministic testing, semantic automation & safe asset reload**
  Enable `ui-testing` to drive apps headlessly through `TestSession` with virtual time, CPU pixel snapshots, semantic assertions, and self-contained HTML diff reports on failure. Opt in to `automation` (explicit stdio or token-authenticated loopback) for structured external control, and `asset-reload` to live-reload themes, keymaps, catalogs, and WGSL shaders with automatic rollback on invalid input.

---

## Quick Start

Add `meneau` to `Cargo.toml`:

```toml
[dependencies]
meneau = "0.3.1"
```

A minimal native window with transactional state updates (`src/main.rs`):

```rust
use meneau::prelude::*;

struct Counter {
    count: usize,
}

impl View for Counter {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .size_full()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(12.0)
            .child(text(format!("Count: {}", self.count)))
            .child(
                div()
                    .px(16.0)
                    .py(8.0)
                    .rounded(6.0)
                    .child(text("Increment"))
                    .on_activate(ui.action(|this, tx| {
                        this.count += 1;
                        tx.notify();
                    })),
            )
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .title("Meneau")
        .size(480, 240)
        .run_view(|_, app| app.new_entity(|_| Counter { count: 0 }))
}
```

### Run the demos

```sh
cargo run -p meneau --example hello                                                    # Minimal window
cargo run -p meneau --example pane_shell                                               # Multi-pane desktop shell
cargo run -p meneau --features devtools --example incremental_inspector -- --nodes 10000  # F12 30-frame inspector
cargo run -p meneau --example controlled_document -- --verify-json                     # 100,000-line dual-view editor
cargo run -p meneau --features asset-reload --example asset_reload                     # Live theme/keymap/WGSL reload
cargo test -p meneau --no-default-features --features ui-testing --test html_report    # Headless HTML diff report
```

See [Getting Started](docs/getting-started.md) for reactive `Signal`/`Memo` patterns, headless testing, and platform setup.

---

## Architecture

Meneau is structured as a strict 5-layer workspace so headless tools, custom embedders, and full desktop apps only pay for the layers they use.

```mermaid
flowchart TD
    facade["L4 · meneau"] --> ui["L3 · meneau-ui"]
    facade --> win["L3 · meneau-window"]
    win --> render["L2 · meneau-render"]
    win --> i18n["L2 · meneau-i18n"]
    ui --> theme["L2 · meneau-theme"]
    ui --> text["L2 · meneau-text"]
    render --> text
    text --> config["L0 · meneau-config"]
    text --> core["L1 · meneau-core"]
    i18n --> core
    theme --> core
```

| Crate | Role | Default Features | Opt-in Features |
| --- | --- | --- | --- |
| [`meneau`](crates/meneau/README.md) | Facade, prelude, `Application` & `WindowHost` | `theme-config`, `ui-editing`, `render`, `window` | `software`, `ui-testing`, `devtools`, `automation`, `asset-reload` |
| [`meneau-ui`](crates/meneau-ui/README.md) | Reactive runtime, widgets, keymaps, commands, scoped tasks | — | `editing`, `testing`, `diagnostics`, `devtools`, `semantic-driver`, `automation` |
| [`meneau-core`](crates/meneau-core/README.md) | Geometry, retained Taffy layout, scene, a11y, RTL | — | — |
| [`meneau-render`](crates/meneau-render/README.md) | `wgpu` GPU renderer & deterministic CPU rasterizer | `gpu` | `software`, `asset-reload` |
| [`meneau-window`](crates/meneau-window/README.md) | `winit` loop, `wgpu` surface, AccessKit, clipboard, dialogs | — | `asset-reload` |
| [`meneau-text`](crates/meneau-text/README.md) | `cosmic-text` shaping, soft wrapping, `swash` rasterizer | — | `editing` |
| [`meneau-theme`](crates/meneau-theme/README.md) | Semantic tokens, WCAG AA/AAA checks, `ColorVision`, TOML | `config` | — |
| [`meneau-i18n`](crates/meneau-i18n/README.md) | Locale negotiation, catalogs, partial CLDR integer plurals | — | — |
| [`meneau-config`](crates/meneau-config/README.md) | Shared defaults, app data/log paths, TOML validation | — | — |

---

## Platform Support

- **Tier 1 (Hardware-Verified):** **Windows x64** (all 9 DX12/CPU/interactive checks verified on physical RTX 5080) and **macOS arm64** (physical Apple M1 Metal 4 desktop session verified across IME, VoiceOver, dialogs, and multi-window lifecycle).
- **Tier 2 (CI-Verified / Experimental):** **Linux X11** and **Linux Wayland** (Ubuntu CI green across tests, Clippy, MSRV 1.89, Miri, and feature matrix; physical Linux desktop sessions remain **EXPERIMENTAL** for `0.3.1`), plus **Windows ARM64** and **Linux ARM64** (`CI-CHECKED` cross-compilation).

See the [platform matrix](docs/verification/0.3.1-matrix.md) and [gate register](docs/verification/0.3.1-gate-signoff.md) for exact evidence digests.

| Capability | Windows | macOS | Linux |
| --- | --- | --- | --- |
| Window & GPU | `winit` + `wgpu` (DX12 / Vulkan) | `winit` + `wgpu` (Metal) | `winit` + `wgpu` (Vulkan / GL) |
| Clipboard (text, RGBA, files) | Win32 | `NSPasteboard` | `arboard` (Wayland / X11) |
| File dialogs | Native | Native | XDG Desktop Portal |
| Open / Reveal | `ShellExecuteW` / Explorer | `open` / Finder | `xdg-open` / parent dir |
| System tray | Native | `Unsupported` | `Unsupported` |
| System locale | Win32 | `NSLocale` | POSIX locale env |

---

## Verification & Benchmarks

```sh
cargo test --locked --workspace --lib --tests --no-fail-fast
cargo test --locked --workspace --doc
cargo bench -p meneau-core --bench layout --offline
python scripts/verify.py --examples
```

Headless / software-only checks:

```sh
cargo check --locked -p meneau --no-default-features
cargo check --locked -p meneau --no-default-features --features ui-testing
cargo test --locked -p meneau-render --no-default-features --features software --lib --tests
```

---

## Documentation & Community

- **Docs**: [Developer Docs (EN)](docs/en/index.md) · [开发者文档 (中文)](docs/zh-CN/index.md) · [Offline Site](site/docs/index.html) · [Docs Hub](docs/README.md)
- **Design**: [Architecture](docs/architecture.md) · [ADRs](docs/adr/README.md) · [Comparison with GPUI & MyGo](docs/comparison.md) · [Roadmap](docs/roadmap.md)
- **Releases**: [0.3 Migration](docs/migration-0.3.md) · [CHANGELOG](CHANGELOG.md) · [Third-Party Notices](THIRD_PARTY_NOTICES.md)
- **Project**: [Contributing](CONTRIBUTING.md) · [Governance](GOVERNANCE.md) · [Security](SECURITY.md) · [Support](SUPPORT.md) · [Code of Conduct](CODE_OF_CONDUCT.md)

## License

Dual-licensed under [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
