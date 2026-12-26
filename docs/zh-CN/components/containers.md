# 容器与虚拟化

视口决定内容**显示在哪里**，虚拟列表决定**构建哪些行**。分开处理这两个问题，长列表滚动时就可以更换实际构建的行，同时保留正确的滚动条总长度。

| 布局需求 | 首选入口 | 持久状态 |
| --- | --- | --- |
| 排列响应式子节点 | `div` | 父级模型 |
| 拖动调整双栏 | `splitter` | `SplitterModel` 中的比例 |
| 重排标签组 | `dock` | `DockModel` 和面板 ID |
| 裁剪少量内容 | `scroll_view` | `ScrollViewModel` 中的偏移量 |
| 显示成千上万行 | `VariableHeightVirtualList` | 高度、偏移与稳定的行 ID |
| 展示键值属性面板 | `inspector` | 来自业务模型的属性行 |

> [!NOTE]
> 示例运行时不创建窗口。在[视图](../guide/views.md)中使用时，应在初始化阶段创建模型实体，后续构建复用它们。

<!-- anchor: div -->
## div

运行时弹性容器可接收文字、控件和嵌套容器。让需要占用剩余空间的子节点调用 `flex_1()`。父级应有可用宽度，或放入尺寸受约束的祖先节点中。

依赖 · 无需默认特性。

<!-- example: component-div; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let _bar = div().w(px(420.0)).flex_row().gap(px(8.0))
        .child(text("Path"))
        .child(div().flex_1().child(text("src/lib.rs").truncate()))
        .into_node();
}
```

查阅源码 · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs)

<!-- anchor: scroll-view -->
## scroll_view · ScrollViewModel

给运行时视口一个有限高度，让内容超出视口。模型同时保留当前位置与目标位置。平滑滚动期间，用 `offset_y()` 判断当前可见内容。布局完成前还无法确定最终滚动上限。

依赖 · 无需默认特性。

<!-- example: component-scroll-view; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let scroll = app.new_entity(ScrollViewModel::new);
    let _panel = scroll_view(&scroll).h(px(100.0))
        .child(div().h(px(480.0)).child(text("Log")))
        .into_node();
    assert_eq!(scroll.read(&app).unwrap().offset_y(), 0.0);
}
```

查阅源码 · [scroll_view.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/scroll_view.rs)

<!-- anchor: splitter -->
## splitter · SplitterModel

每个可拖动分隔条对应一个运行时模型。比例表示第一块区域的占比。默认左右排列，调用 `vertical()` 改为上下排列。最小尺寸会限制拖动，应确保空间能容纳两个区域。

依赖 · 无需默认特性。

<!-- example: component-splitter; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let ratio = app.new_entity(|cx| SplitterModel::new(0.25, cx));
    let _workspace = splitter(&ratio, text("Files"), text("Editor"))
        .min_sizes(px(120.0), px(300.0)).size_full().into_node();
    assert_eq!(ratio.read(&app).unwrap().ratio(), 0.25);
}
```

查阅源码 · [splitter.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/splitter.rs)

<!-- anchor: dock -->
## dock · DockModel · DockNode

运行时停靠布局由分割分支和带标签页的叶节点构成。每个叶节点分配唯一的 `DockPaneId`。内容回调收到面板 ID、标签索引和标题，可据此查找当前编辑器。标题可能重名，标签关闭后索引也会变化，应独立保存文档身份。

依赖 · 无需默认特性。

<!-- example: component-dock; profile: minimal -->
```rust
use meneau::prelude::*;
use meneau::runtime::AnyElement;

fn main() {
    let mut app = AppContext::new();
    let tree = DockNode::split(SplitDirection::Horizontal, 0.3,
        DockNode::pane(DockPaneId::new(1), ["Files"]),
        DockNode::pane(DockPaneId::new(2), ["main.rs", "lib.rs"]));
    let model = app.new_entity(|cx| DockModel::new(tree, cx));
    let _dock = dock(model, |pane, _, title, _, _| {
        AnyElement::new(text(format!("{} / {title}", pane.get())))
    }).into_node();
}
```

查阅源码 · [dock.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/dock.rs)

<!-- anchor: variable-height-virtual-list -->
## VariableHeightVirtualList

长列表或聊天消息适合从正数估计值开始，行出现时再回报实测高度。锚点上方的行变高时，这个运行时模型会补偿滚动偏移。`build` 向闭包传入相对视口的位置。

依赖 · 无需默认特性。

<!-- example: component-variable-height-virtual-list; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut rows = VariableHeightVirtualList::new(5000, 20.0);
    rows.set_viewport(360.0, 200.0, 1);
    rows.jump_to(100);
    rows.measure(40, 60.0);
    assert_eq!(rows.scroll_offset(), 2040.0);
    let visible = rows.build(|index, top| (index, top));
    assert!(visible.contains(&(100, 0.0)));
}
```

视口高度为零时范围为空。换行条件变化后更新宽度或字体代数，让旧测量结果失效。

查阅源码 · [virtual_list.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/virtual_list.rs)

<!-- anchor: tree -->
## tree · TreeModel · TreeItem

将带层级深度的扁平 `TreeItem` 列表存放在 `Entity<TreeModel>` 中，再用 `tree` 渲染。折叠分支时会自动隐藏其后代节点。键盘导航支持 `ArrowUp`/`ArrowDown`、`ArrowRight`（展开或进入子项）、`ArrowLeft`（折叠或返回父项）、`Home`、`End` 与 `Enter`。

依赖 · 无需默认特性。

<!-- example: component-tree; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let items = vec![
        TreeItem::new("src", "src").expandable(true).expanded(true),
        TreeItem::new("lib", "lib.rs").depth(1),
    ];
    let model = app.new_entity(|cx| TreeModel::new(items, cx));
    model.update(&mut app, |m, cx| {
        m.select(1, cx);
    });
    let _files = tree(&model).label("Files").into_node();
    assert_eq!(model.read(&app).unwrap().selected_id().map(SharedString::as_str), Some("lib"));
}
```

查阅源码 · [tree.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/tree.rs)

<!-- anchor: data-grid -->
## data_grid · DataGridModel · DataGridColumn · DataGridRow

在 `Entity<DataGridModel>` 中保存列定义和行数据并传给 `data_grid`。点击可排序表头或调用 `toggle_sort` 会重排 `visible_row_indices()` 而不改动原始行顺序，同时保留 `Grid`、`Row`、`ColumnHeader` 与 `GridCell` 无障碍角色。

依赖 · 无需默认特性。

<!-- example: component-data-grid; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let columns = vec![
        DataGridColumn::new("File").width(180.0),
        DataGridColumn::new("Lines").width(80.0),
    ];
    let rows = vec![
        DataGridRow::new("main", vec!["main.rs".into(), "42".into()]),
        DataGridRow::new("lib", vec!["lib.rs".into(), "120".into()]),
    ];
    let model = app.new_entity(|cx| DataGridModel::new(columns, rows, cx));
    model.update(&mut app, |m, cx| {
        m.toggle_sort(0, cx);
    });
    let _table = data_grid(&model).label("Source files").into_node();
    assert_eq!(model.read(&app).unwrap().visible_row_indices(), vec![1, 0]);
}
```

查阅源码 · [data_grid.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/data_grid.rs)

<!-- anchor: inspector -->
## inspector · Inspector · InspectorRow

`inspector` 用于渲染双列键值属性面板及可选分组标题。通过 `label_width` 跨分组对齐标签列，并用 `section`、`row` 或 `rows` 追加属性条目。

依赖 · 无需默认特性。

<!-- example: component-inspector; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let _panel = inspector()
        .title("Selection")
        .label_width(110.0)
        .section("Geometry")
        .row("Width", "320 px")
        .row("Height", "180 px")
        .rows([InspectorRow::new("Scale", "1.0x")])
        .into_node();
}
```

查阅源码 · [inspector.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/inspector.rs)

通过 [IDE 分栏实战](../cookbook/ide-layout.md)组合这些运行时控件。
