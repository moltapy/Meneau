//! Owner and mount integrity (D01–D03, D10).
#![cfg(feature = "editing")]
use meneau_text::TextSelection;
use meneau_ui::runtime::*;
use std::{cell::RefCell, ops::Range, rc::Rc};

struct Doc(u64, u64);
impl TextSnapshot for Doc {
    fn document_key(&self) -> DocumentKey {
        DocumentKey(self.0)
    }
    fn revision(&self) -> u64 {
        self.1
    }
    fn line_count(&self) -> usize {
        1
    }
    fn read_lines(&self, _: Range<usize>) -> Option<(usize, String)> {
        Some((0, format!("doc {}", self.1)))
    }
}

fn spec(view: u64) -> ProjectionSpec {
    ProjectionSpec {
        view: ViewKey(view),
        lines: 0..1,
        selection: TextSelection::caret(5),
    }
}

#[test]
fn d01_d02_commit_revalidates_every_operation() {
    for intent in [
        EditIntent::ReplaceRange {
            range: 0..0,
            text: "!".into(),
        },
        EditIntent::Undo,
        EditIntent::Redo,
    ] {
        let request = EditRequest::new(DocumentKey(5), ViewKey(9), 3, intent);
        let check = |d, v, r| request.validate(DocumentKey(d), ViewKey(v), r, "doc 3");
        assert_eq!(check(5, 9, 4), Err(EditRejection::StaleRevision));
        assert_eq!(check(6, 9, 3), Err(EditRejection::WrongDocument));
        assert_eq!(check(5, 8, 3), Err(EditRejection::WrongView));
        assert_eq!(check(5, 9, 3), Ok(()));
    }
}

#[test]
fn d03_shared_revision_independent_views_reused_tab_and_out_of_order_replies() {
    let mut cx = AppContext::new();
    let left = ControlledTextArea::new(&Doc(1, 2), spec(1), &mut cx).unwrap();
    let right = ControlledTextArea::new(&Doc(1, 2), spec(2), &mut cx).unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    let _sub = cx
        .subscribe(left.model(), move |e: &TextAreaEvent, _| {
            if let TextAreaEvent::EditRequested(edit) = e {
                log.borrow_mut().push(edit.clone());
            }
        })
        .unwrap();
    left.replace(4..5, "3", &mut cx).unwrap();
    left.request(EditIntent::Undo, &mut cx).unwrap();
    left.request(EditIntent::Redo, &mut cx).unwrap();
    cx.flush_effects();
    let events = events.borrow();
    assert_eq!(events.len(), 3);
    assert_eq!(events[1].request.intent, EditIntent::Undo);
    assert_eq!(events[2].request.intent, EditIntent::Redo);
    let first = events[0].ticket;
    let applied = EditOutcome::Applied {
        revision: 3,
        selection: TextSelection::caret(5),
    };
    let reject = EditOutcome::Rejected {
        current_revision: Some(2),
        reason: EditRejection::HistoryUnavailable,
    };
    assert_eq!(
        right.resolve(first, applied.clone(), &mut cx),
        Err(EditRejection::WrongView)
    );
    left.resolve(events[2].ticket, reject.clone(), &mut cx)
        .unwrap();
    assert_eq!(
        left.resolve(events[2].ticket, reject.clone(), &mut cx),
        Err(EditRejection::Conflict)
    );
    left.resolve(first, applied.clone(), &mut cx).unwrap();
    assert_eq!(
        left.update(&Doc(1, 4), spec(1), &mut cx),
        Err(ProjectionError::Conflict)
    );
    assert_eq!(
        left.update(&Doc(2, 3), spec(1), &mut cx),
        Err(ProjectionError::WrongDocument)
    );
    assert_eq!(
        left.update(&Doc(1, 3), spec(2), &mut cx),
        Err(ProjectionError::WrongView)
    );
    assert_eq!(left.model().read(&cx).unwrap().text(), "doc 2");
    left.update(&Doc(1, 3), spec(1), &mut cx).unwrap();
    assert_eq!(left.model().read(&cx).unwrap().text(), "doc 3");
    assert_eq!(
        left.resolve(events[1].ticket, reject, &mut cx),
        Err(EditRejection::StaleRevision)
    );
    assert_eq!(
        left.update(&Doc(1, 2), spec(1), &mut cx),
        Err(ProjectionError::Conflict)
    );
    assert_eq!(right.model().read(&cx).unwrap().text(), "doc 2");
    drop(left);
    cx.flush_effects();
    let reused = ControlledTextArea::new(&Doc(1, 2), spec(1), &mut cx).unwrap();
    reused.replace(4..5, "3", &mut cx).unwrap();
    assert_eq!(
        reused.resolve(first, applied, &mut cx),
        Err(EditRejection::WrongView)
    );
}

#[test]
fn atomic_publication_preserves_ticket_on_error_and_resync_skips_coalesced_revision() {
    let mut cx = AppContext::new();
    let editor = ControlledTextArea::new(&Doc(1, 9), spec(1), &mut cx).unwrap();
    let tickets = Rc::new(RefCell::new(Vec::new()));
    let log = tickets.clone();
    let _sub = cx
        .subscribe(editor.model(), move |e: &TextAreaEvent, _| {
            if let TextAreaEvent::EditRequested(edit) = e {
                log.borrow_mut().push(edit.ticket);
            }
        })
        .unwrap();
    editor.replace(4..5, "10", &mut cx).unwrap();
    cx.flush_effects();
    let first = tickets.borrow()[0];
    assert_eq!(
        editor.resolve_and_update(first, &Doc(1, 9), spec(1), &mut cx),
        Err(ProjectionError::Conflict)
    );
    assert_eq!(
        editor.resolve_and_update(first, &Doc(1, 10), spec(2), &mut cx),
        Err(ProjectionError::WrongView)
    );
    assert_eq!(editor.model().read(&cx).unwrap().revision(), 9);
    editor
        .resolve_and_update(first, &Doc(1, 10), spec(1), &mut cx)
        .unwrap();
    assert_eq!(
        editor.resolve_and_update(first, &Doc(1, 11), spec(1), &mut cx),
        Err(ProjectionError::Conflict)
    );
    editor.replace(4..6, "11", &mut cx).unwrap();
    cx.flush_effects();
    let second = tickets.borrow()[1];
    editor
        .resolve(
            second,
            EditOutcome::Applied {
                revision: 11,
                selection: TextSelection::caret(6),
            },
            &mut cx,
        )
        .unwrap();
    assert_eq!(
        editor.update(&Doc(1, 12), spec(1), &mut cx),
        Err(ProjectionError::Conflict)
    );
    assert_eq!(
        editor.resync(&Doc(1, 11), spec(1), &mut cx),
        Err(ProjectionError::Conflict)
    );
    assert_eq!(
        editor.resync(&Doc(2, 12), spec(1), &mut cx),
        Err(ProjectionError::WrongDocument)
    );
    assert_eq!(
        editor.request(EditIntent::Undo, &mut cx),
        Err(EditRejection::Conflict)
    );
    editor.resync(&Doc(1, 12), spec(1), &mut cx).unwrap();
    assert_eq!(editor.model().read(&cx).unwrap().text(), "doc 12");
    editor.request(EditIntent::Undo, &mut cx).unwrap();
    assert_eq!(
        editor.resync(&Doc(1, 11), spec(1), &mut cx),
        Err(ProjectionError::Conflict)
    );
}

struct FullDoc {
    key: DocumentKey,
    revision: u64,
    text: String,
}

impl FullDoc {
    fn new(key: u64, text: &str) -> Self {
        Self {
            key: DocumentKey(key),
            revision: 1,
            text: text.to_owned(),
        }
    }

    fn line_starts(&self) -> Vec<usize> {
        let mut starts = vec![0];
        for (i, b) in self.text.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        starts
    }

    fn apply_request(&mut self, view: ViewKey, request: &EditRequest) -> TextSelection {
        request
            .validate(self.key, view, self.revision, &self.text)
            .expect("valid edit request");
        match &request.intent {
            EditIntent::ReplaceRange { range, text } => {
                let inserted = if self.text.contains("\r\n") {
                    text.as_str().replace('\n', "\r\n")
                } else {
                    text.to_string()
                };
                self.text.replace_range(range.clone(), &inserted);
                self.revision += 1;
                request.resolve_selection(range.start, &inserted)
            }
            _ => panic!("unexpected intent in test"),
        }
    }
}

impl TextSnapshot for FullDoc {
    fn document_key(&self) -> DocumentKey {
        self.key
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn line_count(&self) -> usize {
        self.line_starts().len()
    }

    fn read_lines(&self, lines: Range<usize>) -> Option<(usize, String)> {
        let starts = self.line_starts();
        if lines.is_empty() || lines.end > starts.len() {
            return None;
        }
        let start = starts[lines.start];
        let mut end = if lines.end == starts.len() {
            self.text.len()
        } else {
            starts[lines.end]
        };
        if lines.end < starts.len() {
            let slice = &self.text[start..end];
            if slice.ends_with("\r\n") {
                end -= 2;
            } else if slice.ends_with('\n') {
                end -= 1;
            }
        }
        Some((start, self.text[start..end].to_owned()))
    }
}

#[test]
fn p0_1_nonzero_projection_crlf_cjk_emoji_coordinate_helpers() {
    let mut cx = AppContext::new();
    let doc = FullDoc::new(7, "line0\r\n你好😀\r\nworld\r\ntail");
    // Line 1 starts at byte 7 ("line0\r\n").
    let line1_start = "line0\r\n".len();
    let line2_start = "line0\r\n你好😀\r\n".len();
    let view1 = ControlledTextArea::new(
        &doc,
        ProjectionSpec {
            view: ViewKey(1),
            lines: 1..3,
            selection: TextSelection::caret(line1_start + "你好".len()),
        },
        &mut cx,
    )
    .unwrap();
    let view2 = ControlledTextArea::new(
        &doc,
        ProjectionSpec {
            view: ViewKey(2),
            lines: 2..4,
            selection: TextSelection::caret(line2_start + 2),
        },
        &mut cx,
    )
    .unwrap();

    assert_eq!(view1.projection_lines(&cx), Some(1..3));
    assert_eq!(view2.projection_lines(&cx), Some(2..4));

    // Local selection inside view1 is projection-relative; document_selection is document-absolute.
    let local1 = view1.model().read(&cx).unwrap().selection();
    assert_eq!(local1, TextSelection::caret("你好".len()));
    assert_eq!(
        view1.document_selection(&cx),
        Some(TextSelection::caret(line1_start + "你好".len()))
    );
    assert_eq!(
        view1.model().read(&cx).unwrap().document_selection(),
        TextSelection::caret(line1_start + "你好".len())
    );

    // Bidirectional byte conversion across CRLF + multi-byte UTF-8 boundary.
    let doc_world = line2_start + 3; // "wor|ld"
    let local_world = view1.document_to_local_byte(doc_world, &cx).unwrap();
    // Projection text has normalized LF: "你好😀\nworld\n"
    assert_eq!(local_world, "你好😀\nwor".len());
    assert_eq!(
        view1.local_to_document_byte(local_world, &cx),
        Ok(doc_world)
    );
    // Invalid local offsets (mid-UTF-8 emoji, past projection end, usize::MAX) are rejected.
    assert_eq!(
        view1.local_to_document_byte(7, &cx),
        Err(EditRejection::InvalidUtf8Boundary)
    );
    assert_eq!(
        view1.local_to_document_byte(100, &cx),
        Err(EditRejection::InvalidRange)
    );
    assert_eq!(
        view1.local_to_document_byte(usize::MAX, &cx),
        Err(EditRejection::InvalidRange)
    );
    // Byte before projection start or after projection end maps to Err(InvalidRange).
    assert_eq!(
        view1.document_to_local_byte(0, &cx),
        Err(EditRejection::InvalidRange)
    );
    assert_eq!(
        view1.document_to_local_byte(doc.text.len(), &cx),
        Err(EditRejection::InvalidRange)
    );

    // Second view over lines 2..4 maps its own window independently.
    assert_eq!(
        view2.document_selection(&cx),
        Some(TextSelection::caret(line2_start + 2))
    );
    assert_eq!(
        view2.document_to_local_byte(line1_start, &cx),
        Err(EditRejection::InvalidRange)
    );
    assert_eq!(view2.document_to_local_byte(line2_start, &cx), Ok(0));
}

#[test]
fn p0_2_code_mode_auto_pair_preserves_caret_between_brackets() {
    use meneau_core::{InputEvent, Size};

    let mut cx = AppContext::new();
    let mut doc = FullDoc::new(11, "fn main() {\r\n    \r\n}");
    let indent_pos = "fn main() {\r\n    ".len();
    let editor = ControlledTextArea::new(
        &doc,
        ProjectionSpec {
            view: ViewKey(1),
            lines: 0..3,
            selection: TextSelection::caret(indent_pos),
        },
        &mut cx,
    )
    .unwrap();

    let edits = Rc::new(RefCell::new(Vec::<PendingEdit>::new()));
    let log = edits.clone();
    let _sub = cx
        .subscribe(editor.model(), move |e: &TextAreaEvent, _| {
            if let TextAreaEvent::EditRequested(edit) = e {
                log.borrow_mut().push(edit.clone());
            }
        })
        .unwrap();

    struct Host {
        editor: ControlledTextArea,
    }
    impl View for Host {
        fn view(&self, _ui: &Ui<Self>) -> Node {
            self.editor
                .element()
                .key("code-editor")
                .code_mode(true)
                .w_full()
                .h_full()
                .into_node()
        }
    }

    let root = cx.new_entity(|_| Host {
        editor: editor.clone(),
    });
    let view = AnyView::from_view(root);
    let mut window = WindowContext::new(Size::new(400.0, 200.0), 1.0);
    window.focus(editor.model().read(&cx).unwrap().focus_id());
    let _ = window.render_root(&view, &mut cx, &mut MonospaceEstimateMeasurer);

    // Typing '(' in code_mode inserts "()" with suggested_selection at caret 1 (between '(' and ')').
    window.dispatch_input(InputEvent::Text("(".into()), &mut cx);
    cx.flush_effects();

    let first_edit = edits.borrow().first().cloned().expect("edit emitted");
    assert_eq!(
        first_edit.request.intent,
        EditIntent::ReplaceRange {
            range: indent_pos..indent_pos,
            text: "()".into(),
        }
    );
    assert_eq!(
        first_edit.request.suggested_selection,
        Some(TextSelection::caret(1))
    );

    let next_sel = doc.apply_request(ViewKey(1), &first_edit.request);
    assert_eq!(next_sel, TextSelection::caret(indent_pos + 1));
    assert_eq!(doc.text, "fn main() {\r\n    ()\r\n}");

    editor
        .resolve_and_update(
            first_edit.ticket,
            &doc,
            ProjectionSpec {
                view: ViewKey(1),
                lines: 0..3,
                selection: next_sel,
            },
            &mut cx,
        )
        .unwrap();

    let _ = window.render_root(&view, &mut cx, &mut MonospaceEstimateMeasurer);

    // Follow-up character 'x' inserts inside the auto-closed parens: "(x)".
    window.dispatch_input(InputEvent::Text("x".into()), &mut cx);
    cx.flush_effects();

    let second_edit = edits
        .borrow()
        .get(1)
        .cloned()
        .expect("follow-up edit emitted");
    let final_sel = doc.apply_request(ViewKey(1), &second_edit.request);
    assert_eq!(doc.text, "fn main() {\r\n    (x)\r\n}");
    assert_eq!(final_sel, TextSelection::caret(indent_pos + 2));

    // Also verify CRLF resolution when suggested_selection crosses a newline.
    let crlf_req = EditRequest::new(
        DocumentKey(1),
        ViewKey(1),
        1,
        EditIntent::ReplaceRange {
            range: 4..4,
            text: "a\nb\nc".into(),
        },
    )
    .with_suggested_selection(TextSelection::caret(3)); // after "a\nb" in LF
    // In CRLF "a\r\nb\r\nc", LF offset 3 maps to CRLF offset 4 ("a\r\nb").
    assert_eq!(
        crlf_req.resolve_selection(4, "a\r\nb\r\nc"),
        TextSelection::caret(8)
    );

    // Partial out-of-range suggested_selection falls back cleanly to a collapsed caret (not a range).
    let partial_oob = EditRequest::new(
        DocumentKey(1),
        ViewKey(1),
        1,
        EditIntent::ReplaceRange {
            range: 10..10,
            text: "abc".into(),
        },
    )
    .with_suggested_selection(TextSelection::new(0, 99));
    assert_eq!(
        partial_oob.resolve_selection(10, "abc"),
        TextSelection::caret(13)
    );
}

#[test]
fn p0_a_crlf_grapheme_merge_never_deadlocks_controlled_editor() {
    use meneau_core::{InputEvent, InputKey, KeyState, Modifiers, Size};

    let mut cx = AppContext::new();
    let mut doc = FullDoc::new(21, "e\r\n\u{0301}");
    let line2_start = "e\r\n".len();
    let editor = ControlledTextArea::new(
        &doc,
        ProjectionSpec {
            view: ViewKey(1),
            lines: 0..2,
            selection: TextSelection::caret(line2_start),
        },
        &mut cx,
    )
    .unwrap();

    let edits = Rc::new(RefCell::new(Vec::<PendingEdit>::new()));
    let log = edits.clone();
    let _sub = cx
        .subscribe(editor.model(), move |e: &TextAreaEvent, _| {
            if let TextAreaEvent::EditRequested(edit) = e {
                log.borrow_mut().push(edit.clone());
            }
        })
        .unwrap();

    struct Host {
        editor: ControlledTextArea,
    }
    impl View for Host {
        fn view(&self, _ui: &Ui<Self>) -> Node {
            self.editor
                .element()
                .key("grapheme-editor")
                .w_full()
                .h_full()
                .into_node()
        }
    }

    let root = cx.new_entity(|_| Host {
        editor: editor.clone(),
    });
    let view = AnyView::from_view(root);
    let mut window = WindowContext::new(Size::new(300.0, 120.0), 1.0);
    window.focus(editor.model().read(&cx).unwrap().focus_id());
    let _ = window.render_root(&view, &mut cx, &mut MonospaceEstimateMeasurer);

    // Backspace at start of line 2 deletes "\r\n", merging "e" and "\u{0301}" into one grapheme cluster.
    window.dispatch_input(
        InputEvent::Key {
            key: InputKey::Backspace,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
        &mut cx,
    );
    cx.flush_effects();

    let edit = edits
        .borrow()
        .first()
        .cloned()
        .expect("backspace edit emitted");
    edit.request
        .validate(doc.key, ViewKey(1), doc.revision, &doc.text)
        .expect("valid backspace edit");
    let EditIntent::ReplaceRange { range, text } = &edit.request.intent else {
        panic!("expected ReplaceRange");
    };
    doc.text.replace_range(range.clone(), text.as_str());
    doc.revision += 1;
    assert_eq!(doc.text, "e\u{0301}");

    let snapped = edit
        .request
        .resolve_selection_in_document(range.start, text.as_str(), &doc.text);
    // Must land on a valid grapheme boundary (0 or 3), never byte 1 inside "e\u{0301}".
    assert!(snapped.focus() == 0 || snapped.focus() == doc.text.len());

    editor
        .resolve_and_update(
            edit.ticket,
            &doc,
            ProjectionSpec {
                view: ViewKey(1),
                lines: 0..1,
                selection: snapped,
            },
            &mut cx,
        )
        .expect("update must succeed without deadlocking");

    let _ = window.render_root(&view, &mut cx, &mut MonospaceEstimateMeasurer);
    // Follow-up edit works cleanly (not stuck in Conflict).
    window.dispatch_input(InputEvent::Text("!".into()), &mut cx);
    cx.flush_effects();
    assert_eq!(edits.borrow().len(), 2);
}
