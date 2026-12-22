use meneau_core::Size;
use meneau_ui::runtime::*;
use std::{
    cell::{Cell, RefCell},
    future::pending,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};
fn poll<T>(task: &mut Task<T>) -> Poll<Result<T, TaskError>> {
    Pin::new(task).poll(&mut Context::from_waker(Waker::noop()))
}
#[test]
fn panicking_foreground_jobs_fail_without_abandoning_the_batch() {
    let mut app = AppContext::new();
    let mut future = app.spawn_local(TaskScope::App, async { panic!("failed poll") });
    let period = std::time::Duration::from_millis(1);
    let mut interval = app.interval(TaskScope::App, period, |_| panic!("failed tick"));
    let mut after = app.spawn_local(TaskScope::App, async { 7 });
    app.update_foreground(app.now() + period);
    assert_eq!(poll(&mut future), Poll::Ready(Err(TaskError::WorkerFailed)));
    assert_eq!(
        poll(&mut interval),
        Poll::Ready(Err(TaskError::WorkerFailed))
    );
    assert_eq!(poll(&mut after), Poll::Ready(Ok(7)));
    assert_eq!(app.live_task_count(), 0);
}

#[test]
fn cancel_discards_an_already_completed_unobserved_value() {
    let mut app = AppContext::new();
    let value = Rc::new(());
    let result = value.clone();
    let mut task = app.spawn_local(TaskScope::App, async move { result });
    app.update_foreground(app.now());
    assert_eq!(app.live_task_count(), 0);
    assert_eq!(Rc::strong_count(&value), 2);
    task.cancel();
    task.cancel();
    assert_eq!(Rc::strong_count(&value), 1);
    assert_eq!(poll(&mut task), Poll::Ready(Err(TaskError::Cancelled)));
}
#[test]
fn t01_t02_drop_close_and_await() {
    let mut app = AppContext::new();
    let win = app.open_window_scope();
    let mut result = app.spawn_local(TaskScope::App, async { 42u64 });
    let mut unobserved = app.spawn_local(TaskScope::Window(win), async { 19u64 });
    let mut waiting = app.spawn_local(TaskScope::Window(win), pending::<()>());
    let dropped = app.spawn_local(TaskScope::App, async { panic!("dropped") });
    drop(dropped);
    app.update_foreground(app.now());
    assert_eq!(poll(&mut result), Poll::Ready(Ok(42)));
    assert_eq!(poll(&mut waiting), Poll::Pending);
    app.close_window_scope(win);
    assert_eq!(
        poll(&mut unobserved),
        Poll::Ready(Err(TaskError::ScopeExpired))
    );
    assert_eq!(
        poll(&mut waiting),
        Poll::Ready(Err(TaskError::ScopeExpired))
    );
    let mut task = app.spawn_local(TaskScope::App, pending::<()>());
    drop(app);
    assert_eq!(poll(&mut task), Poll::Ready(Err(TaskError::ExecutorClosed)));
}

struct Shared(RefCell<Vec<UiAction<()>>>, Vec<(TaskScope, Task<()>)>);
impl View for Shared {
    fn view(&self, ui: &Ui<Self>) -> Node {
        self.0
            .borrow_mut()
            .push(ui.action(|m, tx| m.1.push((tx.task_scope(), tx.spawn_local(pending())))));
        div().size_full().into_node()
    }
}
struct Empty;
impl View for Empty {
    fn view(&self, _: &Ui<Self>) -> Node {
        div().into_node()
    }
}
#[test]
fn t03_t04_unmount_isolated_between_windows_even_for_a_shared_entity() {
    let mut app = AppContext::new();
    let model = app.new_entity(|_| Shared(RefCell::default(), Vec::new()));
    let root = AnyView::from_view(model.clone());
    let mut windows = [0, 1].map(|_| WindowContext::new(Size::new(100., 100.), 1.));
    for w in &mut windows {
        w.bind_scope(app.open_window_scope());
        let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
        let action = model.read(&app).unwrap().0.borrow_mut().pop().unwrap();
        action.dispatch(&(), w, &mut app).unwrap();
    }
    assert_eq!(app.live_task_count(), 2);
    let dead_scope = model.read(&app).unwrap().1[0].0;
    app.wake_handle()
        .post(dead_scope, Delivery::Critical, None, |_| panic!("stale"))
        .unwrap();
    let other = AnyView::from_view(app.new_entity(|_| Empty));
    let _ = windows[0].render_root(&other, &mut app, &mut MonospaceEstimateMeasurer);
    assert_eq!(app.wake_stats().cancelled_after_accept, 1);
    app.update_foreground(app.now());
    assert_eq!(app.live_task_count(), 1);
    model.update(&mut app, |m, _| {
        assert_ne!(m.1[0].0, m.1[1].0);
        assert_eq!(
            poll(&mut m.1[0].1),
            Poll::Ready(Err(TaskError::ScopeExpired))
        );
        assert_eq!(poll(&mut m.1[1].1), Poll::Pending);
    });
}
#[test]
fn t08_wake_while_polling_survives_batch() {
    let mut app = AppContext::new();
    let count = Rc::new(Cell::new(0));
    let n = count.clone();
    let mut task = app.spawn_local(
        TaskScope::App,
        std::future::poll_fn(move |cx| {
            n.set(n.get() + 1);
            if n.get() == 1 {
                cx.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(n.get())
            }
        }),
    );
    app.update_foreground(app.now());
    assert_eq!(count.get(), 1);
    app.update_foreground(app.now());
    assert_eq!(poll(&mut task), Poll::Ready(Ok(2)));
}
#[cfg(not(miri))]
#[test]
fn t07_t11_worker_failure_cancellation_and_reserved_result() {
    use std::sync::mpsc;
    let mut app = AppContext::new();
    let win = app.open_window_scope();
    let (sender, receiver) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let mut task = app
        .spawn_background(TaskScope::Window(win), move |token| {
            sender.send(()).unwrap();
            wait.recv().unwrap();
            assert!(token.is_cancelled());
            sender.send(()).unwrap();
        })
        .unwrap();
    receiver.recv().unwrap();
    app.close_window_scope(win);
    release.send(()).unwrap();
    receiver.recv().unwrap();
    assert_eq!(poll(&mut task), Poll::Ready(Err(TaskError::ScopeExpired)));
    let mut failed = app
        .spawn_background(TaskScope::App, |_| panic!("failure"))
        .unwrap();
    let mut value = app.spawn_background(TaskScope::App, |_| 99u64).unwrap();
    let wake = app.wake_handle();
    for _ in 0..1024 {
        wake.post(TaskScope::App, Delivery::Critical, None, |_| {})
            .unwrap();
    }
    let deadline = app.now() + std::time::Duration::from_secs(10);
    while app.live_task_count() != 0 && app.now() < deadline {
        app.update_foreground(app.now());
        std::thread::yield_now();
    }
    assert_eq!(poll(&mut failed), Poll::Ready(Err(TaskError::WorkerFailed)));
    assert_eq!(poll(&mut value), Poll::Ready(Ok(99)));
}
