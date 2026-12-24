# 导航与浮层

先确定交互目的。标签用于切换当前文档，菜单用于执行命令，弹出面板在不改变原布局的情况下补充上下文。只有必须打断当前任务时才用模态框或对话框。

以下构建器均从 `meneau::prelude` 导出，示例只构造响应式节点，不打开窗口。实际视图应由父模型保留实体与信号，构建时用 `ui.get` 读取可见性信号。

> [!TIP]
> 用键盘完整测试一次。从触发器打开浮层，移动选中项，按 Escape 关闭，检查焦点落点。只在视觉上隐藏浮层而保留交互节点，仍可能干扰导航。

<!-- anchor: tab -->
## tab

父级已有当前文档状态时可自定义运行时标签栏。把激活标志传给每个标签，通过点击处理器更新共享选择。方向键导航和关闭行为需自行实现。

依赖 · 无需默认特性。

<!-- example: component-tab; profile: minimal -->
```rust
use meneau::prelude::*;

struct Tabs {
    current: Signal<usize>,
}

impl View for Tabs {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let active = ui.get(&self.current).unwrap_or(0);
        let mut bar = div().flex_row();
        for (i, label) in ["Editor", "Preview"].into_iter().enumerate() {
            bar = bar.child(tab(label, active == i, Theme::dark())
                .on_activate(ui.action(move |tabs, tx| {
                    let _ = tx.set(&tabs.current, i);
                })));
        }
        bar.into_node()
    }
}

fn main() {
    let mut app = AppContext::new();
    let current = app.signal(0usize);
    let _view = AnyView::from_view(app.new_entity(|_| Tabs { current }));
}
```

查阅源码 · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs)

<!-- anchor: tab-bar -->
## tab_bar · TabBarModel

需要方向键导航与关闭请求时用运行时标签栏。示例初始索引为零，`TabSpec::id` 给类型化事件提供稳定身份。收到关闭请求后，在模型中移除标签并选择有效的下一项，最后一项关闭时还要处理空状态。

依赖 · 无需默认特性。

<!-- example: component-tab-bar; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let tabs = app.new_entity(|cx| TabBarModel::new(0, cx));
    let _bar = tab_bar(&tabs)
        .tab(TabSpec::new("Start").id("welcome"))
        .tab(TabSpec::new("lib.rs").id("src/lib.rs").closable(true))
        .on_close(|index, _, _| println!("Close tab {index}"))
        .into_node();
    assert_eq!(tabs.read(&app).unwrap().active_index(), 0);
}
```

查阅源码 · [tab_bar.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/tab_bar.rs)

<!-- anchor: select -->
## select · SelectModel · SelectOption

单选下拉框的运行时模型以 `None` 初始化时显示提示。回调提供索引和选项值。标签会翻译、选项会重排时，应持久化选项值，恢复时再映射为当前索引。

依赖 · 无需默认特性。

<!-- example: component-select; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let language = app.new_entity(|cx| SelectModel::new(None, cx));
    let _picker = select(&language).placeholder("Language")
        .option(SelectOption::new("en", "English"))
        .option(SelectOption::new("zh-CN", "简体中文"))
        .on_change(|_, value, _, _| println!("Locale {value}"))
        .into_node();
}
```

查阅源码 · [select.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/select.rs)

<!-- anchor: menu -->
## menu · MenuModel

每行触发一个动作时使用运行时菜单。键盘导航会跳过禁用项和分隔符。移动活动行只改变候选项高亮，应在 `on_select` 中执行命令，关闭逻辑另行处理。

依赖 · 无需默认特性。

<!-- example: component-menu; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let model = app.new_entity(MenuModel::new);
    let save = MenuItemSpec::item("Save").on_select(|_, _| println!("Save"));
    let _actions = menu(&model).item(save)
        .item(MenuItemSpec::item("Revert").disabled(true))
        .on_close(|_, _| println!("Restore focus"))
        .into_node();
}
```

查阅源码 · [menu.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/menu.rs)

<!-- anchor: menu-bar -->
## menu_bar · MenuBarModel · MenuBarItem

用 `MenuBarItem` 组织顶层菜单并存放在 `Entity<MenuBarModel>` 中，再通过 `menu_bar` 渲染。下拉菜单通过延后绘制的弹出层显示并自动约束在视口内，方向键可在菜单和条目间切换并跳过分隔符与禁用项。

依赖 · 无需默认特性。

<!-- example: component-menu-bar; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let file = MenuBarItem::new("file", "File", vec![
        MenuItemSpec::item("Open").id("file.open"),
        MenuItemSpec::separator(),
        MenuItemSpec::item("Quit").id("app.quit"),
    ]);
    let model = app.new_entity(|cx| MenuBarModel::new(vec![file], cx));
    model.update(&mut app, |bar, cx| {
        bar.open(0, cx);
    });
    let _bar = menu_bar(&model).label("Main menu").into_node();
    assert_eq!(model.read(&app).unwrap().open_menu(), Some(0));
}
```

查阅源码 · [menu_bar.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/menu_bar.rs)

<!-- anchor: toolbar -->
## toolbar · ToolbarModel · ToolbarItem

用 `toolbar` 和 `Entity<ToolbarModel>` 构建单 Tab 停靠点的命令条。游走焦点会自动跳过 `ToolbarItem::separator()` 和禁用项，设置 `vertical()` 时方向键导航自动切换为上下方向。

依赖 · 无需默认特性。

<!-- example: component-toolbar; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let items = vec![
        ToolbarItem::new("pen", "Pen").active(true),
        ToolbarItem::separator(),
        ToolbarItem::new("erase", "Eraser"),
    ];
    let model = app.new_entity(|cx| ToolbarModel::new(items, cx));
    model.update(&mut app, |bar, cx| {
        bar.move_next(cx);
    });
    let _strip = toolbar(&model).label("Tools").into_node();
    assert_eq!(model.read(&app).unwrap().focused_index(), 2);
}
```

查阅源码 · [toolbar.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/toolbar.rs)

<!-- anchor: command-palette -->
## command_palette · CommandPaletteModel · CommandPaletteHost

将命令条目放入 `CommandPaletteModel`（可直接构造或用 `CommandPaletteModel::from_registry` 投影），支持多词子串与模糊子序列匹配。可将快照直接传给 `command_palette`，或将 `Entity<CommandPaletteHost>` 传给 `CommandPalette::from_host` 在模态浮层中实时筛选。

依赖 · 无需默认特性。

<!-- example: component-command-palette; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let mut model = CommandPaletteModel::new(vec![
        CommandPaletteEntry::new("file.open", "Open file").with_shortcut("Ctrl+O"),
        CommandPaletteEntry::new("view.zoom", "Zoom in"),
    ]);
    model.set_query("open");
    assert_eq!(model.len(), 1);
    let _snapshot = command_palette(&model).title("Commands").into_node();
    let host = app.new_entity(|cx| CommandPaletteHost::new(model, cx));
    host.update(&mut app, |palette, cx| {
        palette.open(cx);
    });
    let _live = CommandPalette::from_host(&host).into_node();
}
```

结合 `CommandRegistry` 与 `Keymap` 快捷键提示的完整桌面示例见下方源码（需要 `window`、`ui-editing` 和 `theme-config`）。

查阅源码 · [command_palette.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/command_palette.rs) · [command_palette.rs](../../../crates/meneau/examples/command_palette.rs)

<!-- anchor: tooltip -->
## tooltip · Tooltip

用 `tooltip` 包裹任意触发元素，在延后浮层中显示不可交互的悬停提示，可越过祖先裁剪并在视口边界自动翻转。通过 `PopupPlacement` 配置期望方向和对齐方式，或用 `open(true)` 在聚焦提示与测试中强制展示。

依赖 · 无需默认特性。

<!-- example: component-tooltip; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let placement = PopupPlacement::new(PopupSide::Bottom, PopupAlign::Start);
    let _hint = tooltip("Save changes", text("Save"))
        .placement(placement)
        .open(true)
        .into_node();
}
```

查阅源码 · [tooltip.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/tooltip.rs)

<!-- anchor: popover -->
## popover

需要相对触发器定位的交互内容时用运行时弹出面板。触发器留在原布局中，浮层内容延后绘制，可越过祖先裁剪区域。父级应保存开关状态并在关闭时更新，否则下次构建可能再次打开。

依赖 · 无需默认特性。

<!-- example: component-popover; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let open = app.signal(true);
    let visible = open.get(&app).unwrap_or(false);
    let _panel = popover(visible, text("Details"), text("2 files changed"))
        .on_close(move |_, app| { open.set(false, app); })
        .into_node();
}
```

查阅源码 · [popover.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/popover.rs)

<!-- anchor: modal -->
## modal

需要集中处理一个决定时使用运行时模态框。若误点背景可能导致工作丢失，应禁用背景关闭。把 `on_close` 视为取消，破坏性命令只由明确的确认动作触发。

依赖 · 无需默认特性。

<!-- example: component-modal; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let open = app.signal(true);
    let visible = open.get(&app).unwrap_or(false);
    let _dialog = modal(visible, "Unsaved changes", text("Save before closing."))
        .dismiss_on_backdrop(false)
        .on_close(move |_, app| { open.set(false, app); })
        .into_node();
}
```

查阅源码 · [modal.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/modal.rs)

<!-- anchor: dialog -->
## dialog · Dialog

`dialog` 提供带标题、正文插槽、可选自定义页脚与尾部操作按钮的结构化模态对话框。底层复用 `Modal` 处理全视口遮罩、`AccessibilityRole::Dialog`、点击背景关闭和 `Escape` 关闭，并同时支持 `on_dismiss`（`UiAction`）与 `on_close`。

依赖 · 无需默认特性。

<!-- example: component-dialog; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let open = app.signal(true);
    let visible = open.get(&app).unwrap_or(false);
    let _settings = dialog("Settings")
        .open(visible)
        .w(px(360.0))
        .body(text("Theme and editor preferences."))
        .action(button("Done", Theme::dark()))
        .on_close(move |_, cx| {
            open.set(false, cx);
        })
        .into_node();
}
```

查阅源码 · [dialog.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/dialog.rs)

<!-- anchor: toast -->
## toast · Toast · ToastKind

`toast` 用于在不抢夺焦点的前提下播报短暂通知。`ToastKind::Info` 与 `ToastKind::Success` 映射到温和的 `AccessibilityRole::Status`，`ToastKind::Warning` 与 `ToastKind::Error` 映射到主动播报的 `AccessibilityRole::Alert`。可附带行内操作按钮或关闭回调，并确保重要恢复操作在通知消失后仍可访问。

依赖 · 无需默认特性。

<!-- example: component-toast; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let _notice = toast("Saved document")
        .kind(ToastKind::Success)
        .title("Saved")
        .action_label("Undo")
        .into_node();
    assert_eq!(ToastKind::Success.role(), AccessibilityRole::Status);
    assert_eq!(ToastKind::Error.role(), AccessibilityRole::Alert);
}
```

查阅源码 · [toast.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/toast.rs)

快捷键路由详见[输入、焦点与命令](../guide/input.md)。
