//! A pool of background threads for blocking work.
//!
//! The executor polls futures on the UI thread, so a future that blocks
//! stalls the frame that polls it. Reading a file, resolving a name, or
//! compressing a buffer belongs on another thread; the pool in this module
//! runs that work and hands the result back to the UI thread.
//!
//! The pool starts empty. A thread is created when a job arrives and no
//! worker is idle, so a burst of jobs does not queue behind one slow job.
//! Dropping the pool stops the workers and waits for the job that is still
//! running, so a background thread does not outlive the application that
//! asked for the work.
//!
//! A queued job that is dropped before it runs tells the task that waits for
//! it that the job is gone, so no task waits for a result that can no longer
//! arrive.
//!
//! The pool can also be shut down explicitly. The shutdown stops the workers,
//! joins their threads, and releases the queued jobs, so a task that waits
//! for a result is released even when a handle to the pool outlives the
//! application. A job that arrives after the shutdown is dropped right away
//! and never runs.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};

/// One unit of blocking work.
///
/// The job knows how to run itself and how to report that it will never
/// run, so a task that waits for the result is released in both cases.
pub(crate) struct Job {
    run: Option<Box<dyn FnOnce() + Send + 'static>>,
    abandon: Option<Box<dyn FnOnce() + Send + 'static>>,
    /// Position in the enqueue order of its pool.
    ///
    /// The number lets the caller that queued the job take it back when no
    /// worker could be started for it, without touching another caller's job.
    id: u64,
}

impl Job {
    /// Creates a job that runs the work and reports a lost job with abandon.
    pub(crate) fn new(
        run: impl FnOnce() + Send + 'static,
        abandon: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            run: Some(Box::new(run)),
            abandon: Some(Box::new(abandon)),
            id: 0,
        }
    }

    /// Runs the job.
    pub(super) fn run(&mut self) {
        if let Some(run) = self.run.take() {
            run();
            // The abandonment hook is cleared only after the work returned. A
            // completion path that panics leaves it in place, so dropping the
            // job still releases the task that waits for it.
            self.abandon = None;
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // The job was dropped without running. The task that waits for its
        // result must not wait forever.
        if let Some(abandon) = self.abandon.take() {
            abandon();
        }
    }
}

/// The state that the workers of one pool share.
struct Shared {
    state: Mutex<PoolState>,
    available: Condvar,
}

/// The queue and the counters of one pool.
struct PoolState {
    /// Jobs that no worker has taken yet.
    queue: VecDeque<Job>,
    /// Workers that wait for a job.
    idle: usize,
    /// Workers that exist.
    live: usize,
    /// Jobs a worker has taken and has not returned yet.
    running: usize,
    /// Whether the pool is shutting down.
    shutdown: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A pool of background threads.
///
/// The pool owns the threads it creates. Dropping it stops the workers and
/// waits for the running job, so a background thread never outlives the
/// application that asked for the work.
#[derive(Clone)]
pub(crate) struct BackgroundPool {
    inner: Arc<Pool>,
}

/// The pool that owns the worker threads.
struct Pool {
    shared: Arc<Shared>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    limit: usize,
    /// The sequence number of the next queued job.
    next_job: AtomicU64,
}

impl BackgroundPool {
    /// Creates a pool without any thread.
    pub(crate) fn new() -> Self {
        Self::with_limit(worker_limit())
    }

    /// Creates a pool that may start at most `limit` workers.
    pub(crate) fn with_limit(limit: usize) -> Self {
        Self {
            inner: Arc::new(Pool {
                shared: Arc::new(Shared {
                    state: Mutex::new(PoolState {
                        queue: VecDeque::new(),
                        idle: 0,
                        live: 0,
                        running: 0,
                        shutdown: false,
                    }),
                    available: Condvar::new(),
                }),
                threads: Mutex::new(Vec::new()),
                limit,
                next_job: AtomicU64::new(0),
            }),
        }
    }

    /// Queues a job for a background thread.
    ///
    /// The job runs on a worker of this pool. A worker is created when no
    /// worker is idle, so one slow job does not hold up the others.
    ///
    /// Worker creation failure abandons the job without blocking the UI.
    pub(crate) fn execute(&self, mut job: Job) {
        job.id = self.inner.next_job.fetch_add(1, Ordering::Relaxed);
        let id = job.id;
        {
            let mut state = self.inner.shared.lock();
            if state.shutdown {
                // The pool is closed. The job is dropped, which releases the
                // task that waits for it.
                return;
            }
            state.queue.push_back(job);
            let spawn = state.idle == 0 && state.live < self.inner.limit;
            if spawn {
                state.live += 1;
            }
            drop(state);

            if spawn {
                let mut threads = self
                    .inner
                    .threads
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let still_open = !self.inner.shared.lock().shutdown;
                if still_open {
                    let shared = Arc::clone(&self.inner.shared);
                    let worker = thread::Builder::new()
                        .name("meneau-background".to_string())
                        .spawn(move || run_worker(shared));
                    match worker {
                        Ok(handle) => {
                            threads.push(handle);
                        }
                        Err(_) => {
                            drop(threads);
                            let abandoned = {
                                let mut state = self.inner.shared.lock();
                                state.live -= 1;
                                state.take_job(id)
                            };
                            drop(abandoned);
                        }
                    }
                } else {
                    let mut state = self.inner.shared.lock();
                    state.live = state.live.saturating_sub(1);
                }
            }
        }
        self.inner.shared.available.notify_one();
    }

    /// Returns the number of jobs that are queued or running.
    pub(crate) fn in_flight(&self) -> usize {
        let state = self.inner.shared.lock();
        state.queue.len() + state.running
    }

    /// Stops the workers of the pool and releases the queued jobs.
    ///
    /// The workers are woken and their threads are joined, so a background
    /// thread does not outlive the pool. The queued jobs are dropped, which
    /// releases the tasks that wait for their result. A job that arrives
    /// after the shutdown is dropped without running.
    #[cfg(test)]
    pub(crate) fn shutdown(&self) {
        self.inner.shutdown();
    }
}

impl Pool {
    /// Stops the workers of the pool and releases the queued jobs.
    ///
    /// The shutdown is idempotent: a second call finds the workers joined
    /// and the queue empty.
    fn shutdown(&self) {
        let queue = {
            let mut state = self.shared.lock();
            state.shutdown = true;
            // The queued jobs are released, so the tasks that wait for their
            // result are not left waiting.
            std::mem::take(&mut state.queue)
        };
        drop(queue);
        self.shared.available.notify_all();
        let threads = {
            let mut handles = self
                .threads
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *handles)
        };
        for handle in threads {
            let _ = handle.join();
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Runs jobs until the pool shuts down.
impl PoolState {
    /// Takes back the queued job with `id`.
    ///
    /// The caller that failed to start a worker takes back the job it just
    /// queued. It must not run whatever sits at the front of the queue, which
    /// may belong to another caller.
    fn take_job(&mut self, id: u64) -> Option<Job> {
        let index = self.queue.iter().position(|job| job.id == id)?;
        self.queue.remove(index)
    }
}

fn run_worker(shared: Arc<Shared>) {
    loop {
        let mut job = {
            let mut state = shared.lock();
            loop {
                if state.shutdown {
                    return;
                }
                if let Some(job) = state.queue.pop_front() {
                    state.running += 1;
                    break job;
                }
                state.idle += 1;
                state = shared
                    .available
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state.idle -= 1;
            }
        };
        // A job whose completion path panics must not keep the worker count
        // high or take the worker down: the job is dropped while unwinding,
        // which releases the task that waits for it, and the worker keeps
        // serving the queue.
        let _ = catch_unwind(AssertUnwindSafe(|| job.run()));
        {
            let mut state = shared.lock();
            state.running -= 1;
        }
    }
}

/// Returns the number of workers the pool may create.
///
/// Blocking work is rare in a user interface, so the pool grows when it is
/// needed and stays small when it is not. The limit keeps a runaway
/// application from filling the process with threads.
fn worker_limit() -> usize {
    let parallelism = thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1);
    parallelism.saturating_mul(4).clamp(8, 64)
}

#[cfg(all(test, not(miri)))]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;

    fn job(counter: Arc<AtomicUsize>, done: mpsc::Sender<()>) -> Job {
        Job::new(
            move || {
                counter.fetch_add(1, Ordering::Relaxed);
                let _ = done.send(());
            },
            || {},
        )
    }

    #[test]
    fn a_job_runs_on_a_background_thread() {
        let pool = BackgroundPool::new();
        let counter = Arc::new(AtomicUsize::new(0));
        let (done, received) = mpsc::channel();
        pool.execute(job(Arc::clone(&counter), done));
        received
            .recv_timeout(Duration::from_secs(5))
            .expect("the job ran");
        assert_eq!(counter.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_dropped_job_reports_that_it_will_not_run() {
        let lost = Arc::new(AtomicUsize::new(0));
        let job = Job::new(|| {}, {
            let lost = Arc::clone(&lost);
            move || {
                lost.fetch_add(1, Ordering::Relaxed);
            }
        });
        drop(job);
        assert_eq!(lost.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_pool_counts_the_jobs_in_flight() {
        let pool = BackgroundPool::new();
        assert_eq!(pool.in_flight(), 0);
        let (done, received) = mpsc::channel();
        pool.execute(job(Arc::new(AtomicUsize::new(0)), done));
        received
            .recv_timeout(Duration::from_secs(5))
            .expect("the job ran");
        // The job has run, but the worker retires it a moment after the
        // closure returns, so wait for the count to fall instead of racing
        // the worker.
        let deadline = Instant::now() + Duration::from_secs(5);
        while pool.in_flight() != 0 {
            assert!(Instant::now() < deadline, "the job was never retired");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_shutdown_releases_the_queued_jobs() {
        let pool = BackgroundPool::with_limit(0);
        let lost = Arc::new(AtomicUsize::new(0));
        pool.execute(Job::new(|| {}, {
            let lost = Arc::clone(&lost);
            move || {
                lost.fetch_add(1, Ordering::Relaxed);
            }
        }));
        assert_eq!(pool.in_flight(), 1);
        pool.shutdown();
        assert_eq!(lost.load(Ordering::Relaxed), 1);
        assert_eq!(pool.in_flight(), 0);
    }

    #[test]
    fn a_job_that_arrives_after_the_shutdown_never_runs() {
        let pool = BackgroundPool::new();
        pool.shutdown();
        let ran = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&ran);
        pool.execute(Job::new(
            move || {
                counter.fetch_add(1, Ordering::Relaxed);
            },
            || {},
        ));
        assert_eq!(ran.load(Ordering::Relaxed), 0);
        assert_eq!(pool.in_flight(), 0);
    }

    #[test]
    fn a_failed_thread_spawn_takes_back_the_job_it_queued() {
        // The queue models the state of a pool whose thread creation failed:
        // the caller has to take back the job it pushed, wherever it sits.
        let mut state = PoolState {
            queue: VecDeque::new(),
            idle: 0,
            live: 0,
            running: 0,
            shutdown: false,
        };
        for id in 1..=3u64 {
            let mut job = Job::new(|| {}, || {});
            job.id = id;
            state.queue.push_back(job);
        }

        let taken = state.take_job(2).expect("the job that was just queued");
        assert_eq!(taken.id, 2);
        let remaining: Vec<u64> = state.queue.iter().map(|job| job.id).collect();
        assert_eq!(
            remaining,
            vec![1, 3],
            "another caller's jobs keep their place"
        );
        assert!(state.take_job(9).is_none());
    }

    #[test]
    fn a_job_that_panics_in_its_completion_path_releases_the_awaiter() {
        let pool = BackgroundPool::new();
        let lost = Arc::new(AtomicUsize::new(0));
        let reported = Arc::clone(&lost);
        pool.execute(Job::new(
            move || panic!("the completion path failed"),
            move || {
                reported.fetch_add(1, Ordering::Relaxed);
            },
        ));

        // A panic in the completion path must still retire the job and report
        // it as lost, so the task that waits for the value is not stranded.
        // Allow ample slack for first-panic PDB symbol loading under
        // `RUST_BACKTRACE=1` on slower Windows CI runners.
        let deadline = Instant::now() + Duration::from_secs(30);
        while pool.in_flight() != 0 {
            assert!(
                Instant::now() < deadline,
                "the worker never released the panicking job"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(lost.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_queued_job_reports_that_it_will_not_run_when_the_pool_closes() {
        // A pool that may not start a worker keeps the job in the queue.
        let pool = BackgroundPool::with_limit(0);
        let lost = Arc::new(AtomicUsize::new(0));
        pool.execute(Job::new(|| {}, {
            let lost = Arc::clone(&lost);
            move || {
                lost.fetch_add(1, Ordering::Relaxed);
            }
        }));
        assert_eq!(pool.in_flight(), 1);
        drop(pool);
        assert_eq!(lost.load(Ordering::Relaxed), 1);
    }
}
