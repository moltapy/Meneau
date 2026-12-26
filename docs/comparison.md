# Choosing a desktop UI stack

> This document describes 0.3.1. For 0.4.0 see the [developer guide](https://moltapy.github.io/Meneau/en-index.html) and [migration notes](implementation/0.4.0-migration.en.md).

Meneau is an independently developed Rust UI framework inspired by GPUI, MyGo and modern reactive UI systems. Compare the actual paths your application needs. Desktop support can vary by target, feature and upstream revision.

| Question | Meneau 0.3.1 | Where to check |
| --- | --- | --- |
| What owns a view? | A runtime `Entity<T>` lives in one `AppContext`. A weak back edge avoids an ownership cycle. | [Store](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/store.rs) |
| Can a change skip the parent? | A direct or derived binding to a cached `Div` paint slot for `bg`, `border_color` or `opacity` can. Text content, width, height and tracked render reads rebuild. | [Frame and dispatch tests](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element.rs) |
| Can I test without a window or adapter? | Use `meneau-render` with defaults off and `software` enabled. The separate GPU tests compare specific CPU reference frames within 1 LSB per RGB channel. | [CPU example](../crates/meneau-render/examples/render_cpu.rs) and [golden tests](../crates/meneau-render/src/golden_tests.rs) |
| Which features add GPU dependencies? | `window` enables `render`. The facade can also be built with neither. | [Facade manifest](../crates/meneau/Cargo.toml) |
| How far can I extend the UI? | Use `canvas` for drawing, `observe_bounds` for geometry and `Surface` for resource preparation, input and semantics. | [Consumer test](../crates/meneau/tests/extensions/mod.rs) |
| Who owns edits? | The application owns history, revisions and line endings. The runtime projects visible text for each view. | [Dual-view document](../crates/meneau/examples/controlled_document.rs) |
| Can I explain a slow update? | F12 with `devtools` exposes the last 30 frames, damage, slots and fallback reasons. | [Inspector](../crates/meneau/examples/incremental_inspector.rs) |
| Can I drive the same UI from another process? | Enable `automation` and bind a private local transport. Use stable semantic keys for input and assertions. | [Transport tests](../crates/meneau/tests/automation_transport.rs) |

An application's fonts, IME, screen reader and GPU driver can change observed
behavior. Check the [platform matrix](verification/0.3.1-matrix.md) before
choosing a target. Local Criterion benchmarks (`cargo bench -p meneau-core --bench layout`)
measure Meneau revisions under recorded conditions and provide no speed
ranking against other frameworks.

## Shared ideas and other implementations

[GPUI](https://github.com/zed-industries/gpui/blob/a923622dad256b17ee2b95f64d7d847f510754cd/crates/gpui/Cargo.toml) also uses entity handles, scoped contexts and phased elements. Its platform and rendering layers are separate crates. The [Linux manifest](https://github.com/zed-industries/gpui/blob/a923622dad256b17ee2b95f64d7d847f510754cd/crates/gpui_platform_linux/Cargo.toml) uses `gpui_renderer_wgpu` for X11 and Wayland. Earlier workspace references use the name `gpui_wgpu`.

[MyGo](https://github.com/egoist/mygo/blob/79bd11635b9cd8d2ffec83ed9febcdec05d57315/README.md) offers Go views with signals and memos, [CPU rendering and Vulkan on Linux](https://github.com/egoist/mygo/blob/79bd11635b9cd8d2ffec83ed9febcdec05d57315/docs/ui/rendering.md), Grid layout and native screen reader support. For a Rust application, check how existing models will integrate with the chosen language and event loop.

Evaluate [Iced](https://iced.rs), [egui](https://github.com/emilk/egui) and [Slint](https://slint.dev) separately. Try the same editing, keyboard navigation, scale and deployment workflow in each. See [platform verification](verification.md) for the limits of the evidence here.
