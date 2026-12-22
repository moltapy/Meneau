//! Wall time is isolated here and never drives UI behaviour.
use std::time::Instant;

pub(super) struct PerformanceClock;

impl PerformanceClock {
    pub(super) fn now() -> Instant {
        Instant::now()
    }
}
