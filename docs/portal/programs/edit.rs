use meneau::editor::{DocumentId, LineEdit, TextBuffer};

fn main() {
    let mut text = TextBuffer::new(DocumentId(7), "one\r\ntwo".to_owned());
    text.mark_saved();
    text.select_all();
    assert!(text.edit_lines(LineEdit::ToggleComment("//")));
    assert!(text.is_modified());
    assert!(text.text().contains("\r\n"));
    assert!(text.undo());
    assert!(!text.is_modified());
    text.select_all();
    text.set_preedit("中文");
    assert_eq!(text.displayed(), "中文");
    assert_eq!(text.text(), "one\r\ntwo");
    text.set_preedit("");
    assert!(text.insert("中文"));
    println!("{}", text.text());
}

#[test]
fn composition_and_history() {
    main()
}
