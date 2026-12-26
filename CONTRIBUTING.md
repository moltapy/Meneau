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

Meneau 0.4.0 uses Rust 1.92+, Python 3.11+ and Node.js. See the [migration notes](docs/implementation/0.4.0-migration.en.md) and [platform matrix](docs/verification/0.4.0-matrix.md).

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-targets
python scripts/layer_guard.py
python scripts/prelude_guard.py
python scripts/build_portal.py
```

Document public items, keep unsafe library code inside `meneau-window` and cover behavior changes with tests. Check [API compatibility](docs/api/0.4/README.md) before changing exports.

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
