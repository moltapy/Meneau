use meneau_core::{Color, SceneCommand, Size};
use meneau_ui::runtime::*;

struct Panel(Reactive<Color>);
impl View for Panel {
    fn view(&self, _: &Ui<Self>) -> Node {
        div().size_full().bg(self.0.clone()).into_node()
    }
}
fn win() -> WindowContext {
    WindowContext::new(Size::new(100., 100.), 1.)
}
fn prepare(w: &mut WindowContext, cx: &mut AppContext, root: &AnyView) -> FrameOutput {
    cx.clear_frame_dirty();
    w.render_root_incremental(root, cx, &mut MonospaceEstimateMeasurer)
}
fn fixture(
    memo: bool,
) -> (
    AppContext,
    Signal<Color>,
    AnyView,
    WindowContext,
    WindowContext,
) {
    let mut app = AppContext::new();
    let source = app.signal(Color::BLACK);
    let signal = source.clone();
    let binding = if memo {
        app.memo(move |cx| signal.get(cx).unwrap()).into()
    } else {
        signal.into()
    };
    let root = AnyView::from_view(app.new_entity(|_| Panel(binding)));
    let (mut a, mut b) = (win(), win());
    for w in [&mut a, &mut b] {
        let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    }
    (app, source, root, a, b)
}
fn shared(reverse: bool, memo: bool) {
    let (mut app, source, root, mut a, mut b) = fixture(memo);
    if reverse {
        std::mem::swap(&mut a, &mut b);
    }
    source.set(Color::WHITE, &mut app);
    let first = prepare(&mut a, &mut app, &root);
    assert_eq!(first.report.paint_slots_changed, 1);
    assert!(b.has_pending_frame(&app));
    a.acknowledge_frame(&mut app, first.token);
    assert!(b.has_pending_frame(&app));
    let second = prepare(&mut b, &mut app, &root);
    assert_eq!(second.report.paint_slots_changed, 1);
    assert_ne!(first.token, second.token);
    b.acknowledge_frame(&mut app, second.token);
    assert!(!a.has_pending_frame(&app) && !b.has_pending_frame(&app));
}
#[test]
fn shared_signal_a_then_b() {
    shared(false, false)
}
#[test]
fn shared_signal_b_then_a() {
    shared(true, false)
}
#[test]
fn shared_memo_two_windows() {
    shared(true, true)
}

#[test]
fn failed_present_preserves_changes() {
    let (mut app, source, root, mut a, _) = fixture(false);
    source.set(Color::WHITE, &mut app);
    let first = prepare(&mut a, &mut app, &root);
    a.retry_frame(&mut app, first.token);
    assert!(a.has_pending_frame(&app));
    let second = prepare(&mut a, &mut app, &root);
    assert!(
        second
            .scene
            .iter_commands()
            .any(|c| matches!(c, SceneCommand::FillRect{color,..} if *color==Color::WHITE))
    );
    a.acknowledge_frame(&mut app, first.token);
    a.retry_frame(&mut app, second.token);
    assert!(a.has_pending_frame(&app));
}

#[test]
fn hidden_window_coalesces_updates() {
    let (mut app, source, root, mut a, mut b) = fixture(true);
    for v in 1..=20 {
        source.set(Color::rgb(v, 0, 0), &mut app);
        let output = prepare(&mut a, &mut app, &root);
        a.acknowledge_frame(&mut app, output.token);
    }
    let frame = prepare(&mut b, &mut app, &root);
    assert_eq!(frame.report.paint_slots_changed, 1);
    assert!(
        frame
            .scene
            .iter_commands()
            .any(|c| matches!(c, SceneCommand::FillRect{color,..} if *color==Color::rgb(20,0,0)))
    );
}

#[test]
fn write_during_prepare_survives() {
    struct Writer(Signal<Color>);
    impl View for Writer {
        fn view(&self, cx: &Ui<Self>) -> Node {
            observe_bounds(
                "write",
                div().size_full().bg(self.0.clone()),
                cx.action_with(|model, _, tx| {
                    tx.set(&model.0, Color::WHITE).unwrap();
                }),
            )
        }
    }
    let mut app = AppContext::new();
    let signal = app.signal(Color::BLACK);
    let root = AnyView::from_view(app.new_entity(|_| Writer(signal.clone())));
    let mut a = win();
    let first = prepare(&mut a, &mut app, &root);
    a.acknowledge_frame(&mut app, first.token);
    assert!(a.has_pending_frame(&app));
    let second = prepare(&mut a, &mut app, &root);
    signal.set(Color::BLACK, &mut app);
    a.acknowledge_frame(&mut app, second.token);
    assert_eq!(
        prepare(&mut a, &mut app, &root).report.paint_slots_changed,
        1
    );
}

#[test]
fn same_entity_different_window_mounts() {
    let (mut app, source, root, mut a, mut b) = fixture(false);
    let scope = app.open_window_scope();
    b.bind_scope(scope);
    let _ = b.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    assert!(!app.window_needs_redraw(scope));
    source.set(Color::WHITE, &mut app);
    assert!(app.window_needs_redraw(scope));
    app.close_window_scope(scope);
    assert!(!app.window_needs_redraw(scope));
    assert_eq!(
        prepare(&mut a, &mut app, &root).report.paint_slots_changed,
        1
    );
}

#[test]
fn prepare_does_not_consume_sibling_window() {
    let (mut app, source, root, mut a, b) = fixture(false);
    source.set(Color::WHITE, &mut app);
    let first = prepare(&mut a, &mut app, &root);
    assert!(b.has_pending_frame(&app));
    a.acknowledge_frame(&mut app, first.token);
    assert!(b.has_pending_frame(&app));
}

#[test]
fn headless_window_identity_is_unique() {
    let (mut app, source, root, mut a, mut b) = fixture(false);
    source.set(Color::WHITE, &mut app);
    let first = prepare(&mut a, &mut app, &root);
    assert!(b.has_pending_frame(&app));
    let second = prepare(&mut b, &mut app, &root);
    assert_ne!(first.token, second.token);
    a.acknowledge_frame(&mut app, first.token);
    b.retry_frame(&mut app, second.token);
    assert!(!a.has_pending_frame(&app));
    assert!(b.has_pending_frame(&app));
}
