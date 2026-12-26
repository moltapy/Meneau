# Custom Graphics

Start with the cheapest extension that solves the problem. A status dot needs drawing. A popup beside the dot needs committed geometry. An interactive plot needs cached resources and hit regions. These are separate responsibilities.

<!-- anchor: canvas -->
## Draw a fixed-size badge with canvas

This [headless badge](../../../crates/meneau/examples/extensions.rs) works with defaults disabled. `canvas` reserves logical space and records drawing through a `Painter`. The example uses the runtime’s estimate measurer so you can inspect the scene without a native host.

<!-- example: advanced-badge; profile: minimal -->
```rust
use meneau::prelude::*;

#[derive(Default)]
struct Badge(Option<Rect>);
impl View for Badge {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let accent = ui.theme().accent;
        let dot = canvas(Size::new(12., 12.), move |info, p| {
            p.fill_rect(info.bounds, accent);
            p.stroke_rect(info.bounds, 1., Color::BLACK);
        });
        div()
            .size_full()
            .p(8.)
            .child(observe_bounds(
                "badge",
                dot,
                ui.action_with(|model, value: &BoundsSnapshot, _| model.0 = Some(value.bounds)),
            ))
            .into_node()
    }
}

fn main() {
    let mut app = AppContext::new();
    let model = app.new_entity(|_| Badge::default());
    let mut window = WindowContext::new(Size::new(48., 48.), 1.);
    let scene = window.render_root(
        &AnyView::from_view(model.clone()),
        &mut app,
        &mut meneau::runtime::MonospaceEstimateMeasurer,
    );
    println!(
        "Badge bounds {:?}, {} drawing commands",
        model.read(&app).and_then(|badge| badge.0),
        scene.commands().len()
    );
}
```

<!-- anchor: bounds -->
## Observe committed geometry

`observe_bounds` wraps a child and delivers a `BoundsSnapshot` through an action. Look for a 12 by 12 rectangle inset by the parent padding. If you only need a point between siblings, insert a zero-size `layout_anchor` and read `AnchorPosition::origin`. Both arrive at commit, after the build that requested them.

> [!WARNING]
> Compare the old and new geometry before notifying. Feeding every measurement back into the measured width can keep scheduling frames.

<!-- anchor: surface -->
## Retain state with Surface

1. Keep data in the view. Use `Surface::State` for caches tied to the key, type and owner. A change of identity can discard them.
2. In `prepare` inspect `SurfaceContext::bounds` and `clip`, register unique `HitRegion` keys and prepare per-pass data. Route input back through typed actions.
3. In `draw` record commands using that data. Returning `SurfaceError` discards staged drawing and registrations together. Check [surface.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/surface.rs) for focus, IME and accessibility constraints.
