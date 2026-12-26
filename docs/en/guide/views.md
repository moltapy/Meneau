# Views and Composition

Start with a status bar inside a workspace. The workspace decides whether the bar is present. The bar decides how to display its file name. Separate those decisions if the bar needs its own state or subscriptions.

<!-- anchor: compose -->
## Mount a child entity

With the default desktop features, import `View`, `Ui`, `Entity` and `IntoNode` from `meneau::prelude`. Allocate the child once when the window starts. Pass its handle to the parent.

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

The [view contract](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/view.rs) borrows `self` and `Ui` for one build. The returned `Node` owns its subtree. `into_node()` erases the concrete builder type, so different branches can return a label or a panel. `ui.child` already returns a node with a separate mount.

<!-- anchor: read -->
## Read only what the parent needs

If the window title also needs the file name, `ui.read(&self.bar)` registers the parent as a reader when the borrow succeeds. Handle `None` for a foreign or currently leased entity. If only the child needs the name, let it read its own field and keep the parent out of this dependency.

<!-- anchor: lifetime -->
## Separate mount and model lifetime

Hide the bar by omitting the child. The parent still holds a strong `Entity`, so showing it again can reuse the file name. Bind fresh actions on the new mount. Reusing an old action can return `ActionError::Unmounted` even while the model lives.

> [!WARNING]
> A parent and child holding strong handles to each other can leak. Store a `WeakEntity` from `downgrade()` on the return path and handle failed upgrades. For edits, bind a [typed action](reactivity.md) during the build.
