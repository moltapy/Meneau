# Meneau Architecture & API Layers

> This document describes 0.3.1. For 0.4.0 see the [developer guide](https://moltapy.github.io/Meneau/en-index.html) and [migration notes](implementation/0.4.0-migration.en.md).

Meneau 0.3.1 groups its nine crates into five layers. Each arrow below points to a production dependency. L4 is the facade. L3 separates UI from native windows. L2 contains rendering, text, theme and localization. L1 is the core and L0 is configuration. `meneau-window` always brings in the GPU backend. Use `meneau-render` with defaults off and `software` enabled for CPU-only work.

## Workspace Crate Layering

```mermaid
flowchart TD
    meneau["meneau (Facade · Prelude · Application · WindowHost)"]
    ui["meneau-ui (Reactive Runtime · Widgets · Keymaps · Commands · Scoped Tasks)"]
    window["meneau-window (winit Loop · wgpu Surface · AccessKit · Clipboard · Dialogs)"]
    render["meneau-render (wgpu GPU Renderer · Deterministic CPU Renderer)"]
    theme["meneau-theme (Semantic Tokens · WCAG Checks · ColorVision · TOML)"]
    text["meneau-text (cosmic-text Shaping · WrapEngine · Swash Rasterizer)"]
    i18n["meneau-i18n (Locales · Fallback Chains · Catalogs · Partial integer plurals)"]
    core["meneau-core (Geometry · Taffy Layout · Scene · A11yTree)"]
    config["meneau-config (Shared Defaults · Paths · TOML Validation)"]

    meneau --> ui
    meneau -. optional .-> window
    meneau -. optional .-> render
    meneau --> theme
    meneau --> text
    meneau --> i18n
    meneau --> core
    meneau --> config

    window --> render
    window --> text
    window --> i18n
    window --> core

    render --> text
    render --> core

    ui --> theme
    ui --> text
    ui --> core

    text --> config
    text --> core
    theme --> core
    i18n --> core
```

### Strict Dependency & Safety Boundaries

- **Zero `unsafe` outside `meneau-window`**: Every other crate (`meneau`,
  `meneau-core`, `meneau-ui`, `meneau-render`, `meneau-text`, `meneau-theme`,
  `meneau-i18n`, `meneau-config`) enforces `#![forbid(unsafe_code)]`.
- **Window layer is UI/theme-agnostic**: `meneau-window` has no dependency on
  `meneau-ui` or `meneau-theme`. It retains `meneau-render` (`wgpu`) so
  Windows DWM `DxgiFromVisual` synchronized resize stays frame-accurate.
- **UI isolation**. `meneau-ui` excludes `wgpu`, `winit`, `meneau-window` and `meneau-render` even for development. `meneau-core` uses only `taffy`, `thiserror` and `tracing` as external production dependencies. [Layer checks](../scripts/layer_guard.py) inspect declarations and the resolved graph.

## Application entry point

Import `meneau::prelude::*`. Start an application with `Application::run_view`,
or `run_multi_view` for a separate root per window. Each root is an `Entity<V>`
owned by one `AppContext`. Keep strong references to children and use
`WeakEntity` for back edges. `AppContext::set_global` replaces the previous
value of that type in this application.

For a headless test, turn off facade defaults and enable `ui-testing`.
`TestSession::open_view` mounts the same read-only view. For a standalone
layout or drawing pipeline, use `meneau::core` and enable the appropriate
renderer. Qualify low-level types explicitly. The facade prelude exposes
one runtime definition for each shared name.

## Read-only views and extensions

`Application::run_view` and `AnyView::from_view` build a `Node` from
`View::view(&self, ui)`. `ui.read` borrows an entity. `ui.get`, `ui.read_signal`
and `ui.memo` read reactive values. Each build replaces the mount's read set.
Bind mutation to `ui.action` or `ui.action_with`. The transaction checks the
weak target and mount and batches notifications. The [counter](getting-started.md) shows a structural update.

| Need | API | Frame contract |
| --- | --- | --- |
| Stateless drawing | `canvas` | `Painter` uses logical coordinates and a bounded clip. |
| Geometry | `observe_bounds`, `layout_anchor` | Only changed observations are delivered after a successful frame. Writes affect the next frame. |
| Interactive resources | `Surface` | Prepaint runs prepare and records draw commands locally. Success publishes the regions. Paint commits the commands. |

See the [migration guide](migration-0.3.md) for event routing and feature gates.

## What changes in a frame

The dependency graph distinguishes structural reads, layout, paint, semantics and
derived values. A read with `ui.get` tracks the view. To update just a cached
paint slot, bind a `Signal` or `Memo` directly to `bg`, `border_color` or
`opacity`. A memo replaces its read set when its branch changes. An unchanged
result stops propagation. Each window consumes its own pending changes.

The committed `Scene` shares immutable fragments. A `ScenePatch` validates
the base revision and each `PaintSlotId` (namespace, index, generation)
before replacing affected paths. Use `iter_commands()` to avoid materializing
a contiguous copy. On supported paint-only updates after mount, `FrameReport`
should show zero rebuilt views, layout passes, laid-out nodes, full scene clones
and copied scene bytes. Equal outputs also leave the slot count and damage at
zero. A text, dimension or structure change can require a full pass. Inspect
`fallback` for the reason. [Incremental frame tests](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/tests/incremental_frame.rs)
cover the contract.

## Document ownership, tasks and verification

- The application owns storage, line endings, undo history and revision checks.
  A `TextSnapshot` supplies bounded line ranges. Each projection has a `ViewKey`.
  Recheck the document, view, expected revision, permissions and UTF-8/CRLF
  boundaries before resolving an `EditRequest` with an `EditOutcome`.
  Publish matching snapshots to every view. IME preedit stays local.
- Keep each `Task<T>` in named state. Dropping the handle requests cancellation.
  Blocking work cooperates via `CancellationToken`. The UI checks scope liveness
  before delivery. `AppWakeHandle` queues up to 1,024 critical results in order
  and coalesces up to 256 latest values by scope and key. Handle rejected posts.
- `TestSession` uses virtual time and CPU rendering. Fix fonts, viewport and DPI
  when comparing screenshots. On failure, inspect the self-contained HTML
  report for pixels, scene commands, semantic changes and `FrameReport`.
- With `devtools`, F12 opens a separate overlay with per-window damage, signal
  and memo paths, fallback reasons and a 30-frame history. Compare two retained
  frames without changing business state.
- `automation` is off by default. Explicit binding selects private stdio or
  token-authenticated loopback for JSON-RPC. Semantic actions go through the
  normal input path. `asset-reload` validates theme, keymap, catalog and custom
  GPU shader changes before installation. Errors preserve the previous valid
  asset and application state. See [ADR 17](adr/0017-verification-automation-and-asset-reload.md).

## Three-Phase `UiElement` Pipeline

Every runtime element participates in a deterministic three-phase frame cycle:

1. **`request_layout`**: Builds or updates Taffy constraints and measures
   intrinsic text and leaves in logical coordinates. `Pixels` and `DevicePixels` mark conversion boundaries. `Rect` and some builders still accept raw floats.
2. **`prepaint`**: Receives resolved layout bounds, registers hit regions,
   focus targets, accessibility nodes, and text layout handles.
3. **`paint`**: Emits backend-agnostic `SceneCommand` primitives (fills,
   gradients, decoded RGBA images, drop shadows, borders, rounded clips,
   opacity/blend groups, and text) into `Scene`.

In the runtime layer, `TextElement` participates in `z_index`, rounded clips,
opacity, and hit testing. `Scene::push_text` stores a `SceneTextRun`, appends
`SceneCommand::Text { text: id }` in painter's order and returns the scene's
`TextId`. Use the owning scene to resolve one ID or inspect all runs.

```rust
pub fn push_text(&mut self, run: SceneTextRun) -> TextId;
pub fn text(&self, id: TextId) -> Option<&SceneTextRun>;
pub fn texts(&self) -> &[SceneTextRun];
```

### Integration limits

- External `UiElement` implementations can measure and paint. `AnyElement` lifecycle forwarding and hit-node registration are crate-private. Compose `Div` for input and focus. See [the external test](../crates/meneau/tests/custom_element.rs).
- `meneau-i18n` approximates selected CLDR integer cardinal families using the primary language. Regions share rules, decimals are outside scope and unknown languages use `Other`. Core layout supports RTL. Some runtime text and editor paths still default to LTR. Check mixed-script layout, hit testing and IME manually.
- Windows and macOS `RevealOutcome::Requested` means the request was dispatched. Linux opens the parent directory. `DialogOutcome::Selected` contains a selection. Native `rfd` maps an empty result to `Cancelled` even if the backend silently failed. Explicit preflight errors remain `Err`. Tray startup failure logs a warning and leaves the host without a lease.

## Rendering Contract

Meneau enforces one explicit color and compositing rule across both `GpuRenderer`
(`wgpu`) and `CpuRenderer` (software):

- **Straight alpha at the API boundary**: `Color`, `ImageData`, color glyph
  bitmaps, and every `SceneCommand` carry straight-alpha sRGB values.
- **Premultiplied alpha inside renderers**: Both backends convert to
  premultiplied alpha before blending so translucent overlaps and color emojis
  composite accurately.
- **Target-matched blending space**: sRGB render targets composite in linear
  light; non-sRGB targets composite in encoded space (`CpuRenderer::with_linear_colors`
  matches sRGB GPU targets).
- **Isolated blend groups**: `Multiply`, `Darken`, and `Lighten` isolate source
  alpha before compositing against the backdrop; `Normal`, `Screen`, and
  `PlusLighter` use fixed-function GPU blending.
- **Executable parity**: Only the [golden tests](../crates/meneau-render/src/golden_tests.rs) compare selected encoded RGB scenes directly
  against committed CPU reference PPM frames within 1 LSB across 100%, 125%,
  150%, and 200% DPI in dark and light themes. Other scenes, font stacks and render targets can differ. [Incremental and full GPU repaints](../crates/meneau-render/tests/incremental_damage.rs) require zero pixel or channel error.

## Error & Safety Contracts

Every crate defines a `thiserror`-backed, `#[non_exhaustive]` error enum with
proper `Error::source()` chaining (`WindowError` → `RenderError` → `TextError`).
Workspace guard tests enforce:

- `panicking_calls.rs` rejects explicit `.unwrap()`/`panic!()` in non-test library code and unlisted `assert!` calls, and tracks documented exceptions. It excludes benches and examples and cannot prove panic freedom.
- Complete `std::error::Error` + `source()` compliance (`error_types.rs`)
- `#[non_exhaustive]` on all public enums across the workspace (`public_enums.rs`)
- `#[must_use]` on public builders and trees (`builder_types.rs`)
- `// SAFETY:` comments on every `unsafe` block in `meneau-window`
  (`safety_notes.rs`)
- Miri verification of `meneau-core` and `meneau-ui` runtime tests in CI.

## Testing, Snapshots & Diagnostics

- **Unit & integration suite**: `cargo test --locked --workspace --lib --tests`
- **Visual & semantic snapshots (`insta`)**: Shaped text clusters, AccessKit
  semantic trees, widget display lists, and CPU/GPU PPM golden frames.
- **Benchmarks (`criterion`)**: 10,000-row layout benchmark in
  `crates/meneau-core/benches/layout.rs`.
- **Diagnostics** include JSON frame statistics, Chrome Trace export
  (`ChromeTrace`), and the opt-in F12 inspector. The `tracing` spans
  include `meneau.render`, `meneau.render.draw`, `meneau.window.frame`, and
  `meneau.blit`. Filter events by target `meneau::atlas` to see `atlas_grow`,
  `atlas_reset`, `atlas_full`, `evicted_cold_shelf`, and `evicted_cold_glyph`.
