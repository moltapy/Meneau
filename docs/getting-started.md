# Getting Started with Meneau

This guide walks you through setting up the unreleased Meneau 0.3.0 candidate, running your first
native window, adding fine-grained reactive updates, and testing UI frames
headlessly.

## Prerequisites

These setup notes describe experimental targets. Check the [platform matrix](verification/0.3.0-matrix.md) before deployment.

- **Rust 1.89 or newer** (MSRV is checked in CI across Windows, macOS, and Linux).
- **Platform notes**:
  - **Windows**: Standard MSVC toolchain (`x86_64-pc-windows-msvc` or
    `aarch64-pc-windows-msvc`). DirectX 12 / Vulkan GPU adapter via `wgpu`.
  - **macOS**: Xcode Command Line Tools; Metal rendering via `wgpu`.
  - **Linux**: Vulkan or OpenGL driver for GPU rendering. In headless CI or
    software-only environments, install `mesa-vulkan-drivers` (lavapipe) or use
    `meneau-render` with `--no-default-features --features software`.

## 1. Add Meneau to `Cargo.toml`

Use the current checkout. These paths assume your project and the Meneau
directory are siblings. See [migration](migration-0.3.md) for breaking changes.

```toml
[dependencies]
meneau = { path = "../Meneau/crates/meneau" }
```

Default features enable `theme-config`, `ui-editing`, `render` (`wgpu` GPU
backend), and `window` (`winit` host).

For headless layout or CPU snapshot rendering without a window or GPU:

```toml
[dependencies]
meneau = { path = "../Meneau/crates/meneau", default-features = false, features = ["software"] }
```

## 2. Your first native window

Use the **default** dependency above for all three desktop examples. Save each program separately in `src/main.rs` and run `cargo run`.

```rust
use meneau::prelude::*;

struct Hello;

impl View for Hello {
    fn view(&self, _: &Ui<Self>) -> Node {
        div()
            .size_full()
            .flex_col()
            .items_center()
            .justify_center()
            .p(24.0)
            .child(text("Hello, Meneau!"))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .title("Meneau")
        .size(480, 240)
        .run_view(|_, app| app.new_entity(|_| Hello))
}
```

## 3. Updating a model with an action

The view reads the current count. On activation, the action receives the
live model and a transaction. Calling `tx.notify()` schedules a rebuild.
The binding expires when the view unmounts.

```rust
use meneau::prelude::*;

struct Counter {
    count: u32,
}

impl View for Counter {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let tint = match self.count % 2 {
            0 => Color::rgb(34, 67, 144),
            _ => Color::rgb(18, 104, 85),
        };
        div()
            .size_full()
            .bg(tint)
            .items_center()
            .justify_center()
            .on_activate(ui.action(|model, tx| {
                model.count = model.count.wrapping_add(1);
                tx.notify();
            }))
            .child(text(format!("Clicks: {}", self.count)).color(Color::WHITE))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| app.new_entity(|_| Counter { count: 0 }))
}
```

For a color-only change, bind a `Signal<Color>` to `bg` and write through
`tx.set`. Direct paint bindings can reuse cached slots. Reading the value
with `ui.get` subscribes the view to structural updates. Text, width and
height changes require layout.

### A foreground task with an app scope and a view-owned handle

Keep each `Task` in named state. Dropping the handle cancels pending work. The local future posts a UI update. The changed text requires layout. `AppWakeHandle` supports 1,024 critical posts and 256 latest values keyed by scope. Handle backpressure at the producer.

```rust
use meneau::prelude::*;

struct Status {
    label: Signal<SharedString>,
    _task: Task<()>,
}

impl View for Status {
    fn view(&self, _: &Ui<Self>) -> Node {
        div().p(24.).child(text(self.label.clone())).into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| {
        let label = app.signal(SharedString::from("Starting"));
        let output = label.clone();
        let wake = app.wake_handle();
        let task = app.spawn_local(TaskScope::App, async move {
            let status = wake.post(TaskScope::App, Delivery::Latest(WakeKey(1)), None, move |cx| {
                output.set(SharedString::from("Ready"), cx);
            });
            if let Err(error) = status { eprintln!("Status update failed: {error}"); }
        });
        app.new_entity(|_| Status { label, _task: task })
    })
}
```

## 4. Headless CPU test

Run `cargo run -p meneau-render --no-default-features --features software --example render_cpu`. For an independent binary use these dependencies together.

```toml
[dependencies]
meneau-core = { path = "../Meneau/crates/meneau-core" }
meneau-text = { path = "../Meneau/crates/meneau-text" }
meneau-render = { path = "../Meneau/crates/meneau-render", default-features = false, features = ["software"] }
```

```rust
use meneau_core::{Color, Rect, Scene, SceneCommand};
use meneau_render::CpuRenderer;
use meneau_text::CosmicTextEngine;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut scene = Scene::new();
    for (x, width, color) in [
        (0., 64., Color::rgb(20, 22, 27)),
        (16., 32., Color::rgb(48, 108, 220)),
    ] {
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(x, 0., width, 32.),
            color,
            radius: [0.; 2],
        });
    }
    let mut cpu = CpuRenderer::new(64, 32)?;
    let image = cpu.render(&scene, &mut CosmicTextEngine::new())?;
    assert_eq!(image.pixel(32, 16), Some([48, 108, 220, 255]));
    assert_eq!(image.pixel(8, 16), Some([20, 22, 27, 255]));
    Ok(())
}
```

`TestSession` needs only `ui-testing`. Default features already include `window` and hence GPU support.

## 5. Runnable workspace examples

Clone the repository and explore the built-in examples:

| Command | Demonstrates |
| --- | --- |
| `cargo run -p meneau --example hello` | Minimal `Application` + `View` desktop window |
| `cargo run -p meneau --example background_updates` | Runtime · two windows sharing a Signal, foreground interval and deferred close |
| `cargo run -p meneau --example pane_shell` | Multi-pane IDE-style shell using the `0.3` reactive runtime |
| `cargo run -p meneau --example text_field` | Runtime `text_field`, single-line input, selection, clipboard, and IME |
| `cargo run -p meneau --example scroll_view` | Clipped viewport, overlay scrollbars, and wheel/thumb interaction |
| `cargo run -p meneau --example virtual_list` | Virtualized rendering for large item counts |
| `cargo run -p meneau --example command_palette` | Command registry, keymap hints, and modal filtering |
| `cargo run -p meneau --no-default-features --example headless` | Zero-window layout and scene generation |
| `cargo run -p meneau-render --no-default-features --features software --example render_cpu` | Deterministic CPU snapshot rendering without a GPU |
| `cargo run --release -p meneau-window --example frame_gate -- --gate --json` | Frame budget measurement and JSON timing statistics |
| `cargo run -p meneau --features devtools --example incremental_inspector -- --nodes 10000` | Press F12, browse with arrows, pin a frame with Enter and return to live with End |
| `cargo run -p meneau --example controlled_document -- --verify-json` | Check 100,000 lines, two views, stale rejection, IME, CRLF and undo/redo |
| `cargo test -p meneau --no-default-features --features ui-testing --test html_report` | Exercise self-contained failure reports. To retain copies, set `MENEAU_M3_REPORT_DIR` to an existing output directory |
| `cargo test -p meneau --no-default-features --features automation,ui-testing,ui-editing --test automation_transport` | Exercise private stdio and authenticated loopback |
| `cargo run -p meneau --features asset-reload --example asset_reload` | Load declarative assets and retain the last valid version on error |

## 6. Building an application

- **Multi-window**. Register two `WindowSpec` values on `Application`, call `run_multi_view`, and create a separate root per window. Clone one signal from shared application state. Save deferred close tickets and resolve them on the next interval as in [background_updates](../crates/meneau/examples/background_updates.rs).
- **Themes**. Enable `theme-config`. Parse the following with `ThemeConfig::from_toml`, resolve the base palette with `config.theme(system_scheme)` and use the component override when drawing the button. Handle invalid colors before installing a theme.

```toml
mode = "dark"
[components.button]
accent = "#3366ff"
```

- **Keymap**. Load this separate file with `Keymap::from_toml(source, |name| (name == "save").then_some(Save))` for your own unit action `Save`. Resolve against the active context stack. In runtime views, use `.key_context("editor")`, `window.bind_key` and `.on_action::<Save>` for typed dispatch. See the [loader tests](../crates/meneau-ui/src/input/keymap_config.rs).

```toml
[[bindings]]
key = "ctrl+s"
action = "save"
context = "editor"
```

- **IME**. Enable `ui-editing` and retain a `TextFieldModel` entity across frames. Focus the runtime `text_field`, compose a word, check preedit, cancel, then commit once. Keep temporary composition separate from committed document revisions. For an external buffer, handle `EditRequest` and resolve its ticket with `EditOutcome`. See the [input example](../crates/meneau/examples/text_field.rs) and [controlled editing guide](migration-0.3.md).
- **Custom controls**. Use `canvas` for drawing, `observe_bounds` or `layout_anchor` for geometry and `Surface` for persistent resources and input. See the [extension fixtures](../crates/meneau/tests/extensions/mod.rs). Low-level controls may still implement `UiElement` for layout and drawing. Wrap the leaf in a `div()` for focus, capture and bubble callbacks as in the [external consumer test](../crates/meneau/tests/custom_element.rs). `AnyElement` phase methods and hit-node registration are crate-private.
