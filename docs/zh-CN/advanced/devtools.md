# 增量透视与排障

改颜色后帧变慢了，先看运行时究竟执行了哪些工作。透视工具将已提交帧与计数器关联起来，帮你区分布局计算和绘制槽更新。

<!-- anchor: inspector -->
## 用 F12 比较两帧

在默认桌面 Feature 之外开启 `devtools`。在工作区根目录运行[透视示例](../../../crates/meneau/examples/incremental_inspector.rs)。默认构建会把 F12 留给业务代码。

```bash
cargo run --locked -p meneau --example incremental_inspector --features devtools -- --nodes 10000
```

1. 按 F10 改变颜色，再按 F11 改变宽度，保持视口不变。
2. 按 F12，用方向键浏览历史。按回车固定参考帧，对比变化的绘制命令。
3. 用 End 返回实时帧。保持尺寸与焦点不变，再做一次实验。

<!-- anchor: report -->
## 在应用中记录计数器

prelude 导出 `FrameReport`。下面的桌面程序在原生宿主观察帧时输出报告。调整一次窗口大小，与首次挂载比较。

<!-- example: advanced-observe; profile: devtools -->
```rust
use meneau::prelude::*;

struct Card;
impl View for Card {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div().size_full().bg(ui.theme().background)
            .child(text("Resize me").color(ui.theme().text)).into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .on_frame_observed(|frame| println!("{:?}", frame.report))
        .run_view(|_, app| app.new_entity(|_| Card))
}
```

<!-- anchor: counters -->
## 计时前先读工作量

| 字段 | 排查方向 |
| --- | --- |
| `views_rebuilt` | 哪次变化重新执行了视图构建？ |
| `nodes_laid_out` 与 `layout_passes` | 布局重新计算了，还是只查询了缓存？调用次数包含缓存命中。 |
| `text_lines_shaped` | 哪些行未命中文本塑形缓存？ |
| `paint_slots_changed` | 绑定的绘制属性是否改变？ |
| `scene_bytes_copied` 与 `full_scene_clones` | 复制了多少既有场景数据？ |
| `fallback` | 为何未能增量编辑场景？ |

> [!WARNING]
> 本次实验出现零布局帧，不代表同时改变主题或文本时仍然如此。隔离单个输入，对比[两种绑定方式](../cookbook/paint-only.md)。
