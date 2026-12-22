# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.3.0] - 2026-12-23

- Use read-only `View` roots and explicit update transactions (`ui.action`). Removed the legacy host, executor, and v1 widget families.
- Added scoped tasks, bounded wake delivery, and virtual clocks.
- Added three-tier custom graphics and viewport extensions (`canvas`, `observe_bounds` / `layout_anchor`, and stateful `Surface`).
- Added application-owned text projections (`TextSnapshot`) and revision-checked edit tickets (`EditRequest` / `EditOutcome`) verified at 100,000 lines across split views.
- Added headless verification (`TestSession`, self-contained HTML diff reports), opt-in semantic automation (`automation`), and declarative asset reload (`asset-reload`) with rollback on invalid input.
- Added tracked `Signal` and `Memo` dependencies, fragmented `Scene` patches, public `FrameReport` counters, and an opt-in 30-frame F12 incremental inspector (verified at 10,000 nodes).
- Completed Gates A–G (`GO`) with physical hardware verification on Tier 1 targets (Windows x64 DX12 RTX 5080 and macOS arm64 Apple M1 Metal 4), CI cross-checks for Windows/Linux ARM64, and Tier 2 CI-verified / experimental status for Linux X11 and Linux Wayland. See the [gate register](docs/verification/0.3.0-gate-signoff.md) and [platform matrix](docs/verification/0.3.0-matrix.md).

See [migration notes](docs/migration-0.3.md).

## [0.2.0] - 2026-12-20

### Migration

- Start desktop apps with `Application::run` or `run_multi`. Create an
  `Entity<V>` in the shared `AppContext` and implement `RenderView`. See
  [hello](crates/meneau/examples/hello.rs) and [background updates](crates/meneau/examples/background_updates.rs).
- Import `Entity`, `WeakEntity`, `Popover`, `Tooltip` and `SelectOption` directly
  from the prelude. The runtime prefixes are removed. Use explicit `core` and
  `ui` paths for the low-level types. The v1 `App`, `View` and `ViewContext`
  are deprecated and removed from the facade root and prelude.
- Desktop defaults are `theme-config`, `ui-editing`, `render` and `window`.
  Enable `ui-testing` for tests. For CPU-only snapshots turn off defaults
  and enable `software`. UI and text have empty defaults. The renderer
  defaults to GPU only. Workspace tests still exercise both backends.
- Consumers can use the facade alone. Window hosting moved into `meneau`.
  The native window crate retains wgpu and the renderer for synchronous
  Windows resize. It has no UI or theme dependency.

### Added

- Scoped foreground execution, virtual clocks, application wake handles,
  deferred close tickets, tray leases, device recovery events and frame observers.
- Application-scoped entity identity, signal bindings, pointer capture leases,
  modal focus, input batches and incremental accessibility updates.
- Typed coordinate spaces, shared text layout handles, rich text decoration
  and revision-checked editing intents for `ControlledTextArea`.
- Capability-aware dialogs, clipboard and reveal results, including a Linux
  portal backend and explicit cancellation and unavailability.
- Isolated blend groups, retained damage and generation-aware device recovery.
  Headless window lifecycle tests can reuse a `TestSession`.

- **Layout.** A Taffy-backed engine with flexbox and grid, absolute
  positioning, sibling z-order, percentage lengths, intrinsic leaf
  measurement, and a retained mode that reconciles keyed subtrees instead of
  rebuilding them.
- **Element tree.** Stable element keys, text nodes, per-axis scale, exact
  quarter-turn rotation, stacking contexts, opacity groups, and conservative
  damage derived from scene diffs.
- **Rendering.** A layered scene and display list, a GPU backend and a CPU
  rasterizer for deterministic snapshots, gradients, images, drop shadows,
  inline borders, and a glyph atlas that reuses its free holes.
- **Windowing.** A multi-window event loop, custom chrome with native drag,
  Windows Snap Layouts, sRGB surfaces with linear color blending, Chrome Trace
  frame timelines, and an F12 layout inspector.
- **Input.** Pointer identity with pressure and pen tilt, multi-touch through
  pointer events, eased wheel scrolling, and an application drag-and-drop
  controller.
- **Text.** Shaping, a single-line wrapping engine, conservative text and
  line diffs, a bounded shaping cache, IME input, clipboard access, and a
  bounded undo history.
- **Widgets.** Button, Checkbox, ListRow, TextField, TextArea, Select,
  SpinBox, Slider, Switch, Radio, Progress, DataGrid, Menu, MenuBar, Tree,
  TabBar, ScrollView, Splitter, Tooltip, Toast, command palette, dialog and
  overlay, and a modal layer that makes its background inert.
- **Accessibility.** A 40-role semantic tree with incremental updates, stable
  focus handles, roving focus, a focus router, live-region urgency, and a
  Windows UI Automation adapter.
- **Keyboard.** Context-aware keymap layers, chords, `when` conditions,
  TOML keymaps with unbinding, and menu typeahead.
- **Theme.** Semantic themes with WCAG contrast checks, system following,
  vision simulation, and TOML configuration.
- **Motion.** Deterministic transitions, springs, and unit-aware length
  interpolation.
- **Platform services.** Lifecycle and frame commands, frame statistics as
  JSON, a frame gate that fails when a budget is missed, and `tracing` spans
  for the render and window frames.
- **Internationalization.** The `meneau-i18n` crate with locale tags, a
  fallback chain, a message catalog with placeholders, partial CLDR integer cardinal rules, and
  `TextDirection` for right-to-left runs.
- **Tooling.** An opt-in headless `TestApp`, `insta` snapshots, `criterion`
  benchmarks, and a frame gate that reports its statistics as JSON.

### Changed

- Every traversal that walks the element tree and the layout tree together
  now goes through one view, so paint, hit testing, focus, accessibility, and
  text runs agree on which children exist.
- Public enums are `#[non_exhaustive]`. `SceneCommand`, `Gradient`,
  `BlendMode`, and `GlyphContent` stay exhaustive on purpose: a consumer that
  does not understand every variant would draw the wrong frame.
- Every crate declares its optional parts as features, so
  `meneau-render` can build without `wgpu`.
- Low-level widgets share one rendering contract, `Render`, and `Rendered` binds
  a widget to the application state it draws.
- Theme patches can be applied with a contrast check; a patch that breaks the
  floor is rejected instead of applied.
- All windows of an application share one graphics device.
- `Config::from_toml` rejects an unknown top-level table instead of loading
  the default silently.
- A dropped `Task` cancels the work behind it, and `TaskError::Shutdown`
  tells a shutdown apart from a cancellation.
- `App::context` borrows the app; `App::context_and_view` returns the context
  and the view together for a method that needs both.

### Fixed

- A spacer with children no longer overflows the paint stack.
- The clip stack stays balanced when a clip is empty.
- The compositor is notified before a frame is presented, so Wayland keeps
  delivering frame callbacks.
- Every platform has a clipboard.
- A hidden subtree leaves the accessibility tree **and** the keyboard focus
  tree, so the keyboard cannot reach what assistive technology cannot
  announce.
- The CPU glyph cache is bounded, and the sRGB contract of both render backends
  is stated precisely.
- A scene text run keeps its per-axis scale, mirror, and quarter-turn rotation
  in the rectangle it is painted and damaged in, and a frame whose text changed
  is no longer skipped.
- A hit region with an empty rectangle is transparent like the painting it
  mirrors.
- The renderer paints nested rounded clips and per-corner primitives on both
  backends, keeps images in scene order when they coalesce, and rejects a size
  the device cannot allocate.
- A scroll delta is converted to logical pixels once, and a custom resize drag
  takes its bounds from the window options.
- A wrapped leaf is measured at the width layout gives it, deferred overlays
  drain until they settle, and a click resolves to the element that was pressed.
- Font size and line height are capped at 1024 px, a theme patch that breaks a
  mode the configuration can produce is rejected, and a locale-less lookup falls
  back only when exactly one catalog is registered.

### Performance

- Only the damaged region of an opacity group is repainted.
- Redraws are paced to the display refresh rate, and frames with no damage are
  not presented.
- Clipped primitives are culled and damage bounds are honored.
- Repeated shaping is served from a bounded cache, and one entry is evicted
  instead of flushing it.
- Only changed instance spans are uploaded.
- The undo history trims in constant time, and a frame borrows the layout tree
  instead of cloning it.
