# Layout and Styling

Design a two-pane workspace. Reserve enough space for the file list and let the preview take the rest. Pick the layout layer first, since it determines which child types you can insert.

<!-- anchor: flex -->
## Size a runtime Flex row

With the default `window` feature, `meneau::prelude` supplies `div` and `px`. Give the row the full viewport, put padding around it and a gap between its children. Resize the window and watch the preview absorb the difference.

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

`Pixels` expresses logical size. Use `.w_fraction(0.25)` for a quarter of the reference width, `.h(40.)` for a fixed toolbar height. Two half-width children plus a gap compete for more than the available width. Prefer `flex_1()` for the flexible side. Check contrast after applying opacity to the whole panel.

<!-- anchor: grid -->
## Align multi-column rows and wrapping tiles

Combine fixed label columns with flexible values and `flex_wrap()` inside a reactive `View`. With defaults disabled, `meneau::prelude` still supplies `View`, `div`, `px`, `AppContext`, and `WindowContext`, so you can construct and inspect layouts without opening a window.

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
> Keep runtime controls inside the [Div tree](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element.rs). For two-column property lists use [Inspector](../components/containers.md#inspector), and for a draggable divider use a [splitter](../cookbook/ide-layout.md).
