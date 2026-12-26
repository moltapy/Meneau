# 参与 Meneau 贡献

[English](CONTRIBUTING.md)

感谢你关注并参与 Meneau！本文档说明构建、测试、代码规范与提交流程，帮助你的 Pull Request 更高效地通过审查。

项目治理机制、维护者职责与版本策略请参阅 [`GOVERNANCE.md`](GOVERNANCE.md) 和 [`MAINTAINERS.md`](MAINTAINERS.md)。

## 新贡献者入门

1. 浏览带有 `good first issue` 或 `help wanted` 标签的 Issue（标签规范见 [`.github/labels.yml`](.github/labels.yml)）。
2. 先阅读 [`docs/architecture.md`](docs/architecture.md) 与 [`docs/adr/README.md`](docs/adr/README.md)，了解 9 个 crate 的分层关系以及 `runtime` 推荐层与 `meneau-core` 底层原语的边界。
3. 涉及重大公共 API 变更或架构演进时，请先使用 **RFC / Architecture Proposal** 模板发起提案，达成共识后再投入实现。

## 本地构建与验证

Meneau 0.4.0 需要 Rust 1.92+、Python 3.11+ 和 Node.js。请查阅[迁移指南](docs/implementation/0.4.0-migration.md)和[平台矩阵](docs/verification/0.4.0-matrix.md)。

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-targets
python scripts/layer_guard.py
python scripts/prelude_guard.py
python scripts/build_portal.py
```

请为公开接口编写文档，将库中的 unsafe 代码限定在 `meneau-window`，行为变更需要补充测试。调整导出前请检查[接口兼容性](docs/api/0.4/README.md)。

## 提交与 PR 规范

- 每个 commit 与 PR 聚焦单一主题；提交信息遵循 Conventional Commits（`fix:`、`feat:`、`refactor:`、`perf:`、`test:`、`docs:`、`ci:`、`chore:`），正文说明**为什么**改动。
- 涉及公共契约变更时，同步更新 `README.md`、`README.zh-CN.md`、相关 `docs/` 指南与子 crate `README.md`。
- 坦诚说明未验证范围（如未实测的操作系统或 GPU 驱动）。
- **AI 辅助贡献规范**：欢迎使用 AI 工具辅助开发，但提交者必须完全理解、审查并实测自己提交的每一行代码；重大 AI 生成改动应在 PR 描述中注明，严禁提交未经验证的批量代码或照搬第三方受版权保护的源码。

## 许可协议

Meneau 采用 **MIT OR Apache-2.0** 双许可协议。除非您明确另行声明，您有意提交以纳入 Meneau 的贡献均以相同双许可条款授权，不附加其他条件。提交拉取请求即确认您有权按上述许可贡献这些内容。
