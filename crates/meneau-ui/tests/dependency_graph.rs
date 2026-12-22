//! Public checks for mount-scoped dependency replacement and arena reclamation.
use meneau_core::{Color, Size};
use meneau_ui::runtime::*;

struct Branch(Signal<u8>, Signal<Color>, Signal<Color>);
impl View for Branch {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let root = div().size_full();
        match ui.get(&self.0) {
            Some(0) => root.bg(self.1.clone()),
            Some(1) => root.bg(self.2.clone()),
            _ => root,
        }
        .into_node()
    }
}
fn switch(next: u8) {
    let mut cx = AppContext::new();
    let mut w = WindowContext::new(Size::new(60., 60.), 1.);
    let select = cx.signal(0);
    let a = cx.signal(Color::BLACK);
    let b = cx.signal(Color::BLACK);
    let root = AnyView::from_view(cx.new_entity(|_| Branch(select.clone(), a.clone(), b.clone())));
    let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    select.set(next, &mut cx);
    let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    a.set(Color::WHITE, &mut cx);
    assert!(!w.has_pending_frame(&cx));
    b.set(Color::WHITE, &mut cx);
    assert_eq!(w.has_pending_frame(&cx), next == 1);
}
#[test]
fn replace_reads_unsubscribes_stale_sources() {
    switch(1)
}
#[test]
fn empty_reads_remove_all_edges() {
    switch(2)
}

#[test]
fn peek_does_not_subscribe() {
    let mut cx = AppContext::new();
    let signal = cx.signal(1u8);
    let input = signal.clone();
    let memo = cx.memo(move |cx| *input.peek(cx).unwrap());
    signal.set(2, &mut cx);
    assert_eq!(memo.get(&cx), Some(1));
}

#[test]
fn dropped_memo_releases_edges() {
    let mut cx = AppContext::new();
    let input = cx.signal(12);
    let memo = cx.memo(move |app| input.get(app));
    assert_eq!(cx.live_slot_count(), 2);
    drop(memo);
    cx.collect_garbage();
    assert_eq!(cx.live_slot_count(), 0);
}

#[test]
fn recycled_slot_rejects_old_identity() {
    let mut cx = AppContext::new();
    let input = cx.signal(1);
    let weak = input.downgrade();
    drop(input);
    cx.collect_garbage();
    let next = cx.signal(1);
    assert_ne!(next.id(), weak.id());
    assert!(weak.upgrade(&cx).is_none());
}

#[test]
fn window_drop_releases_graph() {
    let mut cx = AppContext::new();
    let mut w = WindowContext::new(Size::new(60., 60.), 1.);
    let select = cx.signal(0);
    let a = cx.signal(Color::BLACK);
    let branch = cx.new_entity(|_| Branch(select.clone(), a.clone(), a.clone()));
    let root = AnyView::from_view(branch.clone());
    let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    drop(w);
    cx.collect_garbage();
    cx.clear_frame_dirty();
    select.set(1, &mut cx);
    assert!(!cx.dirty_views().contains(&branch.id()));
}

#[test]
fn weak_signal_expiry_invalidates_memos_and_bound_consumers() {
    struct Output(Memo<Color>);
    impl View for Output {
        fn view(&self, _: &Ui<Self>) -> Node {
            div().size_full().bg(self.0.clone()).into_node()
        }
    }
    let mut app = AppContext::new();
    let input = app.signal(42u8);
    let weak = input.downgrade();
    let memo = app.memo(move |cx| weak.upgrade(cx).and_then(|s| s.get(cx)).unwrap_or(0));
    let value = memo.clone();
    let color = app.memo(move |cx| Color::rgb(value.get(cx).unwrap(), 0, 0));
    let root = AnyView::from_view(app.new_entity(|_| Output(color)));
    let mut w = WindowContext::new(Size::new(20., 20.), 1.);
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    app.clear_frame_dirty();
    assert_eq!(memo.get(&app), Some(42));
    drop(input);
    app.collect_garbage();
    assert_eq!(memo.get(&app), Some(0));
    assert!(app.needs_redraw());
    assert!(w.has_pending_frame(&app));
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    assert_eq!(w.last_frame_report().unwrap().paint_slots_changed, 1);
}
