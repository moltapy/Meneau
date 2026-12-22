# Migration Guide: 0.1 → 0.2

> Historical guide for the 0.2 source tree. These examples use APIs removed from the 0.3.0 candidate. Follow the [0.3 migration guide](migration-0.3.md) for this checkout.

Meneau `0.2.0` introduces the unified `Application` host, the reactive
`Entity<T>` + `Signal<T>` runtime, typed coordinates (`Pixels` / `DevicePixels`),
in-scene text runs, and streamlined feature defaults.

## 1. Application Entry Point

**Before (`0.1`)**: Applications implemented `meneau::window::WindowView` or
drove `meneau::ui::App` + `View` manually.

**After (`0.2`)**: Start desktop applications with `Application::new().run(...)`
(or `run_multi` for multi-window apps), creating a root `Entity<V>` implementing
`RenderView`:

```rust
use meneau::prelude::*;

struct MyApp;

impl RenderView for MyApp {
    fn render(&mut self, _window: &mut WindowContext, _cx: &mut EntityContext<'_, Self>) -> AnyElement {
        div().p(16.0).child(text("Hello 0.2")).into_any_element()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .title("My App")
        .size(800, 600)
        .run(|_, app| app.new_entity(|_| MyApp))
}
```

## 2. Prelude & Namespace Changes

- `Entity`, `WeakEntity`, `Popover`, `Tooltip`, and `SelectOption` in
  `meneau::prelude::*` now resolve directly to `meneau::runtime::*` (no
  `Runtime*` prefix).
- Legacy `App`, `View`, and `ViewContext` are marked `#[deprecated]` and removed
  from `meneau`'s root and prelude. They remain reachable under `meneau::ui::*`
  for incremental migration and are **scheduled for removal in `0.3.0`**.
- Low-level core types (`Element`, `LayoutEngine`, `EntityStore`, `layout`,
  `paint`) remain available under `meneau::core::*`.

## 3. Feature Flag Defaults

| Crate | `0.2.0` Default Features | Opt-in Features |
| --- | --- | --- |
| `meneau` | `theme-config`, `ui-editing`, `render`, `window` | `software`, `ui-testing` |
| `meneau-ui` | *(none)* | `editing`, `testing` |
| `meneau-text` | *(none)* | `editing` |
| `meneau-render` | `gpu` | `software` |
| `meneau-theme` | `config` | *(none)* |

Action items:
- For the 0.3.0 candidate, enable `ui-testing` for headless `TestSession`.
  It works with default features disabled, without `window`.
- For headless CPU-only snapshots, disable default features and enable
  `software`:
  ```toml
  meneau = { path = "../Meneau/crates/meneau", default-features = false, features = ["software"] }
  ```

## 4. Window Layer Boundaries

- `Application` and `WindowHost` now live in the `meneau` facade crate rather
  than `meneau-window`.
- `meneau-window` no longer depends on `meneau-ui` or `meneau-theme`, while
  retaining `meneau-render` (`wgpu`) to guarantee synchronous Windows DWM resize.

## 5. Coordinate Spaces & Text

- Use `Pixels` and `DevicePixels` at conversion boundaries. Geometry and several builders still accept raw floats.
- Text in the runtime layer is now a first-class `TextElement` (`text(...)`)
  participating in layout, `z_index`, rounded clips, opacity, and hit testing.
- For editor-grade multi-line text inputs with external buffer ownership and
  revision checking, use `ControlledTextArea` + `TextEditIntent`.

## 6. Runtime updates

`Memo::signal()` returns `ReadSignal<T>`. Pass the memo or its read handle to a binding and write only to its inputs. Direct cached paint slots (`bg`, `border_color`, `opacity`) can bypass the parent. Text content and dimensions trigger rebuild and layout. Keep task handles in named state because `set_global` replaces the previous value of that type in this app.
