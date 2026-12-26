use super::*;
use accesskit::{Action, ActionData, ActionRequest};
const A: WindowKey = WindowKey(1);
const B: WindowKey = WindowKey(2);
fn frame(e: &mut Editor, k: &mut Kernel) {
    e.project(k).unwrap();
    let f = k.prepare_frame().unwrap();
    assert!(k.acknowledge_frame(f.token));
}
#[test]
fn concurrent_views_and_undo_keep_the_same_text_in_view() {
    let mut app = Editor::new(sample(), false);
    let other = app.views.get_mut(&B).unwrap();
    other.first = 98_765;
    other.selection = RawSelection::caret(app.doc.line_start(other.first).unwrap());
    let before = other.selection;
    let mut ka = Kernel::new(A, Size::new(460., 220.));
    let mut kb = Kernel::new(B, Size::new(460., 220.));
    frame(&mut app, &mut ka);
    frame(&mut app, &mut kb);
    let first = app.views[&B].runs[0].text.clone();
    let stale = EditRequest {
        document: DocumentId(1),
        view: EditorViewId(2),
        expected_revision: Revision(0),
        intent: EditIntent::Undo,
    };
    app.edit(
        A,
        EditIntent::ReplaceRange(RawByteOffset(0)..RawByteOffset(0), "中\r\n".into()),
    )
    .unwrap();
    assert!(matches!(
        app.apply(stale),
        Err(EditRejection::StaleRevision(..))
    ));
    frame(&mut app, &mut ka);
    frame(&mut app, &mut kb);
    assert_eq!(app.views[&B].first, 98_766);
    assert_eq!(app.views[&B].runs[0].text, first);
    assert_eq!(app.views[&B].selection.focus.0, before.focus.0 + 5);
    app.edit(A, EditIntent::Undo).unwrap();
    assert_eq!(app.views[&B].selection, before);
    app.edit(B, EditIntent::Redo).unwrap();
    assert_eq!(app.doc.line_count(), 100_001);
}
#[test]
fn single_line_and_atomic_bulk_replacement() {
    let mut app = Editor::new("a".repeat(4 * 1024 * 1024), false);
    let mut k = Kernel::new(A, Size::new(480., 220.));
    for col in [4_000_000, 0, 510, 3_300_100, 4_194_301] {
        let view = app.views.get_mut(&A).unwrap();
        view.left = col;
        view.dirty = true;
        frame(&mut app, &mut k);
        assert!(app.views[&A].runs[0].text.len() <= CHUNK);
        assert_eq!(app.views[&A].reads, 1);
        let at = RawByteOffset(col);
        app.edit(A, EditIntent::ReplaceRange(at..at, "👨‍👧".into()))
            .unwrap();
        app.edit(A, EditIntent::Undo).unwrap();
    }
    let end = RawByteOffset(30_000);
    let replacement = app.doc.text[..end.0].replace("aa", "好");
    assert_eq!(replacement.chars().count(), 15_000);
    app.edit(
        A,
        EditIntent::ReplaceRange(RawByteOffset(0)..end, replacement),
    )
    .unwrap();
    app.edit(A, EditIntent::Undo).unwrap();
    assert!(app.doc.text.bytes().all(|b| b == b'a'));
}
#[test]
fn concurrent_preedit_conflict_rejects_late_commit() {
    let mut app = Editor::new("A".into(), false);
    let mut k = Kernel::new(A, Size::new(420., 100.));
    frame(&mut app, &mut k);
    k.set_focus(k.root());
    app.input(
        &mut k,
        &Native::Ime(Ime::Preedit("zhong".into(), Some((5, 5)))),
        None,
    );
    frame(&mut app, &mut k);
    assert_eq!(app.doc.text, "A");
    assert_eq!(app.views[&A].runs[0].text, "zhongA");
    app.edit(
        B,
        EditIntent::ReplaceRange(RawByteOffset(0)..RawByteOffset(1), "B".into()),
    )
    .unwrap();
    frame(&mut app, &mut k);
    assert!(k.take_ime_reset());
    app.input(&mut k, &Native::Ime(Ime::Commit("中".into())), None);
    assert_eq!(app.doc.text, "B");
    app.input(&mut k, &Native::Ime(Ime::Preedit("wen".into(), None)), None);
    app.input(
        &mut k,
        &Native::Ime(Ime::Preedit(String::new(), None)),
        None,
    );
    app.input(&mut k, &Native::Ime(Ime::Commit("文".into())), None);
    assert_eq!(app.doc.text, "B文");
    app.input(&mut k, &Native::Ime(Ime::Preedit("zi".into(), None)), None);
    app.input(&mut k, &Native::Focused(false), None);
    app.input(&mut k, &Native::Ime(Ime::Commit("字".into())), None);
    assert_eq!(app.doc.text, "B文");
}
#[test]
fn accessibility_round_trip_and_read_beyond_view() {
    let mut app = Editor::new("甲👩‍💻乙\r\n".repeat(100_000), false);
    let mut k = Kernel::new(A, Size::new(450., 55.));
    app.project(&mut k).unwrap();
    let f = k.prepare_frame().unwrap();
    let root = f.accessibility.tree.as_ref().unwrap().root;
    let run = app.views[&A].runs[0].node;
    assert_eq!(
        f.accessibility
            .nodes
            .iter()
            .find(|n| n.0 == run)
            .unwrap()
            .1
            .character_lengths(),
        &[3, 11, 3]
    );
    k.acknowledge_frame(f.token);
    let pos = |index| accesskit::TextPosition {
        node: run,
        character_index: index,
    };
    let send = |app: &mut Editor, k: &mut Kernel, action, data| {
        let req = ActionRequest {
            action,
            target_tree: accesskit::TreeId::ROOT,
            target_node: root,
            data,
        };
        let d = k.accessibility_action(&req).unwrap();
        app.accessible(k, &req, d);
    };
    send(
        &mut app,
        &mut k,
        Action::SetTextSelection,
        Some(ActionData::SetTextSelection(accesskit::TextSelection {
            anchor: pos(1),
            focus: pos(2),
        })),
    );
    assert_eq!(
        app.views[&A].selection.range(),
        RawByteOffset(3)..RawByteOffset(14)
    );
    send(
        &mut app,
        &mut k,
        Action::ReplaceSelectedText,
        Some(ActionData::Value("中".into())),
    );
    assert!(app.doc.text.starts_with("甲中乙\r\n"));
    frame(&mut app, &mut k);
    for _ in 0..6 {
        send(&mut app, &mut k, Action::ScrollDown, None);
        frame(&mut app, &mut k);
    }
    assert_eq!(app.views[&A].runs[0].start, app.doc.line_start(6).unwrap());
    assert!(k.node_count() <= 5);
}

#[test]
fn scroll_and_blink_counters() {
    let mut editor = Editor::new(sample(), false);
    let mut k = Kernel::new(A, Size::new(680., 220.));
    let mut peak = (0, 0);
    for line in (0..120).chain(90_000..90_120).chain([99_999]) {
        let v = editor.views.get_mut(&A).unwrap();
        v.first = line;
        v.dirty = true;
        let begin = editor.fonts.shape_cache_stats();
        frame(&mut editor, &mut k);
        let end = editor.fonts.shape_cache_stats();
        let calls = end.hits + end.misses - begin.hits - begin.misses;
        let v = &editor.views[&A];
        assert_eq!(v.runs[0].start, editor.doc.line_start(line).unwrap());
        assert!(v.reads <= 11 && calls <= 11 && k.node_count() <= 12);
        peak = (peak.0.max(v.reads), peak.1.max(calls));
    }
    assert_eq!(peak, (11, 11));
    println!(
        "241 scroll frames, 10 visible rows, max reads {}, max shape requests {}",
        peak.0, peak.1
    );
    let v = editor.views.get_mut(&A).unwrap();
    v.first = 0;
    v.dirty = true;
    k.set_focus(k.root());
    frame(&mut editor, &mut k);

    meneau::render::retained_image(&k.scene(), 680, 220, &mut editor.fonts).unwrap();
    let before = editor.fonts.shape_cache_stats().misses;
    for _ in 0..8 {
        editor.wake(Wake::User(1));
        editor.project(&mut k).unwrap();
        let f = k.prepare_frame().unwrap();
        let d = f.trace.diagnostics;
        assert_eq!(
            (d.regions_reprojected, d.nodes_laid_out, d.text_measurements),
            (0, 0, 0)
        );
        let rect = f.damage.bounds().unwrap();
        assert!(rect.width <= 2. && rect.height <= 20.);
        meneau::render::retained_image(&k.scene(), 680, 220, &mut editor.fonts).unwrap();
        assert!(k.acknowledge_frame(f.token));
    }
    assert_eq!(editor.fonts.shape_cache_stats().misses, before);
    println!("8 caret frames, no shape misses, no layout, damage <= 2 x 20");
}

#[test]
fn preedit_at_line_end_never_moves_the_caret_to_the_next_hard_line() {
    for separator in ["\r\n", "\n"] {
        let text = format!("wrapping{separator}000001");
        let mut app = Editor::new(text.clone(), false);
        let mut k = Kernel::new(A, Size::new(740., 180.));
        app.views.get_mut(&A).unwrap().selection = RawSelection::caret(RawByteOffset(8));
        frame(&mut app, &mut k);
        let root = k.root().unwrap();
        k.set_focus(Some(root));
        let original = k.caret_rect(root).unwrap();
        for (preedit, cursor) in [("abc", 3), ("abc", 2), ("中文", 6), ("👩‍💻", 11)] {
            app.input(
                &mut k,
                &Native::Ime(Ime::Preedit(preedit.into(), Some((cursor, cursor)))),
                None,
            );
            frame(&mut app, &mut k);
            let caret = k.caret_rect(root).unwrap();
            let first = &app.views[&A].runs[0];
            assert_eq!(first.text, format!("wrapping{preedit}"));
            assert_eq!(caret.y, original.y, "{preedit:?} cursor {cursor}");
            assert_eq!(
                caret.x,
                first.x(8 + grapheme_indices(&preedit[..cursor]).count())
            );
            assert_eq!(app.doc.text, text);
        }
        app.input(
            &mut k,
            &Native::Ime(Ime::Preedit(String::new(), None)),
            None,
        );
        frame(&mut app, &mut k);
        assert_eq!(k.caret_rect(root), Some(original));
    }
}

#[test]
fn wrapping_preedit_has_its_own_run_keys_and_stays_on_the_composing_line() {
    let mut app = Editor::new("a\r\nnext".into(), false);
    app.views.get_mut(&B).unwrap().selection = RawSelection::caret(RawByteOffset(1));
    let mut k = Kernel::new(B, Size::new(40., 220.));
    frame(&mut app, &mut k);
    k.set_focus(k.root());
    let preedit = "abc abc abc";
    let end = preedit.len();
    app.input(
        &mut k,
        &Native::Ime(Ime::Preedit(preedit.into(), Some((end, end)))),
        None,
    );
    frame(&mut app, &mut k);
    let rows = app.views[&B]
        .runs
        .iter()
        .take_while(|r| r.composing)
        .count();
    assert!(rows > 1);
    let caret = k.caret_rect(k.root().unwrap()).unwrap();
    assert_eq!(caret.y, (rows - 1) as f32 * HEIGHT);
    app.input(&mut k, &Native::Ime(Ime::Commit("中".into())), None);
    frame(&mut app, &mut k);
    assert_eq!(app.doc.text, "a中\r\nnext");
    assert_eq!(k.caret_rect(k.root().unwrap()).unwrap().y, 0.);
}
