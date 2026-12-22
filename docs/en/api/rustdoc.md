# Rust API Reference

Use the [crate map](crates.md) to choose a layer and the [prelude reference](prelude.md) to choose an import. Use rustdoc for exact signatures, trait implementations, error variants and links to definitions in this checkout.

<!-- anchor: local-rustdoc -->
## Build the local reference

From the repository root, build the workspace with every optional API visible. `--locked` checks dependency resolution against the existing lockfile. `--no-deps` keeps third-party documentation out of the output.

```bash
cargo doc --locked --workspace --all-features --no-deps --open
```

To build without network access once the dependency cache is ready, run the following command and open `target/doc/meneau/index.html`. If you set `CARGO_TARGET_DIR`, use that directory instead of `target`.

```bash
cargo doc --locked --offline --workspace --all-features --no-deps
```

Rustdoc uses underscores for crate names, so the UI index is `target/doc/meneau_ui/index.html`. The static guide and the local rustdoc output are separate directories.

<!-- anchor: signature-check -->
## Verify a feature-gated call

Search for `TestSession` in rustdoc, then compare `mount` with `open_view`. The former takes an existing view value. The latter takes a closure that can create entities using the session’s `AppContext`. For a stateless view, `mount` suffices.

> [!WARNING]
> A workspace build with every feature enabled exposes more than a default application can import. For this program disable defaults and enable `ui-testing` on `meneau`. A native window is unnecessary.

<!-- example: api-signature-check; profile: testing -->
```rust
use meneau::{prelude::*, testing::{TestError, TestSession}};

struct Ready;

impl View for Ready {
    fn view(&self, _: &Ui<Self>) -> Node {
        text("Ready").into_node()
    }
}

fn main() -> Result<(), TestError> {
    let mut session = TestSession::new()?;
    let window = session.mount(Ready)?;
    let report: FrameReport = session.pump(window)?;
    println!("Layout passes: {}", report.layout_passes);
    Ok(())
}
```

Mounting already commits the first frame. The report printed here describes a subsequent pump. Continue to [headless testing](../advanced/testing.md) for assertions and snapshots.

Source · [session.rs](../../../crates/meneau/src/testing/session.rs) · [lib.rs](../../../crates/meneau/src/lib.rs)

<!-- anchor: published-reference -->
## Find the Pages build

On GitHub Pages the nine crate indexes live under `api/` beside `docs/` in the project path. Start with `api/meneau/index.html` for the facade, then follow re-exports. If you opened the guide from a local file, use the build instructions above. When comparing signatures, check the version in rustdoc and the dependency version in your application together.
