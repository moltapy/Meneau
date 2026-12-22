# 排查 Paint-Only 回退

两个面板看起来一样，一个更新绘制槽，另一个重建视图。通过一次颜色变化和两个独立窗口，观察读取信号的位置如何影响一帧的工作量。

<!-- anchor: experiment -->
## 对比直接绑定与结构读取

关闭默认项并开启 `ui-testing`，从 `meneau::testing` 导入 `TestSession`。两个窗口共享一个信号。第一个窗口由背景属性持有绑定。第二个窗口在视图构建时用 `ui.get` 登记依赖。

<!-- example: recipe-paint; profile: testing -->
```rust
use meneau::{prelude::*, testing::TestSession};

struct Swatch {
    tint: Signal<Color>,
    direct: bool,
}

impl View for Swatch {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let tile = div().w(20.).h(12.);
        let tile = if self.direct {
            tile.bg(self.tint.clone())
        } else {
            tile.bg(ui.get(&self.tint).unwrap())
        };
        div().size_full().child(tile).into_node()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = TestSession::new()?;
    let tint = session.update(|app| app.signal(Color::BLACK));
    let a = session.mount(Swatch { tint: tint.clone(), direct: true })?;
    let b = session.mount(Swatch { tint: tint.clone(), direct: false })?;
    session.update(|app| tint.set(Color::WHITE, app));
    let paint = session.pump(a)?;
    let rebuild = session.pump(b)?;
    println!("direct {paint:?}");
    println!("read   {rebuild:?}");
    assert_eq!(paint.paint_slots_changed, 1);
    assert_eq!(paint.views_rebuilt, 0);
    assert!(rebuild.views_rebuilt > 0);
    Ok(())
}
```

<!-- anchor: read -->
## 并排阅读报告

1. 运行一次程序。忽略初始挂载的工作量。两个 `pump` 报告的是同一次由黑到白变化后的帧。
2. 在直接绑定的报告中检查 `paint_slots_changed` 和 `views_rebuilt`，再对比 `nodes_laid_out` 与 `layout_passes`。[会话回归测试](../../../crates/meneau/tests/test_session.rs)覆盖了直接绑定场景。
3. 检查结构路径的 `fallback`。重建视图仍可复用布局。请独立测量文本塑形与场景复制，再判断开销是否来自布局。

在本地运行这段 0.3.0 程序时，结构读取触发了两次布局调用，却没有节点需要重新计算。这正是两个布局计数器值得一起看的原因。

| 绑定方式 | 视图重建数 | 布局调用数 | 重算节点数 | 改变的绘制槽数 | 回退原因 |
| --- | --- | --- | --- | --- | --- |
| 直接绑定 | 0 | 0 | 0 | 1 | `None` |
| 结构读取 | 1 | 2 | 0 | 0 | `StructureChanged` |

<!-- anchor: triage -->
## 排查回退

遇到 `LayoutChanged` 时检查宽高信号。遇到 `EnvironmentChanged` 时固定视口、缩放和主题。遇到 `StructureChanged` 时查找额外的结构读取或模型通知。查看[回退原因定义](../../../crates/meneau-core/src/frame_report.rs)，并用 [F12 历史帧](../advanced/devtools.md)复现变化。

> [!WARNING]
> 如果该值还控制可见性、文本或无障碍信息，就保留结构读取。移除依赖可能让这些输出过期。上面的断言只适用于这个固定场景。
