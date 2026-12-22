//! Real input dispatch, including stale preedit and clipboard failure (D07–09, D12).
#![cfg(feature = "editing")]
use meneau_core::{Clipboard, DesktopError, InputEvent, InputKey, KeyState, Modifiers, Size};
use meneau_text::TextSelection;
use meneau_ui::runtime::*;
use std::{cell::RefCell, ops::Range, rc::Rc};

struct Doc(u64);
impl TextSnapshot for Doc {
    fn document_key(&self) -> DocumentKey {
        DocumentKey(1)
    }
    fn revision(&self) -> u64 {
        self.0
    }
    fn line_count(&self) -> usize {
        2
    }
    fn read_lines(&self, _: Range<usize>) -> Option<(usize, String)> {
        Some((0, "中\r\ne\u{301}".into()))
    }
}
struct Root(ControlledTextArea);
impl View for Root {
    fn view(&self, _: &Ui<Self>) -> Node {
        div()
            .size_full()
            .child(self.0.element().key("editor").w_full().h_full())
            .into_node()
    }
}
fn spec(selection: TextSelection) -> ProjectionSpec {
    ProjectionSpec {
        view: ViewKey(9),
        lines: 0..2,
        selection,
    }
}
fn fixture(
    selection: TextSelection,
    test: impl FnOnce(
        &mut WindowContext,
        &mut AppContext,
        &ControlledTextArea,
        &Rc<RefCell<Vec<TextAreaEvent>>>,
        &AnyView,
    ),
) {
    let mut cx = AppContext::new();
    let editor = ControlledTextArea::new(&Doc(1), spec(selection), &mut cx).unwrap();
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    let _sub = cx
        .subscribe(editor.model(), move |e: &TextAreaEvent, _| {
            sink.borrow_mut().push(e.clone())
        })
        .unwrap();
    let mut w = WindowContext::new(Size::new(400., 240.), 1.);
    let root = AnyView::from_view(cx.new_entity(|_| Root(editor.clone())));
    w.focus(editor.model().read(&cx).unwrap().focus_id());
    let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    test(&mut w, &mut cx, &editor, &log, &root);
}
fn preedit() -> ImeUpdate {
    ImeUpdate::Preedit {
        text: "ni".into(),
        cursor: Some((2, 2)),
    }
}
fn key(w: &mut WindowContext, cx: &mut AppContext, key: InputKey, modifiers: Modifiers) {
    w.dispatch_input(
        InputEvent::Key {
            key,
            state: KeyState::Pressed,
            modifiers,
            repeat: false,
        },
        cx,
    );
}
fn edits(events: &[TextAreaEvent]) -> Vec<EditIntent> {
    events
        .iter()
        .filter_map(|e| match e {
            TextAreaEvent::EditRequested(p) => Some(p.request.intent.clone()),
            _ => None,
        })
        .collect()
}
#[test]
fn d07_d08_chinese_commit_and_grapheme_deletion_use_raw_offsets() {
    fixture(TextSelection::caret(8), |w, cx, area, log, _| {
        w.dispatch_ime(preedit(), cx);
        let model = area.model().read(cx).unwrap();
        assert_eq!(model.preedit().unwrap().range, 8..8);
        assert_eq!(model.text(), "中\ne\u{301}");
        w.dispatch_ime(
            ImeUpdate::Preedit {
                text: String::new(),
                cursor: None,
            },
            cx,
        );
        w.dispatch_ime(ImeUpdate::Commit("你".into()), cx);
        cx.flush_effects();
        assert_eq!(
            edits(&log.borrow()),
            [EditIntent::ReplaceRange {
                range: 8..8,
                text: "你".into()
            }]
        );
        key(w, cx, InputKey::Backspace, Modifiers::NONE);
        cx.flush_effects();
        assert_eq!(
            edits(&log.borrow())[1],
            EditIntent::ReplaceRange {
                range: 5..8,
                text: "".into()
            }
        );
        assert_eq!(area.model().read(cx).unwrap().revision(), 1);
    });
}
#[test]
fn d09_external_revision_or_focus_loss_cancels_preedit() {
    fixture(TextSelection::caret(5), |w, cx, area, log, root| {
        w.dispatch_ime(preedit(), cx);
        w.dispatch_ime(
            ImeUpdate::Preedit {
                text: String::new(),
                cursor: None,
            },
            cx,
        );
        area.update(&Doc(2), spec(TextSelection::caret(5)), cx)
            .unwrap();
        assert!(!area.model().read(cx).unwrap().is_composing());
        w.dispatch_ime(ImeUpdate::Commit("你".into()), cx);
        w.dispatch_ime(preedit(), cx);
        w.focus(FocusId::new());
        let _ = w.render_root(root, cx, &mut MonospaceEstimateMeasurer);
        cx.flush_effects();
        assert!(!area.model().read(cx).unwrap().is_composing());
        assert!(edits(&log.borrow()).is_empty());
        assert!(log.borrow().iter().any(|event| matches!(
            event,
            TextAreaEvent::EditRejected {
                request: EditRequest {
                    expected_revision: 1,
                    ..
                },
                reason: EditRejection::StaleRevision,
            }
        )));
    });
}
#[test]
fn d12_cut_requires_clipboard_success() {
    struct Locked;
    impl Clipboard for Locked {
        fn write_text_result(&mut self, _: &str) -> Result<(), DesktopError> {
            Err(DesktopError::Busy("locked".into()))
        }
    }
    fixture(TextSelection::new(0, 5), |w, cx, area, log, _| {
        w.set_clipboard(Box::new(Locked));
        key(w, cx, InputKey::Character('x'), Modifiers::PRIMARY);
        cx.flush_effects();
        assert!(edits(&log.borrow()).is_empty());
        assert!(
            log.borrow()
                .iter()
                .any(|e| matches!(e, TextAreaEvent::ClipboardError(_)))
        );
        assert_eq!(
            area.model().read(cx).unwrap().selection(),
            TextSelection::new(0, 4)
        );
        w.set_clipboard(Box::new(meneau_core::MemoryClipboard::default()));
        key(w, cx, InputKey::Character('x'), Modifiers::PRIMARY);
        cx.flush_effects();
        assert_eq!(
            edits(&log.borrow()),
            [EditIntent::ReplaceRange {
                range: 0..5,
                text: "".into()
            }]
        );
    });
}

#[test]
fn bare_commit_after_external_cancellation_starts_on_new_revision() {
    fixture(TextSelection::caret(5), |w, cx, area, log, _| {
        w.dispatch_ime(preedit(), cx);
        area.update(&Doc(2), spec(TextSelection::caret(8)), cx)
            .unwrap();
        assert!(!area.model().read(cx).unwrap().is_composing());
        w.dispatch_ime(ImeUpdate::Commit("x".into()), cx);
        cx.flush_effects();
        let events = log.borrow();
        assert_eq!(
            edits(&events),
            [EditIntent::ReplaceRange {
                range: 8..8,
                text: "x".into()
            }]
        );
        assert!(events.iter().any(|e| matches!(e,
            TextAreaEvent::EditRequested(p) if p.request.expected_revision == 2
        )));
    });
}

#[test]
fn new_preedit_replaces_stale_composition_before_commit() {
    fixture(TextSelection::caret(5), |w, cx, area, log, _| {
        w.dispatch_ime(preedit(), cx);
        w.dispatch_ime(
            ImeUpdate::Preedit {
                text: String::new(),
                cursor: None,
            },
            cx,
        );
        area.update(&Doc(2), spec(TextSelection::caret(8)), cx)
            .unwrap();
        w.dispatch_ime(preedit(), cx);
        w.dispatch_ime(ImeUpdate::Commit("x".into()), cx);
        cx.flush_effects();
        assert_eq!(
            edits(&log.borrow()),
            [EditIntent::ReplaceRange {
                range: 8..8,
                text: "x".into()
            }]
        );
    });
}

#[test]
fn awaiting_snapshot_explicitly_rejects_typing_ime_paste_undo_redo() {
    fixture(TextSelection::caret(5), |w, cx, area, log, _| {
        w.dispatch_input(InputEvent::Text("a".into()), cx);
        cx.flush_effects();
        let ticket = log
            .borrow()
            .iter()
            .find_map(|e| match e {
                TextAreaEvent::EditRequested(p) => Some(p.ticket),
                _ => None,
            })
            .unwrap();
        area.resolve(
            ticket,
            EditOutcome::Applied {
                revision: 2,
                selection: TextSelection::caret(8),
            },
            cx,
        )
        .unwrap();
        w.dispatch_input(InputEvent::Text("b".into()), cx);
        w.dispatch_ime(preedit(), cx);
        w.dispatch_ime(ImeUpdate::Commit("c".into()), cx);
        w.write_clipboard_text_result("paste").unwrap();
        for ch in ['v', 'z', 'y'] {
            key(w, cx, InputKey::Character(ch), Modifiers::PRIMARY);
        }
        cx.flush_effects();
        let rejected: Vec<_> = log
            .borrow()
            .iter()
            .filter_map(|e| match e {
                TextAreaEvent::EditRejected {
                    request,
                    reason: EditRejection::Conflict,
                } => {
                    assert_eq!(request.expected_revision, 1);
                    Some(request.intent.clone())
                }
                _ => None,
            })
            .collect();
        let insert = |text: &str| EditIntent::ReplaceRange {
            range: 5..5,
            text: text.into(),
        };
        assert_eq!(
            rejected,
            [
                insert("b"),
                insert("c"),
                insert("paste"),
                EditIntent::Undo,
                EditIntent::Redo
            ]
        );
        assert_eq!(edits(&log.borrow()), [insert("a")]);
        area.update(&Doc(2), spec(TextSelection::caret(8)), cx)
            .unwrap();
        w.dispatch_input(InputEvent::Text("d".into()), cx);
        cx.flush_effects();
        assert_eq!(
            edits(&log.borrow())[1],
            EditIntent::ReplaceRange {
                range: 8..8,
                text: "d".into()
            }
        );
    });
}
