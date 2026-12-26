# Containers and Virtualization

A viewport decides **where** content appears. A virtual list decides **which** rows to build. Keep these decisions separate so a long list can change its materialized range without changing the scrollbar’s total extent.

| Layout decision | Start with | Persistent state |
| --- | --- | --- |
| Arrange reactive children | `div` | Parent model |
| Resize two panes | `splitter` | Ratio in `SplitterModel` |
| Rearrange tab groups | `dock` | `DockModel` and pane IDs |
| Clip a small collection | `scroll_view` | Offset in `ScrollViewModel` |
| Display thousands of rows | `VariableHeightVirtualList` | Heights, offsets, and stable row IDs |
| Inspect structured properties | `inspector` | Label/value rows from your model |

> [!NOTE]
> The examples run without a window. In a [view](../guide/views.md), create model entities once during setup and reuse them at each build.

<!-- anchor: div -->
## div

Runtime flex containers accept text, controls and nested containers. Apply `flex_1()` to the child that should absorb remaining space. Set a usable width on the parent or give it a bounded ancestor.

Features · no default features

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

Source · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs)

<!-- anchor: scroll-view -->
## scroll_view · ScrollViewModel

Give the runtime viewport a finite height and let its content exceed it. The model stores both current and target offsets. During smooth scrolling, use `offset_y()` for what is visible now. Before layout the model cannot know the final scroll limit.

Features · no default features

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

Source · [scroll_view.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/scroll_view.rs)

<!-- anchor: splitter -->
## splitter · SplitterModel

Use one runtime model for one draggable divider. The ratio describes the first pane. By default the panes sit left to right. Call `vertical()` for top and bottom. Minimum sizes constrain dragging, so ensure both can fit in the available space.

Features · no default features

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

Source · [splitter.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/splitter.rs)

<!-- anchor: dock -->
## dock · DockModel · DockNode

A runtime dock combines split branches and tabbed leaves. Assign each leaf a unique `DockPaneId`. The content callback receives the pane ID, tab index and title, so it can look up the current editor. Titles can collide and indices move when tabs close. Keep your document identity separate.

Features · no default features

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

Source · [dock.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/dock.rs)

<!-- anchor: variable-height-virtual-list -->
## VariableHeightVirtualList

For large lists or chat messages, start with a positive estimate and report measured heights as rows appear. This runtime model compensates the scroll offset when a row above the anchor grows. `build` passes viewport-relative positions to your closure.

Features · no default features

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

A zero-height viewport yields an empty range. Update the width and font generation when wrapping changes to invalidate old measurements.

Source · [virtual_list.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/virtual_list.rs)

<!-- anchor: tree -->
## tree · TreeModel · TreeItem

Store flat depth-annotated `TreeItem` entries in `Entity<TreeModel>` and render them with `tree`. Collapsed branches hide their descendants automatically. Keyboard navigation handles `ArrowUp`/`ArrowDown`, `ArrowRight` (expand or descend), `ArrowLeft` (collapse or ascend), `Home`, `End`, and `Enter`.

Features · no default features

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

Source · [tree.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/tree.rs)

<!-- anchor: data-grid -->
## data_grid · DataGridModel · DataGridColumn · DataGridRow

Store column metadata and rows in `Entity<DataGridModel>` and pass it to `data_grid`. Clicking a sortable header or calling `toggle_sort` reorders `visible_row_indices()` without mutating original row positions, while preserving `Grid`, `Row`, `ColumnHeader`, and `GridCell` accessibility roles.

Features · no default features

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

Source · [data_grid.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/data_grid.rs)

<!-- anchor: inspector -->
## inspector · Inspector · InspectorRow

Use `inspector` for a two-column key/value property sheet with optional section headings. Set `label_width` to align values across sections and append entries incrementally with `section`, `row`, or `rows`.

Features · no default features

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

Source · [inspector.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/inspector.rs)

Combine the runtime controls in the [IDE layout recipe](../cookbook/ide-layout.md).
