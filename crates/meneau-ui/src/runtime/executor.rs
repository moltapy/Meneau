//! UI-thread work. Only the inbox, virtual clock and task wake flags cross threads.
mod background;
mod clock;
mod inbox;
mod task;
use super::{AppContext, AppId, SlotId, element::ViewMountId};
pub use clock::{Clock, SystemClock, VirtualClock};
use inbox::Inbox;
pub use inbox::{AppWakeHandle, Delivery, PostError, PostStatus, WakeKey, WakeStats};
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, Ordering},
};
use std::task::{Context, Wake, Waker};
use std::time::{Duration, Instant};
use task::complete;
pub use task::{CancellationToken, Task, TaskError};

/// Unique window lifetime within one application.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct WindowScope(pub(super) AppId, pub(super) u64);

/// Identity of a mounted view, including its unique mount generation.
/// A headless mount can exist without an explicit window token.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct ViewScope {
    window: Option<WindowScope>,
    mount: ViewMountId,
}

impl ViewScope {
    pub(crate) const fn window(self) -> Option<WindowScope> {
        self.window
    }

    pub(crate) const fn mount(self) -> ViewMountId {
        self.mount
    }
}

/// Lifetime checked immediately before each poll or delivery.
#[non_exhaustive]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum TaskScope {
    /// Until application teardown.
    App,
    /// Until this window closes.
    Window(WindowScope),
    /// Until this mount is detached.
    View(ViewScope),
}
pub(super) struct Ready {
    pub(super) ready: AtomicBool,
    pub(super) cancelled: AtomicBool,
    inbox: Weak<Inbox>,
}
impl Wake for Ready {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.ready.store(true, Ordering::Release);
        if let Some(inbox) = self.inbox.upgrade() {
            inbox.wake();
        }
    }
}

type ForegroundDeliver = Box<dyn FnOnce(&mut AppContext)>;
type LocalBoxFuture<T> = Pin<Box<dyn Future<Output = T>>>;

enum Work {
    Future(LocalBoxFuture<()>),
    FutureThen {
        target: SlotId,
        future: LocalBoxFuture<ForegroundDeliver>,
    },
    Interval {
        next: Option<Instant>,
        period: Duration,
        run: Box<dyn FnMut(&mut AppContext)>,
    },
}

struct DeferredCompletion {
    scope: TaskScope,
    target: SlotId,
    deliver: ForegroundDeliver,
}

pub(super) fn complete_task_slot<T>(slot: &task::Completion<T>, outcome: Result<T, TaskError>) {
    complete(slot, outcome);
}
struct Job {
    scope: TaskScope,
    signal: Arc<Ready>,
    work: Work,
    abandon: Option<Box<dyn FnOnce(TaskError)>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.signal.cancelled.store(true, Ordering::Release);
        if let Some(f) = self.abandon.take() {
            f(TaskError::ScopeExpired);
        }
    }
}

/// Single-threaded scheduler. Futures may own local state.
#[derive(Default)]
pub(super) struct ForegroundExecutor {
    inbox: Arc<Inbox>,
    jobs: VecDeque<Job>,
    deferred_completions: VecDeque<DeferredCompletion>,
    draining_completions: bool,
    active_mounts: RefCell<HashSet<ViewMountId>>,
    workers: Option<background::BackgroundPool>,
    #[cfg(feature = "semantic-driver")]
    manual: Option<VecDeque<background::Job>>,
    serial: u64,
}
impl Drop for ForegroundExecutor {
    fn drop(&mut self) {
        self.inbox.close();
        self.deferred_completions.clear();
        for mut job in self.jobs.drain(..) {
            job.signal.cancelled.store(true, Ordering::Release);
            if let Some(f) = job.abandon.take() {
                f(TaskError::ExecutorClosed);
            }
        }
    }
}
impl ForegroundExecutor {
    fn revoke(&mut self, ends: impl Fn(TaskScope) -> bool) {
        self.inbox.revoke(&ends);
        self.jobs.retain(|job| !ends(job.scope));
        self.deferred_completions.retain(|item| !ends(item.scope));
    }
    pub(super) fn cancel_entities(&mut self, dead: &HashSet<SlotId>) {
        self.active_mounts
            .get_mut()
            .retain(|mount| !dead.contains(&mount.owner));
        self.revoke(|s| matches!(s,TaskScope::View(v) if dead.contains(&v.mount.owner)));
    }
    pub(super) fn unmount(&mut self, mount: ViewMountId) {
        self.active_mounts.get_mut().remove(&mount);
        self.revoke(|s| matches!(s,TaskScope::View(v) if v.mount==mount));
    }
    pub(super) fn wake(&self) {
        self.inbox.wake();
    }
    pub(super) fn ready_task<T: 'static>(
        &self,
        scope: TaskScope,
        outcome: Result<T, TaskError>,
    ) -> Task<T> {
        let task = Task::new(&self.inbox, scope);
        complete(&task.slot, outcome);
        task
    }
    pub(super) fn pending_task<T: 'static>(
        &self,
        scope: TaskScope,
    ) -> (Task<T>, task::Completion<T>, Arc<Ready>) {
        let task = Task::new(&self.inbox, scope);
        let slot = task.slot.clone();
        let signal = task.signal.clone();
        (task, slot, signal)
    }
    fn add<T: 'static>(&mut self, scope: TaskScope, task: &Task<T>, work: Work) {
        let slot = task.slot.clone();
        self.jobs.push_back(Job {
            scope,
            signal: task.signal.clone(),
            work,
            abandon: Some(Box::new(move |err| complete(&slot, Err(err)))),
        });
        self.inbox.wake();
    }
}

impl AppContext {
    /// Creates an application driven by a virtual clock.
    pub fn with_clock(clock: VirtualClock) -> Self {
        let mut app = Self::new();
        if let Some(inbox) = Arc::get_mut(&mut app.executor.inbox) {
            inbox.clock = Some(clock);
        }
        app
    }
    /// Time used for UI behavior.
    pub fn now(&self) -> Instant {
        self.executor.inbox.now()
    }
    pub(crate) fn register_mount(&self, mount: ViewMountId) {
        if mount.owner.app_id() == self.app_id() && self.is_live(mount.owner) {
            self.executor.active_mounts.borrow_mut().insert(mount);
        }
    }
    pub(crate) fn is_mount_active(&self, mount: ViewMountId) -> bool {
        mount.owner.app_id() == self.app_id()
            && self.is_live(mount.owner)
            && self.executor.active_mounts.borrow().contains(&mount)
    }
    /// Register a lifetime after the action owner has passed window validation.
    pub(super) fn view_scope(&self, mount: ViewMountId, window: Option<TaskScope>) -> TaskScope {
        let window = match window {
            Some(TaskScope::Window(scope)) => Some(scope),
            _ => None,
        };
        let scope = TaskScope::View(ViewScope { window, mount });
        if self.is_mount_active(mount) {
            let mut queues = self.executor.inbox.queues();
            if window.is_none_or(|id| queues.valid(TaskScope::Window(id))) {
                queues.active.insert(scope);
            }
        }
        scope
    }
    /// Registers a local future for polling on the next update.
    pub fn spawn_local<T: 'static>(
        &mut self,
        scope: TaskScope,
        future: impl Future<Output = T> + 'static,
    ) -> Task<T> {
        let task = Task::new(&self.executor.inbox, scope);
        let slot = task.slot.clone();
        self.executor.add(
            scope,
            &task,
            Work::Future(Box::pin(async move {
                complete(&slot, Ok(future.await));
            })),
        );
        task
    }
    pub(super) fn spawn_managed(
        &mut self,
        scope: TaskScope,
        target: SlotId,
        future: impl Future<Output = Box<dyn FnOnce(&mut AppContext)>> + 'static,
    ) {
        let signal = Arc::new(Ready {
            ready: AtomicBool::new(true),
            cancelled: AtomicBool::new(false),
            inbox: Arc::downgrade(&self.executor.inbox),
        });
        self.executor.jobs.push_back(Job {
            scope,
            signal,
            work: Work::FutureThen {
                target,
                future: Box::pin(future),
            },
            abandon: None,
        });
        self.executor.inbox.wake();
    }
    fn valid_deferred(&self, item: &DeferredCompletion) -> bool {
        self.valid_scope(item.scope)
    }
    pub(crate) fn drain_deferred_completions(&mut self) {
        if self.executor.deferred_completions.is_empty()
            || self.executor.draining_completions
            || self.has_active_lease_or_batch()
        {
            return;
        }
        self.executor.draining_completions = true;
        loop {
            let mut next_deliver: Option<ForegroundDeliver> = None;
            let mut idx = 0;
            while idx < self.executor.deferred_completions.len() {
                if !self.valid_deferred(&self.executor.deferred_completions[idx]) {
                    self.executor.deferred_completions.remove(idx);
                    continue;
                }
                let target = self.executor.deferred_completions[idx].target;
                if self.is_entity_leased(target) {
                    idx += 1;
                    continue;
                }
                if let Some(item) = self.executor.deferred_completions.remove(idx) {
                    next_deliver = Some(item.deliver);
                }
                break;
            }
            if let Some(deliver) = next_deliver {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    deliver(self);
                }));
                self.flush_effects();
            } else {
                break;
            }
        }
        self.executor.draining_completions = false;
    }
    /// Hold subsequent worker jobs until explicitly completed by a test.
    #[cfg(feature = "semantic-driver")]
    pub fn enable_manual_background(&mut self) {
        self.executor.manual.get_or_insert_with(VecDeque::new);
    }
    /// Number of held worker jobs.
    #[cfg(feature = "semantic-driver")]
    pub fn pending_background(&self) -> usize {
        self.executor.manual.as_ref().map_or(0, VecDeque::len)
    }
    /// Run the selected test job. Results still require an update pass.
    #[cfg(feature = "semantic-driver")]
    pub fn complete_background(&mut self, index: usize) -> bool {
        let Some(mut job) = self
            .executor
            .manual
            .as_mut()
            .and_then(|queue| queue.remove(index))
        else {
            return false;
        };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run()));
        true
    }
    fn schedule_worker(&mut self, job: background::Job) -> Result<(), TaskError> {
        #[cfg(feature = "semantic-driver")]
        if let Some(queue) = &mut self.executor.manual {
            if queue.len() >= 1024 {
                return Err(TaskError::QueueFull);
            }
            queue.push_back(job);
            return Ok(());
        }
        let pool = self
            .executor
            .workers
            .get_or_insert_with(background::BackgroundPool::new);
        if pool.in_flight() >= 1024 {
            return Err(TaskError::QueueFull);
        }
        pool.execute(job);
        Ok(())
    }
    /// Schedule blocking work and reserve an independent one-result channel.
    /// Worker completion is polled only after UI-thread lifetime validation.
    pub fn spawn_background<T: Send + 'static>(
        &mut self,
        scope: TaskScope,
        work: impl FnOnce(CancellationToken) -> T + Send + 'static,
    ) -> Result<Task<T>, TaskError> {
        if !self.valid_scope(scope) {
            return Err(TaskError::ScopeExpired);
        }
        let task = Task::new(&self.executor.inbox, scope);
        let token = CancellationToken(task.signal.clone());
        let (sender, mut receiver) = crate::channel::unbounded();
        self.schedule_worker(background::Job::new(
            move || {
                if !token.is_cancelled() {
                    let _ = sender.send(work(token));
                }
            },
            || {},
        ))?;
        let slot = task.slot.clone();
        self.executor.add(
            scope,
            &task,
            Work::Future(Box::pin(async move {
                complete(&slot, receiver.recv().await.ok_or(TaskError::WorkerFailed));
            })),
        );
        Ok(task)
    }
    /// Schedules periodic work with a 1 ms minimum, coalescing missed intervals after suspension.
    /// A deadline outside the clock range stays dormant until cancellation.
    pub fn interval(
        &mut self,
        scope: TaskScope,
        period: Duration,
        run: impl FnMut(&mut AppContext) + 'static,
    ) -> Task<()> {
        let period = period.max(Duration::from_millis(1));
        let next = self.now().checked_add(period);
        let task = Task::new(&self.executor.inbox, scope);
        self.executor.add(
            scope,
            &task,
            Work::Interval {
                next,
                period,
                run: Box::new(run),
            },
        );
        task
    }
    /// A sender that cannot keep this application alive.
    pub fn wake_handle(&self) -> AppWakeHandle {
        AppWakeHandle(Arc::downgrade(&self.executor.inbox))
    }
    /// Installs the platform wakeup and schedules an initial pass for existing work.
    pub fn set_update_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self
            .executor
            .inbox
            .notify
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(wake));
        self.executor.inbox.wake();
    }
    /// Allocates a lifetime token for a newly opened window.
    pub fn open_window_scope(&mut self) -> WindowScope {
        let id = WindowScope(self.app_id(), self.next_window_serial());
        self.executor
            .inbox
            .queues()
            .active
            .insert(TaskScope::Window(id));
        id
    }
    pub(super) fn next_window_serial(&mut self) -> u64 {
        self.executor.serial = self
            .executor
            .serial
            .checked_add(1)
            .unwrap_or_else(|| std::process::abort());
        self.executor.serial
    }
    /// Cancels all work for this window, including results still in transit.
    pub fn close_window_scope(&mut self, id: WindowScope) {
        if self.valid_scope(TaskScope::Window(id)) {
            let ends = |s| {
                s == TaskScope::Window(id)
                    || matches!(s, TaskScope::View(v) if v.window == Some(id))
            };
            self.executor.revoke(ends);
            self.animations.revoke(ends);
            self.desktop.revoke(ends);
            self.desktop.detach_window(id);
            self.remove_window(id.into());
            self.executor.inbox.wake();
        }
    }
    pub(super) fn valid_scope(&self, scope: TaskScope) -> bool {
        self.executor.inbox.queues().valid(scope)
    }
    fn valid_job(&self, job: &Job) -> bool {
        !job.signal.cancelled.load(Ordering::Acquire) && self.valid_scope(job.scope)
    }
    /// Active local tasks and timers.
    pub fn live_task_count(&self) -> usize {
        let live_jobs = self
            .executor
            .jobs
            .iter()
            .filter(|j| self.valid_job(j))
            .count();
        let live_deferred = self
            .executor
            .deferred_completions
            .iter()
            .filter(|d| self.valid_deferred(d))
            .count();
        live_jobs + live_deferred
    }
    /// Drains a bounded batch, polls ready tasks once and returns the next timer.
    pub fn update_foreground(&mut self, now: Instant) -> Option<Instant> {
        const BUDGET: usize = 64;
        self.flush_effects();
        self.drain_deferred_completions();
        let now = self
            .executor
            .inbox
            .clock
            .as_ref()
            .map_or(now, VirtualClock::now);
        self.deliver_batch(now, BUDGET);
        // Snapshot the queue so spawned jobs and self-wakes cannot starve input.
        let mut batch = std::mem::take(&mut self.executor.jobs);
        let mut budget = BUDGET;
        while budget > 0 {
            let Some(mut job) = batch.pop_front() else {
                break;
            };
            if !self.valid_job(&job) {
                continue;
            }
            let result = match &mut job.work {
                Work::Future(f) if job.signal.ready.swap(false, Ordering::AcqRel) => {
                    budget -= 1;
                    let waker = Waker::from(job.signal.clone());
                    catch_unwind(AssertUnwindSafe(|| {
                        f.as_mut().poll(&mut Context::from_waker(&waker)).is_ready()
                    }))
                }
                Work::FutureThen { target, future }
                    if job.signal.ready.swap(false, Ordering::AcqRel) =>
                {
                    budget -= 1;
                    let target_slot = *target;
                    let waker = Waker::from(job.signal.clone());
                    let polled = catch_unwind(AssertUnwindSafe(|| {
                        future.as_mut().poll(&mut Context::from_waker(&waker))
                    }));
                    match polled {
                        Ok(std::task::Poll::Ready(deliver)) => {
                            if self.is_entity_leased(target_slot) {
                                self.executor
                                    .deferred_completions
                                    .push_back(DeferredCompletion {
                                        scope: job.scope,
                                        target: target_slot,
                                        deliver,
                                    });
                                self.executor.inbox.wake();
                                Ok(true)
                            } else {
                                catch_unwind(AssertUnwindSafe(|| {
                                    deliver(self);
                                    true
                                }))
                            }
                        }
                        Ok(std::task::Poll::Pending) => Ok(false),
                        Err(payload) => Err(payload),
                    }
                }
                Work::Interval { next, period, run } if next.is_some_and(|at| at <= now) => {
                    budget -= 1;
                    *next = now.checked_add(*period);
                    catch_unwind(AssertUnwindSafe(|| {
                        run(self);
                        false
                    }))
                }
                _ => Ok(false),
            };
            match result {
                Ok(true) => {
                    job.abandon = None;
                    continue;
                }
                Err(_) => {
                    if let Some(fail) = job.abandon.take() {
                        fail(TaskError::WorkerFailed);
                    }
                    continue;
                }
                Ok(false) => {}
            }
            if self.valid_job(&job) {
                self.executor.jobs.push_back(job);
            }
        }
        batch.append(&mut self.executor.jobs);
        self.executor.jobs = batch;
        let animation_deadline = self.step_animations(now);
        self.flush_effects();
        let mut deadline = None;
        let mut more = self.executor.inbox.queues().pending()
            || !self.executor.deferred_completions.is_empty();
        for job in &self.executor.jobs {
            if !self.valid_job(job) {
                more = true;
                continue;
            }
            match job.work {
                Work::Future(_) | Work::FutureThen { .. } => {
                    more |= job.signal.ready.load(Ordering::Acquire)
                }
                Work::Interval { next: None, .. } => {}
                Work::Interval {
                    next: Some(next), ..
                } => {
                    more |= next <= now;
                    deadline = Some(deadline.map_or(next, |d: Instant| d.min(next)));
                }
            }
        }
        if let Some(anim_at) = animation_deadline {
            more |= anim_at <= now;
            deadline = Some(deadline.map_or(anim_at, |d: Instant| d.min(anim_at)));
        }
        if more {
            self.executor.inbox.wake();
        }
        deadline
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::EventEmitter;
    use std::sync::atomic::AtomicUsize;
    use std::{cell::Cell, rc::Rc};
    #[test]
    fn oversized_deadlines_do_not_panic_or_spin() {
        let now = Instant::now();
        let clock = VirtualClock::new(now);
        clock.advance(Duration::MAX);
        assert_eq!(clock.now(), now);
        let mut app = AppContext::with_clock(clock);
        let _task = app.interval(TaskScope::App, Duration::MAX, |_| panic!());
        assert_eq!(app.update_foreground(now), None);
    }

    #[test]
    fn g17_local_task_scope_and_late_background_results() {
        struct Model;
        impl EventEmitter<()> for Model {}
        let mut app = AppContext::new();
        let counts = (app.live_task_count(), app.live_subscription_count());
        let window = app.open_window_scope();
        let model = app.new_entity(|_| Model);
        let source = app.new_entity(|_| Model);
        model.update(&mut app, |_, cx| {
            cx.subscribe(&source, |_, _, _: &(), _| panic!())
                .unwrap()
                .detach();
            cx.observe(&source, |_, _, _| panic!()).unwrap().detach();
        });
        assert_eq!(app.live_subscription_count(), 2);
        let shared = Rc::new(Cell::new(0));
        let local = shared.clone();
        let win = TaskScope::Window(window);
        let entity = TaskScope::Window(app.open_window_scope());
        let _window_task = app.spawn_local(win, async move {
            local.set(1);
            std::future::pending::<()>().await;
        });
        let _entity_task = app.spawn_local(entity, std::future::pending::<()>());
        let cancelled = app.spawn_local(TaskScope::App, async { panic!("cancelled task polled") });
        drop(cancelled);
        app.update_foreground(Instant::now());
        assert_eq!((app.live_task_count(), shared.get()), (2, 1));
        let sender = app.wake_handle();
        let worker = sender.clone();
        std::thread::spawn(move || {
            for scope in [win, entity] {
                worker
                    .post(scope, Delivery::Critical, None, |app| {
                        app.set_global(123u32)
                    })
                    .unwrap();
            }
        })
        .join()
        .unwrap();
        app.close_window_scope(window);
        if let TaskScope::Window(other) = entity {
            app.close_window_scope(other);
        }
        drop(model);
        app.flush_effects();
        let _replacement = app.new_entity(|_| Model);
        app.update_foreground(Instant::now());
        assert!(app.global::<u32>().is_none());
        assert_eq!(Rc::strong_count(&shared), 1);
        assert_eq!(
            counts,
            (app.live_task_count(), app.live_subscription_count())
        );
        drop(app);
        assert_eq!(
            sender.post(TaskScope::App, Delivery::Critical, None, |_| panic!()),
            Err(PostError::Closed)
        );
    }

    #[test]
    fn g17_budget_rearms_and_wake_during_poll_is_preserved() {
        let mut app = AppContext::new();
        let wakes = Arc::new(AtomicUsize::new(0));
        let log = wakes.clone();
        app.set_update_waker(move || {
            log.fetch_add(1, Ordering::Relaxed);
        });
        let sender = app.wake_handle();
        app.set_global(0usize);
        for _ in 0..130 {
            sender
                .post(TaskScope::App, Delivery::Critical, None, |app| {
                    app.update_global::<usize, _>(|n| *n += 1);
                })
                .unwrap();
        }
        let polls = Rc::new(Cell::new(0));
        let local = polls.clone();
        let _task = app.spawn_local(
            TaskScope::App,
            std::future::poll_fn(move |cx| {
                local.set(local.get() + 1);
                if local.get() == 1 {
                    cx.waker().wake_by_ref();
                    std::task::Poll::Pending
                } else {
                    std::task::Poll::Ready(())
                }
            }),
        );
        for n in [64, 128, 130] {
            wakes.store(0, Ordering::Relaxed);
            app.update_foreground(Instant::now());
            assert_eq!(app.global::<usize>(), Some(&n));
            assert_eq!(wakes.load(Ordering::Relaxed) > 0, n < 130);
        }
        assert_eq!(polls.get(), 2);
        assert_eq!(app.live_task_count(), 0);
    }
}
