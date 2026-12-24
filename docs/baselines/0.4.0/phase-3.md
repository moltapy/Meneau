# Phase 3 development measurements

For the later 12/12 result, see the [designated reference measurements](README.md#designated-dual-window-reference).
The original development measurements below are preserved for comparison.

**Historical NO-GO.** The local run of revision `492892a` on 2026-12-24 passed the first
eleven automated probes. Both windows missed the 8.33 ms P99 budget and ran on
60 Hz displays. The 120 Hz reference run remains open. The [development exception](../../rfc/0.4.0/README.md) allows Phase 4 work
while item 12 remains outstanding. All twelve checks and separate release
signoff are still required for publication.

The [test record](phase-3-run.json) and [build measurements](phase-3-budget.json)
cover the [RFC-0406 criteria](../../rfc/0.4.0/06-devtools-testing-and-verification.md).
The [release signoff](../../verification/0.4.0-gate-signoff.md) remains independent.

## Cadence

Windows 11 x64 build 26200, NVIDIA GeForce RTX 5080, DX12 driver 32.0.16.1088.
GPU Studio used two native swapchains with 880 × 510 and 680 × 420 initial
physical client sizes, a rotating mesh and a vector overlay. Each window discarded
30 warm-up frames. The timer measures intervals between host acknowledgements
after queue presentation. Queueing and display synchronization affect these
intervals. Physical scanout timing was unavailable.

| Window | Samples | Display | P50 ms | P95 ms | P99 ms | Max ms | Steady View calls |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 240 | 60 Hz | 1.144 | 16.861 | 32.698 | 49.856 | 0 |
| 2 | 240 | 60 Hz | 1.151 | 16.766 | 32.840 | 49.915 | 0 |

An earlier development run measured 21.464 and 21.355 ms P99 on the same setup.
Both runs exceeded the limit. Neither used a designated reference machine.
A separate 16 × 16 hardware readback returned the expected opaque red center pixel.

## Automated coverage

| # | Probe | Observation |
| --- | --- | --- |
| 1 | Toolbar hover | 600 changes, zero projections and zero layouts. Each change patched two paint slots. |
| 2 | Caret blink | Eight Vello frames after warm-up, zero shaping cache misses and zero layouts. Damage stayed within 2 × 20 logical pixels. |
| 3 | Continuous viewport | Both windows made zero projection calls during sampling. Each plugin prepared once. A second probe coalesced 10,000 additional requests. The 120 Hz cadence remains open under item 12. |
| 4 | Document scrolling | 241 frames sampled near the start, near line 90,000 and at the end. Ten visible rows needed at most eleven reads and eleven shaping calls per frame. Both 4 MiB single-line views made one bounded read on startup. |
| 5 | Region isolation | Two kernel instances each changed one of three explicitly versioned regions 120 times. The two unrelated regions skipped 480 evaluations in total. The editor separately verified cross-window selection and scroll anchors through edits and history operations. |
| 6 | Virtual table | Across 100,000 rows, 40 visible and three prefetched on each side yielded at most 46 live rows plus the root. |
| 7 | Preview lifecycle | 100 independent kernel creation and destruction cycles preserved all main-tree identities and focus. Native Workbench presented both windows. A separate transaction test rejected a failed detach. |
| 8 | Keyed reorder | Focus, capture, semantic identity and mount survived a sibling reorder. Replacement invalidated the old identities. |
| 9 | Last window | Registry tests covered both exit policies. With a real Windows tray icon and zero live windows, an injected activation event reopened the main window. |
| 10 | Presentation retry | A rejected frame and an intervening hover retained the 180 × 44 damage union. Applying only the reported rectangles left zero differing bytes against a full software render. |
| 11 | Shared device | A simulated loss discarded both swapchains and replaced the shared device. Both windows presented generation 2 on frame 4. Offscreen tests checked retained camera state and title, 1.5× scaling, rounded corners, menu, tooltip and composition coverage. |
| 12 | 120 Hz reference workload | Failed the local timing budget. No qualified 120 Hz measurement. |

## Build comparison

Both measurements used Windows x64 and Rust 1.99.0. The [initial baseline](build-budget.json)
used empty desktop shells. Workbench now links the desktop host, retained tree,
font shaping, tray and software rendering. The minimal desktop shell stayed unchanged.

| Metric | Initial | Prototype |
| --- | ---: | ---: |
| Clean Debug build | 34.225 s | 32.984 s |
| Clean Release build | 48.318 s | 45.401 s |
| Incremental Workbench edit and relink | 1.513 s | 4.814 s |
| Workspace check | 20.410 s | 22.555 s |
| Peak check process-tree RSS | 3,512,963,072 B | 3,131,092,992 B |
| Minimal Release executable | 494,080 B | 494,080 B |
| Workbench Release executable | 494,080 B | 5,709,312 B |

Incremental edit time rose by 3.301 s and Workbench grew by 5,215,232 bytes.
Review linking cost and feature selection before migrating the control library.
The RFC specifies tracking and comparison without numerical build ceilings.

## Reproduction

Run from the workspace root in an interactive desktop session with Python 3.11+,
psutil and a physical GPU. The first command opens and closes the three prototypes.
It writes `target/route-e-acceptance.json` and exits with status 1 for a failed
or unqualified run. Supply `--reference-adapter` only for the designated machine,
using the exact adapter name, backend and device type printed by GPU Studio.
The runner checks both windows for a reported refresh of at least 120 Hz.

```sh
python scripts/route_e_acceptance.py
python scripts/build_budget.py --baseline docs/baselines/0.4.0/build-budget.json
```

To inspect the workloads independently, use `cargo run --locked -p meneau --example`
with `workbench`, `editor` or `gpu_studio`. Workbench uses Ctrl+P for commands and
F4 for tear-off. In Editor, F2 toggles wrapping and Ctrl+Z/Y controls history.
Append `-- --long` for the large single line. In GPU Studio, drag to orbit,
right-click for the menu and press F5 to simulate device replacement.

## Remaining evidence

Actual Narrator and VoiceOver announcements, platform IME candidate interaction,
manual tray activation, physical device removal and forced swapchain expiration
still need platform checks. The desktop path uses Vello for the retained primitives
and falls back to the compatibility renderer for unsupported content. Legacy UI
fixtures remain outside the active suite. The prototype probes do not authorize
release or migration of the remaining widgets.
