use meneau_editor::*;
fn view(b: &TextBuffer, id: u64, p: usize) -> ControlledEditor {
    ControlledEditor::new(
        b,
        EditorViewId(id),
        MountId(id),
        RawSelection::caret(RawByteOffset(p)),
    )
    .unwrap()
}
#[test]
fn two_views_share_history_and_rebase_composition() {
    let mut b = TextBuffer::new(DocumentId(8), "A\r\n中".into());
    let mut a = view(&b, 1, 0);
    let mut z = view(&b, 2, 3);
    z.preedit(z.mount(), "文".into(), Some(3..3)).unwrap();
    let insert = a.replace(&b, "👍🏽").unwrap();
    let stale = a.replace(&b, "old").unwrap();
    assert_eq!(b.text(), "A\r\n中");
    let c = b.apply_pending(&a, insert).unwrap();
    assert!(matches!(
        b.apply_pending(&a, stale),
        Err(EditRejection::StaleRevision(..))
    ));
    assert!(!z.observe(&b, &c).unwrap());
    a.observe(&b, &c).unwrap();
    assert_eq!(z.selection().focus.0, 11);
    let commit = z.commit_ime(&b, z.mount(), "文".into()).unwrap();
    let c = b.apply_pending(&z, commit).unwrap();
    assert_eq!(b.text(), "👍🏽A\r\n文中");
    a.observe(&b, &c).unwrap();
    z.observe(&b, &c).unwrap();
    for intent in [EditIntent::Undo, EditIntent::Redo] {
        let c = b.apply_pending(&a, a.request(&b, intent).unwrap()).unwrap();
        a.observe(&b, &c).unwrap();
        z.observe(&b, &c).unwrap();
    }
    assert_eq!(b.text(), "👍🏽A\r\n文中");
}
#[test]
fn late_and_read_only_input_never_reaches_the_document() {
    let mut b = TextBuffer::new(DocumentId(42), "a\r\ne\u{301}".into());
    let mut v = view(&b, 1, 3);
    let mut other = view(&b, 2, 3);
    let pending = v.replace(&b, "stale").unwrap();
    v.navigate(&b, Motion::Right, false).unwrap();
    assert_eq!(v.selection().focus.0, 6);
    v.navigate(&b, Motion::Left, false).unwrap();
    assert!(b.apply_pending(&v, pending).is_err());
    assert!(v.select(&b, RawSelection::caret(RawByteOffset(2))).is_err());
    v.preedit(v.mount(), "候".into(), None).unwrap();
    assert!(v.commit_ime(&b, MountId(2), "x".into()).is_err());
    let c = b
        .apply_pending(&other, other.replace(&b, "y").unwrap())
        .unwrap();
    assert!(v.observe(&b, &c).unwrap());
    assert!(v.commit_ime(&b, v.mount(), "late".into()).is_err());
    other.observe(&b, &c).unwrap();
    other.navigate(&b, Motion::Left, false).unwrap();
    let pending = other.delete(&b, false).unwrap().unwrap();
    assert_eq!(
        pending.request().intent,
        EditIntent::ReplaceRange(RawByteOffset(1)..RawByteOffset(3), String::new())
    );
    other.set_read_only(true);
    assert_eq!(
        b.apply_pending(&other, pending),
        Err(EditRejection::ReadOnly)
    );
    assert_eq!(b.text(), "a\r\nye\u{301}");
}

#[test]
fn a_new_kernel_may_reuse_numeric_mount_ids() {
    let mut b = TextBuffer::default();
    let old = view(&b, 1, 0);
    let pending = old.replace(&b, "stale").unwrap();
    let fresh = view(&b, 1, 0);
    assert_eq!(
        b.apply_pending(&fresh, pending),
        Err(EditRejection::RejectedByOwner)
    );
    assert!(b.text().is_empty());
}
