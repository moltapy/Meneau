# 文档首页

用 Rust 和 Meneau 0.3.0 构建原生桌面应用、多面板工作区、自定义图形/画布视口与受控文档工具。从一个窗口、一个按钮起步，逐步组合独立生命周期的面板、自定义图形表面或共享受控文档，并量化每一次更新的实际开销。本手册针对尚未发布的仓库候选版。

<!-- anchor: first-frame -->
## 从模型到第一帧

模型拥有数据，只读视图描述当前树。操作修改模型，并告诉运行时哪些读者需要新结果。先试最小的一步。在门面 crate 上设置 `default-features = false` 就能使用 `AppContext` 和 `Signal`。下面的程序无需显示器或 GPU。

<!-- example: home-signal; profile: minimal -->
```rust
use meneau::prelude::{AppContext, Signal};

fn main() {
    let mut app = AppContext::new();
    let open_tabs: Signal<u32> = app.signal(1);
    assert!(open_tabs.set(2, &mut app));
    assert!(!open_tabs.set(2, &mut app));
    assert_eq!(open_tabs.get(&app), Some(2));
}
```

标签数相同时返回 `false`，但重命名标签仍会改变界面。请单独跟踪标题，或通知保存标题的实体。跟随[快速开始](guide/getting-started.md)打开原生窗口，然后用[事务](guide/reactivity.md)处理第一次点击。

<!-- anchor: paths -->
## 按任务阅读

- 构建应用时，先看[为什么选 Meneau](guide/why-meneau.md)，然后组合[视图](guide/views.md)并接入[命令](guide/input.md)。
- 设计工作区时，从[基础控件](components/basic.md)、[容器](components/containers.md)和 [IDE 配方](cookbook/ide-layout.md)入手。
- 对接现有编辑器时，先跟踪[受控编辑](advanced/controlled-document.md)，再尝试[自定义绘制](advanced/extensions.md)。
- 排查回归时，先做[无窗口复现](advanced/testing.md)，再比较[帧报告](cookbook/paint-only.md)。
- 查询导入路径时，查阅 [crate 地图](api/crates.md)、[prelude](api/prelude.md) 或 [Rust API](api/rustdoc.md)。

> [!TIP]
> 在静态站按 Ctrl+K 或 Cmd+K 搜索 `TextSnapshot`。每个示例都列出导入路径，复制到精简构建前请先核对 Feature 要求。
