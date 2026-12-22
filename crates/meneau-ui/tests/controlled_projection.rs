//! Reversible bounded projection (D04–D07, D11).
#![cfg(feature = "editing")]
use meneau_text::TextSelection;
use meneau_ui::runtime::*;
use std::{cell::Cell, ops::Range};

struct Doc<'a>(&'a str, Cell<usize>);
impl TextSnapshot for Doc<'_> {
    fn document_key(&self) -> DocumentKey {
        DocumentKey(1)
    }
    fn revision(&self) -> u64 {
        1
    }
    fn line_count(&self) -> usize {
        if cfg!(miri) { 128 } else { 100_000 }
    }
    fn read_lines(&self, r: Range<usize>) -> Option<(usize, String)> {
        self.1.set(self.1.get() + r.len());
        Some((100, self.0.into()))
    }
}
fn spec(at: usize) -> ProjectionSpec {
    ProjectionSpec {
        view: ViewKey(8),
        lines: 10..13,
        selection: TextSelection::caret(at),
    }
}
#[test]
fn d04_d05_d06_raw_crlf_utf8_and_utf16_offsets_are_checked() {
    let mut cx = AppContext::new();
    let doc = Doc("中\r\n😀e\u{301}\r\nz", Cell::new(0));
    let editor = ControlledTextArea::new(&doc, spec(105), &mut cx).unwrap();
    let changed = Doc("中\r\n😀e\u{301}\r\nx", Cell::new(0));
    assert_eq!(
        editor.update(&changed, spec(105), &mut cx),
        Err(ProjectionError::Conflict)
    );
    assert_eq!(doc.1.get(), 3);
    assert_eq!(
        editor.model().read(&cx).unwrap().text(),
        "中\n😀e\u{301}\nz"
    );
    for (utf16, raw) in [
        (0, 100),
        (1, 103),
        (2, 105),
        (4, 109),
        (6, 112),
        (7, 114),
        (8, 115),
    ] {
        assert_eq!(editor.utf16_to_document(utf16, &cx), Ok(raw));
    }
    assert_eq!(
        editor.utf16_to_document(3, &cx),
        Err(EditRejection::InvalidRange)
    );
    assert_eq!(
        editor.utf16_to_document(9, &cx),
        Err(EditRejection::InvalidRange)
    );
    for byte in [104, 113] {
        assert_eq!(
            editor.replace(byte..byte, "", &mut cx),
            Err(EditRejection::InvalidLineEndingBoundary)
        );
    }
    assert_eq!(
        editor.replace(101..103, "", &mut cx),
        Err(EditRejection::InvalidUtf8Boundary)
    );
    assert_eq!(
        editor.replace(99..103, "", &mut cx),
        Err(EditRejection::InvalidRange)
    );
    assert_eq!(editor.replace(103..105, "", &mut cx), Ok(()));
    assert_eq!(doc.1.get(), 3);
}
#[test]
fn d07_d11_reject_broken_graphemes_and_malformed_windows_atomically() {
    let mut cx = AppContext::new();
    let doc = Doc("中\r\n😀e\u{301}\r\nz", Cell::new(0));
    let editor = ControlledTextArea::new(&doc, spec(105), &mut cx).unwrap();
    for byte in [99, 101, 104, 107, 110, 113, 116] {
        assert_eq!(
            editor.update(&doc, spec(byte), &mut cx),
            Err(ProjectionError::InvalidSelection)
        );
    }
    for malformed in ["one line", "a\rb\nc\n", "x\u{0}\nb\nc", "a\nb\nc\nd"] {
        assert_eq!(
            editor.update(&Doc(malformed, Cell::new(0)), spec(100), &mut cx),
            Err(ProjectionError::InvalidSnapshot)
        );
    }
    let m = editor.model().read(&cx).unwrap();
    assert_eq!(m.selection(), TextSelection::caret(4));
    assert_eq!(m.text(), "中\n😀e\u{301}\nz");
}
