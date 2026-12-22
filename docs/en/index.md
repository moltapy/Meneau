# Documentation

Build native desktop apps, multi-pane workspaces, custom graphics/canvas surfaces, and document tools with Rust and Meneau 0.3.0. Start with one window and a button, then compose isolated panes, custom viewports, or shared external documents and measure what each update costs. This guide targets the unreleased checkout.

<!-- anchor: first-frame -->
## From a model to a frame

A model owns data. A read-only view describes the current tree. An action updates the model and tells the runtime which readers need fresh output. Try the smallest part first. With `default-features = false` the facade already has `AppContext` and `Signal`. This program needs neither a display nor a GPU.

<!-- example: home-signal; profile: minimal -->
```rust
use meneau::prelude::{AppContext, Signal};

fn main() {
    let mut app = AppContext::new();
    let open_tabs: Signal<u32> = app.signal(1);
    assert!(open_tabs.set(2, &mut app));
    assert!(!open_tabs.set(2, &mut app));
    assert_eq!(open_tabs.get(&app), Some(2));
}
```

An unchanged tab count yields `false`. A renamed tab can still change the UI. Track the titles separately or notify the entity that owns them. Follow [Getting Started](guide/getting-started.md) for a native window and [Transactions](guide/reactivity.md) for your first click.

<!-- anchor: paths -->
## Choose a path

- Building an app? Read [Why Meneau](guide/why-meneau.md), compose [views](guide/views.md) and connect [commands](guide/input.md).
- Designing a workspace? Start with [controls](components/basic.md), [containers](components/containers.md) and the [IDE recipe](cookbook/ide-layout.md).
- Integrating an existing editor? Trace [controlled edits](advanced/controlled-document.md), then try [custom drawing](advanced/extensions.md).
- Hunting a regression? Reproduce it [headlessly](advanced/testing.md) and compare [frame reports](cookbook/paint-only.md).
- Looking up an import? Use the [crate map](api/crates.md), [prelude](api/prelude.md) or [Rust API](api/rustdoc.md).

> [!TIP]
> Press Ctrl+K or Cmd+K in the static site and search for `TextSnapshot`. Each example declares its imports. Check the feature notes before copying it into a minimal build.
