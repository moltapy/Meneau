# 基础交互控件

先想清楚谁处理事件。以下控件均为 `meneau::prelude` 导出的响应式运行时控件，可通过 `ui.action` 事务、实体模型或信号更新状态。按[本地依赖配置](../guide/getting-started.md)建好工程，分别将每个窗口示例保存为 `src/main.rs` 运行。

无窗口示例直接构造响应式节点与模型实体，不打开窗口即可在挂载视图前验证模型不变式。

> [!TIP]
> 把文档 ID 这样的持久选择保存在模型中，悬停与焦点单独计算。指针移开后，当前文档仍应保持选中。

<!-- anchor: button -->
## button

用按钮触发一次命令时，可直接让按钮成为视图根节点。构建时读取计数值生成标签。每次点击后递增计数，调用 `tx.notify()` 让视图再次读取。

依赖 · 默认特性。

<!-- example: component-button; profile: desktop -->
```rust
use meneau::prelude::*;

struct Queue { jobs: u32 }

impl View for Queue {
    fn view(&self, ui: &Ui<Self>) -> Node {
        button(format!("Queued: {}", self.jobs), ui.theme())
            .on_activate(ui.action(|model, tx| {
                model.jobs += 1;
                tx.notify();
            }))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| {
        app.new_entity(|_| Queue { jobs: 0 })
    })
}
```

点击和激活都绑定同一任务容易重复分发。只留一条路径，验证每次点击只增加一项。

查阅源码 · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs) · [transaction.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/transaction.rs)

<!-- anchor: checkbox -->
## checkbox

复选框对应一个独立选项。传入当前布尔值，激活时对模型中的实时值取反。若回调捕获了初始值，反复点击就可能无法正确切换。

依赖 · 默认特性。

<!-- example: component-checkbox; profile: desktop -->
```rust
use meneau::prelude::*;

struct Options { wrap: bool }

impl View for Options {
    fn view(&self, ui: &Ui<Self>) -> Node {
        checkbox("Wrap lines", self.wrap, ui.theme())
            .on_activate(ui.action(|model, tx| {
                model.wrap = !model.wrap;
                tx.notify();
            }))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| {
        app.new_entity(|_| Options { wrap: false })
    })
}
```

查阅源码 · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs)

<!-- anchor: list-row -->
## list_row

由列表统一管理选中项，点击一行时即可取消另一行的选择。示例把稳定的文档 ID 绑定到动作上，避免排序后按索引选错文件。

依赖 · 默认特性。

<!-- example: component-list-row; profile: desktop -->
```rust
use meneau::prelude::*;

struct Files { selected: u32 }

impl View for Files {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let mut rows = div().flex_col();
        for (id, name) in [(7, "main.rs"), (4, "lib.rs")] {
            rows = rows.child(list_row(name, self.selected == id, ui.theme())
                .on_activate(ui.action(move |files, tx| {
                    files.selected = id;
                    tx.notify();
                })));
        }
        rows.into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| app.new_entity(|_| Files { selected: 7 }))
}
```

查阅源码 · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs)

<!-- anchor: radio -->
## radio · radio_group · RadioGroupModel

互斥选择共用一个 `Entity<RadioGroupModel>` 并传给 `radio_group`。方向键、`Home` 与 `End` 会在选项间移动并自动跳过禁用的 `RadioOption`。若由业务模型自行维护互斥状态，也可直接使用独立的 `radio`。

依赖 · 无需默认特性。

<!-- example: component-radio; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let choice = app.new_entity(|cx| RadioGroupModel::new(Some(0), cx).with_count(2));
    choice.update(&mut app, |model, cx| {
        model.select(1, cx);
    });
    let _group = radio_group(&choice)
        .label("Preview")
        .option(RadioOption::new("Off"))
        .option(RadioOption::new("On"))
        .into_node();
    let _single = radio("High contrast", true).into_node();
    assert_eq!(choice.read(&app).unwrap().selected(), Some(1));
}
```

查阅源码 · [radio.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/radio.rs)

<!-- anchor: switch -->
## switch · Switch

开关适合即时生效的二元设置。`switch` 一并绘制带主题配色的轨道、滑块和可见标签，并暴露 `AccessibilityRole::Switch`。使用 `on_toggle` 绑定视图动作，或用 `on_change` 直接更新信号。

依赖 · 无需默认特性。

<!-- example: component-switch; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let auto_save = app.signal(true);
    let checked = auto_save.get(&app).unwrap_or(false);
    let target = auto_save.clone();
    let _toggle = switch("Auto save", checked)
        .key("auto-save")
        .on_change(move |next, _, cx| {
            target.set(next, cx);
        })
        .into_node();
    assert_eq!(auto_save.get(&app), Some(true));
}
```

查阅源码 · [switch.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/switch.rs)

<!-- anchor: slider -->
## slider · SliderModel

把数值范围与可选步进保存在 `Entity<SliderModel>` 中并传给 `slider`。控件内置点击跳转、指针捕获拖动、键盘微调与 `AccessibilityRole::Slider` 范围语义，同时提供响应式 `value_signal()`。

依赖 · 无需默认特性。

<!-- example: component-slider; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let zoom = app.new_entity(|cx| SliderModel::new(25.0, 0.0, 100.0, cx).with_step(5.0, cx));
    zoom.update(&mut app, |model, cx| {
        model.set_value(48.0, cx);
    });
    let _control = slider(&zoom)
        .label("Zoom")
        .w(px(200.0))
        .into_node();
    assert_eq!(zoom.read(&app).unwrap().value(), 50.0);
}
```

查阅源码 · [slider.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/slider.rs)

<!-- anchor: spin-box -->
## spin_box · SpinBoxModel

需要有界步进与格式化数值展示保持一致时，将 `Entity<SpinBoxModel>` 传给 `spin_box`。`SpinBoxModel` 负责把数值裁剪到 `min..=max`、按 `step` 对齐、按小数精度格式化，并发出 `SpinBoxEvent::Changed`。

依赖 · 无需默认特性。

<!-- example: component-spin-box; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let copies = app.new_entity(|cx| {
        SpinBoxModel::new(9.0, 1.0, 10.0, cx).with_step(1.0, cx)
    });
    copies.update(&mut app, |model, cx| {
        model.increment(cx);
        model.increment(cx);
    });
    let _control = spin_box(&copies)
        .label("Copies")
        .w(px(140.0))
        .into_node();
    assert_eq!(copies.read(&app).unwrap().value(), 10.0);
    assert_eq!(copies.read(&app).unwrap().formatted(), "10");
}
```

查阅源码 · [spin_box.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/spin_box.rs)

<!-- anchor: progress -->
## progress · progress_indeterminate · Progress

向 `progress` 传入 `0.0..=1.0` 的完成比例，展示带百分比语义的进度条。总量未知时调用 `progress_indeterminate()`，让辅助技术读出忙碌状态而不误报零进度。

依赖 · 无需默认特性。

<!-- example: component-progress; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let _done = progress(0.75)
        .label("Indexing")
        .w(px(200.0))
        .into_node();
    let _pending = progress_indeterminate()
        .label("Syncing")
        .into_node();
}
```

查阅源码 · [progress.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/progress.rs)

接下来可加入[文本输入](text.md)或[导航](navigation.md)。
