# 三层自定义扩展

先选能解决问题的最轻量扩展。状态点只需绘制，旁边的弹窗需要已提交的几何数据，可交互图表还要缓存资源和登记命中区域。三种职责可以分开处理。

<!-- anchor: canvas -->
## 用 canvas 绘制固定尺寸徽标

这个[无窗口徽标](../../../crates/meneau/examples/extensions.rs)可关闭默认 Feature 运行。`canvas` 预留逻辑空间，通过 `Painter` 记录绘制。示例使用运行时的估算测量器，因此无需原生宿主就能检查场景。

<!-- example: advanced-badge; profile: minimal -->
```rust
use meneau::prelude::*;

#[derive(Default)]
struct Badge(Option<Rect>);
impl View for Badge {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let accent = ui.theme().accent;
        let dot = canvas(Size::new(12., 12.), move |info, p| {
            p.fill_rect(info.bounds, accent);
            p.stroke_rect(info.bounds, 1., Color::BLACK);
        });
        div()
            .size_full()
            .p(8.)
            .child(observe_bounds(
                "badge",
                dot,
                ui.action_with(|model, value: &BoundsSnapshot, _| model.0 = Some(value.bounds)),
            ))
            .into_node()
    }
}

fn main() {
    let mut app = AppContext::new();
    let model = app.new_entity(|_| Badge::default());
    let mut window = WindowContext::new(Size::new(48., 48.), 1.);
    let scene = window.render_root(
        &AnyView::from_view(model.clone()),
        &mut app,
        &mut meneau::runtime::MonospaceEstimateMeasurer,
    );
    println!(
        "Badge bounds {:?}, {} drawing commands",
        model.read(&app).and_then(|badge| badge.0),
        scene.commands().len()
    );
}
```

<!-- anchor: bounds -->
## 观察已提交的几何信息

`observe_bounds` 包住子节点，通过操作传递 `BoundsSnapshot`。预期看到一个 12 乘 12 的矩形，偏移量来自父级内边距。只需兄弟节点之间的定位点时，插入零尺寸 `layout_anchor`，读取 `AnchorPosition::origin`。两者都在发起请求的构建结束后、提交时送达。

> [!WARNING]
> 通知前先比较新旧几何值。把每次测量结果都写回被测宽度，可能导致持续调度新帧。

<!-- anchor: surface -->
## 用 Surface 保留状态

1. 业务数据放在视图模型里。`Surface::State` 用于与键、类型和所有者绑定的缓存，身份改变时缓存可能丢失。
2. 在 `prepare` 中检查 `SurfaceContext::bounds` 和 `clip`，登记具有唯一键的 `HitRegion`，准备本次绘制数据。用类型化操作传回输入。
3. 在 `draw` 中根据这些数据记录命令。返回 `SurfaceError` 时会同时丢弃暂存的绘制与注册信息。焦点、输入法及无障碍约束见 [surface.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/surface.rs)。
