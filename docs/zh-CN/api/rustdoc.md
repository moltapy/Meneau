# Rust API 参考

先用 [crate 地图](crates.md)选择层次，再用 [Prelude 速查](prelude.md)确定导入路径。精确签名、trait 实现、错误变体与当前检出版本的定义位置可在 rustdoc 中核对。

<!-- anchor: local-rustdoc -->
## 构建本地参考

在仓库根目录为整个工作区构建包含全部可选 API 的参考文档。`--locked` 使用现有锁文件检查依赖解析，`--no-deps` 排除第三方依赖文档。

```bash
cargo doc --locked --workspace --all-features --no-deps --open
```

依赖缓存就绪后，可使用下面的命令离线构建，再打开 `target/doc/meneau/index.html`。如果设置了 `CARGO_TARGET_DIR`，请用该目录替换 `target`。

```bash
cargo doc --locked --offline --workspace --all-features --no-deps
```

rustdoc 将 crate 名中的连字符改成下划线，所以 UI 层入口为 `target/doc/meneau_ui/index.html`。静态指南与本地 rustdoc 分别生成到不同目录。

<!-- anchor: signature-check -->
## 核对受特性控制的方法

在 rustdoc 中搜索 `TestSession`，比较 `mount` 和 `open_view`。前者接收已有视图值，后者接收闭包，可用会话的 `AppContext` 创建实体。对于无状态视图，`mount` 已够用。

> [!WARNING]
> 开启全部特性的工作区文档包含默认应用无法直接导入的条目。此程序可关闭默认特性，只为 `meneau` 开启 `ui-testing`，无需原生窗口。

<!-- example: api-signature-check; profile: testing -->
```rust
use meneau::{prelude::*, testing::{TestError, TestSession}};

struct Ready;

impl View for Ready {
    fn view(&self, _: &Ui<Self>) -> Node {
        text("Ready").into_node()
    }
}

fn main() -> Result<(), TestError> {
    let mut session = TestSession::new()?;
    let window = session.mount(Ready)?;
    let report: FrameReport = session.pump(window)?;
    println!("Layout passes: {}", report.layout_passes);
    Ok(())
}
```

挂载时已提交第一帧。这里打印的报告描述后续一次推进。断言与快照见[无窗口测试](../advanced/testing.md)。

查阅源码 · [session.rs](../../../crates/meneau/src/testing/session.rs) · [lib.rs](../../../crates/meneau/src/lib.rs)

<!-- anchor: published-reference -->
## 查找 Pages 构建产物

GitHub Pages 将九个 crate 的入口放在项目路径下与 `docs/` 同级的 `api/` 目录。先打开门面入口 `api/meneau/index.html`，再沿重导出链接查找定义。若通过本地文件打开指南，请使用上方的本地构建方法。对比签名时同时核对 rustdoc 中的版本和应用依赖版本。
