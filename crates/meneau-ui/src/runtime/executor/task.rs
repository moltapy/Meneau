use super::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::task::Poll;

/// Failure before a task could return a value.
#[derive(Clone, Copy, Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum TaskError {
    /// Cancelled by the handle.
    #[error("cancelled")]
    Cancelled,
    /// Window closed or view unmounted.
    #[error("scope expired")]
    ScopeExpired,
    /// Too many outstanding workers.
    #[error("queue full")]
    QueueFull,
    /// Application ended.
    #[error("executor closed")]
    ExecutorClosed,
    /// Worker failed to start or panicked.
    #[error("worker failed")]
    WorkerFailed,
}

/// Cooperative stop flag for blocking worker code.
#[derive(Clone)]
pub struct CancellationToken(pub(super) Arc<Ready>);
impl CancellationToken {
    /// Check between long-running steps.
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
}

pub(crate) struct Slot<T> {
    outcome: Option<Result<T, TaskError>>,
    waiter: Option<Waker>,
}
pub(crate) type Completion<T> = Rc<RefCell<Slot<T>>>;

pub(super) fn complete<T>(slot: &Completion<T>, outcome: Result<T, TaskError>) {
    let waiter = {
        let mut slot = slot.borrow_mut();
        if slot.outcome.is_some() {
            return;
        }
        slot.outcome = Some(outcome);
        slot.waiter.take()
    };
    if let Some(w) = waiter {
        w.wake();
    }
}

/// Scoped local or background work. Dropping the handle requests cancellation.
#[must_use = "dropping a task cancels it"]
pub struct Task<T> {
    scope: TaskScope,
    pub(super) signal: Arc<Ready>,
    pub(super) slot: Completion<T>,
}
impl<T> Task<T> {
    pub(super) fn new(inbox: &Arc<Inbox>, scope: TaskScope) -> Self {
        Self {
            scope,
            signal: Arc::new(Ready {
                ready: AtomicBool::new(true),
                cancelled: AtomicBool::new(false),
                inbox: Arc::downgrade(inbox),
            }),
            slot: Rc::new(RefCell::new(Slot {
                outcome: None,
                waiter: None,
            })),
        }
    }
    /// Cancel outstanding work, discard any unobserved result and wake the waiter.
    pub fn cancel(&self) {
        // Job::drop sets the cooperative stop flag even on normal completion.
        // Explicit cancellation takes precedence until the value is consumed.
        let running = !self.signal.cancelled.swap(true, Ordering::AcqRel);
        let (discard, waiter) = {
            let mut slot = self.slot.borrow_mut();
            (
                slot.outcome.replace(Err(TaskError::Cancelled)),
                slot.waiter.take(),
            )
        };
        drop(discard);
        if let Some(w) = waiter {
            w.wake();
        }
        if running {
            self.signal.wake_by_ref();
        }
    }
}
impl<T> Future for Task<T> {
    type Output = Result<T, TaskError>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut slot = self.slot.borrow_mut();
        if let Some(outcome) = slot.outcome.take() {
            // A completed value may sit unobserved until after its owner unmounts.
            drop(slot);
            Poll::Ready(outcome.and_then(|value| {
                let inbox = self
                    .signal
                    .inbox
                    .upgrade()
                    .ok_or(TaskError::ExecutorClosed)?;
                if !inbox.queues().valid(self.scope) {
                    return Err(TaskError::ScopeExpired);
                }
                Ok(value)
            }))
        } else {
            slot.waiter = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}
impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.cancel();
    }
}
