# Meneau

`v0.4.0` · Rust 1.92+ · MIT / Apache-2.0 · [English](README.md)

Meneau 是面向 Rust 的原生桌面 UI 框架。应用保存状态，框架按需更新布局与绘制。

[快速开始](https://moltapy.github.io/Meneau/install.html) · [控件图鉴](https://moltapy.github.io/Meneau/catalog.html) · [示例](https://moltapy.github.io/Meneau/examples.html) · [API](https://moltapy.github.io/Meneau/api.html) · [从 0.3 迁移](https://moltapy.github.io/Meneau/migration.html)

## 第一个窗口

运行 `cargo new counter`，在 Cargo.toml 中加入依赖，再用以下代码替换 src/main.rs。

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

运行 `cargo run`。点击 Add 更新计数，再点击 Reset。计数为零时，重置按钮自动禁用。

## 开发工具

小应用可从 `SingleWindow`、`AppProjection` 和 `WidgetExt` 开始。多窗口使用 `DesktopProgram`。受控编辑使用 `ControlledEditor`。用 `FrameTraceRecord` 分析帧更新。

## 平台

Windows x64 与 macOS 的实机范围见[平台矩阵](docs/verification/0.4.0-matrix.md)。Windows ARM64 与 Linux ARM64 仅交叉编译。Linux X11 与 Linux Wayland 桌面为 EXPERIMENTAL。

## Crates

| Crate | 用途 | 默认功能 | 可选功能 |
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
