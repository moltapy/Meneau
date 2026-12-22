# Crate Map

For a desktop application, start with the `meneau` facade. The nine crates share version `0.3.0`, Rust 2024 and a minimum Rust version of `1.89`. The local path in [Getting Started](../guide/getting-started.md) lets you use this candidate directly from a checkout.

<!-- anchor: layers -->
## Find the owning crate

Follow the crate names to the public source. Use the middle column to import from an application that depends only on `meneau`.

| Crate | Facade path | When to use it |
| --- | --- | --- |
| [meneau](../../../crates/meneau/src/lib.rs) | `meneau` | Combine views, host integration, configuration and opt-in testing through one dependency. |
| [meneau-ui](../../../crates/meneau-ui/src/lib.rs) | `meneau::ui` | Build widgets and route input. `meneau::runtime` exposes the same reactive runtime as `meneau::ui::runtime`. |
| [meneau-core](../../../crates/meneau-core/src/lib.rs) | `meneau::core` | Inspect geometry, retained layout, accessibility trees, and scene commands before rendering. |
| [meneau-text](../../../crates/meneau-text/src/lib.rs) | `meneau::text` | Measure and shape lines, wrap paragraphs and rasterize glyphs. |
| [meneau-render](../../../crates/meneau-render/src/lib.rs) | `meneau::render` | Rasterize a scene via `render` for GPU or `software` for CPU. |
| [meneau-window](../../../crates/meneau-window/src/lib.rs) | `meneau::window` | Enable `window` for native events, clipboard and presentation. |
| [meneau-theme](../../../crates/meneau-theme/src/lib.rs) | `meneau::theme` | Choose semantic colors. Enable `theme-config` for TOML configuration. |
| [meneau-i18n](../../../crates/meneau-i18n/src/lib.rs) | `meneau::i18n` | Resolve locale tags, translation catalogs, fallbacks and plural forms. |
| [meneau-config](../../../crates/meneau-config/src/lib.rs) | `meneau::TextConfig` | Use selected exports such as font defaults and `meneau::app_data_dir`. The facade also defines its own `Config`. |

<!-- anchor: cpu-frame -->
## Trace a CPU frame

To isolate layout and paint from native events, disable defaults and request `software` alone. This brings in the CPU renderer without a native window. In a sibling application use this dependency.

```toml
[dependencies]
meneau = { path = "../Meneau/crates/meneau", default-features = false, features = ["software"] }
```

Build a 32 by 16 `Scene` directly and rasterize it into an image. The font engine satisfies the renderer’s glyph rasterizer interface even though this scene contains only a solid rectangle.

<!-- example: api-cpu-frame; profile: software -->
```rust
use meneau::{Color, CosmicTextEngine, Rect, Scene, SceneCommand, render::CpuRenderer};

fn main() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 16.0),
        color: Color::WHITE,
        radius: [0.0, 0.0],
    });
    let mut renderer = CpuRenderer::new(32, 16).unwrap();
    let mut fonts = CosmicTextEngine::new();
    let image = renderer.render(&scene, &mut fonts).unwrap();
    assert_eq!(image.pixel(15, 7), Some([255, 255, 255, 255]));
}
```

If the pixel differs, inspect the layout bounds, then the scene commands, then the renderer’s target and blending mode. For a view that needs input and a scheduler, use [headless testing](../advanced/testing.md).

Source · [software.rs](../../../crates/meneau-render/src/software/mod.rs) · [image.rs](../../../crates/meneau-render/tests/image.rs)

<!-- anchor: feature-scope -->
## Check the feature scope

The facade enables `theme-config`, `ui-editing`, `render` and `window` by default. Add `devtools` for the Inspector or `asset-reload` for reload support. Both `ui-testing` and `automation` bring in software rendering. The [manifest](../../../crates/meneau/Cargo.toml) records exactly which flags propagate.

> [!WARNING]
> Feature names belong to a package. For example, `meneau` forwards `ui-editing` to `meneau-ui/editing`. Use the facade flag when declaring a facade dependency. Extra workspace features can hide a missing flag until an independent application builds.
