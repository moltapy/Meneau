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

The workspace excludes the old UI library. The old facade and native host
entry points, dependent fixtures and examples remain as migration references.
Only explicitly registered facade tests and desktop examples build on this branch.
The renderer tests construct scenes directly. Public guide programs compile
against the archived source at the commit pinned in `scripts/public_release.json`.
Release authority stays with the separate verification register.

## Phase 3

The [prototype report](phase-3.md) records the twelve development probes,
the two-window cadence result and a comparison against the initial shells.
The development gate remains closed.
