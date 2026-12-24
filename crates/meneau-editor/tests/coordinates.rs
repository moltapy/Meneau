use meneau_editor::*;
#[test]
fn unicode_and_endings() {
    let text = "中\r\n👨‍👩‍👧‍👦e\u{301}\n\r\nend";
    let map = CrlfProjectionMap::new(TextSlice {
        start: RawByteOffset(0),
        text,
    });
    for i in 0..=text.len() {
        let p = RawByteOffset(i);
        if !is_boundary(text, p) {
            assert!(map.raw_to_lf(p).is_err());
            continue;
        }
        assert_eq!(map.lf_to_raw(map.raw_to_lf(p).unwrap()), Ok(p));
        assert_eq!(map.utf16_to_raw(map.raw_to_utf16(p).unwrap()), Ok(p));
        assert_eq!(map.grapheme_to_raw(map.raw_to_grapheme(p).unwrap()), Ok(p));
    }
    assert_eq!(map.lf_to_raw(LfByteOffset(4)), Ok(RawByteOffset(5)));
    assert!(map.utf16_to_raw(Utf16Offset(4)).is_err());
    assert!(map.lf_to_raw(LfByteOffset(usize::MAX)).is_err());
    assert_eq!(
        step(text, RawByteOffset(5), true).unwrap().0,
        5 + "👨‍👩‍👧‍👦".len()
    );
    assert_eq!(
        step(text, RawByteOffset(5), false).unwrap(),
        RawByteOffset(3)
    );
}
#[test]
fn composition_moves_or_cancels() {
    let mut ime = Some(ImeCompositionSession {
        document: DocumentId(1),
        view: EditorViewId(2),
        mount: MountId(1),
        base_revision: Revision(3),
        selection: RawSelection::caret(RawByteOffset(8)),
        preedit: "ni".into(),
        cursor: None,
    });
    let mut c = EditCommit {
        document: DocumentId(1),
        origin_view: EditorViewId(1),
        origin_selection: RawSelection::default(),
        old_revision: Revision(3),
        new_revision: Revision(4),
        delta: TextDelta {
            replaced: RawByteOffset(0)..RawByteOffset(2),
            inserted_bytes: 4,
        },
        affected_lines: 0..1,
    };
    assert!(ImeCompositionSession::rebase(&mut ime, &c));
    let current = ime.clone().unwrap();
    assert_eq!(current.selection.focus.0, 10);
    assert_eq!(current.base_revision, Revision(4));
    assert!(current.clone().commit(MountId(2), "你".into()).is_none());
    assert_eq!(
        current
            .commit(MountId(1), "你".into())
            .unwrap()
            .expected_revision,
        Revision(4)
    );
    c.old_revision = Revision(4);
    c.new_revision = Revision(5);
    c.delta.replaced = RawByteOffset(8)..RawByteOffset(11);
    assert!(!ImeCompositionSession::rebase(&mut ime, &c));
    assert!(ime.is_none());
}
