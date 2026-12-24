# Navigation and Overlays

Choose the interaction before the surface. A tab changes the active document. A menu runs a command. A popover adds context without reflowing the page. Reserve a modal or dialog for work that must interrupt the current task.

Every builder below is exported from `meneau::prelude` and constructs reactive nodes without opening a window. In a live view, retain model entities and signals on the parent, and read each visibility signal with `ui.get` when building the tree.

> [!TIP]
> Test a complete keyboard round trip. Start at the trigger, open the surface, navigate, dismiss it with Escape, and check the next focus target. A visually hidden layer can still disrupt navigation if its interactive nodes remain mounted.

<!-- anchor: tab -->
## tab

Build a custom runtime tab strip when the parent already knows the current document. Pass the active flag to each tab and attach a click handler to change the shared selection. This factory leaves arrow-key traversal and close behavior to you.

Features · no default features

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

Source · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs)

<!-- anchor: tab-bar -->
## tab_bar · TabBarModel

Use the runtime bar for arrow-key navigation and close requests. The active index starts at zero here. `TabSpec::id` supplies a stable identity for typed events. On close, remove the tab in your model and choose a valid successor, including an empty state for the last tab.

Features · no default features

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

Source · [tab_bar.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/tab_bar.rs)

<!-- anchor: select -->
## select · SelectModel · SelectOption

For a single choice, initialize the runtime model with `None` to display a prompt. The callback receives the index and option value. Persist the value if labels may be translated or options reordered, then remap it to the current index.

Features · no default features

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

Source · [select.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/select.rs)

<!-- anchor: menu -->
## menu · MenuModel

Use the runtime menu when each row triggers an action. Keyboard navigation skips disabled items and separators. Moving the active row only highlights a candidate. Commit the command from `on_select` and handle dismissal separately.

Features · no default features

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

Source · [menu.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/menu.rs)

<!-- anchor: menu-bar -->
## menu_bar · MenuBarModel · MenuBarItem

Group top-level menus as `MenuBarItem` values inside `Entity<MenuBarModel>` and render them with `menu_bar`. Dropdown menus paint as deferred popovers that clamp inside the viewport. Arrow keys move across menus and items while skipping separators and disabled entries.

Features · no default features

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

Source · [menu_bar.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/menu_bar.rs)

<!-- anchor: toolbar -->
## toolbar · ToolbarModel · ToolbarItem

Use `toolbar` with `Entity<ToolbarModel>` for a single-tab-stop command strip. Roving focus automatically skips `ToolbarItem::separator()` and disabled items, and switches between horizontal and vertical arrow navigation when `vertical()` is set.

Features · no default features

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

Source · [toolbar.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/toolbar.rs)

<!-- anchor: command-palette -->
## command_palette · CommandPaletteModel · CommandPaletteHost

Project command entries into `CommandPaletteModel` (directly or via `CommandPaletteModel::from_registry`) to filter by multi-token substring and fuzzy subsequence matching. Pass a snapshot to `command_palette`, or bind an `Entity<CommandPaletteHost>` via `CommandPalette::from_host` for live keyboard filtering inside a modal overlay.

Features · no default features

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

For full desktop integration with `CommandRegistry` and `Keymap` shortcut hints, see the linked example (requires `window`, `ui-editing`, and `theme-config`).

Source · [command_palette.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/command_palette.rs) · [command_palette.rs](../../../crates/meneau/examples/command_palette.rs)

<!-- anchor: tooltip -->
## tooltip · Tooltip

Wrap any trigger with `tooltip` to display a non-interactive hover hint in the deferred overlay layer, escaping ancestor clips and automatically flipping to stay inside the viewport. Configure `PopupPlacement` to control preferred side and alignment, or call `open(true)` to force visibility for focus hints and tests.

Features · no default features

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

Source · [tooltip.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/tooltip.rs)

<!-- anchor: popover -->
## popover

Use a runtime popover for interactive content aligned to a trigger. The trigger stays in the layout while deferred painting lets the floating body escape ancestor clipping. Keep the open flag in the parent and update it on dismissal, or the next build can reopen the panel.

Features · no default features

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

Source · [popover.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/popover.rs)

<!-- anchor: modal -->
## modal

Use a runtime modal for a focused decision. Disable backdrop dismissal if an outside click could lose work. Treat `on_close` as cancellation. Run a destructive command only from its explicit confirmation action.

Features · no default features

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

Source · [modal.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/modal.rs)

<!-- anchor: dialog -->
## dialog · Dialog

Use `dialog` for a structured modal dialog with title, body slot, optional custom footer, and trailing action buttons. Backed by `Modal`, it handles the viewport scrim, `AccessibilityRole::Dialog`, backdrop dismissal, and `Escape` handling, and supports both `on_dismiss` (`UiAction`) and `on_close`.

Features · no default features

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

Source · [dialog.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/dialog.rs)

<!-- anchor: toast -->
## toast · Toast · ToastKind

Use `toast` to announce a transient notification without stealing focus. `ToastKind::Info` and `ToastKind::Success` map to polite `AccessibilityRole::Status`, while `ToastKind::Warning` and `ToastKind::Error` map to assertive `AccessibilityRole::Alert`. Attach an inline action or dismiss callback and keep essential recovery commands accessible after dismissal.

Features · no default features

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

Source · [toast.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/toast.rs)

See [input and commands](../guide/input.md) for routing keyboard shortcuts.
