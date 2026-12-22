# 快速开始与 Feature 选择

使用 0.3.0 候选版的本地仓库。需要支持 Edition 2024 的 Rust 1.89 或更新版本。第一个窗口需要可用的桌面会话和 GPU 后端。只有 CI 环境时，从[无窗口测试](../advanced/testing.md)开始。

<!-- anchor: install -->
## 创建同级项目

进入存放 `Meneau` 仓库的上级目录，新建一个二进制 crate。把它放在框架工作区外，让 Cargo 独立解析你选择的 Feature。

```bash
cargo new --edition 2024 notes
cd notes
```

用下列内容替换 `notes/Cargo.toml` 中的空依赖节。Cargo 相对此清单文件解析路径。

```toml
[dependencies]
meneau = { path = "../Meneau/crates/meneau" }
```

<!-- anchor: hello -->
## 打开第一个窗口

把 `src/main.rs` 替换为 [hello.rs](../../../crates/meneau/examples/hello.rs)。默认开启的 `window` 让 `meneau::prelude` 导出 `Application`。宿主为根模型创建实体，再向视图请求节点。

<!-- example: guide-hello; profile: desktop -->
```rust
use meneau::prelude::*;

struct Hello;

impl View for Hello {
    fn view(&self, _: &Ui<Self>) -> Node {
        div()
            .size_full()
            .flex_col()
            .items_center()
            .justify_center()
            .p(24.0)
            .child(text("Hello, Meneau!"))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .title("Meneau")
        .size(480, 240)
        .run_view(|_, app| app.new_entity(|_| Hello))
}
```

在 `notes` 中运行 `cargo run`，看到居中的问候语后调整窗口大小。根节点填充新空间，子节点保持居中。试着移除 `size_full()`，观察居中为什么需要剩余空间。

<!-- anchor: features -->
## 按目标选择 Feature

| Feature | 默认 | 能力 |
| --- | --- | --- |
| `theme-config` | 是 | 解析 TOML 主题 |
| `ui-editing` | 是 | 编辑控件与受控投影 |
| `render` | 是 | GPU 渲染器 |
| `window` | 是 | 原生宿主，启用 `render` |
| `software` | 否 | CPU 渲染器 |
| `ui-testing` | 否 | 测试会话，启用 `software` |
| `devtools` | 否 | 增量透视 |
| `automation` | 否 | 本地自动化，启用 `software` |
| `asset-reload` | 否 | 热重载，启用 `theme-config` |

独立的 CPU 测试程序可以改用下列依赖和[测试示例](../advanced/testing.md)。升级时请对照[门面清单](../../../crates/meneau/Cargo.toml)。

```toml
[dependencies]
meneau = { path = "../Meneau/crates/meneau", default-features = false, features = ["ui-testing"] }
```

> [!WARNING]
> 只添加 `software` 会保留默认项。关闭默认项后若找不到 `Application`，请给桌面程序恢复 `window`。用 `cargo tree -e features` 查看实际解析结果。
