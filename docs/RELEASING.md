# Release requirements for Meneau 0.4.0

Use this checklist for the 0.4.0 release. Check the [gate register](verification/0.4.0-gate-signoff.md)
and [platform matrix](verification/0.4.0-matrix.md) before promotion. A passing
[RFC-0406 replay](../scripts/route_e_acceptance.py) covers the runtime probes only.
The [public version](../scripts/public_release.json) tracks the last published site.
Do not reuse evidence from 0.3.x for this breaking release.

## Review the candidate

- Match the workspace version and internal requirements in [Cargo.toml](../Cargo.toml).
  Verify licenses, [notices](../THIRD_PARTY_NOTICES.md), [migration](implementation/0.4.0-migration.en.md),
  [security scope](../SECURITY.md) and [changelog](../CHANGELOG.md). Keep
  [citation metadata](../CITATION.cff) free of a release date until one is known.
- Record the candidate's `workspace_common.production_fingerprint()` before acceptance.
  In a separately authorized release phase, verify the actual 40-character commit SHA
  against the accepted files. Match all CI and supply-chain runs, the platform matrix,
  screenshot inputs and package contents to that candidate. Recheck after any drift.
- Require all three OS jobs, Rust 1.92 MSRV, lint, documentation, feature
  combinations, Miri, cross builds, audit and dependency policy checks.
  Inspect hardware and manual results independently of CI.

## Workspace & offline package verification

From a clean checkout, run:

```sh
python scripts/verify.py --mode candidate --examples
cargo test --locked --workspace
cargo package --workspace --locked --offline --no-verify
python scripts/verify.py --check-packages target/package
```

Use the Cargo target directory in the package check if it differs from the default.
To check a partial bundle, run
`python scripts/verify.py --mode candidate --evidence-dir target/release-evidence-0.4.0`.
All completed rows need their matching artifacts. Pending rows still block release.

Review all fourteen package listings (`cargo package --locked --list -p <crate>`),
normalized manifests, features, dependency requirements, READMEs, and both
license files (`LICENSE-MIT` and `LICENSE-APACHE`). Registry resolution,
publication and registry consumption are verified during the release workflow.

## Release order

A separately authorized maintainer must review the protected workflow on the
exact approved revision. Process each crate in this order and wait for the
registry index to reflect each dependency before proceeding.

1. `meneau-config`
2. `meneau-core`
3. `meneau-i18n`
4. `meneau-text`
5. `meneau-theme`
6. `meneau-render`
7. `meneau-window`
8. `meneau-kernel`
9. `meneau-editor`
10. `meneau-view`
11. `meneau-widgets`
12. `meneau-devtools`
13. `meneau-test`
14. `meneau`

## Release workflow checks

Use `python scripts/verify.py --mode candidate` before signing the release. Both the
dry run and publication require `--mode release` after sign-off and conversion
of installation examples to crates.io versions. Keep versioned workspace paths
for local development. Cargo strips them when packaging.

The protected workflow requires successful CI and supply-chain push runs for
the same main commit. Upload the reviewed evidence bundle and pin its artifact
ID and SHA-256 in the repository variables used by the workflow. Complete a dry
run for each package before dispatching its publish step.

Before the first publication, set the protected release environment variable
`MENEAU_RELEASE_MANIFEST` to a JSON object with exactly fourteen keys of the form
`meneau-core@0.4.0`. Every value must be the same reviewed full commit SHA.
Keeping this record outside the commit avoids a self-reference. Each dispatch
checks the manifest and reads the Cargo VCS metadata of **every** preceding
package from crates.io. A missing package or different commit blocks the run.

## Public evidence

Bind the tag, GitHub release and fourteen crate identities to the reviewed revision.
After pushing the release tag, dispatch the Pages workflow on main.
Before announcing, record HTTP 200 and correct content on GitHub, Pages,
crates.io and docs.rs. Confirm all seven gates on that revision, verify the
release date, and document the supported versions explicitly. Stop if any
identity, endpoint or mandatory evidence is missing.
