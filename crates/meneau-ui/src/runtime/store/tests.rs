//! Unit tests for the generational entity/signal store.

use super::*;
use std::cell::Cell;
use std::rc::Rc;

struct Counter {
    value: i32,
}

struct CounterChanged(i32);
impl EventEmitter<CounterChanged> for Counter {}

struct Mirror {
    observed: i32,
    emitted: i32,
}

#[test]
fn g08_foreign_handles_are_inert_even_at_identical_coordinates() {
    let (mut a, mut b) = (AppContext::new(), AppContext::new());
    let x = a.new_entity(|_| Counter { value: 1 });
    let y = b.new_entity(|_| Counter { value: 2 });
    let s = a.signal(10);
    let t = b.signal(20);
    let memo = a.memo(|_| 5);
    let local = b.memo(|_| 6);
    assert_eq!((x.id.index, x.id.generation), (y.id.index, y.id.generation));
    assert_ne!(x, y);
    assert_ne!(s.id.raw_key(), t.id.raw_key());
    assert_ne!(a.app_id().0, 0);
    b.clear_frame_dirty();
    assert!(x.read(&b).is_none());
    assert!(x.update(&mut b, |_, _| panic!()).is_none());
    assert!(x.downgrade().upgrade(&b).is_none());
    assert!(x.downgrade().upgrade(&a).is_some());
    assert!(s.downgrade().upgrade(&b).is_none());
    assert!(s.downgrade().upgrade(&a).is_some());
    let (_, reads) = b.track_reads(|cx| {
        assert_eq!(s.get(cx), None);
        assert_eq!(s.peek(cx), None);
        assert_eq!(memo.get(cx), None);
    });
    assert!(reads.is_empty());
    assert!(!s.set(3, &mut b));
    assert!(!s.update(&mut b, |_| panic!()));
    assert!(b.subscribe(&x, |_: &CounterChanged, _| panic!()).is_none());
    y.update(&mut b, |_, cx| {
        assert!(cx.observe(&x, |_, _, _| panic!()).is_none());
        assert!(
            cx.subscribe(&x, |_, _, _: &CounterChanged, _| panic!())
                .is_none()
        );
    });
    b.register_view_signal_deps(x.id(), HashSet::from([t.id()]));
    b.register_view_signal_deps(y.id(), HashSet::from([s.id()]));
    assert!(b.graph.consumers.is_empty() && b.graph.sources.is_empty());
    assert!(!b.needs_redraw());
    assert_eq!(y.read(&b).unwrap().value, 2);
    assert_eq!(t.get(&b), Some(20));
    assert_eq!(local.get(&b), Some(6));
    assert_eq!(b.live_subscription_count(), 0);
    let old = y.id();
    let weak = y.downgrade();
    drop(y);
    b.flush_effects();
    let z = b.new_entity(|_| Counter { value: 3 });
    assert_eq!(old.index, z.id.index);
    assert_ne!(old.generation, z.id.generation);
    assert!(weak.upgrade(&b).is_none());
    assert!(b.read_slot::<Counter>(old).is_none());
    drop((x, s, t, memo, local, z));
    a.flush_effects();
    b.flush_effects();
    assert_eq!((a.live_slot_count(), b.live_slot_count()), (0, 0));
}

#[test]
fn g08_unwind_restores_leases_and_nested_reads() {
    let mut app = AppContext::new();
    let e = app.new_entity(|_| 1);
    let s = app.signal(2);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app.track_reads_mut(|cx| {
            e.update(cx, |_, cx| {
                cx.track_reads(|cx| {
                    s.get(cx);
                    panic!("nested")
                })
            })
        });
    }));
    assert!(result.is_err());
    assert!(app.tracked_reads.borrow().is_empty());
    assert_eq!(app.lease_depth.get(), 0);
    assert_eq!(e.update(&mut app, |x, _| *x + 1), Some(2));
    drop((e, s));
    app.flush_effects();
    assert_eq!(app.live_slot_count(), 0);
}

#[test]
fn g08_drop_releases_listener_captures_and_cascades_in_one_flush() {
    let mut app = AppContext::new();
    let source = app.new_entity(|_| Counter { value: 0 });
    let child = app.signal(42);
    let memo = app.memo(move |cx| child.get(cx).unwrap_or_default());
    let output = memo.signal().id();
    let sub = app
        .subscribe(&source, move |_: &CounterChanged, cx| {
            memo.get(cx);
        })
        .unwrap();
    assert_eq!(sub.source(), source.id());
    let second = app.subscribe(&source, |_: &CounterChanged, _| {}).unwrap();
    assert!(sub != second);
    drop(second);
    assert_eq!(app.live_slot_count(), 3);
    drop(sub);
    app.flush_effects();
    assert!(!app.is_live(output));
    assert_eq!(app.live_subscription_count(), 0);
    assert_eq!(app.live_slot_count(), 1);
    std::thread::spawn(move || drop(source)).join().unwrap();
    app.flush_effects();
    assert_eq!(app.live_slot_count(), 0);
}

#[test]
fn strong_entity_gc_and_cross_entity_update() {
    let mut cx = AppContext::new();
    let a = cx.new_entity(|_| Counter { value: 1 });
    let b = cx.new_entity(|_| Counter { value: 10 });
    let weak_b = b.downgrade();

    // Cross-entity update inside `a.update` works with zero borrow conflicts.
    a.update(&mut cx, |a_state, cx| {
        let b_val = b.read(cx).map(|s| s.value).unwrap_or(0);
        a_state.value += b_val;
        b.update(cx.app(), |b_state, _| b_state.value = 99);
    });
    assert_eq!(a.read(&cx).map(|s| s.value), Some(11));
    assert_eq!(b.read(&cx).map(|s| s.value), Some(99));

    drop(b);
    cx.collect_garbage();
    assert!(weak_b.upgrade(&cx).is_none());
    assert_eq!(cx.live_slot_count(), 1);
}

#[test]
fn observe_and_subscribe_deliver_notifications_and_events() {
    let mut cx = AppContext::new();
    let counter = cx.new_entity(|_| Counter { value: 0 });
    let mirror = cx.new_entity(|cx| {
        cx.observe(&counter, |m: &mut Mirror, c, _| {
            m.observed += 1;
            let _ = c;
        })
        .unwrap()
        .detach();
        cx.subscribe(&counter, |m: &mut Mirror, _c, ev: &CounterChanged, _| {
            m.emitted = ev.0;
        })
        .unwrap()
        .detach();
        Mirror {
            observed: 0,
            emitted: 0,
        }
    });

    counter.update(&mut cx, |c, cx| {
        c.value = 42;
        cx.notify();
        cx.emit(CounterChanged(42));
    });

    assert_eq!(
        mirror.read(&cx).map(|m| (m.observed, m.emitted)),
        Some((1, 42))
    );
}

#[test]
fn collected_view_is_not_redirtied_by_signals_it_read() {
    let mut cx = AppContext::new();
    let signal = cx.signal(1_i32);
    let view = cx.new_entity(|_| Counter { value: 0 });
    let view_id = view.id();
    cx.register_view_signal_deps(view_id, HashSet::from([signal.id()]));

    drop(view);
    cx.collect_garbage();
    cx.clear_frame_dirty();

    assert!(signal.set(2, &mut cx));
    assert!(
        !cx.dirty_views().contains(&view_id),
        "a collected view must not be dirtied by a signal it used to read"
    );
}

#[test]
fn re_registering_view_dependencies_unlinks_stale_signals() {
    let mut cx = AppContext::new();
    let used = cx.signal(1_i32);
    let dropped = cx.signal(2_i32);
    let view = cx.new_entity(|_| Counter { value: 0 });
    let view_id = view.id();

    cx.register_view_signal_deps(view_id, HashSet::from([used.id(), dropped.id()]));
    cx.register_view_signal_deps(view_id, HashSet::from([used.id()]));
    cx.clear_frame_dirty();

    assert!(dropped.set(3, &mut cx));
    assert!(
        !cx.dirty_views().contains(&view_id),
        "the view stopped reading this signal, so it must not be dirtied"
    );

    assert!(used.set(4, &mut cx));
    assert!(
        cx.dirty_views().contains(&view_id),
        "a signal the view still reads must dirty it"
    );
}

#[test]
fn memo_stops_recomputing_a_dependency_it_no_longer_reads() {
    let mut cx = AppContext::new();
    let flag = cx.signal(true);
    let left = cx.signal(1_i32);
    let right = cx.signal(100_i32);
    let runs = Rc::new(Cell::new(0usize));

    let (flag_in, left_in, right_in, runs_in) =
        (flag.clone(), left.clone(), right.clone(), Rc::clone(&runs));
    let memo = cx.memo(move |cx| {
        runs_in.set(runs_in.get() + 1);
        if flag_in.get(cx).unwrap_or(false) {
            left_in.get(cx).unwrap_or(0)
        } else {
            right_in.get(cx).unwrap_or(0)
        }
    });

    assert_eq!(runs.get(), 1);
    assert_eq!(memo.get(&cx), Some(1));

    // Switch branches: the memo now reads only `right`.
    assert!(flag.set(false, &mut cx));
    assert_eq!(memo.get(&cx), Some(100));
    let after_switch = runs.get();

    assert!(left.set(2, &mut cx));
    assert_eq!(
        runs.get(),
        after_switch,
        "a memo must not recompute for a dependency its last evaluation dropped"
    );

    assert!(right.set(101, &mut cx));
    assert_eq!(runs.get(), after_switch + 1);
    assert_eq!(memo.get(&cx), Some(101));
}

struct Watcher {
    hits: usize,
    chain: usize,
}

#[test]
fn observer_notifying_its_source_reentrantly_is_delivered_later() {
    let mut cx = AppContext::new();
    let source = cx.new_entity(|_| Counter { value: 0 });
    let watcher = cx.new_entity(|ecx| {
        ecx.observe(
            &source,
            move |state: &mut Watcher,
                  src: Entity<Counter>,
                  cx: &mut EntityContext<'_, Watcher>| {
                state.hits += 1;
                if state.chain > 0 {
                    state.chain -= 1;
                    src.update(cx.app(), |_counter, cx| cx.notify());
                }
            },
        )
        .unwrap()
        .detach();
        Watcher { hits: 0, chain: 1 }
    });
    source.update(&mut cx, |_counter, cx| cx.notify());
    assert_eq!(
        watcher.read(&cx).map(|w| w.hits),
        Some(2),
        "a notify issued from inside an observer must be delivered after the round"
    );
    assert_eq!(watcher.read(&cx).map(|w| w.chain), Some(0));
}

#[test]
fn g18_frame_swap_preserves_mid_frame_changes() {
    let mut app = AppContext::new();
    let first = app.signal(0u32);
    let second = app.signal(0u32);
    first.set(1, &mut app);
    app.clear_frame_dirty();
    second.set(2, &mut app);
    assert_eq!(app.frame_signals, HashSet::from([first.id()]));
    assert_eq!(app.dirty_signals, HashSet::from([second.id()]));
    assert!(app.needs_redraw());
    app.clear_frame_dirty();
    assert_eq!(app.frame_signals, HashSet::from([second.id()]));
    assert!(!app.needs_redraw());
}
#[test]
fn signal_short_circuits_equal_writes_and_drives_memo() {
    let mut cx = AppContext::new();
    let count = cx.signal(2_i32);
    let c_for_memo = count.clone();
    let doubled = cx.memo(move |cx| c_for_memo.get(cx).unwrap_or(0) * 2);

    assert_eq!(doubled.get(&cx), Some(4));
    cx.clear_frame_dirty();

    // Writing the exact same value must NOT dirty anything.
    assert!(!count.set(2, &mut cx));
    assert!(!cx.needs_redraw());
    assert!(cx.dirty_signals().is_empty());

    // Writing a new value updates the memo automatically.
    assert!(count.set(5, &mut cx));
    assert_eq!(doubled.get(&cx), Some(10));
    assert!(cx.needs_redraw());
    assert!(cx.dirty_signals().contains(&count.id()));
    assert!(cx.dirty_signals().contains(&doubled.signal().id()));
}

#[test]
fn new_entity_swap_and_guard_take_do_not_corrupt_or_wedge_contexts() {
    let mut a = AppContext::new();
    let mut b = AppContext::new();
    let b_entity = b.new_entity(|_| Counter { value: 999 });

    // Swapping `a` and `b` inside `new_entity` must neither overwrite `b_entity`
    // nor lose the newly constructed entity in the original context.
    let a_entity = a.new_entity(|cx| {
        std::mem::swap(cx.app(), &mut b);
        Counter { value: 42 }
    });
    // Now `b` holds the original context `a`, and `a` holds the original context `b`.
    assert_eq!(b_entity.read(&a).map(|c| c.value), Some(999));
    assert_eq!(a_entity.read(&b).map(|c| c.value), Some(42));
    assert_eq!(
        a_entity.update(&mut b, |c, _| {
            c.value += 1;
            c.value
        }),
        Some(43)
    );

    // Taking `AppContext` inside an observer/subscriber callback must clean up
    // `*_in_flight` on the original context and return listeners to it.
    let mut orig = AppContext::new();
    let src = orig.new_entity(|_| Counter { value: 0 });
    let stolen: Rc<RefCell<Option<AppContext>>> = Rc::new(RefCell::new(None));
    let obs_hits = Rc::new(Cell::new(0usize));
    let sub_hits = Rc::new(Cell::new(0usize));

    let stolen_obs = Rc::clone(&stolen);
    let obs_hits_cb = Rc::clone(&obs_hits);
    let watcher = orig.new_entity(|ecx| {
        ecx.observe(&src, move |_: &mut Counter, _, cx| {
            obs_hits_cb.set(obs_hits_cb.get() + 1);
            if obs_hits_cb.get() == 1 {
                *stolen_obs.borrow_mut() = Some(std::mem::take(cx.app()));
            }
        })
        .unwrap()
        .detach();
        Counter { value: 0 }
    });
    let _watcher = watcher;

    let stolen_sub = Rc::clone(&stolen);
    let sub_hits_cb = Rc::clone(&sub_hits);
    let _sub = orig.subscribe(&src, move |_: &CounterChanged, app| {
        sub_hits_cb.set(sub_hits_cb.get() + 1);
        if sub_hits_cb.get() == 1 {
            *stolen_sub.borrow_mut() = Some(std::mem::take(app));
        }
    });

    src.update(&mut orig, |_, cx| {
        cx.notify();
    });
    let mut moved_orig = stolen.borrow_mut().take().expect("moved original app");
    assert_eq!(obs_hits.get(), 1);
    // Original context must NOT be wedged in `observers_in_flight`: subsequent
    // notifications and events must still fire cleanly!
    src.update(&mut moved_orig, |_, cx| {
        cx.notify();
        cx.emit(CounterChanged(1));
    });
    assert_eq!(obs_hits.get(), 2);
    assert_eq!(sub_hits.get(), 1);
    // Subscriber also took `AppContext` on its first hit; original context
    // must NOT be wedged in `subscribers_in_flight` either!
    let mut moved_again = stolen
        .borrow_mut()
        .take()
        .expect("moved original app from subscriber");
    src.update(&mut moved_again, |_, cx| {
        cx.emit(CounterChanged(2));
    });
    assert_eq!(sub_hits.get(), 2);

    // Three-listener ordering test: `[front, mid, back]`. When `mid` moves
    // `AppContext` out via `mem::take` and returns normally, `back` must NOT
    // be invoked against the empty replacement context (which would drop it),
    // and must remain attached to the original context on subsequent rounds.
    let mut app3 = AppContext::new();
    let emitter = app3.new_entity(|_| Counter { value: 0 });
    let obs_counts = Rc::new(RefCell::new([0usize; 3]));
    let sub_counts = Rc::new(RefCell::new([0usize; 3]));
    let stolen3: Rc<RefCell<Option<AppContext>>> = Rc::new(RefCell::new(None));
    let mut keep_watchers = Vec::new();
    let mut keep_subs = Vec::new();

    for idx in 0..3 {
        let obs_counts = Rc::clone(&obs_counts);
        let stolen3_obs = Rc::clone(&stolen3);
        let w = app3.new_entity(|ecx| {
            ecx.observe(&emitter, move |_: &mut Counter, _, cx| {
                obs_counts.borrow_mut()[idx] += 1;
                if idx == 1 && obs_counts.borrow()[1] == 1 {
                    *stolen3_obs.borrow_mut() = Some(std::mem::take(cx.app()));
                }
            })
            .unwrap()
            .detach();
            Counter { value: idx as i32 }
        });
        keep_watchers.push(w);

        let sub_counts = Rc::clone(&sub_counts);
        let stolen3_sub = Rc::clone(&stolen3);
        let s = app3.subscribe(&emitter, move |_: &CounterChanged, app| {
            sub_counts.borrow_mut()[idx] += 1;
            if idx == 1 && sub_counts.borrow()[1] == 1 {
                *stolen3_sub.borrow_mut() = Some(std::mem::take(app));
            }
        });
        keep_subs.push(s);
    }
    let _keep = (keep_watchers, keep_subs);

    emitter.update(&mut app3, |_, cx| cx.notify());
    assert_eq!(*obs_counts.borrow(), [1, 1, 0]);
    let mut restored_obs = stolen3.borrow_mut().take().expect("taken by mid observer");
    emitter.update(&mut restored_obs, |_, cx| cx.notify());
    assert_eq!(*obs_counts.borrow(), [2, 2, 1]);

    emitter.update(&mut restored_obs, |_, cx| cx.emit(CounterChanged(10)));
    assert_eq!(*sub_counts.borrow(), [1, 1, 0]);
    let mut restored_sub = stolen3
        .borrow_mut()
        .take()
        .expect("taken by mid subscriber");
    emitter.update(&mut restored_sub, |_, cx| cx.emit(CounterChanged(20)));
    assert_eq!(*sub_counts.borrow(), [2, 2, 1]);
}
