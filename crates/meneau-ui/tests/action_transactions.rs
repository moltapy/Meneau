//! A01–A14, through real pointer, key and non-input dispatch.
use meneau_core::{
    ClickCount, InputEvent, InputKey, KeyState, Modifiers, Point, PointerButton, PointerEvent,
    PointerId, Size,
};
use meneau_ui::runtime::*;
use std::{cell::RefCell, rc::Rc};

fn window() -> WindowContext {
    WindowContext::new(Size::new(200., 100.), 1.)
}
fn mount<V: View>(w: &mut WindowContext, cx: &mut AppContext, v: &Entity<V>) {
    let _ = w.render_root(
        &AnyView::from_view(v.clone()),
        cx,
        &mut MonospaceEstimateMeasurer,
    );
}
fn click(w: &mut WindowContext, cx: &mut AppContext) {
    let position = Point::new(8., 10.);
    let button = PointerButton::Left;
    let click_count = ClickCount::SINGLE;
    let pointer_id = PointerId::MOUSE;
    for p in [
        PointerEvent::Pressed {
            position,
            button,
            click_count,
            pointer_id,
            contact: Default::default(),
        },
        PointerEvent::Released {
            position,
            button,
            click_count,
            pointer_id,
            contact: Default::default(),
        },
    ] {
        w.dispatch_input(InputEvent::Pointer(p), cx);
    }
}

struct Counter {
    count: u32,
    child: Entity<i32>,
    value: Signal<i32>,
    foreign: Signal<i32>,
}
impl EventEmitter<u32> for Counter {}
impl View for Counter {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .size_full()
            .on_activate(ui.action(|model, tx| {
                model.count += 1;
                tx.notify();
                tx.entity_context().notify();
                tx.entity_context().app().clear_frame_dirty();
                assert!(tx.entity_context().app().needs_redraw());
                tx.notify();
                assert_eq!(tx.set(&model.value, 5), Ok(false));
                assert_eq!(
                    tx.set(&model.foreign, 42),
                    Err(ActionError::ForeignApplication)
                );
                assert_eq!(tx.global::<u32>(), Some(&13));
                tx.emit(1);
                tx.update(&model.child, |child, inner| {
                    *child += 1;
                    inner.entity_context().notify();
                    inner.notify();
                    assert_eq!(
                        inner.update(&model.child, |_, _| ()),
                        Err(ActionError::ReentrantUpdate)
                    );
                })
                .unwrap();
                tx.emit(2);
                model.count += 10;
            }))
            .into_node()
    }
}

#[test]
fn one_click_coalesces_nested_notifications_then_delivers_events_in_order() {
    let mut cx = AppContext::new();
    cx.set_global(13u32);
    let child = cx.new_entity(|_| 0);
    let foreign = AppContext::new().signal(1);
    let counter = cx.new_entity(|tx| Counter {
        count: 0,
        child: child.clone(),
        value: tx.signal(5),
        foreign,
    });
    let mirror = cx.new_entity(|tx: &mut EntityContext<'_, Vec<u32>>| {
        tx.observe(&counter, |v, c, tx| v.push(c.read(tx).unwrap().count))
            .unwrap()
            .detach();
        tx.observe(&child, |v, c, tx| v.push(*c.read(tx).unwrap() as u32))
            .unwrap()
            .detach();
        Vec::new()
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    let source = counter.downgrade();
    let _sub = cx
        .subscribe(&counter, move |e: &u32, cx| {
            assert_eq!(source.upgrade(cx).unwrap().read(cx).unwrap().count, 11);
            log.borrow_mut().push(*e);
        })
        .unwrap();
    let mut w = window();
    mount(&mut w, &mut cx, &counter);
    cx.clear_frame_dirty();
    click(&mut w, &mut cx);
    assert_eq!(counter.read(&cx).unwrap().count, 11);
    assert_eq!(mirror.read(&cx).unwrap(), &[11, 1]);
    assert_eq!(&*events.borrow(), &[1, 2]);
    assert!(cx.dirty_signals().is_empty());
}

struct Saved {
    activations: usize,
    binding: Rc<RefCell<Option<UiAction>>>,
}
impl View for Saved {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let mut binding = self.binding.borrow_mut();
        let action = binding.get_or_insert_with(|| ui.action(|m, _| m.activations += 1));
        div().size_full().on_activate(action.clone()).into_node()
    }
}

#[test]
fn bindings_are_weak_and_cannot_cross_windows_apps_or_remounts() {
    let mut cx = AppContext::new();
    let mut first = window();
    let binding = Rc::new(RefCell::new(None));
    let target = cx.new_entity(|_| Saved {
        activations: 0,
        binding: binding.clone(),
    });
    let weak = target.downgrade();
    mount(&mut first, &mut cx, &target);
    click(&mut first, &mut cx);
    let mut second = window();
    mount(&mut second, &mut cx, &target);
    click(&mut second, &mut cx);
    let mut other = AppContext::new();
    let foreign = other.new_entity(|_| Saved {
        activations: 0,
        binding: binding.clone(),
    });
    let mut foreign_window = window();
    mount(&mut foreign_window, &mut other, &foreign);
    click(&mut foreign_window, &mut other);
    assert_eq!(foreign.read(&other).unwrap().activations, 0);
    first.unmount(&mut cx);
    mount(&mut first, &mut cx, &target);
    click(&mut first, &mut cx);
    assert_eq!(target.read(&cx).unwrap().activations, 1);
    drop(target);
    cx.collect_garbage();
    assert!(weak.upgrade(&cx).is_none());
    let reused = cx.new_entity(|_| Saved {
        activations: 0,
        binding,
    });
    mount(&mut first, &mut cx, &reused);
    click(&mut first, &mut cx);
    assert_eq!(reused.read(&cx).unwrap().activations, 0);
}

struct PanicOnce(bool);
impl View for PanicOnce {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .size_full()
            .on_activate(ui.action(|m, tx| {
                if !m.0 {
                    m.0 = true;
                    panic!("unwind during action")
                }
                tx.notify();
            }))
            .into_node()
    }
}

#[test]
fn unwind_restores_handler_lease_and_batch_without_remount() {
    let mut cx = AppContext::new();
    let target = cx.new_entity(|_| PanicOnce(false));
    let observer = cx.new_entity(|tx: &mut EntityContext<'_, usize>| {
        tx.observe(&target, |count, _, _| *count += 1)
            .unwrap()
            .detach();
        0
    });
    let mut w = window();
    mount(&mut w, &mut cx, &target);
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| click(&mut w, &mut cx))).is_err()
    );
    assert!(target.read(&cx).unwrap().0);
    click(&mut w, &mut cx);
    assert_eq!(observer.read(&cx), Some(&1));
}

struct Controls {
    focus: FocusId,
    other: FocusId,
    keys: usize,
    bubbles: usize,
    clicks: usize,
    anchor: bool,
}
impl View for Controls {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .size_full()
            .on_activate(ui.action(|m, _| m.bubbles += 1))
            .on_key_down(ui.action_with(|m, _, _| m.bubbles += 1))
            .child(
                div()
                    .h(40.)
                    .track_focus(self.focus)
                    .on_key_down_capture(ui.action_with(|m, key: &KeyDownEvent, tx| {
                        m.keys += 1;
                        if key.key == InputKey::Tab {
                            tx.prevent_default().unwrap()
                        } else {
                            tx.stop_propagation().unwrap()
                        }
                    }))
                    .on_click(ui.action_with(|m, _, tx| {
                        m.clicks += 1;
                        tx.stop_propagation().unwrap();
                        assert_eq!(
                            tx.capture_pointer("wrong".into()),
                            Err(ActionError::InvalidPhase)
                        );
                        assert_eq!(
                            tx.focus(FocusId::new()),
                            Err(ActionError::InvalidFocusOwner)
                        );
                        tx.focus(m.focus).unwrap();
                    })),
            )
            .child(div().h(40.).track_focus(self.other))
            .child(layout_anchor(
                "anchor",
                ui.action_with(|m, _, tx| {
                    m.anchor = true;
                    assert_eq!(tx.prevent_default(), Err(ActionError::InvalidPhase));
                    assert_eq!(tx.stop_propagation(), Err(ActionError::InvalidPhase));
                    assert_eq!(tx.focus(m.focus), Err(ActionError::InvalidPhase));
                    assert_eq!(tx.blur(), Err(ActionError::InvalidPhase));
                    assert_eq!(
                        tx.capture_pointer("bad".into()),
                        Err(ActionError::InvalidPhase)
                    );
                }),
            ))
            .into_node()
    }
}

#[test]
fn control_methods_apply_to_this_dispatch_only() {
    let mut cx = AppContext::new();
    let focus = FocusId::new();
    let controls = cx.new_entity(|_| Controls {
        focus,
        other: FocusId::new(),
        keys: 0,
        clicks: 0,
        bubbles: 0,
        anchor: false,
    });
    let mut w = window();
    mount(&mut w, &mut cx, &controls);
    click(&mut w, &mut cx);
    assert!(w.is_focused(focus));
    for key in [InputKey::Tab, InputKey::Escape] {
        w.dispatch_input(
            InputEvent::Key {
                key,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
    }
    assert!(w.is_focused(focus), "Tab was prevented");
    let m = controls.read(&cx).unwrap();
    assert!(m.anchor);
    assert_eq!(
        (m.keys, m.clicks, m.bubbles),
        (2, 1, 1),
        "only Tab should bubble"
    );
}

struct Release(
    PointerCaptureLease,
    Option<Result<(), ActionError>>,
    FocusId,
);
impl View for Release {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .size_full()
            .on_key_down(ui.action_with(|m, _, tx| m.1 = Some(tx.release_pointer_capture(m.0))))
            .track_focus(self.2)
            .into_node()
    }
}

#[test]
fn stale_lease_cannot_release_another_capture() {
    let mut cx = AppContext::new();
    let mut w = window();
    let stale = w.capture_pointer(|_, _, _| {}, |_, _, _| {});
    let id = FocusId::new();
    let target = cx.new_entity(|_| Release(stale, None, id));
    mount(&mut w, &mut cx, &target);
    w.focus(id);
    let current = w.capture_pointer(|_, _, _| {}, |_, _, _| {});
    w.dispatch_input(
        InputEvent::Key {
            key: InputKey::Escape,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
        &mut cx,
    );
    assert_eq!(
        target.read(&cx).unwrap().1,
        Some(Err(ActionError::StaleCapture))
    );
    assert!(w.release_capture(current));
}

#[test]
fn taking_app_during_action_unwinds_both_contexts() {
    struct Replace(Rc<RefCell<Option<AppContext>>>);
    impl View for Replace {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .on_activate(ui.action(|m, tx| {
                    *m.0.borrow_mut() = Some(std::mem::take(tx.entity_context().app()));
                    tx.notify();
                }))
                .into_node()
        }
    }
    let moved = Rc::new(RefCell::new(None));
    let mut app = AppContext::new();
    let model = app.new_entity(|_| Replace(moved.clone()));
    let mut w = window();
    mount(&mut w, &mut app, &model);
    click(&mut w, &mut app);
    let mut old_app = moved.borrow_mut().take().unwrap();
    assert!(model.read(&old_app).is_some());
    assert!(model.update(&mut old_app, |_, _| ()).is_some());
    assert!(model.read(&old_app).is_some());
    for cx in [&mut app, &mut old_app] {
        let test = cx.new_entity(|_| 0usize);
        let obs = cx.new_entity(|e: &mut EntityContext<'_, usize>| {
            e.observe(&test, |v, _, _| *v += 1).unwrap().detach();
            0
        });
        test.update(cx, |_, e| e.notify());
        assert_eq!(obs.read(cx), Some(&1));
    }
}

#[test]
fn stop_click_barrier_does_not_create_accessibility_button() {
    struct Barrier(usize);
    impl View for Barrier {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .on_activate(ui.action(|m, _| m.0 += 1))
                .child(div().key("barrier").size_full().stop_click())
                .into_node()
        }
    }
    let mut app = AppContext::new();
    let model = app.new_entity(|_| Barrier(0));
    let mut w = window();
    mount(&mut w, &mut app, &model);
    let tree = w.accessibility().expect("a11y tree");
    let buttons: Vec<_> = tree
        .root
        .iter()
        .filter(|n| n.role == meneau_core::AccessibilityRole::Button)
        .collect();
    assert_eq!(
        buttons.len(),
        1,
        "only the outer on_activate div should be exposed as a Button"
    );
    assert!(
        !tree
            .root
            .iter()
            .any(|n| n.role == meneau_core::AccessibilityRole::Generic && n.clickable),
        "pure stop_click barrier must not be marked clickable"
    );
    click(&mut w, &mut app);
    assert_eq!(model.read(&app).unwrap().0, 0);
}

#[test]
fn observer_and_subscriber_panic_restores_in_flight_and_remaining() {
    use std::cell::Cell;
    #[derive(Clone, Copy)]
    struct Ping;
    struct Source;
    impl EventEmitter<Ping> for Source {}

    let mut app = AppContext::new();
    let src = app.new_entity(|_| Source);
    let panic_once = Rc::new(Cell::new(true));
    let obs_hits = Rc::new(Cell::new(0usize));
    let sub_hits = Rc::new(Cell::new(0usize));

    let p1 = panic_once.clone();
    let h1 = obs_hits.clone();
    let _obs = app.new_entity(|e: &mut EntityContext<'_, usize>| {
        e.observe(&src, move |_, _, _| {
            if p1.replace(false) {
                panic!("observer boom");
            }
        })
        .unwrap()
        .detach();
        e.observe(&src, move |_, _, _| {
            h1.set(h1.get() + 1);
        })
        .unwrap()
        .detach();
        0
    });

    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            src.update(&mut app, |_, e| e.notify());
        }))
        .is_err()
    );
    // Subsequent notification must NOT be permanently blocked by stale observers_in_flight.
    src.update(&mut app, |_, e| e.notify());
    assert_eq!(obs_hits.get(), 1);

    let sub_panic = Rc::new(Cell::new(true));
    let p2 = sub_panic.clone();
    let h2 = sub_hits.clone();
    let _sub = app.new_entity(|e: &mut EntityContext<'_, usize>| {
        e.subscribe::<Source, Ping>(&src, move |_, _, _, _| {
            if p2.replace(false) {
                panic!("subscriber boom");
            }
        })
        .unwrap()
        .detach();
        e.subscribe::<Source, Ping>(&src, move |_, _, _, _| {
            h2.set(h2.get() + 1);
        })
        .unwrap()
        .detach();
        0
    });

    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            src.update(&mut app, |_, e| e.emit(Ping));
        }))
        .is_err()
    );
    src.update(&mut app, |_, e| e.emit(Ping));
    assert_eq!(sub_hits.get(), 1);
}
