# 0.4 公共 API 基线 · Public API baseline

[兼容约定（中文）](../../portal/zh.guide) · [Compatibility guide (English)](../../portal/en.guide) · [分级配置](policy.toml) · [接口清单](surface/) · [功能开关](features.json)

本次基线为开发提交 `0b33446`。它保护 0.4 系列的 Rust 源码调用方式。平台支持、性能数字、二进制 ABI 与发布授权单独评估。0.3.1 用户参阅[迁移说明](../../implementation/0.4.0-migration.md)。

The anchor is development revision `0b33446`. It covers Rust source in the 0.4 series. Hardware support, performance, binary ABI and release authorization are separate decisions. See [migration from 0.3.1](../../implementation/0.4.0-migration.en.md).

## 分级与审查结果 · Review scope

`policy.toml` lists the Stable and Experimental declarations by path under `meneau`. All other declarations start as Advanced. Methods follow the owner. Re-exporting a name in the prelude does not promote it. The Windows reference currently documents 100 Stable, 329 Advanced and 7 Experimental declarations. A signature using a lower-level type does not freeze the internals of that type.

| Crate | Reviewed contract | Scope and constraints |
| --- | --- | --- |
| [meneau](surface/meneau.txt) | 21 prelude imports and the application facade | Stable single-window entry. Custom hosts are Advanced. IPC connection helpers are Experimental. |
| [meneau-core](surface/meneau-core.txt) | Geometry, colors, identities, input and drawing | Stable value types are listed explicitly. Display lists and native requests remain Advanced. |
| [meneau-config](surface/meneau-config.txt) | Text configuration and path helpers | Keep units and validation behavior. Platform paths depend on the host. |
| [meneau-i18n](surface/meneau-i18n.txt) | Catalogs, locale fallback and plural rules | Historical locale consumer covers fallback and plural forms. |
| [meneau-theme](surface/meneau-theme.txt) | Theme values, metrics and overrides | Default light and dark appearances have reference frames. |
| [meneau-text](surface/meneau-text.txt) | Family, weight, text style and grapheme boundaries | Shaping, font selection, caches and rasterization interfaces stay Advanced. |
| [meneau-kernel](surface/meneau-kernel.txt) | Identity, transaction, focus and event routing | Preserve stable handles and reject stale actions. Internal projection data stays Advanced. |
| [meneau-view](surface/meneau-view.txt) | AppProjection, regions, action queues and subscriptions | Preserve view/apply separation and FIFO ordering. Pane topology and descriptor access stay Advanced. |
| [meneau-widgets](surface/meneau-widgets.txt) | Shared layout methods, control naming and labels | Button, Stack, Slider and Text share layout calls. Windowed code editors and dock helpers stay Advanced. |
| [meneau-editor](surface/meneau-editor.txt) | Snapshots, edits, revisions and position units | Preserve raw UTF-8 positions and explicit UTF-16 conversions. Custom adapters stay Advanced. |
| [meneau-render](surface/meneau-render.txt) | Image access, CPU/GPU drawing, viewport and reload | Image reads are Stable. Runtime shader replacement is Experimental. |
| [meneau-window](surface/meneau-window.txt) | Window and native integration | Treat native hooks as Advanced. Verify platform-specific surfaces in the native CI matrix. |
| [meneau-test](surface/meneau-test.txt) | Session, snapshots and virtual time | One production kernel drives behavior and semantic checks. |
| [meneau-devtools](surface/meneau-devtools.txt) | Protocol identifier and diagnostics | Keep `meneau-devtools/v1` identifiable. Tooling and individual diagnostics are versioned separately. |

## 维护约定 · Change policy

- **Stable** 的调用方式、既有默认行为和使用中的功能开关在 0.4.x 内保持兼容。新增能力优先使用新方法或提供默认实现。**Advanced** 跨次版本可调整，需提供迁移说明。**Experimental** 可演进，仍须接受变更审查。
- 文档中的同名简写必须保持语义。`Button::background` 和 `fill` 共用实现，最后一次设置生效。`center` 对应 `align_center`，`centered` 表示双轴。`Slider::on_change` 绑定固定动作，`on_value_change` 则传入新值。
- **已知开发版迁移点**。富文本标签的泛型参数会使部分 `String::as_ref()` 调用失去目标类型。改用 `&title`、`title.as_str()` 或显式的 `&str` 变量。`&mut String` 与 `&mut str` 可以直接传入，复用可变引用时用 `as_str()` 或 `&*value` 重新借用。自定义 `WidgetExt` 实现需跟随泛型签名。
- Preserve Stable call sites and documented behavior in 0.4.x. Prefer additions with defaults. Review Advanced changes at minor upgrades and isolate Experimental calls. The generic label API accepts owned, shared and mutable strings. For ambiguous `String::as_ref()` calls from before this baseline, prefer `as_str()`. Custom `WidgetExt` implementations need the generic signatures.
- 废弃时用 `#[deprecated(since = "0.4.1", note = "Use replacement()")]` 指明实际起始版本和替代写法。在两种语言的迁移指南中给出前后示例，保留原调用的编译测试。稳定入口在 0.4.x 内保留，移除前至少提前一个次版本公告。
- Deprecations must include a release number and an actionable note. Publish both migration examples and keep the old client compiling. Retain deprecated Stable APIs throughout 0.4.x and announce removal at least one minor version in advance.

## 可复现验证 · Reproduction

Use a full Git checkout containing all three revisions in [policy.toml](policy.toml), Python 3.11+, the workspace Rust toolchain and the native build dependencies. Run commands at the workspace root. Nightly emits rustdoc JSON only. The application MSRV stays at Rust 1.92.

```shell
cargo fetch --locked
rustup toolchain install nightly-2026-12-21 --profile minimal
cargo +stable install --locked --version 0.52.0 cargo-semver-checks
python scripts/api_compat.py semver --fetch
python scripts/api_compat.py consumers
```

1. **SemVer** checks all 14 libraries against a clean Git archive under minimal, default and full workspace feature sets. The detector must reject an intentional rename of `Text::title` in a disposable JSON copy. CI runs on Windows, Linux and macOS. Use `--fetch` once to cache old dependencies. Without it the builds run offline.
2. **Consumers** rebuild two historical starter versions and their gallery examples against the current facade. The script only changes package names and the path dependency. It runs the accompanying tests, then [an independent client](consumer.rs) checks shared builder methods, keyboard activation, state changes, queued effects and stale delivery. CI runs this job on Rust 1.92.
3. **Windows inventory** covers all features on `x86_64-pc-windows-msvc`. The sorted listings omit auto traits and blanket implementations and collapse identical lines from re-exports. The separate SemVer job reads the original JSON. Neither tool proves behavioral equivalence or checks every feature subset.
4. **Visual defaults** compare hashes of raw RGBA bytes from the fixed-font renderer on Windows. [Light preview](light.png) and [dark preview](dark.png) show the corresponding samples. Current frames are written under `target/api-compat`. Other hosts run behavior checks without enforcing pixel equivalence.

```shell
cargo +stable install --locked --version 0.53.0 cargo-public-api
python scripts/api_compat.py surface
```

## 更新基线 · Reviewing a change

先检查差异和兼容性报告，再更新需要变动的清单。不要为了消除失败而移动比较起点。改动基线提交、历史应用版本或接口等级时，单独说明原因、旧调用的影响和迁移方案。CI 禁止写回快照。

Review changes before refreshing a reference. On the Windows reference host use `python scripts/api_compat.py surface --record` for intentional API additions or `python scripts/api_compat.py consumers --record` for reviewed visual changes. Inspect the diff and rerun the checks without `--record`. Neither command moves the Git anchor. Update that pin only in a separately reviewed baseline change. Keep historical revisions reachable when integrating branches.
