# Asset Reload

Treat each changed file as a candidate. Keep showing the last valid version until the candidate passes validation. Keep counters, selections and undo history in the model so a theme edit can never replace them.

<!-- anchor: watch -->
## Observe stable bytes

Add `asset-reload` to the default desktop features. Save the [theme sample](theme-i18n.md) as `theme.toml` in the working directory. This synchronous probe takes two matching samples, applies the candidate and prints the installed revision or diagnostic.

<!-- example: advanced-reload; profile: reload -->
```rust
use meneau::assets::{AssetKind, AssetRegistry, AssetWatcher, ReloadOutcome};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut files = AssetWatcher::new();
    let id = files.watch(AssetKind::Theme, "theme.toml");
    let mut registry = AssetRegistry::new();
    for _ in 0..2 {
        for change in files.poll_now()? {
            match registry.apply(change) {
                ReloadOutcome::Applied { revision, .. } => println!("{revision:?}"),
                ReloadOutcome::Rejected { .. } => eprintln!("{:?}", registry.diagnostic(id)),
                _ => {}
            }
        }
    }
    Ok(())
}
```

<!-- anchor: apply -->
## Publish one resource at a time

For continuous updates keep the handle from `AssetWatcher::start` and drain it on the UI thread. After `ReloadOutcome::Applied`, pick up the resource by ID and update the relevant app global or signal. The [desktop example](../../../crates/meneau/examples/asset_reload.rs) demonstrates all four inputs.

```bash
cargo run --locked -p meneau --example asset_reload --features asset-reload
```

- `Theme` validates contrast before installation. Resolve component overrides after success.
- `Keymap` needs `register_action` for known actions. Reject conflicting prefixes before displaying shortcut hints.
- `Catalog` validates locale and messages. Read the installed localizer to update translated labels.
- `Wgsl` requires a GPU backend. A module can parse yet fail pipeline creation. Inspect the diagnostic and keep the previous shader.

<!-- anchor: recovery -->
## Recover after a device change

Forward `on_shader_device` events to `AssetRegistry::set_device`. During suspension, the registry retains source but rendering can fail. Recovery rebuilds installed shaders without advancing their revisions and then retries pending candidates. Log each returned diagnostic. Only a successful new installation advances the revision.

> [!WARNING]
> A successful exchange covers one registration. Multiple files can be at different revisions. Test malformed TOML after a valid save, then fix it and verify that the counter survives. See [registry.rs](../../../crates/meneau/src/assets/registry.rs).
