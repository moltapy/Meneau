# 文本与编辑

先决定谁管理文本。已有值直接用标签，用户编辑本地缓冲区时用模型，其他子系统持有文档时用投影。下面六种构建方式都属于运行时，启用对应特性后可通过 `meneau::prelude` 导入。

| 需求 | 构建入口 | 需要保留的状态 |
| --- | --- | --- |
| 标签或徽标 | `text` | 原始值 |
| 行内样式或帮助文档 | `rich_text`、`markdown` | 内容和可选的选择模型 |
| 搜索或笔记 | `text_field`、`text_area` | 每个缓冲区一个实体 |
| 共享文件 | `ControlledTextArea` | 快照、修订号、各视图的独立身份 |

> [!WARNING]
> 编辑控件需要默认开启的 `ui-editing`。关闭默认特性后要显式启用。示例只构造节点，无需桌面宿主，实际显示时从[视图](../guide/views.md)返回节点。

<!-- anchor: text -->
## text · TextElement

侧栏中的路径标签应先限制父容器宽度，再设置字号和颜色。`truncate()` 会关闭换行。若可用宽度没有上限，就不会触发截断。

依赖 · 无需默认特性。

<!-- example: component-text; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let path: TextElement = text("src/workspace/commands/search.rs")
        .size(px(14.0)).color(Color::BLACK).truncate();
    let _row = div().w(px(150.0)).bg(Color::WHITE).child(path).into_node();
}
```

查阅源码 · [element.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element.rs)

<!-- anchor: rich-text -->
## rich_text · RichText · RichSpan

只强调句子中的一个词时，按阅读顺序添加片段，整句仍是同一段富文本。空格需要写入字符串。用 `plain_text()` 检查拼接结果，再添加样式或链接回调。

依赖 · 无需默认特性。

<!-- example: component-rich-text; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let status: RichText = rich_text()
        .span(RichSpan::new("Build ").bold())
        .span(RichSpan::new("succeeded").italic());
    assert_eq!(status.plain_text(), "Build succeeded");
    let _node = status.into_node();
}
```

查阅源码 · [rich_text.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/rich_text.rs)

<!-- anchor: markdown -->
## markdown · Markdown

帮助面板包含标题、列表和围栏代码时可直接传入源文本。渲染器支持 CommonMark 子集。显式处理链接，例如先匹配已知目标再进入设置页，切勿把任意文本直接传给系统启动器。

依赖 · 无需默认特性。

<!-- example: component-markdown; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let help: Markdown = markdown("# Setup\n\nOpen [settings](#settings).")
        .on_link(|url, _, _| {
            if url == "#settings" {
                println!("Show settings");
            }
        });
    let _node = help.into_node();
}
```

查阅源码 · [markdown.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/markdown.rs)

<!-- anchor: text-field -->
## text_field · TextFieldModel

初始化时只创建一次实体。视图使用同一个句柄重建输入框，焦点身份就能保持稳定。实时筛选用 `on_change`，回车提交用 `on_submit`。需要主动聚焦时读取模型的 `focus_id()`。

依赖 · `ui-editing`。

<!-- example: component-text-field; profile: editing -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let query = app.new_entity(|cx| TextFieldModel::new("", cx));
    let mut window = WindowContext::new(Size::new(640.0, 480.0), 1.0);
    window.focus(query.read(&app).unwrap().focus_id());
    let _input = text_field(&query)
        .placeholder("Search files")
        .on_submit(|value, _, _| println!("Find {value}"))
        .into_node();
}
```

输入法组字期间把输入交给控件。逐键替换缓冲区会干扰组字并重置水平滚动。

查阅源码 · [text_field.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_field.rs)

<!-- anchor: text-area -->
## text_area · TextAreaModel

本地多行缓冲区从实体读取选区，通过 `on_change` 处理修改。更细粒度的监听需要区分 `TextAreaEvent::Changed`、`SelectionChanged` 和 `PreeditChanged`。移动光标或输入法组字不应触发保存。

依赖 · `ui-editing`。

<!-- example: component-text-area; profile: editing -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let notes = app.new_entity(|cx| TextAreaModel::new("a\nb", cx));
    let model = notes.read(&app).unwrap();
    assert_eq!(model.text(), "a\nb");
    println!("{:?}", model.selection());
    let _editor = text_area(&notes).code_mode(true)
        .on_change(|value, _, _| println!("{} bytes", value.len()))
        .into_node();
}
```

`set_text` 会重置滚动并取消预编辑，适合打开新文件等明确的整段替换操作。

查阅源码 · [text_area.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area.rs)

<!-- anchor: controlled-text-area -->
## ControlledTextArea

多个编辑器共享一个缓冲区时，从 `TextSnapshot` 投影一段逻辑行。这个单行快照由一个三字节汉字和一个 ASCII 字符组成。光标位于第 3 字节偏移，即汉字后方。偏移 1 会切开这个字符。

依赖 · `ui-editing`。

<!-- example: component-controlled-text-area; profile: editing -->
```rust
use meneau::prelude::*;
use std::ops::Range;

struct Line;

impl TextSnapshot for Line {
    fn document_key(&self) -> DocumentKey { DocumentKey(1) }
    fn revision(&self) -> u64 { 1 }
    fn line_count(&self) -> usize { 1 }
    fn read_lines(&self, lines: Range<usize>) -> Option<(usize, String)> {
        (lines == (0..1)).then(|| (0, "文A".to_owned()))
    }
}

fn main() {
    let mut app = AppContext::new();
    let spec = ProjectionSpec {
        view: ViewKey(4),
        lines: 0..1,
        selection: TextSelection::caret(3),
    };
    let editor = ControlledTextArea::new(&Line, spec, &mut app).unwrap();
    assert_eq!(editor.model().read(&app).unwrap().revision(), 1);
    let _node = editor.element().into_node();
}
```

示例只挂载初始投影。接收输入前，先由文档所有者处理 `EditRequested` 并回应每张票据。冲突与跨视图同步见[受控文档协议](../advanced/controlled-document.md)。

查阅源码 · [projection.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area/projection.rs) · [controlled.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area/controlled.rs)
