#![cfg(feature = "ui-testing")]
use meneau::{
    CloseDecision,
    prelude::*,
    testing::{TestError, TestOptions, TestSession},
};
use std::{cell::Cell, rc::Rc};

struct Panel(Signal<Color>);
impl View for Panel {
    fn view(&self, _: &Ui<Self>) -> Node {
        div()
            .size_full()
            .child(div().w(20.).h(12.).bg(self.0.clone()))
            .into_node()
    }
}

#[test]
fn viewport_dpi_shared_updates_and_present_retry() {
    let mut session = TestSession::with_options(
        TestOptions::new()
            .with_viewport(Size::new(96., 48.))
            .with_scale_factor(1.5),
    )
    .unwrap();
    let color = session.update(|app| app.signal(Color::BLACK));
    let a = session.mount(Panel(color.clone())).unwrap();
    let b = session
        .open_view(|app| app.new_entity(|_| Panel(color.clone())))
        .unwrap();
    let png = session.screenshot_png(a).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png[16..24], &[0, 0, 0, 144, 0, 0, 0, 72]);
    session.update(|app| color.set(Color::WHITE, app));
    let retry = session.present(a, false).unwrap();
    assert_eq!(retry.paint_slots_changed, 1);
    assert!(matches!(
        session.snapshot(a),
        Err(TestError::FrameUnavailable)
    ));
    let report = session.pump(b).unwrap();
    assert_eq!(report.paint_slots_changed, 1);
    assert_eq!(
        (
            report.views_rebuilt,
            report.layout_passes,
            report.nodes_laid_out,
            report.scene_bytes_copied,
            report.full_scene_clones
        ),
        (0, 0, 0, 0, 0)
    );
    assert!(!session.pump(a).unwrap().damage.is_none());
    session.run_until_idle(4).unwrap();
    assert_ne!(png, session.screenshot_png(a).unwrap());
    assert_eq!(
        session.screenshot_png(a).unwrap(),
        session.screenshot_png(b).unwrap()
    );
}

#[test]
fn deferred_close_reject_then_approve_discards_accepted_critical() {
    let mut session = TestSession::new().unwrap();
    let id = session
        .open_view(|app| {
            let color = app.signal(Color::WHITE);
            app.new_entity(|_| Panel(color))
        })
        .unwrap();
    let ticket = Rc::new(Cell::new(None));
    let out = ticket.clone();
    session.on_close_requested(move |req| {
        out.set(Some(req.ticket));
        CloseDecision::Defer(req.ticket)
    });
    session.close(id).unwrap();
    let first = ticket.get().unwrap();
    assert!(session.resolve_close(first, CloseDecision::KeepOpen));
    assert_eq!(session.window_count(), 1);
    session.close(id).unwrap();
    assert!(!session.resolve_close(first, CloseDecision::Allow));
    let scope = session.task_scope(id).unwrap();
    session.update(|app| {
        app.wake_handle()
            .post(scope, Delivery::Critical, None, |_| {
                panic!("dead UI mutation")
            })
            .unwrap()
    });
    assert!(session.resolve_close(ticket.get().unwrap(), CloseDecision::Allow));
    assert!(matches!(session.pump(id), Err(TestError::WindowClosed)));
    let stats = session.update(|app| app.wake_stats());
    assert_eq!(
        (
            stats.accepted,
            stats.delivered,
            stats.pending,
            stats.cancelled_after_accept
        ),
        (1, 0, 0, 1)
    );
}

#[test]
fn malformed_fonts_and_report_directory_are_rejected_before_mount() {
    assert!(matches!(
        TestSession::with_options(TestOptions::new().with_fonts(vec![vec![0; 32]])),
        Err(TestError::InvalidFonts)
    ));
    assert!(matches!(
        TestSession::with_options(TestOptions::new().with_run_id("../outside")),
        Err(TestError::InvalidOptions)
    ));
}

#[test]
fn semantic_actions_commit_before_assertions() {
    struct Counter(u32);
    impl View for Counter {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .key("counter")
                .accessibility(
                    Accessibility::new(AccessibilityRole::Button).label(self.0.to_string()),
                )
                .on_activate(ui.action(|model, tx| {
                    model.0 += 1;
                    tx.notify()
                }))
                .into_node()
        }
    }
    let mut session = TestSession::new().unwrap();
    let id = session.mount(Counter(0)).unwrap();
    session.assert_text(id, "counter", "0").unwrap();
    session.click(id, "counter").unwrap();
    session.assert_text(id, "counter", "1").unwrap();
    session
        .assert_frame_report(id, |r| r.views_rebuilt == 1)
        .unwrap();
    assert!(session.assert_text(id, "counter", "0").is_err());
    assert!(
        session
            .assert_frame_report(id, |r| r.views_rebuilt == 0)
            .is_err()
    );
}
