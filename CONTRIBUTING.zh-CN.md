# 参与 Meneau 贡献

[English](CONTRIBUTING.md)

感谢你关注并参与 Meneau！本文档说明构建、测试、代码规范与提交流程，帮助你的 Pull Request 更高效地通过审查。

项目治理机制、维护者职责与版本策略请参阅 [`GOVERNANCE.md`](GOVERNANCE.md) 和 [`MAINTAINERS.md`](MAINTAINERS.md)。

## 新贡献者入门

1. 浏览带有 `good first issue` 或 `help wanted` 标签的 Issue（标签规范见 [`.github/labels.yml`](.github/labels.yml)）。
2. 先阅读 [`docs/architecture.md`](docs/architecture.md) 与 [`docs/adr/README.md`](docs/adr/README.md)，了解 9 个 crate 的分层关系以及 `runtime` 推荐层与 `meneau-core` 底层原语的边界。
3. 涉及重大公共 API 变更或架构演进时，请先使用 **RFC / Architecture Proposal** 模板发起提案，达成共识后再投入实现。

## 本地构建与验证

Meneau 0.3.1 使用 Rust 1.89+、Python 3.11+ 和 Node.js。桌面应用从 `Application::run_view` 开始。请先阅读[迁移指南](docs/migration-0.3.md)与[门禁登记](docs/verification/0.3.1-gate-signoff.md)。首次构建可用 `cargo fetch --locked` 准备缓存。

```sh
python scripts/verify.py --examples
python scripts/m4_guard.py
python -m unittest discover -s scripts -p "test_*.py"
node --check site/app.js
node scripts/site-test.cjs --structure
cargo test --locked --offline -p meneau --features ui-testing --test devtools_host default_build_passes_f12_to_business -- --exact
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-targets
cargo test --locked --workspace --doc
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --no-default-features
```

在 PowerShell 下请先执行 `$env:RUSTDOCFLAGS = "-D warnings"` 再运行 `cargo doc`。

默认 F12 测试必须恰好执行一项。站点结构检查只验证页面结构。正式采集后还需运行 `node scripts/site-test.cjs` 和 `python scripts/gallery.py --check`（需要 Pillow）。各平台待验证项见[平台矩阵](docs/verification/0.3.1-matrix.md)。

### MSRV 与 Feature 矩阵

本工作区声明的最低支持 Rust 版本（MSRV）为 **1.89**。CI 会在 Windows、macOS、Linux 三端验证 MSRV，同时验证 `--all-features`、`--no-default-features` 以及 `meneau-render --no-default-features --features software`。

### GPU 适配器说明

GPU 渲染测试需要图形适配器。Linux CI 安装了 `mesa-vulkan-drivers`（lavapipe 软件光栅器）；无 GPU 环境可先验证纯软件路径 `--no-default-features --features software`。

## 代码与工程规范

- **测试代码之外禁止 `unwrap` 与 `panic!`**：`crates/meneau/tests/panicking_calls.rs` 扫描库源码，检查 `assert!`，逐项维护带说明的例外。示例和基准不在范围内。
- **所有公共 API 必须有文档注释**：全仓启用 `warn(missing_docs)`（`meneau-ui` 为 `deny(missing_docs)`）。
- **`meneau-window` 之外零 `unsafe`**：其余 8 个 crate 均开启 `#![forbid(unsafe_code)]`；`meneau-window` 内每一处 `unsafe` 必须附带 `// SAFETY:` 说明（由 `safety_notes.rs` 门禁检查）。
- **公共枚举默认 `#[non_exhaustive]`**：除 4 个渲染协议枚举（`SceneCommand`、`Gradient`、`BlendMode`、`GlyphContent`）外全部开放扩展，由 `public_enums.rs` 检查。
- **构建器与树类型标注 `#[must_use]`**，且公共错误类型实现标准 `Error::source()` 链（分别由 `builder_types.rs`、`error_types.rs` 检查）。

## 提交与 PR 规范

- 每个 commit 与 PR 聚焦单一主题；提交信息遵循 Conventional Commits（`fix:`、`feat:`、`refactor:`、`perf:`、`test:`、`docs:`、`ci:`、`chore:`），正文说明**为什么**改动。
- 涉及公共契约变更时，同步更新 `README.md`、`README.zh-CN.md`、相关 `docs/` 指南与子 crate `README.md`。
- 坦诚说明未验证范围（如未实测的操作系统或 GPU 驱动）。
- **AI 辅助贡献规范**：欢迎使用 AI 工具辅助开发，但提交者必须完全理解、审查并实测自己提交的每一行代码；重大 AI 生成改动应在 PR 描述中注明，严禁提交未经验证的批量代码或照搬第三方受版权保护的源码。

## 许可协议

Meneau 采用 **MIT OR Apache-2.0** 双许可协议。除非您明确另行声明，您有意提交以纳入 Meneau 的贡献均以相同双许可条款授权，不附加其他条件。提交拉取请求即确认您有权按上述许可贡献这些内容。
