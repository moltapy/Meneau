//! Tests for deferred prepaint/paint passes and overflow handling.

use super::*;
use DeferredPhase::{Paint, Prepaint};
use meneau_core::{InputEvent, KeyState, PointerEvent, SceneCommand};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn window() -> WindowContext {
    WindowContext::new(Size::new(220., 120.), 1.)
}

fn schedule(w: &mut WindowContext, phase: DeferredPhase, rounds: usize, count: Rc<Cell<usize>>) {
    let step = move |w: &mut WindowContext| {
        count.set(count.get() + 1);
        if rounds > 1 {
            schedule(w, phase, rounds - 1, count);
        }
    };
    match phase {
        Prepaint => w.defer_prepaint(0, move |w, _| step(w)),
        Paint => w.defer_paint(0, move |w, _, _| step(w)),
    }
}

fn drain(w: &mut WindowContext, phase: DeferredPhase) -> Result<(), DeferredOverflow> {
    let mut cx = AppContext::new();
    match phase {
        Prepaint => w.run_deferred_prepaints(&mut cx),
        Paint => w.run_deferred_paints(&mut Scene::new(), &mut cx),
    }
}

#[test]
fn deferred_empty_queues_settle() {
    let mut w = window();
    for phase in [Prepaint, Paint] {
        assert_eq!(drain(&mut w, phase), Ok(()));
    }
}

fn check_boundary(phase: DeferredPhase) {
    for rounds in [63, 64, 65] {
        let mut w = window();
        let count = Rc::new(Cell::new(0));
        schedule(&mut w, phase, rounds, count.clone());
        let expected = if rounds <= 64 {
            Ok(())
        } else {
            Err(DeferredOverflow {
                phase,
                rounds: 64,
                pending: 1,
            })
        };
        assert_eq!(drain(&mut w, phase), expected);
        assert_eq!(count.get(), rounds.min(64));
        assert_eq!(drain(&mut w, phase), Ok(()));
        assert_eq!(count.get(), rounds.min(64));
    }
}

#[test]
fn deferred_prepaint_round_boundary() {
    check_boundary(Prepaint);
}

#[test]
fn deferred_paint_round_boundary() {
    check_boundary(Paint);
}

#[test]
fn deferred_multiple_callbacks_count_batches() {
    for phase in [Prepaint, Paint] {
        let mut w = window();
        let count = Rc::new(Cell::new(0));
        for rounds in [64, 65, 65] {
            schedule(&mut w, phase, rounds, count.clone());
        }
        assert_eq!(
            drain(&mut w, phase),
            Err(DeferredOverflow {
                phase,
                rounds: 64,
                pending: 2
            })
        );
        assert_eq!(count.get(), 3 * 64);
    }
}

#[test]
fn deferred_stable_z_order() {
    for phase in [Prepaint, Paint] {
        let mut w = window();
        let order = Rc::new(RefCell::new(Vec::new()));
        for (z, id) in [(5, 1), (2, 2), (5, 3), (-1, 4)] {
            let order = order.clone();
            match phase {
                Prepaint => w.defer_prepaint(z, move |_, _| order.borrow_mut().push(id)),
                Paint => w.defer_paint(z, move |_, _, _| order.borrow_mut().push(id)),
            }
        }
        drain(&mut w, phase).unwrap();
        assert_eq!(*order.borrow(), [4, 2, 1, 3]);
    }
}

fn view(cx: &mut AppContext, build: impl Fn(&mut WindowContext) -> Div + 'static) -> AnyView {
    AnyView::instrument(cx.new_entity(|_| ()), move |w, _| {
        build(w).into_any_element()
    })
}

fn frame(w: &mut WindowContext, cx: &mut AppContext, root: &AnyView) -> Scene {
    cx.clear_frame_dirty();
    w.render_root(root, cx, &mut MonospaceEstimateMeasurer)
}

fn overflow(w: &mut WindowContext, phase: DeferredPhase) {
    schedule(w, phase, 65, Rc::new(Cell::new(0)));
}

fn discard(phase: DeferredPhase) {
    let mut w = window();
    let mut cx = AppContext::new();
    let painted = Rc::new(Cell::new(false));
    let observed = painted.clone();
    let color = cx.signal(Color::WHITE);
    let width = cx.signal(meneau_core::px(100.));
    let root = view(&mut cx, move |w| {
        overflow(w, phase);
        let painted = painted.clone();
        w.defer_paint(0, move |w, _, scene| {
            assert!(w.accessibility().is_some());
            assert!(!scene.is_empty());
            painted.set(true);
        });
        div()
            .w(width.clone())
            .h(50.)
            .bg(color.clone())
            .on_raw_click(|_, _, _, _| {})
    });
    assert!(frame(&mut w, &mut cx, &root).is_empty());
    assert_eq!(observed.get(), phase == Paint);
    assert_eq!(
        w.last_deferred_overflow,
        Some(DeferredOverflow {
            phase,
            rounds: 64,
            pending: 1
        })
    );
    assert!(w.retained.is_none() && w.paint_slots.is_empty() && w.layout_bindings.is_empty());
    assert!(w.deferred_prepaints.is_empty() && w.deferred_paints.is_empty());
    assert!(w.hit_nodes.is_empty() && w.hit_parent_stack.is_empty());
    assert!(w.clip_stack.is_empty() && w.rounded.is_empty());
    assert!(w.accessibility().is_none());
    assert!(!cx.needs_redraw());
}

#[test]
fn deferred_prepaint_overflow_discards_frame() {
    discard(Prepaint);
}

#[test]
fn deferred_paint_overflow_discards_frame() {
    discard(Paint);
}

#[test]
fn deferred_overflow_restores_layout_engine() {
    for phase in [Prepaint, Paint] {
        let mut w = window();
        let mut cx = AppContext::new();
        let root = view(&mut cx, move |w| {
            if w.observe_frame_id() == 2 {
                overflow(w, phase);
            }
            div().size_full().bg(Color::WHITE)
        });
        let mut passes = 0;
        for failed in [false, true, false] {
            assert_eq!(frame(&mut w, &mut cx, &root).is_empty(), failed);
            let stats = w.layout_engine.stats();
            assert!(stats.node_count > 0 && stats.passes > passes);
            passes = stats.passes;
        }
    }
}

fn press(down: bool) -> InputEvent {
    let position = Point::new(12., 12.);
    let button = PointerButton::Left;
    let pointer_id = PointerId::MOUSE;
    let click_count = ClickCount::SINGLE;
    InputEvent::Pointer(if down {
        PointerEvent::Pressed {
            position,
            button,
            pointer_id,
            click_count,
            contact: Default::default(),
        }
    } else {
        PointerEvent::Released {
            position,
            button,
            pointer_id,
            click_count,
            contact: Default::default(),
        }
    })
}

fn key(c: char) -> InputEvent {
    InputEvent::Key {
        key: InputKey::Character(c),
        state: KeyState::Pressed,
        modifiers: Modifiers::PRIMARY,
        repeat: false,
    }
}

#[test]
fn deferred_overflow_has_no_ghost_input() {
    for phase in [Prepaint, Paint] {
        let mut w = window();
        let mut cx = AppContext::new();
        let id = FocusId::new();
        let calls = Rc::new(Cell::new(0));
        let observed = calls.clone();
        let root = view(&mut cx, move |w| {
            if w.observe_frame_id() == 2 {
                overflow(w, phase);
            }
            let count = calls.clone();
            div()
                .size_full()
                .track_focus(id)
                .cursor(CursorIcon::Pointer)
                .on_raw_mouse_down(move |_, _, _, _| count.set(count.get() + 1))
                .on_raw_mouse_up(|_, _, _, _| panic!("ghost mouse up"))
                .on_raw_click(|_, _, _, _| panic!("ghost click"))
                .on_raw_key_down(|_, _, _, _| panic!("ghost key"))
                .on_raw_text_input(|_, _, _, _| panic!("ghost text"))
                .on_raw_ime(|_, _, _, _| panic!("ghost IME"))
        });
        let _ = frame(&mut w, &mut cx, &root);
        assert!(w.dispatch_input(press(true), &mut cx));
        assert_eq!(w.focused(), Some(id));
        let target = ElementId::from_raw(w.hit_nodes[0].meta.generation);
        w.set_overlay_press(42);
        w.suppressed = Some(InputBatchId(1));
        w.sequence_focus = Some(id);
        assert!(frame(&mut w, &mut cx, &root).is_empty());
        assert!(w.pressed_target.is_none() && w.overlay_presses.is_empty());
        assert!(w.focused.is_none() && w.focus_order.is_empty() && w.scopes.top().is_none());
        assert!(w.sequence_focus.is_none() && w.suppressed.is_none());
        assert!(w.hovered_chain.is_empty());
        assert_eq!(w.cursor_icon(), CursorIcon::Default);
        for event in [
            press(false),
            press(true),
            key('a'),
            InputEvent::Text("x".into()),
        ] {
            assert!(!w.dispatch_input(event, &mut cx));
        }
        assert!(!w.dispatch_ime(ImeUpdate::Commit("x".into()), &mut cx));
        assert!(!w.accessibility_action(
            A11yAction {
                target,
                kind: A11yActionKind::Click
            },
            &mut cx
        ));
        assert_eq!(observed.get(), 1);
    }
}

#[test]
fn deferred_overflow_cancels_active_capture_once() {
    for phase in [Prepaint, Paint] {
        let mut w = window();
        let mut cx = AppContext::new();
        let root = view(&mut cx, move |w| {
            overflow(w, phase);
            div().size_full()
        });
        let ends = Rc::new(RefCell::new(Vec::new()));
        let events = ends.clone();
        w.capture_drag(
            |_, _, _| panic!("stale capture"),
            move |reason, _| events.borrow_mut().push(reason),
        );
        assert!(w.has_pointer_capture());
        let _ = frame(&mut w, &mut cx, &root);
        assert!(!w.has_pointer_capture());
        assert!(cx.needs_redraw());
        assert!(!w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Moved {
                position: Point::new(4., 6.),
                pointer_id: PointerId::MOUSE,
                contact: Default::default(),
            }),
            &mut cx
        ));
        w.dispatch_input(press(false), &mut cx);
        w.focus_lost(&mut cx);
        let _ = frame(&mut w, &mut cx, &root);
        assert!(!cx.needs_redraw());
        assert_eq!(*ends.borrow(), [CaptureEndReason::Cancelled]);
    }
}

fn preedit() -> ImeUpdate {
    ImeUpdate::Preedit {
        text: "ma".into(),
        cursor: Some((2, 2)),
    }
}

#[test]
fn deferred_overflow_does_not_cancel_another_editor() {
    for phase in [Prepaint, Paint] {
        let mut w = window();
        let mut cx = AppContext::new();
        let first = FocusId::new();
        let other = FocusId::new();
        let log = Rc::new(RefCell::new(Vec::new()));
        let cancels = log.clone();
        let root =
            view(&mut cx, move |w| {
                let id = if w.observe_frame_id() == 1 {
                    first
                } else {
                    overflow(w, phase);
                    other
                };
                w.focus(id);
                w.set_ime(true, Some(Rect::new(0., 0., 2., 10.)));
                let log = log.clone();
                div()
                    .size_full()
                    .on_raw_ime(|_, _, _, _| panic!("stopped IME reached parent"))
                    .child(div().size_full().track_focus(id).on_raw_ime(
                        move |event, control, w, _| {
                            if event == &ImeUpdate::Disabled {
                                log.borrow_mut().push((id, w.focused()));
                            }
                            control.stop_propagation();
                        },
                    ))
            });
        let _ = frame(&mut w, &mut cx, &root);
        assert!(w.dispatch_ime(preedit(), &mut cx));
        let _ = frame(&mut w, &mut cx, &root);
        assert!(!w.ime_allowed() && w.ime_cursor_rect().is_none());
        assert!(!w.dispatch_ime(ImeUpdate::Disabled, &mut cx));
        assert_eq!(*cancels.borrow(), [(first, Some(first))]);
    }
}

#[cfg(feature = "editing")]
#[test]
fn deferred_overflow_preserves_committed_ime_text() {
    use crate::runtime::{TextAreaEvent, TextAreaModel, text_area};
    for phase in [Prepaint, Paint] {
        let mut w = window();
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| TextAreaModel::new("", cx));
        let editor = model.clone();
        let id = model.read(&cx).unwrap().focus_id();
        let root = view(&mut cx, move |w| {
            if w.observe_frame_id() == 3 {
                overflow(w, phase);
            }
            div()
                .size_full()
                .child(text_area(&editor).w_full().h_full())
        });
        w.focus(id);
        let _ = frame(&mut w, &mut cx, &root);
        assert!(w.dispatch_ime(ImeUpdate::Commit("\u{4f60}\u{597d}".into()), &mut cx));
        let before = model.read(&cx).unwrap();
        let state = (before.revision(), before.selection());
        let count = Rc::new(Cell::new(0));
        let cancelled = count.clone();
        let _sub = cx.subscribe(&model, move |event: &TextAreaEvent, _| {
            if matches!(event, TextAreaEvent::PreeditChanged(None)) {
                count.set(count.get() + 1);
            }
        });
        assert!(w.dispatch_ime(preedit(), &mut cx));
        // A healthy rebuild must hand off composition without cancelling it.
        assert!(!frame(&mut w, &mut cx, &root).is_empty());
        assert!(model.read(&cx).unwrap().preedit().is_some());
        assert!(w.ime_client().unwrap().composing);
        assert_eq!(cancelled.get(), 0);
        assert!(frame(&mut w, &mut cx, &root).is_empty());
        let after = model.read(&cx).unwrap();
        assert_eq!(after.text(), "\u{4f60}\u{597d}");
        assert_eq!((after.revision(), after.selection()), state);
        assert!(after.preedit().is_none() && !after.is_composing());
        assert!(!w.ime_allowed() && w.ime_cursor_rect().is_none());
        assert!(!w.dispatch_ime(ImeUpdate::Commit("x".into()), &mut cx));
        assert_eq!(cancelled.get(), 1);
        w.focus(id);
        let _ = frame(&mut w, &mut cx, &root);
        assert!(w.dispatch_input(key('z'), &mut cx));
        assert_eq!(model.read(&cx).unwrap().text(), "");
        assert!(w.dispatch_input(key('y'), &mut cx));
        assert_eq!(model.read(&cx).unwrap().text(), "\u{4f60}\u{597d}");
        assert_eq!(cancelled.get(), 1);
    }
}

#[test]
fn deferred_overflow_preserves_signal_updates() {
    let mut w = window();
    let mut cx = AppContext::new();
    let value = cx.signal(1u8);
    let source = value.clone();
    let color = cx.memo(move |cx| Color::rgb(source.get(cx).unwrap(), 2, 3));
    let write = value.clone();
    let root = view(&mut cx, move |w| {
        if w.observe_frame_id() == 2 {
            let write = write.clone();
            w.defer_prepaint(0, move |_, cx| {
                assert!(write.set(2, cx));
            });
            overflow(w, Paint);
        }
        div().size_full().bg(color.signal())
    });
    let _ = frame(&mut w, &mut cx, &root);
    assert!(frame(&mut w, &mut cx, &root).is_empty());
    assert!(cx.needs_redraw() && cx.dirty_signals().contains(&value.id()));
    for n in [2, 3] {
        if n == 3 {
            assert!(value.set(n, &mut cx));
        }
        assert!(cx.needs_redraw());
        let scene = frame(&mut w, &mut cx, &root);
        assert!(scene.commands().iter().any(|cmd| matches!(cmd,
            SceneCommand::FillRect { color,.. } if *color == Color::rgb(n,2,3)
        )));
    }
}

#[test]
fn failed_frame_keeps_previous_dependencies() {
    let mut app = AppContext::new();
    let mut window = window();
    let first = app.signal(Color::WHITE);
    let second = app.signal(Color::BLACK);
    let (a, b) = (first.clone(), second.clone());
    let root = view(&mut app, move |w| {
        let binding = if w.observe_frame_id() == 2 {
            overflow(w, Paint);
            b.clone()
        } else {
            a.clone()
        };
        div().size_full().bg(binding)
    });
    let snapshot = frame(&mut window, &mut app, &root);
    assert!(frame(&mut window, &mut app, &root).is_empty());
    assert_eq!(
        window.last_frame_report().unwrap().fallback,
        Some(FallbackReason::DeferredOverflow)
    );
    let key = window.lease.as_ref().unwrap().key;
    second.set(Color::WHITE, &mut app);
    assert!(app.windows[&key].pending.paint.is_empty());
    first.set(Color::BLACK, &mut app);
    assert_eq!(app.windows[&key].pending.paint.len(), 1);
    let recovered = frame(&mut window, &mut app, &root);
    assert_ne!(snapshot, recovered);
    assert!(
        snapshot
            .iter_commands()
            .any(|cmd| matches!(cmd, SceneCommand::FillRect{color,..} if *color==Color::WHITE))
    );
    assert!(
        recovered
            .iter_commands()
            .any(|cmd| matches!(cmd, SceneCommand::FillRect{color,..} if *color==Color::BLACK))
    );
}

#[test]
fn deferred_overflow_recovers_next_frame() {
    for phase in [Prepaint, Paint] {
        let mut cx = AppContext::new();
        let mut w = window();
        let scope = cx.open_window_scope();
        w.bind_scope(scope);
        let color = cx.signal(Color::WHITE);
        let binding = color.clone();
        let renders = Rc::new(Cell::new(0));
        let count = renders.clone();
        let root = view(&mut cx, move |w| {
            count.set(count.get() + 1);
            if w.observe_frame_id() == 2 {
                overflow(w, phase);
            }
            div()
                .size_full()
                .bg(binding.clone())
                .on_raw_mouse_down(|_, _, _, _| {})
                .accessibility(Accessibility::new(AccessibilityRole::Button))
        });
        let _ = frame(&mut w, &mut cx, &root);
        assert!(w.retained.is_some());
        assert!(frame(&mut w, &mut cx, &root).is_empty());
        assert!(w.retained.is_none());
        assert_eq!(
            w.task_scope(),
            Some(crate::runtime::TaskScope::Window(scope))
        );
        for expected in [Color::BLACK, Color::WHITE] {
            assert!(color.set(expected, &mut cx));
            assert!(cx.needs_redraw());
            let scene = frame(&mut w, &mut cx, &root);
            assert!(scene.commands().iter().any(|cmd| matches!(cmd,
                SceneCommand::FillRect { color,.. } if *color == expected
            )));
            assert_eq!(renders.get(), 3);
            assert_eq!(w.layout_frames(), 3);
            assert!(w.last_deferred_overflow.is_none() && w.retained.is_some());
            assert!(!w.accessibility().unwrap().root.children.is_empty());
        }
        assert!(w.dispatch_input(press(true), &mut cx));
    }
}
