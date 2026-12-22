# Contributing to Meneau

[简体中文](CONTRIBUTING.zh-CN.md)

Thanks for looking at Meneau. This guide explains how to build, test, and
contribute changes cleanly so pull requests are fast to review and safe to land.

For project decision-making, maintainer roles, and versioning rules, see
[`GOVERNANCE.md`](GOVERNANCE.md) and [`MAINTAINERS.md`](MAINTAINERS.md).

## First-time contributors

1. Browse issues labeled `good first issue` or `help wanted` (see
   [`.github/labels.yml`](.github/labels.yml)).
2. Read [`docs/architecture.md`](docs/architecture.md) to understand the 9-crate
   dependency graph and the difference between the recommended `runtime` API and
   the low-level `meneau-core` primitives.
3. For large features or public API changes, open an **RFC / Architecture
   Proposal** issue first so we can align on design before you spend time
   writing code.

## Build and test

The 0.3.0 unreleased candidate uses Rust 1.89+, Python 3.11+ and Node.js.
Start desktop apps with `Application::run_view`. Review the [migration guide](docs/migration-0.3.md)
and [gate register](docs/verification/0.3.0-gate-signoff.md). Prepare an empty
Cargo cache with `cargo fetch --locked` before the offline checks.

```sh
python scripts/verify.py --examples
python scripts/m4_guard.py
python -m unittest discover -s scripts -p "test_*.py"
node --check site/app.js
node scripts/site-test.cjs --structure
cargo test --locked --offline -p meneau --features ui-testing --test devtools_host default_build_passes_f12_to_business -- --exact
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-targets
cargo test --locked --workspace --doc
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --no-default-features
```

On PowerShell, set `$env:RUSTDOCFLAGS = "-D warnings"` before `cargo doc`.

The default F12 test must run exactly once. The structure check covers the
page skeleton. After capture also run `node scripts/site-test.cjs` and
`python scripts/gallery.py --check` with Pillow installed. Record untested
targets in the [platform matrix](docs/verification/0.3.0-matrix.md).

### MSRV and feature matrix

The workspace declares Rust **1.89** as its MSRV. CI checks it on Windows,
macOS, and Linux, along with `--all-features`, `--no-default-features`, and
`meneau-render --no-default-features --features software`.

Set `RUSTUP_TOOLCHAIN` when testing a specific toolchain: `rust-toolchain.toml`
pins `stable` by default and rustup prefers it over the default toolchain.

### GPU adapter note

Rendering tests need a GPU adapter. On Linux CI installs `mesa-vulkan-drivers`
(lavapipe); on a developer machine, install a vendor driver. Tests that require
no GPU adapter run under `--no-default-features --features software`.

## Code conventions

- **No `unwrap` and no `panic!` outside test code.** `crates/meneau/tests/panicking_calls.rs` scans library sources and checks `assert!` and tracks documented exceptions. Examples and benchmarks are excluded.
- **Every public item is documented.** All crates enable `warn(missing_docs)`
  (and `meneau-ui` enables `deny(missing_docs)`).
- **Zero `unsafe` outside `meneau-window`.** Every other crate sets
  `#![forbid(unsafe_code)]`. Inside `meneau-window`, every `unsafe` block must
  carry a `// SAFETY:` comment enforced by
  `crates/meneau-window/tests/safety_notes.rs`.
- **Public enums are `#[non_exhaustive]`** unless they are an exhaustive
  rendering protocol enum (`SceneCommand`, `Gradient`, `BlendMode`,
  `GlyphContent`), enforced by `crates/meneau/tests/public_enums.rs`.
- **Public tree and builder types are `#[must_use]`**, enforced by
  `crates/meneau/tests/builder_types.rs`.
- **All public error types implement `std::error::Error` with `source()`**,
  enforced by `crates/meneau/tests/error_types.rs`.

## Commits

Keep one logical concern per commit. Use a lowercase imperative subject with a
Conventional Commits prefix (`fix:`, `feat:`, `refactor:`, `perf:`, `test:`,
`docs:`, `ci:`, `chore:`). Explain **why** the change was needed in the commit
body.

Breaking API changes must be called out explicitly in the commit body and PR
description, and should land with migration notes in [`CHANGELOG.md`](CHANGELOG.md).

## Pull requests

- Keep each pull request focused on one concern so it can be reviewed as a unit.
- Describe the behavior change and the exact commands you ran to verify it. A
  regression test that fails before the fix is the strongest evidence.
- Update documentation when public contracts change. Keep `README.md`,
  `README.zh-CN.md`, relevant `docs/` guides, and crate `README.md` files in
  sync.
- State clearly what you could not verify (for example, an untested OS, an
  untested GPU driver, or an unmeasured performance expectation).
- **AI-assisted contributions**: AI tools are welcome, provided you fully
  understand, review, and test every line you submit. Disclose non-trivial
  AI-generated code in the PR description and never submit unverified
  "drive-by" patches or copied third-party code.

## Reporting bugs and security issues

- For bugs, use [`.github/ISSUE_TEMPLATE/bug_report.yml`](.github/ISSUE_TEMPLATE/bug_report.yml)
  with the crate, version, platform, and a minimal reproduction.
- For usage questions, use [GitHub Discussions](https://github.com/moltapy/Meneau/discussions)
  (see [`SUPPORT.md`](SUPPORT.md)).
- For security vulnerabilities, report privately as described in
  [`SECURITY.md`](SECURITY.md).

## License and contribution terms

Meneau is dual-licensed under **MIT OR Apache-2.0**. Unless you explicitly state
otherwise, any contribution intentionally submitted for inclusion in Meneau is
dual-licensed under the same terms, without any additional terms or conditions.
By submitting a pull request, you certify that you have the right to contribute
the work under these licenses.
