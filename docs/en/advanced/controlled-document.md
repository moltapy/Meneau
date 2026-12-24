# Controlled Documents

Let the application own the document. The widget displays a bounded projection and proposes edits. This matters when two views share 100,000 lines but disagree on the visible page, caret and IME state. Enable `ui-editing` for all the editing types in `meneau::prelude`.

<!-- anchor: protocol -->
## Follow a proposal through the owner

One `DocumentKey` identifies the store. Allocate a different `ViewKey` for each mount, including a reused tab. Subscribe to `TextAreaEvent::EditRequested` on the model and retain the subscription. Return the original single-use `EditTicket` to the originating area.

```text
Document + revision + undo/redo
            |
TextSnapshot + ProjectionSpec
            |
ControlledTextArea::new
            | input / IME commit
PendingEdit { request: EditRequest, ticket: EditTicket }
            |
   validate + apply at owner
         /           \
    accepted        rejected
        |               |
resolve_and_update   resolve(Rejected)
        |
update other views
        |
resync if revisions were coalesced
```

<!-- anchor: projection -->
## Keep raw offsets across CRLF

`ProjectionSpec::lines` is a zero-based half-open range. `TextSnapshot::read_lines` returns the absolute UTF-8 start byte and contiguous raw lines with internal separators, omitting the separator after the last requested row. Count a final empty line. Both selection endpoints are absolute raw UTF-8 byte offsets.

For `a` followed by CRLF and `中`, the second line starts at byte 3 and ends at byte 6. In the normalized full projection, local UTF-16 position 2 maps to raw byte 3. Use `utf16_to_document` for this conversion. Reject ranges inside a scalar or CRLF pair. Keep the selection inside the published projection and on valid grapheme boundaries.

<!-- anchor: atomic -->
## Acknowledge and install atomically

Try a single-line owner with defaults disabled and only `ui-editing`. This independent example accepts a known replacement, checks the live revision, publishes a new snapshot and verifies the displayed text. A real owner should branch on each intent and enforce writability and liveness before committing.

<!-- example: advanced-atomic; profile: editing -->
```rust
use meneau::prelude::*;
use std::{cell::RefCell, ops::Range, rc::Rc};

struct Line(u64, String);

impl TextSnapshot for Line {
    fn document_key(&self) -> DocumentKey { DocumentKey(1) }
    fn revision(&self) -> u64 { self.0 }
    fn line_count(&self) -> usize { 1 }
    fn read_lines(&self, lines: Range<usize>) -> Option<(usize, String)> {
        (lines == (0..1)).then(|| (0, self.1.clone()))
    }
}

fn main() {
    let mut app = AppContext::new();
    let mut doc = Line(7, "abc".into());
    let spec = ProjectionSpec {
        view: ViewKey(2), lines: 0..1, selection: TextSelection::caret(3),
    };
    let area = ControlledTextArea::new(&doc, spec.clone(), &mut app).unwrap();
    let inbox = Rc::new(RefCell::new(None));
    let sink = inbox.clone();
    let _sub = app.subscribe(area.model(), move |event: &TextAreaEvent, _| {
        if let TextAreaEvent::EditRequested(edit) = event {
            *sink.borrow_mut() = Some(edit.clone());
        }
    }).unwrap();

    area.replace(2..3, "d", &mut app).unwrap();
    app.flush_effects();
    let edit = inbox.borrow_mut().take().unwrap();
    edit.request.validate(doc.document_key(), spec.view, doc.0, &doc.1).unwrap();
    let EditIntent::ReplaceRange { range, text } = edit.request.intent else {
        panic!("expected replacement")
    };
    doc.1.replace_range(range, text.as_str());
    doc.0 += 1;
    area.resolve_and_update(edit.ticket, &doc, spec, &mut app).unwrap();
    assert_eq!(area.model().read(&app).unwrap().text(), "abd");
}
```

If projection validation fails, fix the projection and retry publication with the same pending ticket. Avoid applying the patch twice. For a refused operation, call `resolve` with `EditOutcome::Rejected` and the reason. Never apply a stale range to a newer revision.

<!-- anchor: conflict -->
## Handle races and composition

1. A separate `resolve` with `EditOutcome::Applied` blocks new proposals until `update` publishes the promised revision and selection. Prefer `resolve_and_update` when the snapshot is ready.
2. Rebase the other view’s selection and call `update`. If the owner skipped an acknowledged revision, `resync` can supersede its selection only with a newer revision. Identity and monotonicity checks still apply.
3. Keep IME preedit transient. An empty preedit can precede the final commit. If the underlying revision changed, handle rejection and refresh the projection. Commit text once, through the same validation as a keyboard edit.

<!-- anchor: large-file -->
## Reproduce the two-view case

Run this at the workspace root. The [100,000-line example](../../../crates/meneau/examples/controlled_document.rs) pages 256 lines at a time, stores inverse patches for undo and redo and uses separate resolution and publication. Compare the [protocol checks](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/tests/controlled_document.rs) for repeated or out-of-order replies.

```bash
cargo run --locked -p meneau --example controlled_document -- --verify-json
```
