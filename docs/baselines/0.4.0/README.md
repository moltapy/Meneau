# Development baseline

Run `python scripts/build_budget.py --baseline docs/baselines/0.4.0/build-budget.json`
with Python 3.11+ and psutil. The script copies workspace sources into an isolated
directory. Debug and Release start with empty profile directories and a warm Cargo
registry. Check runs after both builds. Incremental time includes relinking after
one change to the Workbench title. RSS is the sampled sum across Cargo and its
children every 50 ms. Shared pages may be counted more than once.

The first Windows sample used the two winit shells before content migration.
Both were 494080 bytes. Compare runs on the same runner and toolchain before
setting thresholds. The RFC specifies metrics but no compile-time ceilings.

## Transition

The old UI crate implementation was removed in Phase 4. Its published README
and licenses remain for the historical portal. See the tagged release for the
original sources.
Only explicitly registered facade tests and desktop examples build on this branch.
The renderer tests construct scenes directly. Public guide programs compile
against the archived source at the commit pinned in `scripts/public_release.json`.
Release authority stays with the separate verification register.

## Phase 3

The [prototype report](phase-3.md) records the twelve development probes,
the two-window cadence result and a comparison against the initial shells.
The strict cadence check remains open. The [development exception](../../rfc/0.4.0/README.md) permits work on Phase 4 when checks 1–11 pass with complete cadence samples.

## Phase 4 development measurements

The [three local runs and controls build](phase-4-development.json) are development
evidence only. All three runs passed checks 1–11, including zero steady-state
projection. Check 12 failed each time. Both windows reported 60 Hz on an RTX 5080
using DX12. Each window contributed 240 frame intervals per run.

| Revision | First window P99 | Second window P99 |
| --- | ---: | ---: |
| `c0c5f08` | 17.285 ms | 17.373 ms |
| `9ab98fc` | 17.877 ms | 17.952 ms |
| `19f492d` | 33.164 ms | 33.282 ms |

The last medians were 16.515 ms and 16.555 ms. The tail varied between roughly
one and two 60 Hz refresh periods. These intervals include presentation waits.
They do not isolate CPU or GPU execution. No designated 120 Hz run was available.
Release remains NO-GO until both windows meet 8.33 ms on the reference setup
and separate release verification is complete.

The controls build before the optional inspector used Rust 1.99.0 on Windows.
The incremental edit took 4.601 s versus 4.814 s in Phase 3. Workbench increased
from 5,709,312 to 5,801,472 bytes. The minimal executable stayed at 494,080 bytes.
Clean Release took 57.476 s versus 45.401 s. Concurrent local builds during
this measurement limit timing comparisons. The raw delta percentages compare
to the original empty shells.

To reproduce the desktop probes run `python scripts/route_e_acceptance.py --development`.
The development switch only changes the exit criterion. See the
[application guide](../../implementation/0.4.0-authoring.en.md) for the separate
native inspector test and the [Chinese guide](../../implementation/0.4.0-authoring.md)
for the control migration.

## Gallery and workspace probes

[Three repeated runs and build data](phase-4-gallery.json) cover the same application code
at `70dda3a`. Each window recorded 240 intervals per run on the 60 Hz desktop.
Checks 1–11 passed in each run. Both windows had zero steady-state view calls.
The exemption remains limited to development. The strict result is NO-GO.

| Run | Window 1 P50 / P99 (ms) | Window 2 P50 / P99 (ms) |
| --- | ---: | ---: |
| 1 | 16.452 / 18.001 | 16.549 / 17.372 |
| 2 | 16.535 / 17.861 | 16.575 / 17.721 |
| 3 | 16.470 / 31.569 | 16.561 / 31.568 |

The slower tail recurred without a code change. These presentation intervals
cannot establish how much time belongs to the compositor, CPU or GPU. A physical
120 Hz reference run is still required. The separate DX12 red-pixel readback
passed on Windows x64. The [platform matrix](../../verification/0.4.0-matrix.md)
and [release gates](../../verification/0.4.0-gate-signoff.md) still require fresh candidate evidence.

On Windows x64 with Rust 1.99.0 the clean Debug and Release builds took
35.334 s and 47.784 s. The incremental edit took 3.659 s and workspace check took
21.765 s. The minimal and Workbench binaries measured 494,080 and 5,827,072 bytes.
The example setup builds overlapped with dependency resolution in other tests
and encountered package cache locks. Their elapsed times are excluded from the
reported clean and incremental measurements. Treat these as local observations.

The [gallery](../../../crates/meneau/examples/gallery.rs) covers live pointer
and keyboard dispatch plus a deterministic pixel and semantics round trip.
Run `cargo test --locked -p meneau --all-features --example gallery` separately
from the workspace suite. The [development guide](../../implementation/0.4.0-authoring.en.md)
documents the sampled inspector, control boundaries and native limitations.

## Workspace interactions and inspection

[Local observations](phase-4-workspace.json) cover the editor viewport, paged
table, split preview, tab reorder, tree inspection and optional GPU timing.
Each cadence run collected 240 intervals per window with profiling disabled.
Checks 1–11 passed, with zero steady-state view calls in both windows. The
60 Hz desktop remains unqualified for the physical 120 Hz test. Strict status
remains NO-GO and development entry remains conditional.

| Code revision | Window 1 P50 / P99 (ms) | Window 2 P50 / P99 (ms) |
| --- | ---: | ---: |
| `27516e4` | 16.563 / 17.613 | 16.607 / 17.465 |
| `9b58f70` | 16.585 / 17.708 | 16.619 / 17.714 |

A separate profiling smoke test returned viewport timestamps from both
windows before and after simulated device loss. The eight samples measure
only the plugin commands. They exclude presentation waits and cannot
attribute the tail of the cadence distribution. Reconnecting an independent
tree inspector succeeded on both an idle Workbench and an animating GPU
Studio after startup. Run the [inspector checks](../../implementation/0.4.0-authoring.en.md)
on an interactive desktop.

## Popup and tab interaction checks

[Two development runs](phase-4-interactions.json) passed checks 1–11.
Each window supplied 240 intervals, with zero steady-state view calls.
Both displays reported 60 Hz. The strict result remains NO-GO.

| Code revision | Window 1 P50 / P99 (ms) | Window 2 P50 / P99 (ms) |
| --- | ---: | ---: |
| `2b0c025` | 16.559 / 30.475 | 16.526 / 30.889 |
| `17f254e` | 16.622 / 32.316 | 16.647 / 32.341 |

The last code change only affected Workbench keyboard dispatch. GPU Studio
showed long presentation intervals on both runs. These samples do not isolate
the cause or qualify the requested 120 Hz machine.

Run `cargo test --locked -p meneau --all-features --example gallery --example workbench`
for the separate interaction checks. Five Gallery tests include secondary
pointer input at 2× scale, dismissal, focus restoration and AccessKit routing.
Ten Workbench tests include moving tabs between panels, restoring a collapsed
split, native detach decisions and overlay isolation. The fixed-font preview
uses the same overlay callback as the interactive window.

## Editor views and line commands

[Two runs on `b4bac5c`](phase-4-editor.json) passed checks 1–11 with 240
intervals per window and zero steady-state view calls. Both windows reported
60 Hz on both runs. Check 12 remains open and the release result is NO-GO.

| Run | Window 1 P50 / P99 (ms) | Window 2 P50 / P99 (ms) |
| --- | ---: | ---: |
| 1 | 0.880 / 6.135 | 0.883 / 5.898 |
| 2 | 0.738 / 7.804 | 0.740 / 7.749 |

GPU Studio times successive `presented` callbacks after 30 warm-up frames.
These medians are well below a 60 Hz refresh period. Multiple callbacks can
fit inside one refresh period. Neither run establishes physical scanout timing
or qualifies the requested reference machine. The editor changes do not
explain the difference from the preceding measurements.

Run `cargo test --locked -p meneau-editor -p meneau-widgets --lib` for the
focused checks. They cover directional block selections, save points, budget
rejection, repeated front edits, wrapping in both directions, composition,
pointer mapping and revision-checked syntax spans. A 1 MiB single-line test
limits lexer input to the last 64-byte window when viewing the tail.
