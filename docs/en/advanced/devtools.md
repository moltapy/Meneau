# Incremental Inspector

A frame got slower after a color change. First find out which work ran. The Inspector pairs a committed frame with its counters so you can distinguish a layout pass from a patched paint slot.

<!-- anchor: inspector -->
## Compare two frames with F12

Enable `devtools` alongside the default desktop features. Run the [Inspector example](../../../crates/meneau/examples/incremental_inspector.rs) from the workspace root. Default builds leave F12 available to application code.

```bash
cargo run --locked -p meneau --example incremental_inspector --features devtools -- --nodes 10000
```

1. Press F10 to change color, then F11 to change width. Keep the viewport fixed.
2. Press F12 and browse the history with arrow keys. Pin a reference frame with Enter and compare the changed commands.
3. Return to live frames with End. Repeat the experiment without resizing or changing focus.

<!-- anchor: report -->
## Record the counters in your own application

The prelude exports `FrameReport`. This desktop probe logs reports as the native host observes frames. Resize once and compare with the initial mount.

<!-- example: advanced-observe; profile: devtools -->
```rust
use meneau::prelude::*;

struct Card;
impl View for Card {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div().size_full().bg(ui.theme().background)
            .child(text("Resize me").color(ui.theme().text)).into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .on_frame_observed(|frame| println!("{:?}", frame.report))
        .run_view(|_, app| app.new_entity(|_| Card))
}
```

<!-- anchor: counters -->
## Read work before timing it

| Field | Question |
| --- | --- |
| `views_rebuilt` | Which change reran a builder? |
| `nodes_laid_out` and `layout_passes` | Was layout recomputed or merely queried? Passes include cache hits. |
| `text_lines_shaped` | Did lines miss the shaping cache? |
| `paint_slots_changed` | Did bound paint properties change? |
| `scene_bytes_copied` and `full_scene_clones` | How much existing scene data was duplicated? |
| `fallback` | Why was incremental scene editing unavailable? |

> [!WARNING]
> A zero-layout frame in this experiment says nothing about a simultaneous theme or text change. Isolate one input and compare the [two binding styles](../cookbook/paint-only.md).
