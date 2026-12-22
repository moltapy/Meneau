use meneau_ui::runtime::*;
use std::time::{Duration, Instant};
#[test]
fn closing_a_window_immediately_releases_both_lanes() {
    let mut app = AppContext::new();
    let wake = app.wake_handle();
    let closed = app.open_window_scope();
    let live = TaskScope::Window(app.open_window_scope());
    let fill = |scope| {
        for _ in 0..1024 {
            wake.post(scope, Delivery::Critical, None, |_| {}).unwrap();
        }
        for key in 0..256 {
            wake.post(scope, Delivery::Latest(WakeKey(key)), None, |_| {})
                .unwrap();
        }
    };
    fill(TaskScope::Window(closed));
    app.close_window_scope(closed);
    assert_eq!(
        app.wake_stats(),
        WakeStats {
            accepted: 1024,
            cancelled_after_accept: 1024,
            ..Default::default()
        }
    );
    fill(live);
    assert_eq!(
        app.wake_stats(),
        WakeStats {
            accepted: 2048,
            cancelled_after_accept: 1024,
            pending: 1024,
            ..Default::default()
        }
    );
}
#[test]
fn t05_t06_t09_latest_flood_and_fair_critical_fifo_conservation() {
    let mut app = AppContext::new();
    let wake = app.wake_handle();
    let count = if cfg!(miri) { 257 } else { 100_000 };
    for i in 0..count {
        let status = wake
            .post(
                TaskScope::App,
                Delivery::Latest(WakeKey(0)),
                None,
                move |cx| cx.set_global(i),
            )
            .unwrap();
        assert_eq!(
            status,
            if i == 0 {
                PostStatus::Enqueued
            } else {
                PostStatus::Coalesced
            }
        );
    }
    for id in 1..256 {
        wake.post(TaskScope::App, Delivery::Latest(WakeKey(id)), None, |_| {})
            .unwrap();
    }
    assert_eq!(
        wake.post(TaskScope::App, Delivery::Latest(WakeKey(256)), None, |_| {}),
        Err(PostError::Full)
    );
    app.set_global(Vec::<usize>::new());
    for id in 0..1024 {
        wake.post(TaskScope::App, Delivery::Critical, None, move |cx| {
            cx.update_global::<Vec<usize>, _>(|v| v.push(id));
        })
        .unwrap();
    }
    assert_eq!(
        wake.post(TaskScope::App, Delivery::Critical, None, |_| panic!()),
        Err(PostError::Full)
    );
    app.update_foreground(app.now());
    assert_eq!(app.global::<i32>(), Some(&(count - 1)));
    assert_eq!(app.wake_stats().delivered, 32);
    for _ in 1..20 {
        app.update_foreground(app.now());
    }
    assert_eq!(
        app.global::<Vec<usize>>().unwrap(),
        &(0..1024).collect::<Vec<_>>()
    );
    assert_eq!(
        app.wake_stats(),
        WakeStats {
            accepted: 1024,
            delivered: 1024,
            ..Default::default()
        }
    );
}
#[test]
fn scope_expiry_and_deadlines_are_distinct_before_and_after_accept() {
    let clock = VirtualClock::new(Instant::now());
    let mut app = AppContext::with_clock(clock.clone());
    let win = app.open_window_scope();
    let end = clock.now() + Duration::from_secs(1);
    let wake = app.wake_handle();
    let post = |scope, expires| {
        wake.post(scope, Delivery::Critical, expires, |_| {
            panic!("late delivery")
        })
    };
    post(TaskScope::Window(win), None).unwrap();
    post(TaskScope::App, Some(end)).unwrap();
    app.close_window_scope(win);
    clock.advance(Duration::from_secs(1));
    assert_eq!(post(TaskScope::App, Some(end)), Err(PostError::Expired));
    assert_eq!(
        post(TaskScope::Window(win), None),
        Err(PostError::ScopeExpired)
    );
    app.update_foreground(clock.now());
    assert_eq!(
        app.wake_stats(),
        WakeStats {
            accepted: 2,
            expired_after_accept: 1,
            cancelled_after_accept: 1,
            ..Default::default()
        }
    );
    drop(app);
    assert_eq!(post(TaskScope::App, None), Err(PostError::Closed));
}

#[cfg(not(miri))]
#[test]
fn concurrent_latest_flood_and_critical_producers_account_for_every_result() {
    let mut app = AppContext::new();
    app.set_global(Vec::<usize>::new());
    let sender = app.wake_handle();
    let barrier = std::sync::Barrier::new(3);
    let producer = |start: usize| {
        barrier.wait();
        let mut full = 0;
        for id in start..start + 700 {
            match sender.post(TaskScope::App, Delivery::Critical, None, move |app| {
                app.update_global::<Vec<usize>, _>(|messages| messages.push(id));
            }) {
                Ok(PostStatus::Enqueued) => (),
                Err(PostError::Full) => full += 1,
                status => panic!("unexpected status {status:?}"),
            }
        }
        full
    };
    let latest_count: i32 = if cfg!(miri) { 256 } else { 100_000 };
    let rejected = std::thread::scope(|scope| {
        let latest = scope.spawn(|| {
            barrier.wait();
            for seq in 0..latest_count {
                sender
                    .post(
                        TaskScope::App,
                        Delivery::Latest(WakeKey(8)),
                        None,
                        move |app| app.set_global(seq),
                    )
                    .unwrap();
            }
        });
        let producer = &producer;
        let a = scope.spawn(move || producer(0));
        let b = scope.spawn(move || producer(700));
        latest.join().unwrap();
        a.join().unwrap() + b.join().unwrap()
    });
    let stats = app.wake_stats();
    assert_eq!(stats.accepted + rejected, 1400);
    assert_eq!((stats.accepted, stats.pending), (1024, 1024));
    app.update_foreground(app.now());
    assert_eq!(app.global::<i32>(), Some(&(latest_count - 1)));
    for _ in 1..17 {
        app.update_foreground(app.now());
    }
    let stats = app.wake_stats();
    assert_eq!(stats.pending, 0);
    assert_eq!(
        stats.accepted,
        stats.delivered + stats.pending + stats.cancelled_after_accept + stats.expired_after_accept
    );
    let delivered = app.global::<Vec<usize>>().unwrap();
    let unique = delivered.iter().collect::<std::collections::HashSet<_>>();
    assert_eq!(unique.len(), 1024);
    assert_eq!(delivered.len(), unique.len());
    for start in [0, 700] {
        assert!(
            delivered
                .iter()
                .filter(|id| (start..start + 700).contains(*id))
                .is_sorted()
        );
    }
}
