# Meneau Governance

This document describes how Meneau is maintained, how technical decisions are
made, and how contributors can move into maintainer roles.

## Project model

Meneau is currently maintained under a **single-maintainer** model during its
pre-1.0 (`0.x`) development phase, with decisions documented transparently in
the repository through Architecture Decision Records ([`docs/adr/`](docs/adr/README.md)).

### Roles

- **Contributors**: Anyone who submits issues, discussions, documentation
  improvements, bug fixes, or feature pull requests.
- **Maintainers**: Trusted contributors with merge privileges responsible for
  code review, release quality, security response, and long-term architectural
  coherence. Current maintainers are listed in [`MAINTAINERS.md`](MAINTAINERS.md).

## Decision process

1. **Routine fixes & scoped improvements**: Discussed directly in GitHub Issues
   and Pull Requests. All PRs require passing CI and supply-chain checks on the final revision. A maintainer reviews contributor PRs. For the sole maintainer’s own PR, record a second pass over the final diff, test results and risks in the PR before merging. Request outside review for sensitive changes and disclose when none was available.
2. **Public API changes & architectural decisions**: Significant changes to the
   runtime model, rendering contract, cross-platform guarantees, or workspace
   boundaries must be proposed via an RFC issue (using the **RFC / Architecture
   Proposal** template) and recorded as an ADR in `docs/adr/` before landing.
3. **Breaking changes**: Pre-1.0 minor releases (`0.2` → `0.3`) may include
   breaking changes when justified by an ADR, and must include migration notes
   in [`CHANGELOG.md`](CHANGELOG.md) and `docs/migration-*.md`. Patch releases
   (`0.2.x`) are strictly backwards-compatible.

## Versioning & deprecation policy

- Meneau follows [Semantic Versioning 2.0.0](https://semver.org/).
- Deprecated public APIs are marked with `#[deprecated(since = "...", note = "...")]`
  and retained for at least one minor release cycle before removal whenever
  practical (for example, legacy `meneau::ui::App` and `View` are deprecated in
  `0.2.0` and scheduled for removal in `0.3.0`).
- Minimum Supported Rust Version (**MSRV**, currently `1.89`) bumps are
  documented in `CHANGELOG.md` and only happen on minor releases unless forced
  by a security fix.

## Becoming a maintainer

Consistent, high-quality contributions across reviews, issue triage,
documentation, or crate maintenance are the path to becoming a maintainer.
Existing maintainers nominate candidates by consensus and record updates in
[`MAINTAINERS.md`](MAINTAINERS.md) and [`.github/CODEOWNERS`](.github/CODEOWNERS).

## Code of Conduct

All project spaces are governed by the [Code of Conduct](CODE_OF_CONDUCT.md).
Maintainers are responsible for upholding it fairly and confidentially.
