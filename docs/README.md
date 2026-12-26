# Meneau 0.4.0 documentation

[Get started](getting-started.md) · [Guide](implementation/0.4.0-authoring.en.md) · [Widgets](https://moltapy.github.io/Meneau/en-catalog.html) · [Migration](implementation/0.4.0-migration.en.md) · [Platform matrix](verification/0.4.0-matrix.md)

[快速开始](https://moltapy.github.io/Meneau/install.html) · [开发指南](implementation/0.4.0-authoring.md) · [控件图鉴](https://moltapy.github.io/Meneau/catalog.html) · [迁移指南](implementation/0.4.0-migration.md)

Use Rust 1.92 or later. Follow the [portal instructions](portal/README.md) to build the current documentation for offline use.

## 0.3.1 archive · 历史文档

**[Developer guide](en/index.md) · [简体中文开发者文档](zh-CN/index.md) · [Offline site / 本地文档站](../site/docs/index.html)**

Open `site/docs/index.html` directly from your checkout for offline search.
在本地仓库中双击 `site/docs/index.html`，按 Ctrl+K 或 Cmd+K 搜索文档。

Meneau 0.3.1 is a native, incrementally verifiable desktop UI runtime for Rust.
Start with Rust 1.89+ and `meneau = "0.3.1"`, or run `cargo doc --locked --workspace --all-features --no-deps` to browse the API locally.

| Goal | Read |
| --- | --- |
| Build a native window, counter, foreground task or CPU test | [Getting started](getting-started.md) |
| Move an existing app to `View`, actions and scoped tasks | [0.3 migration](migration-0.3.md) |
| Trace a state change to a committed frame | [Architecture and API boundaries](architecture.md) |
| Evaluate editing, accessibility and renderer trade-offs | [Comparison](comparison.md) |
| Check the current evidence | [Verification](verification.md) · [Platform matrix](verification/0.3.1-matrix.md) · [Gate register](verification/0.3.1-gate-signoff.md) |
| Review the release requirements | [SPEC](spec/0.3.0-spec.md) ([简体中文](spec/0.3.0-spec.zh-CN.md)) · [Roadmap](roadmap.md) · [Release process](RELEASING.md) |

## Decision history

[ADR index](adr/README.md) covers the original design and later amendments.
The [0.1 to 0.2 guide](migration-0.2.md) describes earlier snapshots. Use the 0.3 guide for
current API names and the gate register for outstanding release conditions.

## Contributing

[English](../CONTRIBUTING.md) · [简体中文](../CONTRIBUTING.zh-CN.md) · [Dependencies and prior art](../THIRD_PARTY_NOTICES.md)

Edit the matching Markdown files in `en/` and `zh-CN/` together. [Navigation](nav.json)
defines the order and titles. Put `<!-- anchor: transaction -->` immediately above
each level 2 or 3 heading, using an ID unique to that page. Mark each complete
Rust program with a comment such as `<!-- example: guide-counter; profile: desktop -->`
immediately above its fence. Keep the IDs, order and [feature profiles](../scripts/docs_guard.py)
identical across translations. See the [counter](en/guide/reactivity.md) for a working pair.

同步编辑 `en/` 与 `zh-CN/` 的 Markdown。标题和顺序见[导航清单](nav.json)。
在二、三级标题前写锚点注释，在 Rust 代码块前写示例 ID 与编译配置，格式见[计数器](zh-CN/guide/reactivity.md)。
两种语言共用同一组 ID、顺序和配置。每段 Rust 示例都要有独立的 `main` 函数。

From the repository root, use Python 3.11+ to regenerate and check the site.
在仓库根目录用 Python 3.11 及以上版本重新生成并检查站点。首次离线编译前请先缓存锁定依赖。

```sh
cargo fetch --locked
python scripts/build_docs.py
python scripts/build_docs.py --check
python scripts/docs_guard.py
python scripts/docs_consumer.py
node scripts/site-test.cjs
```
