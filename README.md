# Meneau

`v0.4.0` · Rust 1.92+ · MIT / Apache-2.0 · [简体中文](README.zh-CN.md)

Meneau is a native desktop UI framework for Rust. Your application owns the state and Meneau updates layout and paint as needed.

[Quick start](https://moltapy.github.io/Meneau/en-install.html) · [Widgets](https://moltapy.github.io/Meneau/en-catalog.html) · [Examples](https://moltapy.github.io/Meneau/en-examples.html) · [API](https://moltapy.github.io/Meneau/en-api.html) · [Migrate from 0.3](https://moltapy.github.io/Meneau/en-migration.html)

## Your first window

Run `cargo new counter`, add the dependency to Cargo.toml and replace src/main.rs with this example.

```toml
[dependencies]
meneau = "0.4.0"
```

```rust
use meneau::{desktop::SingleWindow, prelude::*};

struct Counter;
#[derive(Clone)]
enum Action {
    Add,
    Reset,
}

impl AppProjection for Counter {
    type State = u32;
    type Action = Action;

    fn view(&self, count: &u32, ui: &mut ViewBuilder<'_, Action>) -> Node {
        ui.row([
            ui.button("Add")
                .icon(Icon::Add)
                .primary()
                .on_click(Action::Add),
            ui.text(*count).font_size(22).build(),
            ui.button("Reset")
                .disabled(*count == 0)
                .on_click(Action::Reset),
        ])
        .gap(16)
        .padding(24)
        .align_center()
        .build()
    }

    fn apply(&mut self, count: &mut u32, action: Action, _: &mut CommandQueue<Action>) {
        *count = match action {
            Action::Add => count.saturating_add(1),
            Action::Reset => 0,
        };
    }
}

fn main() -> Result<(), String> {
    SingleWindow::new("Counter", (360, 112), Counter, 0).run()
}
```

Run `cargo run`. Click Add to update the count and Reset to clear it. The reset button is disabled at zero.

## Development tools

Start with `SingleWindow`, `AppProjection` and `WidgetExt`. Use `DesktopProgram` for multiple windows, `ControlledEditor` for editing and `FrameTraceRecord` for frame diagnostics.

## Platforms

See the [matrix](docs/verification/0.4.0-matrix.md) for Windows x64 and macOS hardware coverage. Windows ARM64 and Linux ARM64 are cross-compiled only. Linux X11 and Linux Wayland desktops are EXPERIMENTAL.

## Crates

| Crate | Purpose | Default | Optional |
| --- | --- | --- | --- |
| [`meneau-config`](https://docs.rs/meneau-config/0.4.0/) | Typed configuration and application defaults for Meneau desktop UIs | — | — |
| [`meneau-core`](https://docs.rs/meneau-core/0.4.0/) | Geometry, layout, accessible semantics and retained scene primitives for Meneau | — | — |
| [`meneau-i18n`](https://docs.rs/meneau-i18n/0.4.0/) | Locale negotiation and localized message catalogs for Meneau applications | — | — |
| [`meneau-text`](https://docs.rs/meneau-text/0.4.0/) | Text shaping, glyph layout and line geometry for Meneau editors | — | `editing` |
| [`meneau-theme`](https://docs.rs/meneau-theme/0.4.0/) | Semantic palettes, component overrides and contrast checks for Meneau | `config` | — |
| [`meneau-render`](https://docs.rs/meneau-render/0.4.0/) | CPU and wgpu rendering with incremental damage tracking for Meneau scenes | `gpu` | `asset-reload`, `software` |
| [`meneau-window`](https://docs.rs/meneau-window/0.4.0/) | Native window hosting, IME, clipboard and desktop integration for Meneau | — | `asset-reload` |
| [`meneau-kernel`](https://docs.rs/meneau-kernel/0.4.0/) | Retained trees, input routing and frame transactions | — | — |
| [`meneau-editor`](https://docs.rs/meneau-editor/0.4.0/) | Versioned editing and document projections | — | — |
| [`meneau-view`](https://docs.rs/meneau-view/0.4.0/) | Application projections, actions and docking | — | — |
| [`meneau-widgets`](https://docs.rs/meneau-widgets/0.4.0/) | Reusable controls and virtual views | — | — |
| [`meneau-devtools`](https://docs.rs/meneau-devtools/0.4.0/) | Structured kernel diagnostics | — | — |
| [`meneau-test`](https://docs.rs/meneau-test/0.4.0/) | Headless interaction and rendering tests | — | — |
| [`meneau`](https://docs.rs/meneau/0.4.0/) | A Rust desktop UI framework with incremental rendering, controlled text editing and headless testing | `window`, `render`, `theme-config`, `software` | `asset-reload`, `devtools`, `ui-testing` |

[Changelog](CHANGELOG.md) · [Security](SECURITY.md) · [Contributing](CONTRIBUTING.md)
