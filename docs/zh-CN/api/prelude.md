# Prelude 速查

编写大多数视图时，`use meneau::prelude::*` 可以同时导入节点工厂和转换 trait。一个函数跨越多层时建议显式导入。尤其要注意门面 prelude 与底层 `meneau::ui::prelude` 的导出范围不同。

<!-- anchor: runtime-imports -->
## 信号与派生值

关闭默认特性后，运行时的 `Signal`、`Memo` 与 `AppWakeHandle` 仍可从门面 prelude 导入。在同一 `AppContext` 中创建信号和派生值。若其他持有者也需要写入信号，先克隆句柄，再移入计算闭包。

<!-- example: api-runtime-imports; profile: minimal -->
```rust
use meneau::prelude::{AppContext, AppWakeHandle, Memo, Signal};

fn main() {
    let mut app = AppContext::new();
    let count: Signal<u32> = app.signal(3);
    let source = count.clone();
    let total: Memo<u32> = app.memo(move |cx| source.get(cx).unwrap_or(0) * 2);
    let _wake: AppWakeHandle = app.wake_handle();
    assert_eq!(total.get(&app), Some(6));
}
```

查阅源码 · [store.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/store.rs) · [executor.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/executor.rs)

<!-- anchor: explicit-imports -->
## 何时显式导入

| 需求 | 导入 | 门面特性 |
| --- | --- | --- |
| 运行时按钮 | `meneau::prelude::button` | 无需额外特性 |
| 软件渲染器 | `meneau::render::CpuRenderer` | `software` |
| 命令注册表 | `meneau::ui::CommandRegistry` | 无需额外特性 |
| 无窗口会话 | `meneau::testing::TestSession` | `ui-testing` 或 `automation` |
| 原生应用 | `meneau::prelude::Application` | `window` |
| 本地编辑器 | `meneau::prelude::TextAreaModel` | `ui-editing` |

这个最小注册表把命令标识与可翻译的标题分开。按 ID 分发后，先检查结果再更新界面。

<!-- example: api-explicit-imports; profile: minimal -->
```rust
use meneau::ui::{Command, CommandOutcome, CommandRegistry};

fn main() {
    let mut commands = CommandRegistry::<bool>::new();
    commands.register(Command::new("wrap", "Wrap", |on: &mut bool| *on = !*on))
        .unwrap();
    let mut enabled = false;
    assert_eq!(commands.execute(&mut enabled, "wrap"), CommandOutcome::Executed);
    assert!(enabled);
}
```

查阅源码 · [command.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/input/command.rs)

<!-- anchor: allowlist -->
## 阅读导出索引

[白名单](../../../scripts/prelude_allowlist.json)按职责、定义模块和所需特性对名称分组。静态文档站在下方展示这份清单。阅读仓库源码时也可以直接检查[门面导出](../../../crates/meneau/src/lib.rs)。

> [!TIP]
> `meneau_ui::runtime` 这样的来源模块说明定义的位置。只依赖 `meneau` 的应用应通过门面导入。如果找不到方法，还需确认相关 trait 已引入作用域，例如 `IntoNode`。
