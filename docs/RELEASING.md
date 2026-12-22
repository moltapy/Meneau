# Release requirements for Meneau 0.3.0

**0.3.0 release · Public release GO.** Gates A–G are signed off in the
[gate register](verification/0.3.0-gate-signoff.md) against the locked
production fingerprint
`4a26c4e3390011ff0810dd0e9a55773e67508dacdabb46c6bf80d587463ccaaa`. Tier 1
desktop targets (Windows x64 DX12 and macOS arm64 Metal) are physically
verified; Linux X11 and Linux Wayland are explicitly scoped as Tier 2
(Ubuntu CI verified, physical desktop `EXPERIMENTAL`) in the
[platform matrix](verification/0.3.0-matrix.md).

## Review the candidate

- Match the workspace version and internal requirements in [Cargo.toml](../Cargo.toml).
  Verify licenses, [notices](../THIRD_PARTY_NOTICES.md), [migration](migration-0.3.md),
  [security scope](../SECURITY.md) and [changelog](../CHANGELOG.md). Keep
  [citation metadata](../CITATION.cff) free of a release date until one is known.
- Record the candidate's `workspace_common.production_fingerprint()` before acceptance.
  In a separately authorized release phase, verify the actual 40-character commit SHA
  against the accepted files. Match all CI and supply-chain runs, the platform matrix,
  screenshot inputs and package contents to that candidate. Recheck after any drift.
- Require all three OS jobs, Rust 1.89 MSRV, lint, documentation, feature
  combinations, Miri, cross builds, audit and dependency policy checks.
  Inspect hardware and manual results independently of CI.

## Workspace & offline package verification

From a clean checkout, run:

```sh
python scripts/verify.py --examples
cargo test --locked --workspace
cargo package --workspace --locked --offline --no-verify
```

Review all nine package listings (`cargo package --locked --list -p <crate>`),
normalized manifests, features, dependency requirements, READMEs, and both
license files (`LICENSE-MIT` and `LICENSE-APACHE`). Registry resolution,
publication and registry consumption are verified during the release workflow.

## Future release order

A separately authorized maintainer must review the protected workflow on the
exact approved revision. Process each crate in this order and wait for the
registry index to reflect each dependency before proceeding.

1. `meneau-config`
2. `meneau-core`
3. `meneau-i18n`
4. `meneau-text`
5. `meneau-theme`
6. `meneau-ui`
7. `meneau-render`
8. `meneau-window`
9. `meneau`

## Release workflow checks

Use `python scripts/verify.py --mode candidate` for the current tree. Both the
dry run and publication require `--mode release` after sign-off and conversion
of installation examples to crates.io versions. Keep versioned workspace paths
for local development. Cargo strips them when packaging.

Before the first publication, set the protected release environment variable
`MENEAU_RELEASE_MANIFEST` to a JSON object with exactly nine keys of the form
`meneau-core@0.3.0`. Every value must be the same reviewed full commit SHA.
Keeping this record outside the commit avoids a self-reference. Each dispatch
checks the manifest and reads the Cargo VCS metadata of **every** preceding
package from crates.io. A missing package or different commit blocks the run.

## Public evidence

Bind the tag, GitHub release and nine crate identities to the reviewed revision.
Before announcing, record HTTP 200 and correct content on GitHub, Pages,
crates.io and docs.rs. Confirm all seven gates on that revision, verify the
release date, and document the supported versions explicitly. Stop if any
identity, endpoint or mandatory evidence is missing.
