# 搭建 IDE 分栏

搭建一个工作区，包含可滚动的资源管理器、可拖动分隔线和两个文档标签。切换文件时保留导航状态。使用桌面默认 Feature 与 `meneau::prelude` 即可。

<!-- anchor: shell -->
## 一次性构建工作区模型

把下面的程序放进[入门项目](../guide/getting-started.md)。外层分栏控件管理工具区和文档区的分界。停靠区负责编辑器标签栏并选择活动内容。资源管理器拥有自己的垂直滚动位置。

<!-- example: recipe-ide; profile: desktop -->
```rust
use meneau::prelude::*;
use meneau::runtime::IntoUiElement;

struct Workspace {
    split: Entity<SplitterModel>,
    files: Entity<ScrollViewModel>,
    editor: Entity<DockModel>,
    focus: FocusId,
}

impl View for Workspace {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let t = ui.theme();
        let files = div().size_full().flex_col().p(8.)
            .child(text("Explorer").bold().color(t.text))
            .child(scroll_view(&self.files).flex_1().children(
                (1..=80).map(|n| div().h(28.)
                    .child(text(format!("note-{n}.md")).color(t.muted)))
            ));
        let editor = dock(self.editor.clone(), move |_, _, title, _, _| {
            div().size_full().p(16.)
                .child(text(format!("Editing {title}")).color(t.text))
                .into_any_element()
        });
        div().size_full().bg(t.background)
            .track_focus(self.focus).key_context("workspace")
            .child(splitter(&self.split, files, editor)
                .min_sizes(120., 240.).size_full())
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().size(900, 560).run_view(|window, app| {
        let focus = FocusId::new();
        window.focus(focus);
        let split = app.new_entity(|cx| SplitterModel::new(0.25, cx));
        let files = app.new_entity(ScrollViewModel::new);
        let root = DockNode::pane(DockPaneId::new(1), ["note-1.md", "note-2.md"]);
        let editor = app.new_entity(|cx| DockModel::new(root, cx));
        app.new_entity(|_| Workspace { split, files, editor, focus })
    })
}
```

<!-- anchor: check -->
## 检查状态是否独立

1. 把文件列表滚动到中间。列表行只是标签，切换文档请用右侧标签栏。
2. 拖动分隔条加宽资源管理器，检查两侧是否都能保留可用空间。
3. 选择第二个标签，标题应变为 `Editing note-2.md`，资源管理器保持原滚动位置。可以继续向 `workspace` [按键上下文](../guide/input.md)添加快捷键。

<!-- anchor: extend -->
## 增加一个编辑器组

将单个叶子换成 `DockNode::split` 和两个使用不同 `DockPaneId` 的叶子。每个叶子内部管理自己的 `TabBarModel`。若应用需要自定义关闭行为，请对照 [pane_shell.rs](../../../crates/meneau/examples/pane_shell.rs) 中显式组合的 `tab_bar` 与 `scroll_view`。

> [!WARNING]
> 重新排列时保持面板 ID 稳定。相邻标签关闭后索引可能变化。按文档身份保存实际内容，让停靠区决定可见性。
