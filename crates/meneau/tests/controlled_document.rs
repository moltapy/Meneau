//! Controlled editing through the facade, usable without a desktop host.
#![cfg(feature = "ui-editing")]

use meneau::prelude::*;
use std::{cell::Cell, ops::Range, rc::Rc};

struct Indexed {
    revision: u64,
    rows: usize,
    reads: Cell<usize>,
}
impl TextSnapshot for Indexed {
    fn document_key(&self) -> DocumentKey {
        DocumentKey(3)
    }
    fn revision(&self) -> u64 {
        self.revision
    }
    fn line_count(&self) -> usize {
        self.rows
    }
    fn read_lines(&self, lines: Range<usize>) -> Option<(usize, String)> {
        if lines.is_empty() || lines.end > self.rows {
            return None;
        }
        self.reads.set(self.reads.get() + lines.len());
        let start = lines.start * 5;
        let text = (lines)
            .map(|_| if self.revision == 1 { "中" } else { "文" })
            .collect::<Vec<_>>()
            .join("\r\n");
        Some((start, text))
    }
}
#[test]
fn bounded_dual_projections_share_document_but_not_ticket_or_selection() {
    let mut cx = AppContext::new();
    let mut doc = Indexed {
        revision: 1,
        rows: if cfg!(miri) { 128 } else { 100_000 },
        reads: Cell::new(0),
    };
    let page = doc.rows.min(512);
    let spec = |view, start| ProjectionSpec {
        view: ViewKey(view),
        lines: start..start + page,
        selection: TextSelection::caret(start * 5),
    };
    let first = spec(4, 0);
    let last = spec(5, doc.rows - page);
    let a = ControlledTextArea::new(&doc, first.clone(), &mut cx).unwrap();
    let b = ControlledTextArea::new(&doc, last.clone(), &mut cx).unwrap();
    assert_eq!(doc.reads.get(), page * 2);
    let ticket = Rc::new(Cell::new(None));
    let result = ticket.clone();
    let _sub = cx
        .subscribe(a.model(), move |event: &TextAreaEvent, _| {
            if let TextAreaEvent::EditRequested(PendingEdit { ticket, request }) = event {
                assert_eq!(request.view, ViewKey(4));
                assert_eq!(request.document, DocumentKey(3));
                assert_eq!(request.expected_revision, 1);
                assert_eq!(
                    request.intent,
                    EditIntent::ReplaceRange {
                        range: 0..3,
                        text: "文".into()
                    }
                );
                result.set(Some(*ticket));
            }
        })
        .unwrap();
    a.replace(0..3, "文", &mut cx).unwrap();
    cx.flush_effects();
    assert_eq!(doc.reads.get(), page * 2);
    let t = ticket.take().unwrap();
    let outcome = EditOutcome::Applied {
        revision: 2,
        selection: TextSelection::caret(3),
    };
    assert_eq!(
        b.resolve(t, outcome.clone(), &mut cx),
        Err(EditRejection::WrongView)
    );
    a.resolve(t, outcome, &mut cx).unwrap();
    assert_eq!(a.model().read(&cx).unwrap().revision(), 1);
    doc.revision = 2;
    a.update(
        &doc,
        ProjectionSpec {
            selection: TextSelection::caret(3),
            ..first
        },
        &mut cx,
    )
    .unwrap();
    b.update(&doc, last, &mut cx).unwrap();
    assert_eq!(
        a.model().read(&cx).unwrap().selection(),
        TextSelection::caret(3)
    );
    assert_eq!(
        b.model().read(&cx).unwrap().selection(),
        TextSelection::caret(0)
    );
    assert_eq!(b.model().read(&cx).unwrap().revision(), 2);
}
