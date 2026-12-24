//! Integration tests for 0.3.1 `Ui<'_, V>` and `Transaction<'_, V>` context capabilities,
//! nested transaction identities, reentrancy/unmount safety, and `on_complete` task delivery.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use meneau_core::{
    ClickCount, ClipboardContent, Element, ImageData, InputEvent, LayoutNode, MemoryClipboard,
    Point, PointerButton, PointerContact, PointerEvent, PointerId, Rect, Scene, Size,
    TextDirection,
};
use meneau_theme::Theme;
use meneau_ui::{
    MotionPreference,
    runtime::{
        ActionError, AnyView, AppContext, Entity, EventEmitter, FocusId, IntoNode, Memo,
        MonospaceEstimateMeasurer, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Node, ReadSignal,
        SharedString, Signal, TaskError, TaskScope, Ui, UiAction, UiElement, View, VirtualClock,
        WeakEntity, WindowContext, div, text,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AppCounter(u32);

struct ChildModel {
    value: u32,
    self_weak: Option<WeakEntity<ChildModel>>,
    seen_scope: Option<TaskScope>,
}

struct FullContextView {
    focus_a: FocusId,
    focus_b: FocusId,
    child: Entity<ChildModel>,
    count: Signal<u32>,
    ro: ReadSignal<u32>,
    doubled: Memo<u32>,
    observed_weak_match: bool,
    observed_global: Option<AppCounter>,
    observed_motion: MotionPreference,
    observed_scale: Option<f32>,
    observed_text_scale: f32,
    spawned_signal_val: Option<u32>,
    spawned_memo_val: Option<u32>,
    spawned_entity_val: Option<u32>,
    clipboard_roundtrip_ok: bool,
    reentrant_err: Option<ActionError>,
    captured_action: Rc<std::cell::RefCell<Option<UiAction<()>>>>,
}

impl View for FullContextView {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let weak_self = ui.weak();
        let global_val = ui.global::<AppCounter>().copied();
        let motion = ui.motion_preference();
        let _focused = ui.focused();

        *self.captured_action.borrow_mut() = Some(ui.action(|this, tx| {
            let _ = tx.set(&this.count, 999);
        }));

        div()
            .size_full()
            .child(
                div()
                    .key("focus_a")
                    .w(40.0)
                    .h(20.0)
                    .tab_stop()
                    .track_focus(self.focus_a),
            )
            .child(
                div()
                    .key("focus_b")
                    .w(40.0)
                    .h(20.0)
                    .tab_stop()
                    .track_focus(self.focus_b),
            )
            .child(
                div()
                    .key("run")
                    .w(80.0)
                    .h(30.0)
                    .on_activate(ui.action(move |this, tx| {
                        this.observed_weak_match = tx.weak_self() == Some(weak_self.clone());
                        this.observed_global = global_val;
                        this.observed_motion = motion;
                        assert_eq!(tx.motion_preference(), motion);
                        this.observed_scale = tx.scale_factor();
                        this.observed_text_scale = tx.text_scale();
                        let _ = tx.theme();
                        let _ = tx.wake_handle();

                        // Signal & Memo read/write/create inside Transaction without backdoors.
                        assert_eq!(tx.get(&this.count), Some(10));
                        assert_eq!(tx.read_signal(&this.ro), Some(10));
                        assert_eq!(tx.memo(&this.doubled), Some(20));
                        assert_eq!(tx.update_signal(&this.count, |v| *v += 5), Ok(true));
                        assert_eq!(tx.get(&this.count), Some(15));
                        assert_eq!(tx.memo(&this.doubled), Some(30));

                        let s = tx.signal(7_u32);
                        let s_for_memo = s.clone();
                        let m = tx.new_memo(move |cx| s_for_memo.get(cx).unwrap_or(0) * 3);
                        let e = tx.new_entity(|_| 42_u32);
                        this.spawned_signal_val = tx.get(&s);
                        this.spawned_memo_val = tx.memo(&m);
                        this.spawned_entity_val = tx.read(&e).copied();

                        // Global mutation inside Transaction.
                        tx.set_global(AppCounter(100));
                        let prev = tx.update_global::<AppCounter, _>(|g| {
                            let old = g.0;
                            g.0 += 23;
                            old
                        });
                        assert_eq!(prev, Some(100));
                        assert_eq!(tx.global::<AppCounter>(), Some(&AppCounter(123)));
                        tx.set_theme(Theme::light());

                        // Focus traversal inside input phase.
                        let _ = tx.focus(this.focus_a);
                        assert_eq!(tx.focus_next(), Ok(Some(this.focus_b)));
                        assert_eq!(tx.focus_previous(), Ok(Some(this.focus_a)));

                        // Clipboard text, image, files, content & clear inside input phase.
                        let img = ImageData::from_rgba8(1, 1, vec![10, 20, 30, 255]).unwrap();
                        let files = vec![PathBuf::from("alpha.txt")];
                        let ok_text = tx.write_clipboard_text("hello").unwrap().is_ok()
                            && tx.read_clipboard_text().unwrap().as_deref() == Some("hello");
                        let ok_img = tx.write_clipboard_image(&img).unwrap().is_ok()
                            && tx.read_clipboard_image().unwrap().unwrap().is_some();
                        let ok_files = matches!(
                            tx.write_clipboard_files(&files),
                            Ok(Err(meneau_core::DesktopError::Unsupported))
                        ) && matches!(
                            tx.read_clipboard_files(),
                            Ok(Err(meneau_core::DesktopError::Unsupported))
                        );
                        let content = ClipboardContent::from_text("bundle");
                        let ok_bundle = tx.write_clipboard_content(&content).unwrap().is_ok()
                            && tx.read_clipboard_text().unwrap().as_deref() == Some("bundle");
                        let ok_clear = tx.clear_clipboard().unwrap().is_ok()
                            && tx.read_clipboard_text().unwrap().is_none();
                        this.clipboard_roundtrip_ok =
                            ok_text && ok_img && ok_files && ok_bundle && ok_clear;

                        // Nested tx.update preserves outer mount scope while updating inner weak_self.
                        let outer_scope = tx.task_scope();
                        let child = this.child.clone();
                        tx.update(&child, |c, inner_tx| {
                            c.value += 1;
                            c.self_weak = inner_tx.weak_self();
                            c.seen_scope = Some(inner_tx.task_scope());
                        })
                        .unwrap();
                        assert_eq!(
                            tx.read(&this.child).and_then(|c| c.seen_scope),
                            Some(outer_scope)
                        );

                        // Reentrant update on currently leased child entity returns ReentrantUpdate cleanly.
                        let child_again = this.child.clone();
                        let child_reentrant = this.child.clone();
                        let err = tx
                            .update(&child_again, move |_, inner_tx| {
                                inner_tx.update(&child_reentrant, |_, _| ())
                            })
                            .unwrap()
                            .unwrap_err();
                        this.reentrant_err = Some(err);
                        tx.notify();
                    })),
            )
            .child(text(format!("{global_val:?}")))
            .into_node()
    }
}

fn click_at(window: &mut WindowContext, cx: &mut AppContext, x: f32, y: f32) {
    for ev in [
        PointerEvent::Pressed {
            pointer_id: PointerId::MOUSE,
            position: Point::new(x, y),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
        PointerEvent::Released {
            pointer_id: PointerId::MOUSE,
            position: Point::new(x, y),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
    ] {
        window.dispatch_input(InputEvent::Pointer(ev), cx);
    }
}

#[test]
fn ui_and_transaction_context_capabilities_work_end_to_end_without_backdoors() {
    let mut cx = AppContext::new();
    cx.set_global(AppCounter(7));
    cx.set_motion_preference(MotionPreference::Reduced);

    let mut window = WindowContext::new(Size::new(240.0, 160.0), 1.5);
    window.set_clipboard(Box::new(meneau_core::MemoryClipboard::new()));
    let child = cx.new_entity(|_| ChildModel {
        value: 0,
        self_weak: None,
        seen_scope: None,
    });
    let count = cx.signal(10_u32);
    let ro: ReadSignal<u32> = count.read_only();
    let count_for_memo = count.clone();
    let doubled = cx.memo(move |app| count_for_memo.get(app).unwrap_or(0) * 2);
    let captured_action = Rc::new(std::cell::RefCell::new(None));
    let view = cx.new_entity(|_| FullContextView {
        focus_a: FocusId::new(),
        focus_b: FocusId::new(),
        child: child.clone(),
        count: count.clone(),
        ro,
        doubled,
        observed_weak_match: false,
        observed_global: None,
        observed_motion: MotionPreference::Full,
        observed_scale: None,
        observed_text_scale: 0.0,
        spawned_signal_val: None,
        spawned_memo_val: None,
        spawned_entity_val: None,
        clipboard_roundtrip_ok: false,
        reentrant_err: None,
        captured_action: captured_action.clone(),
    });
    let root = AnyView::from_view(view.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    // Click the "run" div (stacked vertically below two 20px divs -> y in 40..70).
    click_at(&mut window, &mut cx, 20.0, 50.0);

    let v = view.read(&cx).unwrap();
    assert!(v.observed_weak_match);
    assert_eq!(v.observed_global, Some(AppCounter(7)));
    assert_eq!(v.observed_motion, MotionPreference::Reduced);
    assert_eq!(v.observed_scale, Some(1.5));
    assert!((v.observed_text_scale - 1.0).abs() < 1e-5);
    assert_eq!(v.spawned_signal_val, Some(7));
    assert_eq!(v.spawned_memo_val, Some(21));
    assert_eq!(v.spawned_entity_val, Some(42));
    assert!(v.clipboard_roundtrip_ok);
    assert_eq!(v.reentrant_err, Some(ActionError::ReentrantUpdate));

    let c = child.read(&cx).unwrap();
    assert_eq!(c.value, 1);
    assert_eq!(
        c.self_weak.as_ref().and_then(|w| w.upgrade(&cx)),
        Some(child.clone())
    );

    // Unmount window and verify stale UiAction rejects with Unmounted, and foreign AppContext rejects with WrongApp.
    let stale_action = captured_action.borrow().clone().unwrap();
    let mut foreign_cx = AppContext::new();
    assert_eq!(
        stale_action.dispatch(&(), &window, &mut foreign_cx),
        Err(ActionError::ForeignApplication)
    );
    window.unmount(&mut cx);
    assert_eq!(
        stale_action.dispatch(&(), &window, &mut cx),
        Err(ActionError::Unmounted)
    );
}

#[test]
fn on_complete_delivers_to_live_view_and_cancels_on_unmount() {
    struct AsyncLeaf {
        delivered: Signal<u32>,
        drop_probe: Rc<Cell<usize>>,
    }

    struct DropsOnCancel(Rc<Cell<usize>>);
    impl Drop for DropsOnCancel {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    impl View for AsyncLeaf {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .key("start")
                .size_full()
                .on_activate(ui.action(|this, tx| {
                    let clock_task = tx.spawn_local(async { 88_u32 });
                    let probe = DropsOnCancel(this.drop_probe.clone());
                    tx.on_complete(clock_task, move |model, outcome, tx| {
                        let _keep = &probe;
                        if let Ok(val) = outcome {
                            let _ = tx.set(&model.delivered, val);
                        }
                    })
                    .unwrap();
                }))
                .into_node()
        }
    }

    struct Host {
        mounted: bool,
        leaf: Entity<AsyncLeaf>,
    }

    impl View for Host {
        fn view(&self, _: &Ui<Self>) -> Node {
            let mut root = div().size_full();
            if self.mounted {
                root = root.child(self.leaf.clone());
            }
            root.into_node()
        }
    }

    let t0 = Instant::now();
    let clock = VirtualClock::new(t0);
    let mut cx = AppContext::with_clock(clock);
    let mut window = WindowContext::new(Size::new(120.0, 80.0), 1.0);
    let delivered = cx.signal(0_u32);
    let drop_probe = Rc::new(Cell::new(0));
    let leaf = cx.new_entity(|_| AsyncLeaf {
        delivered: delivered.clone(),
        drop_probe: drop_probe.clone(),
    });
    let host = cx.new_entity(|_| Host {
        mounted: true,
        leaf: leaf.clone(),
    });
    let root = AnyView::from_view(host.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    // 1. Live view receives `on_complete` on foreground update.
    click_at(&mut window, &mut cx, 20.0, 20.0);
    cx.update_foreground(t0 + Duration::from_millis(1));
    assert_eq!(delivered.get(&cx), Some(88));
    assert_eq!(drop_probe.get(), 1);

    // 2. Start another async task that never resolves immediately, then unmount the child view!
    struct PendingLeaf {
        never_called: Rc<Cell<bool>>,
        dropped: Rc<Cell<bool>>,
    }
    struct DropFlag(Rc<Cell<bool>>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    impl View for PendingLeaf {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .on_activate(ui.action(|this, tx| {
                    let pending = tx.spawn_local(std::future::pending::<u32>());
                    let called = this.never_called.clone();
                    let guard = DropFlag(this.dropped.clone());
                    tx.on_complete(pending, move |_, _: Result<u32, TaskError>, _| {
                        let _g = &guard;
                        called.set(true);
                    })
                    .unwrap();
                }))
                .into_node()
        }
    }
    struct PendingHost {
        show: bool,
        leaf: Entity<PendingLeaf>,
    }
    impl View for PendingHost {
        fn view(&self, _: &Ui<Self>) -> Node {
            let mut d = div().size_full();
            if self.show {
                d = d.child(self.leaf.clone());
            }
            d.into_node()
        }
    }

    let never_called = Rc::new(Cell::new(false));
    let dropped = Rc::new(Cell::new(false));
    let pleaf = cx.new_entity(|_| PendingLeaf {
        never_called: never_called.clone(),
        dropped: dropped.clone(),
    });
    let phost = cx.new_entity(|_| PendingHost {
        show: true,
        leaf: pleaf,
    });
    let proot = AnyView::from_view(phost.clone());
    let pf0 = window.render_root_incremental(&proot, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, pf0.token);

    click_at(&mut window, &mut cx, 10.0, 10.0);
    assert!(!dropped.get());

    // Unmount PendingLeaf -> managed `on_complete` closure must drop immediately and never run!
    phost.update(&mut cx, |h, ecx| {
        h.show = false;
        ecx.notify();
    });
    let pf1 = window.render_root_incremental(&proot, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, pf1.token);
    cx.update_foreground(t0 + Duration::from_millis(10));
    assert!(dropped.get());
    assert!(!never_called.get());
}

#[test]
fn reentrant_update_foreground_inside_action_defers_ready_on_complete_until_lease_releases() {
    struct ReentrantAsyncView {
        outer_finished: bool,
        delivered: Vec<(u32, bool)>,
        call_count: Rc<Cell<usize>>,
    }

    impl View for ReentrantAsyncView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .key("trigger")
                .size_full()
                .on_activate(ui.action(|this, tx| {
                    // Register 33 pairs (66 jobs total, crossing the 64-poll executor budget).
                    for seq in 0..33_u32 {
                        let ready_task = tx.spawn_local(async move { seq });
                        let calls = this.call_count.clone();
                        tx.on_complete(ready_task, move |model, outcome, _| {
                            calls.set(calls.get() + 1);
                            model
                                .delivered
                                .push((outcome.unwrap(), model.outer_finished));
                        })
                        .unwrap();
                    }

                    // Pump foreground executor TWICE reentrantly while `&mut Self` is still leased!
                    // Pump 1 exhausts the 64-poll budget on pairs 0..32; Pump 2 polls pair 32.
                    let now = tx.now();
                    tx.entity_context().app().update_foreground(now);
                    tx.entity_context()
                        .app()
                        .update_foreground(now + Duration::from_millis(1));

                    // Completions must not run while `Self` is leased, nor be dropped or reordered.
                    assert_eq!(this.call_count.get(), 0);
                    assert!(this.delivered.is_empty());
                    this.outer_finished = true;
                }))
                .into_node()
        }
    }

    let t0 = Instant::now();
    let clock = VirtualClock::new(t0);
    let mut cx = AppContext::with_clock(clock.clone());
    let mut window = WindowContext::new(Size::new(100.0, 60.0), 1.0);
    let call_count = Rc::new(Cell::new(0));
    let view = cx.new_entity(|_| ReentrantAsyncView {
        outer_finished: false,
        delivered: Vec::new(),
        call_count: call_count.clone(),
    });
    let root = AnyView::from_view(view.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    click_at(&mut window, &mut cx, 10.0, 10.0);

    // All 33 deferred completions execute in strict FIFO order once the outer batch releases `&mut V`.
    assert_eq!(call_count.get(), 33);
    let expected: Vec<(u32, bool)> = (0..33_u32).map(|i| (i, true)).collect();
    assert_eq!(view.read(&cx).unwrap().delivered, expected);

    // Subsequent foreground pumps must not re-run already-delivered completions.
    clock.advance(Duration::from_millis(5));
    cx.update_foreground(clock.now());
    assert_eq!(call_count.get(), 33);
}

#[test]
fn unmounted_view_bind_model_event_never_fires_during_switch_frame_prepaint() {
    struct SharedBus;
    impl EventEmitter<u32> for SharedBus {}

    struct PrepaintBindAndEmit {
        bus: Entity<SharedBus>,
        action: UiAction<u32>,
        emit_in_prepaint: Option<u32>,
    }

    impl UiElement for PrepaintBindAndEmit {
        type RequestLayoutState = ();
        type PrepaintState = ();

        fn request_layout(
            &mut self,
            _: &mut WindowContext,
            _: &mut AppContext,
        ) -> (Element, Self::RequestLayoutState) {
            (Element::column().width(40.0).height(20.0), ())
        }

        fn prepaint(
            &mut self,
            _: Rect,
            _: &LayoutNode,
            _: &mut Self::RequestLayoutState,
            window: &mut WindowContext,
            cx: &mut AppContext,
        ) -> Self::PrepaintState {
            window.bind_model_event(&self.bus, Some("bus".into()), self.action.clone(), cx);
            if let Some(value) = self.emit_in_prepaint {
                self.bus.update(cx, |_, ecx| {
                    ecx.emit(value);
                });
            }
        }

        fn paint(
            &mut self,
            _: Rect,
            _: &LayoutNode,
            _: &mut Self::RequestLayoutState,
            _: &mut Self::PrepaintState,
            _: &mut WindowContext,
            _: &mut AppContext,
            _: &mut Scene,
        ) {
        }
    }

    struct OldView {
        bus: Entity<SharedBus>,
        events: Vec<u32>,
        saved_action: Rc<std::cell::RefCell<Option<UiAction<u32>>>>,
    }

    impl View for OldView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let act = ui.action_with(|this, ev: &u32, _| {
                this.events.push(*ev);
            });
            *self.saved_action.borrow_mut() = Some(act.clone());
            PrepaintBindAndEmit {
                bus: self.bus.clone(),
                action: act,
                emit_in_prepaint: None,
            }
            .into_node()
        }
    }

    struct NewView {
        bus: Entity<SharedBus>,
        events: Vec<u32>,
    }

    impl View for NewView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let act = ui.action_with(|this, ev: &u32, _| {
                this.events.push(*ev);
            });
            PrepaintBindAndEmit {
                bus: self.bus.clone(),
                action: act,
                emit_in_prepaint: Some(77),
            }
            .into_node()
        }
    }

    struct OverflowingCandidateView {
        bus: Entity<SharedBus>,
        events: Vec<u32>,
    }

    impl View for OverflowingCandidateView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let act = ui.action_with(|this, ev: &u32, _| {
                this.events.push(*ev);
            });
            let mut chain = div().w(20.0).h(20.0).into_node();
            for _ in 0..66 {
                chain =
                    meneau_ui::Popover::anchored(true, Rect::new(10.0, 10.0, 40.0, 20.0), chain)
                        .into_node();
            }
            div()
                .child(PrepaintBindAndEmit {
                    bus: self.bus.clone(),
                    action: act,
                    emit_in_prepaint: Some(999),
                })
                .child(chain)
                .into_node()
        }
    }

    #[derive(Clone, Copy)]
    enum ActiveBranch {
        Old,
        OverflowCandidate,
        New,
    }

    struct SwitchRoot {
        branch: ActiveBranch,
        old_view: Entity<OldView>,
        overflow_view: Entity<OverflowingCandidateView>,
        new_view: Entity<NewView>,
    }

    impl View for SwitchRoot {
        fn view(&self, ui: &Ui<Self>) -> Node {
            match self.branch {
                ActiveBranch::Old => ui.child(&self.old_view),
                ActiveBranch::OverflowCandidate => ui.child(&self.overflow_view),
                ActiveBranch::New => ui.child(&self.new_view),
            }
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(160.0, 100.0), 1.0);
    let bus = cx.new_entity(|_| SharedBus);
    let saved_old_action = Rc::new(std::cell::RefCell::new(None));
    // Keep `old_view` strong handle alive across the entire test so unmounting does NOT drop the entity!
    let old_view = cx.new_entity(|_| OldView {
        bus: bus.clone(),
        events: Vec::new(),
        saved_action: saved_old_action.clone(),
    });
    let overflow_view = cx.new_entity(|_| OverflowingCandidateView {
        bus: bus.clone(),
        events: Vec::new(),
    });
    let new_view = cx.new_entity(|_| NewView {
        bus: bus.clone(),
        events: Vec::new(),
    });
    let host = cx.new_entity(|_| SwitchRoot {
        branch: ActiveBranch::Old,
        old_view: old_view.clone(),
        overflow_view: overflow_view.clone(),
        new_view: new_view.clone(),
    });
    let root = AnyView::from_view(host.clone());

    // Frame 1: mount OldView and verify its model event binding works while mounted.
    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);
    bus.update(&mut cx, |_, ecx| ecx.emit(10));
    assert_eq!(old_view.read(&cx).unwrap().events, vec![10]);
    old_view.update(&mut cx, |v, _| v.events.clear());

    // Candidate Frame 2 (overflows deferred prepaint & discards!):
    // OverflowingCandidateView binds and emits `999` during prepaint before the frame fails.
    // Neither `old_view` nor `overflow_view` may observe any callback side effects!
    host.update(&mut cx, |h, ecx| {
        h.branch = ActiveBranch::OverflowCandidate;
        ecx.notify();
    });
    let failed = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    assert_eq!(
        failed.report.fallback,
        Some(meneau_core::FallbackReason::DeferredOverflow)
    );
    assert!(old_view.read(&cx).unwrap().events.is_empty());
    assert!(
        overflow_view.read(&cx).unwrap().events.is_empty(),
        "discarded frame candidate must never deliver staged model-event callbacks"
    );

    // Frame 3: unmount OldView and mount NewView cleanly, whose prepaint emits `77` on `bus`!
    host.update(&mut cx, |h, ecx| {
        h.branch = ActiveBranch::New;
        ecx.notify();
    });
    let f1 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f1.token);

    assert!(
        old_view.read(&cx).unwrap().events.is_empty(),
        "unmounted OldView must not receive prepaint emissions during the switch frame"
    );
    assert!(overflow_view.read(&cx).unwrap().events.is_empty());
    assert_eq!(new_view.read(&cx).unwrap().events, vec![77]);

    // Attempting to re-bind OldView's stale UiAction after unmount must be ignored and never resurrect its scope.
    let stale = saved_old_action.borrow().clone().unwrap();
    window.bind_model_event(&bus, Some("stale".into()), stale, &mut cx);
    bus.update(&mut cx, |_, ecx| ecx.emit(88));
    assert!(old_view.read(&cx).unwrap().events.is_empty());
    assert_eq!(new_view.read(&cx).unwrap().events, vec![77, 88]);
}

#[test]
fn locale_direction_viewport_capture_aliases_and_scoped_non_input_window_capabilities() {
    struct NotifyModel;
    impl EventEmitter<SharedString> for NotifyModel {}

    struct ModelListenerLeaf {
        model: Entity<NotifyModel>,
        action: UiAction<SharedString>,
    }

    impl UiElement for ModelListenerLeaf {
        type RequestLayoutState = ();
        type PrepaintState = ();

        fn request_layout(
            &mut self,
            _: &mut WindowContext,
            _: &mut AppContext,
        ) -> (Element, Self::RequestLayoutState) {
            (Element::column().width(10.0).height(10.0), ())
        }

        fn prepaint(
            &mut self,
            _: Rect,
            _: &LayoutNode,
            _: &mut Self::RequestLayoutState,
            window: &mut WindowContext,
            cx: &mut AppContext,
        ) -> Self::PrepaintState {
            window.bind_model_event(&self.model, Some("m".into()), self.action.clone(), cx);
        }

        fn paint(
            &mut self,
            _: Rect,
            _: &LayoutNode,
            _: &mut Self::RequestLayoutState,
            _: &mut Self::PrepaintState,
            _: &mut WindowContext,
            _: &mut AppContext,
            _: &mut Scene,
        ) {
        }
    }

    struct ParityView {
        model: Entity<NotifyModel>,
        seen_ui_viewport: Size,
        seen_ui_locale: SharedString,
        seen_ui_dir: TextDirection,
        capture_states: (bool, bool, bool),
        stale_release_err: Option<ActionError>,
        async_metrics: Option<(Option<f32>, Option<Size>, Option<String>)>,
        event_metrics: Option<(Option<f32>, Option<Size>, Option<String>)>,
    }

    impl View for ParityView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let vp = ui.viewport_size();
            let loc = ui.locale();
            let loc_for_cb = loc.clone();
            let dir = ui.text_direction();
            let noop_move = ui.action_with(|_, _: &MouseMoveEvent, _| {});
            let noop_up = ui.action_with(|_, _: &MouseUpEvent, _| {});
            let on_model_ev = ui.action_with(|this, payload: &SharedString, tx| {
                let prev = tx.read_clipboard_text().unwrap();
                tx.write_clipboard_text(payload.as_str()).unwrap().unwrap();
                this.event_metrics = Some((tx.scale_factor(), tx.viewport_size(), prev));
            });

            div()
                .size_full()
                .child(
                    div()
                        .key("drag_probe")
                        .w(80.0)
                        .h(40.0)
                        .on_mouse_down(ui.action_with(move |this, _: &MouseDownEvent, tx| {
                            this.seen_ui_viewport = vp;
                            this.seen_ui_locale = loc_for_cb.clone();
                            this.seen_ui_dir = dir;

                            let before = tx.has_capture();
                            let lease =
                                tx.capture_drag(noop_move.clone(), noop_up.clone()).unwrap();
                            let during = tx.has_capture();
                            tx.release_capture(lease).unwrap();
                            let after = tx.has_capture();
                            this.capture_states = (before, during, after);
                            this.stale_release_err = tx.release_capture(lease).err();

                            assert_eq!(tx.locale().as_str(), "en-US");
                            assert_eq!(tx.text_direction(), TextDirection::Ltr);
                            tx.set_locale("ar-EG");
                            tx.set_text_direction(TextDirection::Rtl);
                            assert_eq!(tx.locale().as_str(), "ar-EG");
                            assert_eq!(tx.text_direction(), TextDirection::Rtl);

                            let task = tx.spawn_local(async { "from-on-complete" });
                            tx.on_complete(task, |model, res, async_tx| {
                                let text = res.unwrap();
                                async_tx.write_clipboard_text(text).unwrap().unwrap();
                                let roundtrip = async_tx.read_clipboard_text().unwrap();
                                model.async_metrics = Some((
                                    async_tx.scale_factor(),
                                    async_tx.viewport_size(),
                                    roundtrip,
                                ));
                            })
                            .unwrap();
                        })),
                )
                .child(ModelListenerLeaf {
                    model: self.model.clone(),
                    action: on_model_ev,
                })
                .child(text(format!("{vp:?}-{loc}-{dir:?}")))
                .into_node()
        }
    }

    let t0 = Instant::now();
    let clock = VirtualClock::new(t0);
    let mut cx = AppContext::with_clock(clock.clone());
    let win_scope = cx.open_window_scope();
    let mut window = WindowContext::new(Size::new(320.0, 200.0), 1.75);
    window.set_clipboard(Box::new(MemoryClipboard::new()));
    window.bind_scope(win_scope);

    let model = cx.new_entity(|_| NotifyModel);
    let view = cx.new_entity(|_| ParityView {
        model: model.clone(),
        seen_ui_viewport: Size::ZERO,
        seen_ui_locale: SharedString::empty(),
        seen_ui_dir: TextDirection::Rtl,
        capture_states: (true, false, true),
        stale_release_err: None,
        async_metrics: None,
        event_metrics: None,
    });
    let root = AnyView::from_view(view.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    // Press (15, 15) to test capture/release aliases, locale/direction setters, and schedule `on_complete`.
    click_at(&mut window, &mut cx, 15.0, 15.0);

    {
        let v = view.read(&cx).unwrap();
        assert_eq!(v.seen_ui_viewport, Size::new(320.0, 200.0));
        assert_eq!(v.seen_ui_locale.as_str(), "en-US");
        assert_eq!(v.seen_ui_dir, TextDirection::Ltr);
        assert_eq!(v.capture_states, (false, true, false));
        assert_eq!(v.stale_release_err, Some(ActionError::StaleCapture));
    }

    // Re-render to verify reactive invalidation from `tx.set_locale` and `tx.set_text_direction`!
    let f1 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f1.token);
    assert_eq!(f1.report.views_rebuilt, 1);

    // Resize window BEFORE `on_complete` runs (without re-rendering yet!) -> shared WindowEnv reflects new metrics!
    window.set_viewport(Size::new(400.0, 260.0), 2.25);

    clock.advance(Duration::from_millis(1));
    cx.update_foreground(clock.now());
    assert_eq!(
        view.read(&cx).unwrap().async_metrics,
        Some((
            Some(2.25),
            Some(Size::new(400.0, 260.0)),
            Some("from-on-complete".to_string())
        ))
    );
    assert_eq!(
        window.read_clipboard_text().as_deref(),
        Some("from-on-complete")
    );

    // Emit model event (`input: None`) -> `bind_model_event` transaction reads & writes window clipboard via WindowScope!
    model.update(&mut cx, |_, ecx| {
        ecx.emit(SharedString::from("from-model-event"));
    });
    assert_eq!(
        view.read(&cx).unwrap().event_metrics,
        Some((
            Some(2.25),
            Some(Size::new(400.0, 260.0)),
            Some("from-on-complete".to_string())
        ))
    );
    assert_eq!(
        window.read_clipboard_text().as_deref(),
        Some("from-model-event")
    );
}
