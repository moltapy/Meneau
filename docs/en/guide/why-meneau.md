# Why Meneau

Imagine typing in a split editor. Two panes show the same file at different scroll positions. A status indicator changes color while indexing. Which change needs a new document snapshot? Which needs layout? Meneau makes these decisions visible in your data model.

<!-- anchor: ownership -->
## Give each fact one owner

Keep text, revision and undo history in the application. Each pane owns its focus and selection. Derive status from the shared revision. In this display-free sketch, `meneau::prelude` provides the entire dependency graph with default features disabled.

<!-- example: why-dirty; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let revision = app.signal(7_u64);
    let saved = app.signal(7_u64);
    let dirty = app.memo({
        let current = revision.clone();
        let disk = saved.clone();
        move |cx| current.get(cx) != disk.get(cx)
    });
    assert_eq!(dirty.get(&app), Some(false));
    revision.set(8, &mut app);
    assert_eq!(dirty.get(&app), Some(true));
    saved.set(8, &mut app);
    assert_eq!(dirty.get(&app), Some(false));
}
```

The closure owns handles. Every read uses the current app context, so the value can follow edits and saves. When saving asynchronously, store the revision sent to disk. If revision 9 arrives before save 8 completes, the dirty indicator should stay on.

<!-- anchor: tradeoffs -->
## Check the fit before porting

- For a large document, test two [projections](../advanced/controlled-document.md) across a CRLF boundary. Budget for implementing the snapshot and edit protocol.
- For a dashboard, bind a background directly and measure [paint-only updates](../cookbook/paint-only.md). A width change can still affect every sibling.
- For CI, try [software rendering](../advanced/testing.md) with pinned fonts. Also test native focus, IME and GPU presentation on your target systems.

> [!WARNING]
> The native host targets desktop apps. A passing headless snapshot cannot certify a platform or a release. Review [the platform matrix](../../verification/0.3.1-matrix.md) before making deployment commitments.
