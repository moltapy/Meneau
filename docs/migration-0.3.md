# Moving to the 0.3 API

Use a local path to this checkout. Version 0.3.0 is an unreleased candidate. [Getting started](getting-started.md) has complete
window, counter, task and headless examples.

## Removed entry points

| Previous API | Current replacement |
| --- | --- |
| `ui::App`, `ui::View`, `ViewContext`, `RenderView`, `Application::run` | `Application::run_view` with the runtime `View` and `Ui` |
| `run_multi`, mutable root construction | `run_multi_view` and `AnyView::from_view` |
| `Executor`, `ExecutorHandle`, `TaskHandle`, `TaskCanceller`, `JoinAll` | Scoped tasks, owned handles and cooperative cancellation |
| `TestApp`, `TestView` | `TestSession` with `ui-testing`, including headless builds |
| `TextEditIntent` as the application boundary | `TextSnapshot` and ticketed `EditRequest` / `EditOutcome` |
| `ui_button`, `ui_checkbox`, `ui_list_row`, `ui_tab` | `button`, `checkbox`, `list_row`, `tab` in `meneau::prelude` |
| `meneau::TestSession`, root `testing` / `automation` re-exports | `meneau::testing::TestSession`, `meneau::testing::*`, `meneau::automation::*` |
| Struct literal `Config { ... }` / `TestOptions { ... }` | `#[non_exhaustive]` builders: `Config::new()...`, `TestOptions::new()...` |
| Duplicate widgets and glob prelude exports | Canonical runtime types and explicit facade exports |

## Move one view at a time

1. Keep the model in `Entity<V>` and move initialization to the host builder.
2. Implement `fn view(&self, ui: &Ui<Self>) -> Node` on `View`. End the
   builder with `.into_node()`. Read window size from `ui.viewport()` and
   the theme from `ui.theme()`. Compose children with `ui.child(&entity)`.
3. Replace reads through a mutable entity context with `ui.get(&signal)`,
   `ui.memo(&memo)`, `ui.read_signal(&read_signal)` or `ui.read(&entity)`.
   A borrowed model can be unavailable during a lease or across applications.
   Handle `None`. Dependencies disappear when the next build stops reading them.
4. Bind `.on_activate(ui.action(|model, tx| { ... }))` or use
   `ui.action_with` for a typed input. Mutate the live model and call
   `tx.notify()` for structural changes. `tx.set` reports whether a Signal
   changed. Avoid capturing the build-time `Ui` or a strong handle to the owner.
   Re-entering the same entity through `tx.update` returns an error. A panic
   releases the lease but cannot undo arbitrary model mutations.
5. Mount the new root with `Application::run_view`, `run_multi_view`,
   `TestSession::open_view` or `AnyView::from_view`. Convert every root before upgrading.

## Audit imports

Both the facade root and `meneau::prelude::*` resolve the following names
to `meneau::runtime`.

| Names | Migration |
| --- | --- |
| `Entity`, `WeakEntity` | Single canonical runtime handle in `meneau::runtime` and `meneau::prelude`. |
| `Task` | Keep the scoped `Task<T>` alive. Await it for `Result<T, TaskError>`. |
| `button`, `checkbox`, `list_row`, `tab` | Renamed from `ui_button`, `ui_checkbox`, `ui_list_row`, `ui_tab`. |
| `Dock`, `Markdown`, `Menu`, `RichText`, `ScrollView`, `Select`, `Splitter`, `TabBar`, `Popover`, `Tooltip`, `SelectOption` | Use the runtime models and builders. |
| `TextArea`, `TextField` | Enable `ui-editing`. |

Use `AppContext::spawn_local`, `spawn_background` and `interval` or their
transaction equivalents. A transaction binds work to the current mount.
`Application` requires `window`. `meneau::testing::TestSession` requires `ui-testing`,
and automation APIs live under `meneau::automation::*`. Construct `Config` and
`TestOptions` through `Config::new()` and `TestOptions::new()` builders.

## Choose a custom element

- Use `canvas(size, draw)` for a fixed-size glyph or chart. `CanvasInfo`
  supplies logical bounds, clip and scale factors. Keep drawing in logical
  units. The renderer applies DPI.
- Use `observe_bounds(key, child, action)` for a measured row or
  `layout_anchor(key, action)` for a zero-size marker. Choose stable keys
  across list reordering. Compare application state before notifying.
  Observations run at the end of successful frames.
- Use `surface(key, description)` for a stateful renderer. Cache CPU resources
  in `Surface::State`, prepare hit regions and semantic information in
  `prepare`, then draw using `Painter`. On pointer down, capture with the
  region key and retain the returned lease for release. Route text and IME
  through the focused region. During input, handle errors from focus, capture,
  propagation and default-action controls. A failed prepare or draw leaves
  that surface blank and discards its new registrations.

The [extension fixtures](../crates/meneau/tests/extensions/mod.rs) exercise these
patterns. They use mock data and keep application policy outside Meneau.
The [responsive example](../crates/meneau/examples/readonly_preview.rs)
demonstrates viewport changes. The downstream application remains pinned during this cutover.

## Controlled editing and verification

Implement `TextSnapshot` over application-owned lines. Supply a unique `ViewKey`
per projection. On `TextAreaEvent::EditRequested`, validate the pending
document, view, revision and raw UTF-8 range at commit time. Reject invalid
CRLF boundaries, resolve the matching ticket and publish the new snapshot.
Run `cargo run -p meneau --example controlled_document -- --verify-json`.

Use `Delivery::Critical` for ordered results. Handle `PostError::Full` at
the sender. Use `Delivery::Latest(WakeKey(id))` for replaceable status.
A dropped task stops polling. Blocking work checks `CancellationToken`.

Enable `devtools` and press F12 to inspect recent frames. Enable `automation`
only for applications that explicitly bind a local channel. Enable
`asset-reload` for declarative changes, retaining the last valid asset.
