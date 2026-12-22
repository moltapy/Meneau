# Headless Testing

Test observable behavior with the smallest useful boundary. For one color, paint a core scene and sample a pixel. For a view with actions, timers or accessibility, mount a session and compare committed frames.

<!-- anchor: software -->
## Sample a CPU frame

Disable defaults and enable `software`. Import `CpuRenderer` from `meneau::render`. The [software backend](../../../crates/meneau-render/src/software/mod.rs) paints a complete frame on each call and returns straight-alpha pixels directly from a `Scene`.

<!-- example: advanced-cpu; profile: software -->
```rust
use meneau::{prelude::*, render::CpuRenderer};

fn main() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0., 0., 8., 8.),
        color: Color::BLACK,
        radius: [0.; 2],
    });
    let mut renderer = CpuRenderer::new(8, 8).unwrap();
    let image = renderer.render(&scene, &mut CosmicTextEngine::new()).unwrap();
    assert_eq!(image.pixel(4, 4), Some([0, 0, 0, 255]));
}
```

<!-- anchor: session -->
## Control time in TestSession

Enable only `ui-testing` for this program. `TestSession::new` creates a virtual clock. `mount` commits an initial frame. Use `open_view` instead when you need the shared store to construct the root entity. The invariant here is that a static panel stays identical after time advances.

<!-- example: advanced-session; profile: testing -->
```rust
use meneau::{prelude::*, testing::TestSession};
use std::time::Duration;

struct Panel;
impl View for Panel {
    fn view(&self, _: &Ui<Self>) -> Node {
        div().size_full().bg(Color::BLACK).into_node()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = TestSession::new()?;
    let id = session.mount(Panel)?;
    session.assert_frame_report(id, |frame| frame.views_rebuilt > 0)?;
    let before = session.snapshot(id)?;
    session.advance(Duration::from_secs(1));
    session.pump(id)?;
    session.run_until_idle(16)?;
    session.assert_snapshot(id, "still-panel", &before)?;
    assert_eq!(session.screenshot_png(id)?.as_slice(), before.png());
    Ok(())
}
```

`advance` moves the clock without sleeping. `pump` requests a presentation. `run_until_idle` runs ready work up to a step limit. It neither advances time nor finishes background jobs. Choose the order explicitly with `pending_background` and `complete_background(index)` to reproduce late responses.

<!-- anchor: diff -->
## Separate image and semantic changes

`snapshot` reads the last presentation. `assert_visual_snapshot` checks pixels, dimensions and font identity. `assert_semantic_snapshot` checks semantics independently. `assert_snapshot` covers both. Look under `target/meneau-reports` by default when comparisons fail.

Compare the [pixel-only report](../../../site/assets/reports/pixel-only.html) with the [semantic-only report](../../../site/assets/reports/semantic-only.html). An unchanged screenshot can hide a renamed accessible button. Use `assert_frame_report` before another pump when testing [incremental work](../cookbook/paint-only.md).

> [!WARNING]
> Default glyph masks make comparisons repeatable. Supply fixed font bytes through `TestOptions::fonts` for typography checks. Verify platform text input and GPU presentation separately.
