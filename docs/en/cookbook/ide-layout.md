# IDE Layout

Build a workspace with a scrollable explorer, a draggable boundary and two document tabs. Retain navigation state while switching files. The default desktop features and `meneau::prelude` cover this example.

<!-- anchor: shell -->
## Build the shell once

Put this program in the [starter project](../guide/getting-started.md). The outer splitter owns the boundary between tools and documents. The dock manages the editor’s tab bar and chooses the active content. The explorer owns its vertical scroll position.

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
## Exercise independent state

1. Scroll to the middle of the file list. The rows are labels. Use the tabs on the right to switch documents.
2. Drag the divider to widen the explorer. Check that both panes retain usable space.
3. Select the second tab. The heading should change to `Editing note-2.md` while the explorer keeps its scroll offset. Add shortcuts to the `workspace` [key context](../guide/input.md).

<!-- anchor: extend -->
## Add a second editor group

Replace the single leaf with `DockNode::split` and two leaves with distinct `DockPaneId` values. Each leaf manages a `TabBarModel` internally. If your application needs custom close behavior, compare the explicit `tab_bar` and `scroll_view` composition in [pane_shell.rs](../../../crates/meneau/examples/pane_shell.rs).

> [!WARNING]
> Keep pane IDs stable across rearrangements. A tab index can change after closing its neighbor. Key actual document storage by document identity and let the dock decide visibility.
