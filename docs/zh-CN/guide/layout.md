# 布局与样式

设计一个双栏工作区。为文件列表预留空间，把剩余宽度交给预览区。先选择布局层，它决定了能插入哪些类型的子节点。

<!-- anchor: flex -->
## 给运行时 Flex 行分配宽度

使用默认的 `window` Feature，从 `meneau::prelude` 导入 `div` 与 `px`。让整行占满视口，用内边距留出四周空间，子节点之间留一道间隙。调整窗口尺寸，观察预览区吸收宽度变化。

<!-- example: guide-flex; profile: desktop -->
```rust
use meneau::prelude::*;

struct Panes;
impl View for Panes {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let t = ui.theme();
        let sidebar: Pixels = px(180.);
        div().size_full().flex_row().gap(12.).p(16.).bg(t.background)
            .child(div().w(sidebar).flex_col()
                .child(text("Files").color(t.text)))
            .child(div().flex_1().p(12.).bg(t.background)
                .border(1., t.muted).rounded(8.).opacity(0.95)
                .shadow(BoxShadow::new(Color::rgba(0, 0, 0, 96),
                    Point::new(0., 2.), 8., 0.))
                .child(text("Preview").color(t.text)))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| app.new_entity(|_| Panes))
}
```

`Pixels` 表示逻辑尺寸。用 `.w_fraction(0.25)` 占参考宽度的四分之一，用 `.h(40.)` 固定工具栏高度。两个各占一半的子节点再加间隙，会争抢超出可用宽度的空间。弹性一侧优先使用 `flex_1()`。对整个面板设置透明度后要复查对比度。

<!-- anchor: grid -->
## 对齐多列行与自动换行卡片

在响应式 `View` 中将固定宽度列、弹性列与 `flex_wrap()` 组合使用。关闭默认 Feature 后，`meneau::prelude` 仍提供 `View`、`div`、`px`、`AppContext` 和 `WindowContext`，可在不打开窗口的情况下构建和检查布局。

<!-- example: guide-grid; profile: minimal -->
```rust
use meneau::prelude::*;

struct GridBoard;
impl View for GridBoard {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let t = ui.theme();
        let row = |label: &'static str, value: &'static str| {
            div().w_full().flex_row().gap(12.)
                .child(div().w(px(180.)).child(text(label).color(t.muted)))
                .child(div().flex_1().child(text(value).color(t.text)))
        };
        div().size_full().flex_col().gap(8.).p(16.).bg(t.background)
            .child(row("Target", "desktop"))
            .child(row("Layout", "reactive"))
            .child(div().flex_row().flex_wrap().gap(8.)
                .child(div().w(px(140.)).h(px(48.)).rounded(6.).bg(t.panel))
                .child(div().w(px(140.)).h(px(48.)).rounded(6.).bg(t.panel)))
            .into_node()
    }
}

fn main() {
    let mut app = AppContext::new();
    let root = app.new_entity(|_| GridBoard);
    let _view = AnyView::from_view(root);
    let _window = WindowContext::new(Size::new(640., 400.), 1.);
}
```

> [!WARNING]
> 运行时控件统一留在 [Div 树](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element.rs)中。键值属性列表可使用 [Inspector](../components/containers.md#inspector)，需要可拖动分隔线时请用[分栏控件](../cookbook/ide-layout.md)。
