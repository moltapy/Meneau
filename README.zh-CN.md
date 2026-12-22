# Meneau

**面向复杂桌面应用的可验证增量式 Rust 原生 UI 运行时。**

[English](README.md) · [开发者文档](docs/zh-CN/index.md) · [Developer Docs](docs/en/index.md) · [架构设计](docs/architecture.md) · [验证记录](docs/verification.md)

> **当前状态：** `v0.3.0` · 最低 **Rust 1.89** · **Tier 1** Windows x64（DX12）与 macOS arm64（Metal）实机已验证 · **Tier 2** Linux X11 / Linux Wayland 与 ARM64 经 CI 验证（物理桌面实验性支持）。

---

## 为什么选择 Meneau

用 Rust 写复杂桌面应用（尤其是编辑器、IDE 与多面板工具）时，常常要在开发体验、状态归属和可预测帧率之间妥协。Meneau 围绕四条硬性设计边界构建：

- **只读视图，事务化变更**
  `View::view(&self, ui)` 强制只读——渲染阶段不可能修改业务状态或触发重入借用冲突。所有交互统一收口到 `ui.action` 事务内执行，并自动合并同批次通知。
- **可验证的增量渲染**
  基于细粒度 `Signal` 与 `Memo` 依赖追踪，颜色、边框、透明度等绘制槽（`bg`、`border_color`、`opacity`）变化时可直接原地更新，跳过视图重建、重新布局与整份场景拷贝。每一帧都会输出结构化 `FrameReport`；启用 `devtools` 后按 **F12**（已在 10,000 节点压测），可直接回看最近 30 帧的脏区、命中槽位与全量回退原因。
- **三层自定义图形与视口扩展**
  不止于标准表单控件：用 `canvas` 实现自定义 2D 矢量与图像绘制，用 `observe_bounds` 做几何感知浮层与布局锚点，用 `Surface` 构建带独立资源准备、命中测试、焦点、IME 与无障碍的图像插件、终端或 3D 视口。
- **应用主导的受控文档编辑**
  应用始终拥有原文、版本号与撤销栈的唯一真相源。通过 `TextSnapshot` 将 100,000 行文档同时投影到多个独立分屏视图，并在提交每条 `EditRequest` 前校验文档、视图与版本——原生覆盖中文 IME、CRLF 与过期编辑拦截。
- **确定性测试、语义自动化与安全热重载**
  启用 `ui-testing` 即可用 `TestSession` 在纯软件环境下跑虚拟时钟、CPU 像素快照与语义断言，测试失败自动生成单文件 HTML 视觉差异报告；`automation` 提供显式 stdio 或带令牌的本机回环语义驱动；`asset-reload` 支持主题、键位、多语言目录与 WGSL 着色器热重载，出错自动回滚到上一个有效版本。

---

## 快速开始

在 `Cargo.toml` 中引入依赖：

```toml
[dependencies]
meneau = "0.3.0"
```

编写一个带事务交互的最小原生窗口（`src/main.rs`）：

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
            .child(text(format!("计数：{}", self.count)))
            .child(
                div()
                    .px(16.0)
                    .py(8.0)
                    .rounded(6.0)
                    .child(text("加一"))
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

### 运行内置示例

```sh
cargo run -p meneau --example hello                                                    # 最小窗口
cargo run -p meneau --example pane_shell                                               # 多面板桌面工作台
cargo run -p meneau --features devtools --example incremental_inspector -- --nodes 10000  # F12 30 帧增量透视器
cargo run -p meneau --example controlled_document -- --verify-json                     # 100,000 行双视图受控文档
cargo run -p meneau --features asset-reload --example asset_reload                     # 主题/键位/WGSL 资产热重载
cargo test -p meneau --no-default-features --features ui-testing --test html_report    # 无头测试与 HTML 差异报告
```

更多 `Signal`/`Memo` 反应式用法、无头测试与平台依赖见 [快速上手指南](docs/getting-started.md)。

---

## 架构分层

Meneau 按严格的 5 层单向依赖组织工作区，无头工具、自定义宿主与完整桌面应用可以按需裁剪。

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

| Crate | 职责 | 默认 Features | 可选 Features |
| --- | --- | --- | --- |
| [`meneau`](crates/meneau/README.md) | 门面、prelude、`Application` 与 `WindowHost` | `theme-config`, `ui-editing`, `render`, `window` | `software`, `ui-testing`, `devtools`, `automation`, `asset-reload` |
| [`meneau-ui`](crates/meneau-ui/README.md) | 反应式运行时、控件、快捷键、命令路由、作用域任务 | — | `editing`, `testing`, `diagnostics`, `devtools`, `semantic-driver`, `automation` |
| [`meneau-core`](crates/meneau-core/README.md) | 几何、保留式 Taffy 布局、Scene、无障碍、RTL | — | — |
| [`meneau-render`](crates/meneau-render/README.md) | `wgpu` GPU 渲染器与确定性 CPU 光栅器 | `gpu` | `software`, `asset-reload` |
| [`meneau-window`](crates/meneau-window/README.md) | `winit` 事件循环、`wgpu` Surface、AccessKit、剪贴板、对话框 | — | `asset-reload` |
| [`meneau-text`](crates/meneau-text/README.md) | `cosmic-text` 整形、软换行、`swash` 字形光栅化 | — | `editing` |
| [`meneau-theme`](crates/meneau-theme/README.md) | 语义配色、WCAG AA/AAA 校验、`ColorVision`、TOML 配置 | `config` | — |
| [`meneau-i18n`](crates/meneau-i18n/README.md) | 语言标签协商、消息目录、部分 CLDR 整数基数规则 | — | — |
| [`meneau-config`](crates/meneau-config/README.md) | 共享默认值、应用路径与 TOML 校验 | — | — |

---

## 平台支持

- **Tier 1（实机硬件已验证）**：**Windows x64**（物理 RTX 5080 全部 9 项 DX12/CPU/交互验收通过）与 **macOS arm64**（物理 Apple M1 Metal 4 桌面会话通过中文 IME、VoiceOver、原生对话框与多窗口验证）。
- **Tier 2（CI 已验证 / 实验性）**：**Linux X11** 与 **Linux Wayland**（Ubuntu CI 测试、Clippy、MSRV 1.89、Miri 与特性组合全绿；物理 Linux 桌面会话在 `0.3.0` 中标记为 **EXPERIMENTAL**），以及 **Windows ARM64**、**Linux ARM64**（`CI-CHECKED` 交叉编译通过）。

详见 [平台验证矩阵](docs/verification/0.3.0-matrix.md) 与 [门禁登记](docs/verification/0.3.0-gate-signoff.md)。

| 能力 | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 窗口与 GPU | `winit` + `wgpu`（DX12 / Vulkan） | `winit` + `wgpu`（Metal） | `winit` + `wgpu`（Vulkan / GL） |
| 剪贴板（文本、RGBA、文件） | Win32 | `NSPasteboard` | `arboard`（Wayland / X11） |
| 文件对话框 | 原生 | 原生 | XDG Desktop Portal |
| 打开 / 文件管理器定位 | `ShellExecuteW` / Explorer | `open` / Finder | `xdg-open` / 打开父目录 |
| 系统托盘 | 原生 | `Unsupported` | `Unsupported` |
| 系统语言检测 | Win32 | `NSLocale` | POSIX 环境变量 |

---

## 测试与基准

```sh
cargo test --locked --workspace --lib --tests --no-fail-fast
cargo test --locked --workspace --doc
cargo bench -p meneau-core --bench layout --offline
python scripts/verify.py --examples
```

纯软件 / 最小配置构建检查：

```sh
cargo check --locked -p meneau --no-default-features
cargo check --locked -p meneau --no-default-features --features ui-testing
cargo test --locked -p meneau-render --no-default-features --features software --lib --tests
```

---

## 文档与社区

- **文档**：[开发者文档（中文）](docs/zh-CN/index.md) · [Developer Docs (EN)](docs/en/index.md) · [离线文档站](site/docs/index.html) · [文档总索引](docs/README.md)
- **架构与设计**：[架构说明](docs/architecture.md) · [ADR 决策记录](docs/adr/README.md) · [与 GPUI / MyGo 对比](docs/comparison.md) · [路线图](docs/roadmap.md)
- **版本与致谢**：[0.3 迁移指南](docs/migration-0.3.md) · [CHANGELOG](CHANGELOG.md) · [第三方依赖声明](THIRD_PARTY_NOTICES.md)
- **治理与安全**：[参与贡献](CONTRIBUTING.zh-CN.md) · [治理说明](GOVERNANCE.md) · [安全策略](SECURITY.md) · [支持](SUPPORT.md) · [行为准则](CODE_OF_CONDUCT.md)

## 许可协议

本项目采用 [Apache-2.0](LICENSE-APACHE) 或 [MIT](LICENSE-MIT) 双许可，可任选其一。
