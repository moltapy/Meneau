# 九个 crate 分层地图

桌面应用从 `meneau` 门面开始。九个 crate 共享 `0.3.1` 版本，采用 Rust 2024，最低 Rust 版本为 `1.89`。按[快速开始](../guide/getting-started.md)即可从 crates.io 安装使用。

<!-- anchor: layers -->
## 定位所属 crate

点击 crate 名查看公开源码。应用只依赖 `meneau` 时，使用中间一列的路径导入。

| Crate | 门面入口 | 何时使用 |
| --- | --- | --- |
| [meneau](../../../crates/meneau/src/lib.rs) | `meneau` | 用一个依赖组合视图、宿主集成、配置和按需启用的测试。 |
| [meneau-ui](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/lib.rs) | `meneau::ui` | 构造控件并路由输入。`meneau::runtime` 与 `meneau::ui::runtime` 指向同一响应式运行时。 |
| [meneau-core](../../../crates/meneau-core/src/lib.rs) | `meneau::core` | 在渲染前检查几何、保留式布局、无障碍树与场景命令。 |
| [meneau-text](../../../crates/meneau-text/src/lib.rs) | `meneau::text` | 测量与塑形文本行、段落换行和字形栅格化。 |
| [meneau-render](../../../crates/meneau-render/src/lib.rs) | `meneau::render` | 将场景栅格化。`render` 启用 GPU，`software` 启用 CPU。 |
| [meneau-window](../../../crates/meneau-window/src/lib.rs) | `meneau::window` | 启用 `window` 接入原生事件、剪贴板与画面呈现。 |
| [meneau-theme](../../../crates/meneau-theme/src/lib.rs) | `meneau::theme` | 选择语义色，启用 `theme-config` 读取 TOML 配置。 |
| [meneau-i18n](../../../crates/meneau-i18n/src/lib.rs) | `meneau::i18n` | 处理语言标签、翻译目录、回退和复数形式。 |
| [meneau-config](../../../crates/meneau-config/src/lib.rs) | `meneau::TextConfig` | 使用字体默认值与 `meneau::app_data_dir` 等选定导出。门面还定义了自己的 `Config`。 |

<!-- anchor: cpu-frame -->
## 跟踪一帧 CPU 绘制

要分开检查布局绘制与原生事件，可关闭默认特性，只启用 `software`。这样即可使用 CPU 渲染器，无需原生窗口。在同级应用目录中配置如下依赖。

```toml
[dependencies]
meneau = { version = "0.3.1", default-features = false, features = ["software"] }
```

直接构造一个 32 乘 16 的 `Scene`，再由渲染器输出图像。即便这里只有纯色矩形，仍需提供字体引擎以满足渲染器的字形光栅化接口。

<!-- example: api-cpu-frame; profile: software -->
```rust
use meneau::{Color, CosmicTextEngine, Rect, Scene, SceneCommand, render::CpuRenderer};

fn main() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 16.0),
        color: Color::WHITE,
        radius: [0.0, 0.0],
    });
    let mut renderer = CpuRenderer::new(32, 16).unwrap();
    let mut fonts = CosmicTextEngine::new();
    let image = renderer.render(&scene, &mut fonts).unwrap();
    assert_eq!(image.pixel(15, 7), Some([255, 255, 255, 255]));
}
```

若像素不符，先检查布局边界，再查场景命令，最后核对渲染目标与混合模式。如果视图还需要输入与调度器，请使用[无窗口测试](../advanced/testing.md)。

查阅源码 · [software.rs](../../../crates/meneau-render/src/software/mod.rs) · [image.rs](../../../crates/meneau-render/tests/image.rs)

<!-- anchor: feature-scope -->
## 检查特性作用域

门面默认启用 `theme-config`、`ui-editing`、`render` 和 `window`。按需添加 `devtools` 使用检查器，或添加 `asset-reload` 使用热重载。`ui-testing` 和 `automation` 都会引入软件渲染。具体传播关系见[依赖清单](../../../crates/meneau/Cargo.toml)。

> [!WARNING]
> 特性名称属于具体包。例如 `meneau` 的 `ui-editing` 会转发给 `meneau-ui/editing`。声明门面依赖时应使用前者。工作区其他成员开启的额外特性可能掩盖缺失配置，直到独立应用构建时才暴露问题。
