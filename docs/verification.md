# Verification for the 0.3.0 unreleased candidate

**Public release NO-GO.** Hardware verification and release identity checks remain
open. Windows x64, Windows ARM64, macOS, Linux X11, Linux Wayland and Linux ARM64
remain **EXPERIMENTAL** for this candidate.

- [Platform matrix](verification/0.3.0-matrix.md) separates software, physical hardware, CI and manual checks.
- [Gate register](verification/0.3.0-gate-signoff.md) maps the [SPEC](spec/0.3.0-spec.md) to commands, limitations, owners and remaining conditions.

## Reproduce selected checks

Use Python 3.11+, Node.js and Rust 1.89+ from the workspace root.
Populate a cold Cargo cache once with `cargo fetch --locked`.

```sh
python scripts/verify.py --examples
cargo test --locked --workspace
cargo run --locked --offline -p meneau-render --no-default-features --features software --example render_cpu
cargo run --locked --offline -p meneau --example controlled_document -- --verify-json
cargo test --locked --offline -p meneau --features ui-testing --test devtools_host default_build_passes_f12_to_business -- --exact
cargo test --locked --offline -p meneau --no-default-features --features ui-testing --test html_report
node scripts/site-test.cjs
```

The F12 command must execute exactly one test. To check the inspector itself,
run `cargo run --locked --offline -p meneau --features devtools --example incremental_inspector -- --nodes 10000`.
Run `cargo bench -p meneau-core --bench layout` for Criterion layout benchmarks.
Full site capture verification uses `python scripts/gallery.py --check` and
`node scripts/site-test.cjs` after runtime capture.

## Interpret the evidence

A successful injected [device recovery test](../crates/meneau-window/src/tests.rs)
leaves real device removal open. [Golden tests](../crates/meneau-render/src/golden_tests.rs)
allow 1 LSB per channel for selected scenes. Incremental versus full GPU
rendering requires zero differing pixels. A desktop cadence probe records
session availability separately from those deterministic tests.

Review [CI](https://github.com/moltapy/Meneau/actions/workflows/ci.yml)
and [supply-chain](https://github.com/moltapy/Meneau/actions/workflows/supply-chain.yml)
runs for the precise candidate commit. Historical [desktop decisions](adr/0002-desktop-capabilities.md)
describe their own revisions.
