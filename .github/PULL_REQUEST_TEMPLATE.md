## What this changes

<!-- One paragraph. Name the behavior that changes, not the files that changed. -->

## Why

<!-- The problem this solves. Link the issue or RFC if there is one. -->

## How it was verified

<!--
The commands you ran and what they printed. If something could not be
verified, say so here: an untested platform, an unmeasured performance
claim, or an inference from reading the code.
-->

## AI assistance disclosure (if applicable)

<!-- If AI tools generated non-trivial code or docs, briefly note what was assisted and how you reviewed/tested it. -->

## Checklist

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings` passes
- [ ] `cargo test --workspace --all-targets` passes
- [ ] `cargo test --workspace --doc` passes
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps` passes
- [ ] Docs (`README.md`, `README.zh-CN.md`, `docs/`, or crate `README.md`) were updated if a public contract changed
- [ ] Any breaking API change is called out above and noted in `CHANGELOG.md`
