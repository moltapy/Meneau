use meneau_core::InputKey;
use meneau_ui::{
    FrameClock, KeyContextStack, KeySequenceResult, KeySequenceState, Keymap, runtime::*,
};
use std::time::{Duration, Instant};
#[test]
fn t10_interval_coalesces_without_drift_or_spinning() {
    let clock = VirtualClock::new(Instant::now());
    let mut cx = AppContext::with_clock(clock.clone());
    cx.set_global(0usize);
    let task = cx.interval(TaskScope::App, Duration::ZERO, |cx| {
        cx.update_global::<usize, _>(|v| *v += 1);
    });
    let next = cx.update_foreground(cx.now() + Duration::from_secs(1));
    assert_eq!(next, Some(clock.now() + Duration::from_millis(1)));
    clock.advance(Duration::from_secs(9));
    cx.update_foreground(clock.now());
    cx.update_foreground(clock.now());
    assert_eq!(cx.global::<usize>(), Some(&1));
    drop(task);
    assert_eq!(cx.update_foreground(clock.now()), None);
}
#[test]
fn t12_animation_and_key_timeout_observe_the_same_virtual_clock() {
    let clock = VirtualClock::new(Instant::now());
    let mut frame = FrameClock::with_clock(clock.clone());
    frame.tick();
    let mut state = KeySequenceState::with_timeout(Duration::from_millis(10));
    state.set_clock(Some(clock.clone()));
    let mut map = Keymap::new();
    map.bind_sequence([InputKey::Home.into(), InputKey::End.into()], 1u8);
    let contexts = KeyContextStack::new();
    assert!(matches!(
        map.resolve_sequence(&contexts, InputKey::Home, &mut state),
        KeySequenceResult::Pending
    ));
    let delay = Duration::from_millis(10);
    clock.advance(delay);
    assert!(state.expire());
    assert_eq!(frame.tick().delta(), delay);
    frame.reset();
    frame.tick();
    clock.advance(delay);
    assert_eq!(frame.tick().delta(), delay);
}

#[test]
fn manual_worker_completion_preserves_scope_and_order() {
    use std::{
        pin::Pin,
        task::{Context, Poll, Waker},
    };
    let mut app = AppContext::new();
    app.enable_manual_background();
    let id = app.open_window_scope();
    let mut first: Task<()> = app
        .spawn_background(TaskScope::Window(id), |_| panic!("cancelled job ran"))
        .unwrap();
    let mut second = app.spawn_background(TaskScope::App, |_| 42).unwrap();
    assert_eq!(app.pending_background(), 2);
    assert!(app.complete_background(1));
    app.update_foreground(app.now());
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(Pin::new(&mut second).poll(&mut cx), Poll::Ready(Ok(42)));
    app.close_window_scope(id);
    assert!(app.complete_background(0));
    assert_eq!(
        Pin::new(&mut first).poll(&mut cx),
        Poll::Ready(Err(TaskError::ScopeExpired))
    );
    assert!(!app.complete_background(0));
}
