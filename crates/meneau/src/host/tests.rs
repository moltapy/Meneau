use super::window_host::scale_input_to_logical;
use meneau_core::{InputEvent, Point, PointerContact, PointerEvent, PointerId, ScrollDelta};
#[test]
fn the_host_keeps_a_pixel_scroll_delta_logical_at_two_times() {
    // `convert_scroll` already divided the platform's physical pixel delta by
    // the scale factor, so the host must pass it on unchanged. Dividing it a
    // second time made a trackpad scroll half as far as the fingers moved on
    // a 2x display.
    assert_eq!(
        scale_input_to_logical(
            InputEvent::Scroll(ScrollDelta::Pixels { x: 120.0, y: -80.0 }),
            2.0
        ),
        InputEvent::Scroll(ScrollDelta::Pixels { x: 120.0, y: -80.0 })
    );
    // A line delta is not a distance, so no scale factor applies to it.
    assert_eq!(
        scale_input_to_logical(
            InputEvent::Scroll(ScrollDelta::Lines { x: 1.0, y: -2.0 }),
            2.0
        ),
        InputEvent::Scroll(ScrollDelta::Lines { x: 1.0, y: -2.0 })
    );
}

#[test]
fn the_host_scales_a_pointer_position_into_logical_pixels() {
    let event = scale_input_to_logical(
        InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position: Point::new(200.0, 100.0),
            contact: PointerContact::NONE,
        }),
        2.0,
    );
    let InputEvent::Pointer(PointerEvent::Moved { position, .. }) = event else {
        panic!("the pointer event keeps its variant");
    };
    assert_eq!(position, Point::new(100.0, 50.0));

    // A scale factor the platform reports as unusable must not divide by
    // zero, and the guard keeps the result finite.
    let event = scale_input_to_logical(
        InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position: Point::new(100.0, 100.0),
            contact: PointerContact::NONE,
        }),
        0.0,
    );
    let InputEvent::Pointer(PointerEvent::Moved { position, .. }) = event else {
        panic!("the pointer event keeps its variant");
    };
    assert!(position.x.is_finite() && position.y.is_finite());
}

use super::*;
use meneau_ui::runtime::{TaskScope, VirtualClock};
use std::{cell::Cell, rc::Rc, time::Duration};

#[test]
fn deferred_close_merges_quit_and_rejects_stale_answers() {
    let app = AppContext::new();
    let handle = AppHandle::new(app.wake_handle());
    let first = WindowId {
        raw: 1,
        generation: 1,
    };
    let second = WindowId {
        raw: 2,
        generation: 1,
    };
    let lease = TrayLeaseId::issue().unwrap();
    handle.register(first);
    handle.register(second);
    handle.request_close(first);
    let request = handle.begin(first, Some(lease)).unwrap();
    handle.request_close(first);
    assert!(handle.begin(first, Some(lease)).is_none());
    assert!(handle.finish(first, Some(lease)).is_none());
    handle.quit();
    assert_eq!(
        handle.begin(second, None).unwrap().intent,
        CloseIntent::QuitApp
    );
    assert!(handle.resolve_close(request.ticket, CloseDecision::HideToTray(lease)));
    assert!(!handle.resolve_close(request.ticket, CloseDecision::Allow));
    assert_eq!(
        handle.finish(first, Some(lease)),
        Some(CloseDecision::KeepOpen)
    );
    handle.request_close(first);
    let request = handle.begin(first, Some(lease)).unwrap();
    assert!(handle.resolve_close(request.ticket, CloseDecision::HideToTray(lease)));
    assert_eq!(handle.finish(first, None), Some(CloseDecision::KeepOpen));
    handle.request_close(first);
    let request = handle.begin(first, None).unwrap();
    handle.remove(first);
    handle.register(WindowId {
        generation: 2,
        ..first
    });
    assert!(!handle.resolve_close(request.ticket, CloseDecision::Allow));
}

use meneau_ui::runtime::{AnyView, IntoNode, Node, Ui, View, WindowContext, div};
use meneau_window::{WindowView, can_present};
use std::cell::RefCell;
struct Root;
impl View for Root {
    fn view(&self, _: &Ui<Self>) -> Node {
        div().into_node()
    }
}
fn headless(shared: &Rc<RefCell<DesktopSession>>) -> WindowHost {
    let mut session = shared.borrow_mut();
    let id = WindowId {
        raw: next_id(),
        generation: 1,
    };
    let scope = session.core.open(id);
    let root = AnyView::from_view(session.core.app.new_entity(|_| Root));
    drop(session);
    let window = WindowContext::new(meneau_core::Size::new(400., 300.), 1.);
    WindowHost::shared(shared.clone(), id, scope, window, root, false)
}

#[test]
fn g15_two_minimized_windows_keep_updates_and_coalesce_suspend() {
    let origin = Instant::now();
    let clock = VirtualClock::new(origin);
    let mut app = AppContext::with_clock(clock.clone());
    let ticks = Rc::new(Cell::new(0));
    let count = ticks.clone();
    let period = Duration::from_secs(15);
    let _timer = app.interval(TaskScope::App, period, move |app| {
        count.set(count.get() + 1);
        app.request_redraw();
    });
    let sender = app.wake_handle();
    let shared = Rc::new(RefCell::new(DesktopSession::new(
        app,
        Hooks::default(),
        None,
    )));
    let mut a = headless(&shared);
    let mut b = headless(&shared);
    assert_eq!(a.update(origin), Some(origin + period));
    for window in shared.borrow().windows.values() {
        sender
            .post(
                TaskScope::Window(window.scope),
                meneau_ui::runtime::Delivery::Critical,
                Some(origin + Duration::from_secs(1)),
                |_| panic!("expired command"),
            )
            .unwrap();
    }
    let mut presents = 0;
    for n in 1..=4 {
        clock.advance(period);
        assert_eq!(a.update(clock.now()), Some(clock.now() + period));
        assert_eq!(b.update(clock.now()), None);
        for window in [&a, &b] {
            if window.needs_redraw() && can_present(false, false, Some(true), (400, 300)) {
                presents += 1;
            }
        }
        assert_eq!(ticks.get(), n);
    }
    assert_eq!(presents, 0);
    assert_eq!(clock.now() - origin, Duration::from_secs(60));
    assert!(can_present(false, false, Some(false), (400, 300)));
    drop(a);
    assert_eq!(b.update(clock.now()), Some(clock.now() + period));
    clock.advance(Duration::from_secs(600));
    b.update(clock.now());
    b.update(clock.now());
    assert_eq!(ticks.get(), 5);
    drop(b);
    let mut session = shared.borrow_mut();
    session.core.app.flush_effects();
    assert_eq!(session.core.app.live_slot_count(), 0);
}

#[test]
fn deferred_window_close_cancels_results_before_the_next_delivery() {
    let ticket = Rc::new(Cell::new(None));
    let out = ticket.clone();
    let hooks = Hooks {
        close: Some(Box::new(move |req, _| {
            out.set(Some(req.ticket));
            CloseDecision::Defer(req.ticket)
        })),
        ..Default::default()
    };
    let shared = Rc::new(RefCell::new(DesktopSession::new(
        AppContext::new(),
        hooks,
        None,
    )));
    let mut a = headless(&shared);
    let mut b = headless(&shared);
    let scope = shared.borrow().windows.values().next_back().unwrap().scope;
    assert!(!b.on_close_requested());
    a.update(Instant::now());
    let h = shared.borrow().core.handle.clone();
    assert!(h.resolve_close(ticket.get().unwrap(), CloseDecision::Allow));
    shared
        .borrow()
        .core
        .app
        .wake_handle()
        .post(
            TaskScope::Window(scope),
            meneau_ui::runtime::Delivery::Critical,
            None,
            |_| panic!("closed"),
        )
        .unwrap();
    a.update(Instant::now());
    assert!(!h.resolve_close(ticket.get().unwrap(), CloseDecision::KeepOpen));
}

#[test]
fn g08_any_view_rejects_a_foreign_root_before_render() {
    struct Foreign;
    impl View for Foreign {
        fn view(&self, _: &Ui<Self>) -> Node {
            panic!("foreign render")
        }
    }
    let mut a = AppContext::new();
    let mut b = AppContext::new();
    let x = AnyView::from_view(a.new_entity(|_| Foreign));
    let y = AnyView::from_view(b.new_entity(|_| Foreign));
    assert!(x != y);
    b.clear_frame_dirty();
    let mut window = WindowContext::new(meneau_core::Size::new(10., 10.), 1.);
    let scene = window.render_root(&x, &mut b, &mut CosmicTextEngine::new());
    assert!(scene.is_empty());
    assert!(!b.needs_redraw());
}

#[test]
fn tray_loss_delivers_the_event_and_clears_hidden_windows() {
    let notified = Rc::new(Cell::new(false));
    let observed = notified.clone();
    let lease = TrayLeaseId::issue().unwrap();
    let hooks = Hooks {
        update: Some(Box::new(move |_, update| {
            observed.set(
                update.tray.is_none() && update.tray_events == [TrayEvent::Invalidated(lease)],
            );
        })),
        ..Default::default()
    };
    let shared = Rc::new(RefCell::new(DesktopSession::new(
        AppContext::new(),
        hooks,
        None,
    )));
    let mut host = headless(&shared);
    let id = *shared.borrow().windows.keys().next().unwrap();
    shared.borrow_mut().hidden.insert(id);
    shared
        .borrow()
        .core
        .handle
        .tray_event(TrayEvent::Invalidated(lease));
    host.update(Instant::now());
    assert!(notified.get());
    assert!(shared.borrow().hidden.is_empty());
}

#[test]
fn window_update_releases_the_session_borrow_and_targets_each_window() {
    let calls = Rc::new(RefCell::new(vec![]));
    let seen = calls.clone();
    let hooks = Hooks {
        window_update: Some(Box::new(move |w| {
            seen.borrow_mut().push(w.id());
            assert!(w.handle().is_none());
            w.set_ui_scale(1.25);
            let id = meneau_ui::runtime::FocusId::new();
            w.focus(id);
            assert_eq!(w.focus(meneau_ui::runtime::FocusId::new()), Some(id));
            w.dispatch(meneau_core::WindowInput::from_platform(InputEvent::Text(
                "input".into(),
            )));
        })),
        ..Default::default()
    };
    let shared = Rc::new(RefCell::new(DesktopSession::new(
        AppContext::new(),
        hooks,
        None,
    )));
    let mut first = headless(&shared);
    let mut second = headless(&shared);
    first.update(Instant::now());
    second.update(Instant::now());
    assert_eq!(first.ui_scale(), 1.25);
    assert_eq!(second.ui_scale(), 1.25);
    assert_eq!(
        *calls.borrow(),
        shared.borrow().windows.keys().copied().collect::<Vec<_>>()
    );
}

#[cfg(feature = "ui-testing")]
#[test]
fn read_only_root_uses_the_session_scope_and_drops_with_its_host() {
    use meneau_ui::runtime::{IntoNode, Node, Ui, View};
    struct ReadOnly(Rc<Cell<usize>>);
    impl View for ReadOnly {
        fn view(&self, ui: &Ui<Self>) -> Node {
            assert!(ui.viewport().width > 0.);
            self.0.set(self.0.get() + 1);
            div().size_full().into_node()
        }
    }
    let session = Rc::new(RefCell::new(DesktopSession::new(
        AppContext::new(),
        Hooks::default(),
        None,
    )));
    let count = Rc::new(Cell::new(0));
    let mut host = application::make_host(&session, &WindowSpec::new("M3"), false, |_, w, cx| {
        assert!(w.task_scope().is_some());
        AnyView::from_view(cx.new_entity(|_| ReadOnly(count.clone())))
    });
    assert_eq!(session.borrow().windows.len(), 1);
    host.prepare(&mut CosmicTextEngine::new()).unwrap();
    assert_eq!(count.get(), 1);
    drop(host);
    assert_eq!(session.borrow().windows.len(), 0);
    {
        let app = &mut session.borrow_mut().core.app;
        app.flush_effects();
        assert_eq!(app.live_slot_count(), 0);
    }
}

#[test]
fn tray_error_callback_receives_spawn_failure() {
    let errors = Rc::new(RefCell::new(Vec::new()));
    let captured = errors.clone();
    let hooks = Hooks {
        tray_error: Some(Box::new(move |error| captured.borrow_mut().push(error))),
        ..Default::default()
    };
    let bad_tray = TraySpec::new("Test", Vec::new(), 0, 0);
    let session = DesktopSession::new(AppContext::new(), hooks, Some(bad_tray));
    assert!(session.tray.is_none());
    assert_eq!(errors.borrow().len(), 1);
}

#[test]
fn quit_requested_coordinates_keep_open_defer_and_allow_across_windows() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let deferred = Rc::new(Cell::new(None));
    let seen_cb = seen.clone();
    let deferred_cb = deferred.clone();
    let keep_first = Rc::new(Cell::new(true));
    let keep_first_cb = keep_first.clone();
    let first_id = Rc::new(Cell::new(None));
    let second_id = Rc::new(Cell::new(None));
    let first_id_cb = first_id.clone();
    let second_id_cb = second_id.clone();
    let hooks = Hooks {
        close: Some(Box::new(move |req, _| {
            seen_cb.borrow_mut().push((req.window, req.intent));
            if Some(req.window) == first_id_cb.get() && keep_first_cb.get() {
                CloseDecision::KeepOpen
            } else if Some(req.window) == second_id_cb.get() && deferred_cb.get().is_none() {
                deferred_cb.set(Some(req.ticket));
                CloseDecision::Defer(req.ticket)
            } else {
                CloseDecision::Allow
            }
        })),
        ..Default::default()
    };
    let shared = Rc::new(RefCell::new(DesktopSession::new(
        AppContext::new(),
        hooks,
        None,
    )));
    let mut a = headless(&shared);
    let mut b = headless(&shared);
    let ids: Vec<WindowId> = shared.borrow().windows.keys().copied().collect();
    assert_eq!(ids.len(), 2);
    let (id_a, id_b) = (ids[0], ids[1]);
    first_id.set(Some(id_a));
    second_id.set(Some(id_b));

    // Simulate Cmd+Q / Quit menu arriving at WindowHost: never closes immediately.
    assert!(!a.on_quit_requested());
    a.update(Instant::now());
    b.update(Instant::now());
    assert_eq!(
        *seen.borrow(),
        vec![(id_a, CloseIntent::QuitApp), (id_b, CloseIntent::QuitApp),]
    );
    // Window 1 stayed open (KeepOpen) and Window 2 is still deferred.
    let ticket = deferred.get().expect("window 2 deferred ticket");
    let handle = shared.borrow().core.handle.clone();
    assert!(handle.resolve_close(ticket, CloseDecision::Allow));
    b.update(Instant::now());
    // Window 2 is now closed (removed from handle), while Window 1 stays registered.
    handle.request_close(id_b);
    assert!(handle.begin(id_b, None).is_none());
    // Second quit with Window 1 now allowing close removes Window 1 as well.
    keep_first.set(false);
    assert!(!a.on_quit_requested());
    a.update(Instant::now());
    assert_eq!(seen.borrow().len(), 3);
    assert_eq!(seen.borrow()[2], (id_a, CloseIntent::QuitApp));
    handle.request_close(id_a);
    assert!(handle.begin(id_a, None).is_none());
}

#[test]
fn background_policy_follows_theme_for_default_opaque_and_preserves_explicit_and_transparent() {
    let dark = meneau_theme::Theme::dark();
    let dark_rgb = [dark.background.r, dark.background.g, dark.background.b];

    // S13: default opaque window uses Theme.background and FollowTheme policy.
    let (opaque_opt, opaque_policy) =
        application::resolve_window_options(WindowSpec::new("Default"), dark_rgb);
    assert_eq!(opaque_opt.background, Some(dark_rgb));
    assert_eq!(
        opaque_policy,
        BackgroundPolicy::FollowTheme { last_rgb: dark_rgb }
    );

    // S14: explicit background is preserved and Fixed.
    let explicit_rgb = [12, 34, 56];
    let (exp_opt, exp_policy) = application::resolve_window_options(
        WindowSpec::new("Explicit").with_background(explicit_rgb),
        dark_rgb,
    );
    assert_eq!(exp_opt.background, Some(explicit_rgb));
    assert_eq!(exp_policy, BackgroundPolicy::Fixed);

    // S15: transparent window without explicit background does not force an opaque clear color.
    let (trans_opt, trans_policy) = application::resolve_window_options(
        WindowSpec::new("Transparent").with_transparent(true),
        dark_rgb,
    );
    assert_eq!(trans_opt.background, None);
    assert_eq!(trans_policy, BackgroundPolicy::Fixed);
}

#[test]
fn application_builders_configure_background_and_motion_preference() {
    let custom_bg = meneau_core::Color::rgb(21, 42, 84);
    let _app = Application::new()
        .background(custom_bg)
        .motion_preference(meneau_ui::MotionPreference::Reduced);
}
