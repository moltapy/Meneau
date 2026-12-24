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
