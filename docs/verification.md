# Verification for Meneau 0.3.0

**Public release GO.** Gates A–G are verified on locked production fingerprint
`4a26c4e3390011ff0810dd0e9a55773e67508dacdabb46c6bf80d587463ccaaa`. Tier 1
targets (**Windows x64** RTX 5080 DX12 and **macOS arm64** Apple M1 Metal 4)
are hardware-verified; **Windows ARM64** and **Linux ARM64** are CI
cross-checked; **Linux X11** and **Linux Wayland** are Tier 2 (Ubuntu CI
verified, physical desktop **EXPERIMENTAL**).

- [Platform matrix](verification/0.3.0-matrix.md) separates software, physical hardware, CI and manual checks.
- [Gate register](verification/0.3.0-gate-signoff.md) maps the [SPEC](spec/0.3.0-spec.md) to commands, verified evidence, and release scope.

## Reproduce selected checks

Use Python 3.11+, Node.js and Rust 1.89+ from the workspace root.
Populate a cold Cargo cache once with `cargo fetch --locked`.

```sh
python scripts/verify.py --mode release --expected-sha <COMMIT_SHA> --evidence-dir <EVIDENCE_DIR>
cargo test --locked --workspace
cargo run --locked --offline -p meneau-render --no-default-features --features software --example render_cpu
cargo run --locked --offline -p meneau --example controlled_document -- --verify-json
cargo test --locked --offline -p meneau --features ui-testing --test devtools_host default_build_passes_f12_to_business -- --exact
cargo test --locked --offline -p meneau --no-default-features --features ui-testing --test html_report
node scripts/site-test.cjs --release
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
