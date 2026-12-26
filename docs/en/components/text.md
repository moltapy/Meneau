# Text and Editing

Choose the text owner first. Use a label when the value already exists, a model when the user edits a local buffer, and a projection when another subsystem owns the document. All six builders belong to the runtime and are re-exported through `meneau::prelude` when their features are active.

| Need | Builder | State to keep |
| --- | --- | --- |
| A label or badge | `text` | Source value |
| Inline styles or formatted help | `rich_text`, `markdown` | Source and optional selection model |
| Search or notes | `text_field`, `text_area` | One entity per buffer |
| Shared file | `ControlledTextArea` | Snapshot, revision and per-view identity |

> [!WARNING]
> The editing builders require `ui-editing`, included by default. When disabling defaults, enable it explicitly. The examples construct nodes without a desktop host. To display them, return the node from [a view](../guide/views.md).

<!-- anchor: text -->
## text · TextElement

For a file path in a narrow sidebar, constrain the parent width, then set the font size and color on the label. `truncate()` switches wrapping off. A label with unlimited space has no reason to truncate.

Features · no default features

<!-- example: component-text; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let path: TextElement = text("src/workspace/commands/search.rs")
        .size(px(14.0)).color(Color::BLACK).truncate();
    let _row = div().w(px(150.0)).bg(Color::WHITE).child(path).into_node();
}
```

Source · [element.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element.rs)

<!-- anchor: rich-text -->
## rich_text · RichText · RichSpan

To emphasize one word without splitting a sentence into flex children, append spans in reading order. Spaces belong to the strings. Check `plain_text()` to catch lost spaces before styling or adding link handlers.

Features · no default features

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

Source · [rich_text.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/rich_text.rs)

<!-- anchor: markdown -->
## markdown · Markdown

For help panels with headings, lists and fenced code, pass the source directly. The renderer supports a CommonMark subset. Handle links explicitly, for example by matching a known destination before routing to a settings screen. Never pass arbitrary text straight to a system launcher.

Features · no default features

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

Source · [markdown.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/markdown.rs)

<!-- anchor: text-field -->
## text_field · TextFieldModel

Create the entity once during setup. A view can rebuild the field from the same handle without losing focus identity. Use `on_change` for live filtering and `on_submit` for an explicit Enter action. Route focus using the model’s `focus_id()`.

Features · `ui-editing`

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

During IME composition let the field handle input. Replacing the buffer on every key press interferes with composition and resets horizontal scroll.

Source · [text_field.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_field.rs)

<!-- anchor: text-area -->
## text_area · TextAreaModel

For a local multiline buffer, read the selection from the entity and attach `on_change` to process edits. For finer observation, distinguish `TextAreaEvent::Changed` from `SelectionChanged` and `PreeditChanged`. Moving the caret or composing text should not trigger a file save.

Features · `ui-editing`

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

Calling `set_text` resets scroll and cancels preedit. Reserve it for intentional replacement such as opening a new file.

Source · [text_area.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area.rs)

<!-- anchor: controlled-text-area -->
## ControlledTextArea

For a buffer shared by multiple editors, project a logical line range from a `TextSnapshot`. This single-line snapshot contains one three-byte character followed by ASCII. The caret at byte 3 sits just after that character. A position at byte 1 would split it.

Features · `ui-editing`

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

This mounts the initial projection only. Before accepting input, handle `EditRequested` in the document owner and resolve each ticket. Follow the [controlled document protocol](../advanced/controlled-document.md) for conflicts and updates across views.

Source · [projection.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area/projection.rs) · [controlled.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area/controlled.rs)
