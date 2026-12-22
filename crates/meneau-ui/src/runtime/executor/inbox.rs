use super::*;
use std::sync::{Mutex, MutexGuard};

/// Coalescing identity local to one lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WakeKey(pub u64);

/// Independent bounded lanes with alternating delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Delivery {
    /// Strict FIFO. Backpressure is reported to the sender.
    Critical,
    /// Replace the pending update for this scope and key.
    Latest(WakeKey),
}
/// Result of posting an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PostStatus {
    /// New pending update.
    Enqueued,
    /// Replaced a pending update.
    Coalesced,
}
/// Rejection before ownership transfers to the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PostError {
    /// Lane capacity reached.
    #[error("full")]
    Full,
    /// Application exited.
    #[error("closed")]
    Closed,
    /// Deadline already elapsed.
    #[error("expired")]
    Expired,
    /// Lifetime already ended.
    #[error("scope expired")]
    ScopeExpired,
}
/// Accounting for Critical messages. Latest replacements do not affect these counts.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct WakeStats {
    /// Accepted posts.
    pub accepted: u64,
    /// Delivered callbacks.
    pub delivered: u64,
    /// Awaiting delivery.
    pub pending: u64,
    /// Lifetime ended in transit.
    pub cancelled_after_accept: u64,
    /// Deadline reached in transit.
    pub expired_after_accept: u64,
}
type Notify = Arc<dyn Fn() + Send + Sync>;
struct Message {
    scope: TaskScope,
    expires: Option<Instant>,
    deliver: Box<dyn FnOnce(&mut AppContext) + Send>,
}
#[derive(Default)]
pub(super) struct Queues {
    critical: VecDeque<Message>,
    latest: VecDeque<(WakeKey, Message)>,
    prefer_latest: bool,
    pub(super) active: HashSet<TaskScope>,
    stats: WakeStats,
    closed: bool,
}
impl Queues {
    fn pop(&mut self) -> Option<(bool, Message)> {
        if (self.prefer_latest || self.critical.is_empty())
            && let Some((_, message)) = self.latest.pop_front()
        {
            self.prefer_latest = false;
            return Some((false, message));
        }
        self.prefer_latest = true;
        self.critical.pop_front().map(|m| (true, m))
    }
    pub(super) fn pending(&self) -> bool {
        !self.critical.is_empty() || !self.latest.is_empty()
    }
    pub(super) fn valid(&self, scope: TaskScope) -> bool {
        scope == TaskScope::App || self.active.contains(&scope)
    }
}
#[derive(Default)]
pub(super) struct Inbox {
    messages: Mutex<Queues>,
    pub(super) notify: Mutex<Option<Notify>>,
    pub(super) clock: Option<VirtualClock>,
}
impl Inbox {
    pub(super) fn revoke(&self, ends: impl Fn(TaskScope) -> bool) {
        // Captures may post again from Drop. Retire them outside the lock.
        let mut retired = Vec::new();
        let mut queues = self.queues();
        let before = queues.active.len();
        queues.active.retain(|s| !ends(*s));
        if queues.active.len() == before {
            return;
        }
        for _ in 0..queues.critical.len() {
            if let Some(msg) = queues.critical.pop_front() {
                if ends(msg.scope) {
                    queues.stats.pending -= 1;
                    queues.stats.cancelled_after_accept += 1;
                    retired.push(msg);
                } else {
                    queues.critical.push_back(msg);
                }
            }
        }
        for _ in 0..queues.latest.len() {
            if let Some((key, msg)) = queues.latest.pop_front() {
                if ends(msg.scope) {
                    retired.push(msg);
                } else {
                    queues.latest.push_back((key, msg));
                }
            }
        }
        drop(queues);
    }
    pub(super) fn queues(&self) -> MutexGuard<'_, Queues> {
        self.messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub(super) fn now(&self) -> Instant {
        self.clock
            .as_ref()
            .map_or_else(|| SystemClock.now(), VirtualClock::now)
    }
    pub(super) fn close(&self) {
        self.queues().closed = true;
    }
    pub(super) fn wake(&self) {
        let notify = self
            .notify
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(f) = notify {
            f();
        }
    }
}
impl AppContext {
    /// Snapshot Critical delivery counters.
    pub fn wake_stats(&self) -> WakeStats {
        self.executor.inbox.queues().stats
    }
    pub(super) fn deliver_batch(&mut self, now: Instant, budget: usize) {
        for _ in 0..budget {
            let Some((critical, msg)) = self.executor.inbox.queues().pop() else {
                break;
            };
            let expired = msg.expires.is_some_and(|end| end <= now);
            let valid = self.valid_scope(msg.scope);
            if critical {
                let stats = &mut self.executor.inbox.queues().stats;
                stats.pending -= 1;
                if expired {
                    stats.expired_after_accept += 1;
                } else if !valid {
                    stats.cancelled_after_accept += 1;
                } else {
                    stats.delivered += 1;
                }
            }
            if !expired && valid {
                (msg.deliver)(self);
            }
        }
    }
}

/// Thread-safe, non-owning result sender. Closures run only on the UI thread.
#[derive(Clone)]
pub struct AppWakeHandle(pub(super) Weak<Inbox>);
impl AppWakeHandle {
    /// Schedules an update without posting a result.
    pub fn wake(&self) {
        if let Some(inbox) = self.0.upgrade() {
            inbox.wake();
        }
    }
    /// Enqueue an update. Retry Critical on Full or report failure to its producer.
    pub fn post(
        &self,
        scope: TaskScope,
        delivery: Delivery,
        expires: Option<Instant>,
        deliver: impl FnOnce(&mut AppContext) + Send + 'static,
    ) -> Result<PostStatus, PostError> {
        let inbox = self.0.upgrade().ok_or(PostError::Closed)?;
        let msg = Message {
            scope,
            expires,
            deliver: Box::new(deliver),
        };
        let mut queues = inbox.queues();
        if queues.closed {
            return Err(PostError::Closed);
        }
        if !queues.valid(scope) {
            return Err(PostError::ScopeExpired);
        }
        if expires.is_some_and(|end| end <= inbox.now()) {
            return Err(PostError::Expired);
        }
        let mut replaced = None;
        match delivery {
            Delivery::Critical => {
                if queues.critical.len() >= 1024 {
                    return Err(PostError::Full);
                }
                queues.critical.push_back(msg);
                queues.stats.accepted += 1;
                queues.stats.pending += 1;
            }
            Delivery::Latest(key) => {
                if let Some((_, old)) = queues
                    .latest
                    .iter_mut()
                    .find(|(k, m)| *k == key && m.scope == scope)
                {
                    replaced = Some(std::mem::replace(old, msg));
                } else {
                    if queues.latest.len() >= 256 {
                        return Err(PostError::Full);
                    }
                    queues.latest.push_back((key, msg));
                }
            }
        }
        drop(queues);
        if replaced.is_some() {
            // Destructors may themselves post messages.
            drop(replaced);
            Ok(PostStatus::Coalesced)
        } else {
            inbox.wake();
            Ok(PostStatus::Enqueued)
        }
    }
}
