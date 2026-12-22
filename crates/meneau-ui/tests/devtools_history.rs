#![cfg(feature = "devtools")]
use meneau_core::{Color, FallbackReason, Size};
use meneau_ui::runtime::{devtools::InspectorHistory, *};

struct Panel(Memo<Color>);
impl View for Panel {
    fn view(&self, _: &Ui<Self>) -> Node {
        div().size_full().bg(self.0.clone()).into_node()
    }
}

#[test]
fn frame_31_evicts_frame_1_and_history_is_window_local() {
    let mut app = AppContext::new();
    let source = app.signal(0u8);
    let input = source.clone();
    let memo = app.memo(move |cx| Color::rgb(input.get(cx).unwrap(), 7, 18));
    let root = AnyView::from_view(app.new_entity(|_| Panel(memo)));
    let new_window = || WindowContext::new(Size::new(120., 120.), 1.);
    let (mut a, mut b) = (new_window(), new_window());
    let mut fonts = MonospaceEstimateMeasurer;
    let _ = b.render_root(&root, &mut app, &mut fonts);
    for i in 0..100u8 {
        source.set(i, &mut app);
        let _ = a.render_root(&root, &mut app, &mut fonts);
        let history = a.inspector_history();
        let last = history.latest().unwrap();
        assert_eq!(last.frame_id, u64::from(i) + 1);
        assert_eq!(
            history.len(),
            (usize::from(i) + 1).min(InspectorHistory::CAPACITY)
        );
        if i == 0 {
            assert_eq!(last.report.fallback, Some(FallbackReason::InitialMount));
        } else {
            assert_eq!(last.report.fallback, None);
            assert_eq!(last.report.scene_bytes_copied, 0);
            assert_eq!(last.changes.slots, 1);
            assert!(
                last.trace
                    .iter()
                    .any(|t| !t.source.is_empty() && !t.memos.is_empty() && t.slot.is_some())
            );
        }
        if i == 30 {
            assert_eq!(history.iter().next().unwrap().frame_id, 2);
        }
    }
    assert_eq!(a.inspector_history().iter().next().unwrap().frame_id, 71);
    assert_eq!(b.inspector_history().len(), 1);
    a.unmount(&mut app);
    assert!(a.inspector_history().is_empty());
    assert_eq!(b.inspector_history().len(), 1);
}

#[test]
fn history_is_isolated_per_window() {
    let mut app = AppContext::new();
    let source = app.signal(0u8);
    let input = source.clone();
    let memo = app.memo(move |cx| Color::rgb(input.get(cx).unwrap(), 1, 2));
    let root = AnyView::from_view(app.new_entity(|_| Panel(memo)));
    let (mut a, mut b) = (
        WindowContext::new(Size::new(120., 120.), 1.),
        WindowContext::new(Size::new(120., 120.), 1.),
    );
    let mut fonts = MonospaceEstimateMeasurer;
    let _ = a.render_root(&root, &mut app, &mut fonts);
    let _ = b.render_root(&root, &mut app, &mut fonts);
    source.set(9, &mut app);
    let _ = a.render_root(&root, &mut app, &mut fonts);
    assert_eq!(a.inspector_history().len(), 2);
    assert_eq!(b.inspector_history().len(), 1);
}

#[test]
fn arbitrary_diff_and_evicted_selection_return_to_live() {
    use meneau_core::InputKey;
    use meneau_ui::runtime::devtools::Timeline;
    let mut app = AppContext::new();
    let source = app.signal(0u8);
    let input = source.clone();
    let memo = app.memo(move |cx| Color::rgb(input.get(cx).unwrap(), 10, 30));
    let root = AnyView::from_view(app.new_entity(|_| Panel(memo)));
    let mut w = WindowContext::new(Size::new(48., 48.), 1.);
    for i in 0..30u8 {
        source.set(i, &mut app);
        let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    }
    let history = w.inspector_history();
    let mut timeline = Timeline::default();
    timeline.navigate(InputKey::Home, history);
    timeline.navigate(InputKey::Enter, history);
    assert_eq!(timeline.baseline(), Some(1));
    timeline.navigate(InputKey::ArrowRight, history);
    assert_eq!(timeline.selected(history).unwrap().frame_id, 2);
    timeline.navigate(InputKey::ArrowLeft, history);
    assert_eq!(timeline.selected(history).unwrap().frame_id, 1);
    let diff = history.diff(8, 23).unwrap();
    assert!(diff.semantics.is_empty());
    assert_eq!(diff.commands.len(), 1);
    assert_eq!(
        diff.commands[0].before,
        history.diff(23, 8).unwrap().commands[0].after
    );
    w.browsing_inspector();
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    assert!(w.inspector_history().get(1).is_some());
    source.set(35, &mut app);
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    let history = w.inspector_history();
    timeline.reconcile(history);
    assert_eq!(timeline.baseline(), None);
    assert_eq!(timeline.selected(history).unwrap().frame_id, 31);
    assert!(history.diff(1, 30).is_err());
}

#[test]
fn diamond_preserves_both_paths_and_counts_shared_nodes_once() {
    let mut app = AppContext::new();
    let source = app.signal(0u8);
    let branch = |app: &mut AppContext, offset| {
        let input = source.clone();
        app.memo(move |cx| input.get(cx).unwrap() + offset)
    };
    let a = branch(&mut app, 1u8);
    let b = branch(&mut app, 2u8);
    let name = |id: SlotId| format!("Memo {}", id.raw_key());
    let (left, right) = (name(a.id()), name(b.id()));
    let c = app.memo(move |cx| Color::rgb(a.get(cx).unwrap(), b.get(cx).unwrap(), 0));
    let shared = name(c.id());
    let root = AnyView::from_view(app.new_entity(|_| Panel(c)));
    let mut w = WindowContext::new(Size::new(20., 20.), 1.);
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    source.set(4, &mut app);
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    let frame = w.inspector_history().latest().unwrap();
    assert_eq!(frame.changes.sources, 1);
    assert_eq!(frame.changes.memos, 3);
    assert_eq!(frame.changes.slots, 1);
    assert_eq!(frame.trace.len(), 2);
    for parent in [left, right] {
        assert!(frame.trace.iter().any(|trace| trace.source
            == format!("Signal {}", source.id().raw_key())
            && trace.memos == [parent.clone(), shared.clone()]
            && trace.slot.is_some()));
    }
}
