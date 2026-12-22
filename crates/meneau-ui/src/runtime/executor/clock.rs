use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Monotonic source shared by the event loop and all its controls.
pub trait Clock {
    /// Current timestamp.
    fn now(&self) -> Instant;
}

/// Platform monotonic time.
#[derive(Clone, Copy, Default)]
pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// A shared monotonic clock for deterministic application tests.
#[derive(Clone, Debug)]
pub struct VirtualClock(Arc<Mutex<Instant>>);
impl VirtualClock {
    /// Starts at a caller-selected origin.
    pub fn new(now: Instant) -> Self {
        Self(Arc::new(Mutex::new(now)))
    }
    /// Current virtual time.
    pub fn now(&self) -> Instant {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    /// Advances without sleeping or delivering intermediate ticks. Ignores overflow.
    pub fn advance(&self, delta: Duration) {
        let mut now = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(next) = now.checked_add(delta) {
            *now = next;
        }
    }
}
impl Clock for VirtualClock {
    fn now(&self) -> Instant {
        self.now()
    }
}

impl PartialEq for VirtualClock {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for VirtualClock {}
