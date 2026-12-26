# 视图与组件组合

从工作区中的状态栏开始。工作区决定是否显示状态栏，状态栏决定怎样显示文件名。一旦状态栏需要自己的状态或订阅，就可以拆开这两个决定。

<!-- anchor: compose -->
## 挂载子实体

启用桌面默认 Feature，从 `meneau::prelude` 导入 `View`、`Ui`、`Entity` 和 `IntoNode`。启动窗口时只分配一次子实体，把句柄交给父模型。

<!-- example: guide-child; profile: desktop -->
```rust
use meneau::prelude::*;

struct Status(String);
struct Workspace {
    bar: Entity<Status>,
}

impl View for Status {
    fn view(&self, ui: &Ui<'_, Self>) -> Node {
        text(self.0.clone()).color(ui.theme().text).into_node()
    }
}

impl View for Workspace {
    fn view(&self, ui: &Ui<'_, Self>) -> Node {
        div().size_full().flex_col().bg(ui.theme().background)
            .child(div().flex_1().child(text("Editor")))
            .child(ui.child(&self.bar))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| {
        let bar = app.new_entity(|_| Status("notes.md".into()));
        app.new_entity(|_| Workspace { bar })
    })
}
```

[视图契约](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/view.rs)只在一次构建期间借用 `self` 和 `Ui`。返回的 `Node` 拥有子树。`into_node()` 擦除具体构建器类型，因此不同分支可以分别返回标签或面板。`ui.child` 已返回独立挂载的节点。

<!-- anchor: read -->
## 只读取父级需要的数据

如果窗口标题也需要文件名，`ui.read(&self.bar)` 借用成功时会登记父视图为读者。实体来自其他应用或正被独占借用时，请处理 `None`。若只有子级需要文件名，让它读取自己的字段，父级就无需参与这条依赖。

<!-- anchor: lifetime -->
## 区分挂载与模型生命周期

隐藏状态栏时省略子节点即可。父级仍持有强引用 `Entity`，再次显示时可以复用文件名。新挂载要重新绑定操作。即使模型还活着，复用旧操作也可能返回 `ActionError::Unmounted`。

> [!WARNING]
> 父子互持强句柄可能泄漏。反向引用用 `downgrade()` 得到的 `WeakEntity`，并处理升级失败。要修改数据，请在构建时绑定[类型化操作](reactivity.md)。
