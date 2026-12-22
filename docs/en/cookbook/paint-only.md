# Diagnosing Paint-Only Fallbacks

Two panels look identical. One updates a paint slot. The other rebuilds a view. Use a single color change and two isolated windows to see how the place where you read a signal affects the frame.

<!-- anchor: experiment -->
## Compare a binding with a structural read

Disable defaults and enable `ui-testing`. Import `TestSession` from `meneau::testing`. Both windows share a signal. In the first window the background property owns the binding. In the second, `ui.get` records a dependency during the view build.

<!-- example: recipe-paint; profile: testing -->
```rust
use meneau::{prelude::*, testing::TestSession};

struct Swatch {
    tint: Signal<Color>,
    direct: bool,
}

impl View for Swatch {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let tile = div().w(20.).h(12.);
        let tile = if self.direct {
            tile.bg(self.tint.clone())
        } else {
            tile.bg(ui.get(&self.tint).unwrap())
        };
        div().size_full().child(tile).into_node()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = TestSession::new()?;
    let tint = session.update(|app| app.signal(Color::BLACK));
    let a = session.mount(Swatch { tint: tint.clone(), direct: true })?;
    let b = session.mount(Swatch { tint: tint.clone(), direct: false })?;
    session.update(|app| tint.set(Color::WHITE, app));
    let paint = session.pump(a)?;
    let rebuild = session.pump(b)?;
    println!("direct {paint:?}");
    println!("read   {rebuild:?}");
    assert_eq!(paint.paint_slots_changed, 1);
    assert_eq!(paint.views_rebuilt, 0);
    assert!(rebuild.views_rebuilt > 0);
    Ok(())
}
```

<!-- anchor: read -->
## Read the reports side by side

1. Run the binary once. Ignore initial mount work. Each `pump` reports the frame following the same black-to-white change.
2. In the direct report, check `paint_slots_changed` and `views_rebuilt`. Then compare `nodes_laid_out` and `layout_passes`. The [session regression test](../../../crates/meneau/tests/test_session.rs) covers the direct case.
3. Inspect `fallback` on the structural path. A rebuild can reuse layout. Measure shaping and scene copies independently before attributing the cost to layout.

In a local 0.3.0 run of this program, the structural read triggered two layout calls but no recomputed nodes. This is why the two layout counters are worth reading together.

| Binding | Views rebuilt | Layout passes | Nodes laid out | Changed paint slots | Fallback |
| --- | --- | --- | --- | --- | --- |
| Direct | 0 | 0 | 0 | 1 | `None` |
| Structural read | 1 | 2 | 0 | 0 | `StructureChanged` |

<!-- anchor: triage -->
## Investigate a fallback

For `LayoutChanged`, check width and height signals. For `EnvironmentChanged`, hold viewport, scale and theme constant. For `StructureChanged`, look for an extra structural read or a model notification. Inspect the [fallback definitions](../../../crates/meneau-core/src/frame_report.rs) and reproduce the change with [F12 history](../advanced/devtools.md).

> [!WARNING]
> Keep a structural read if the value also controls visibility, text or accessibility. Optimizing away the dependency can leave those outputs stale. The assertions above apply to this fixed scene only.
