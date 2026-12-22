# Meneau roadmap

The 0.3.0 unreleased candidate includes one read-only view model, scoped tasks,
incremental scene patches, controlled editing, a frame inspector, semantic
automation and declarative asset reload. See [migration](migration-0.3.md)
for breaking changes.

## Before public release

1. Reproduce Criterion layout benchmarks (`cargo bench -p meneau-core --bench layout`),
   selected golden frames, exact incremental GPU parity and physical DX12 readback
   on the candidate.
2. Verify desktop sessions, IME, accessibility and device recovery in the
   [platform matrix](verification/0.3.0-matrix.md). Windows x64, Windows ARM64,
   macOS, Linux X11, Linux Wayland and Linux ARM64 remain experimental.
3. Complete downstream consumer validation against the 0.3.0 API surface.
4. Resolve the [remaining release conditions](verification/0.3.0-gate-signoff.md)
   with one reviewed commit and a separate release decision. Public release is NO-GO.

## Future design questions

Investigate an optional Rust view reload adapter for 0.3.x. Current reload
covers themes, keymaps, catalogs and custom WGSL. macOS and Linux tray support
and Linux file selection in the file manager remain possible follow-ups.
Stable 1.0 APIs would need a separate compatibility review across all nine crates.

Propose changes through an [RFC](https://github.com/moltapy/Meneau/issues/new?template=rfc_proposal.yml).
