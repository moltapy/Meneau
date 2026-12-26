use meneau_kernel::{Kernel, KernelClock, MountId};
use std::time::Duration;

/// A recurring action identified by a key within a mount.
pub struct Subscription<A> {
    key: u64,
    period: Duration,
    action: A,
    enabled: bool,
}
impl<A> Subscription<A> {
    /// Zero periods disable the timer.
    pub fn every(key: u64, period: Duration, action: A) -> Self {
        Self {
            key,
            period,
            action,
            enabled: true,
        }
    }
    /// Disable to cancel. Enabling again starts a fresh interval.
    pub fn when(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Transform the payload without changing the identity or interval.
    pub fn map<B>(self, f: impl FnOnce(A) -> B) -> Subscription<B> {
        Subscription {
            key: self.key,
            period: self.period,
            enabled: self.enabled,
            action: f(self.action),
        }
    }
}
struct Entry<A> {
    mount: MountId,
    key: Option<u64>,
    due: Duration,
    period: Duration,
    action: A,
}
/// Per-window deadlines driven exclusively by the supplied logical clock.
pub struct Timers<A>(Vec<Entry<A>>);
impl<A> Default for Timers<A> {
    fn default() -> Self {
        Self(Vec::new())
    }
}
impl<A> Timers<A> {
    /// Schedule one action, independent of recurring declarations.
    pub fn after(&mut self, clock: &impl KernelClock, mount: MountId, delay: Duration, action: A) {
        if let Some(due) = clock.elapsed().checked_add(delay) {
            self.0.push(Entry {
                mount,
                key: None,
                due,
                period: Duration::ZERO,
                action,
            });
        }
    }
    /// Replace recurring declarations. Unchanged periods keep their original deadlines.
    pub fn sync(
        &mut self,
        clock: &impl KernelClock,
        k: &Kernel,
        declarations: impl IntoIterator<Item = (MountId, Subscription<A>)>,
    ) {
        let now = clock.elapsed();
        let mut old = std::mem::take(&mut self.0);
        for (mount, sub) in declarations {
            if !k.is_mount_alive(mount) || !sub.enabled || sub.period.is_zero() {
                continue;
            }
            let key = Some(sub.key);
            if self.0.iter().any(|e| e.mount == mount && e.key == key) {
                continue;
            }
            let due = old
                .iter()
                .find(|e| e.mount == mount && e.key == key && e.period == sub.period)
                .map(|e| e.due)
                .or_else(|| now.checked_add(sub.period));
            if let Some(due) = due {
                self.0.push(Entry {
                    mount,
                    key,
                    due,
                    period: sub.period,
                    action: sub.action,
                });
            }
        }
        self.0.extend(
            old.drain(..)
                .filter(|e| e.key.is_none() && k.is_mount_alive(e.mount)),
        );
        self.0.sort_by_key(|e| e.due);
    }
    /// Earliest deadline relative to the clock epoch.
    pub fn next_deadline(&self) -> Option<Duration> {
        self.0.iter().map(|e| e.due).min()
    }
    /// Deliver at most one action per subscription, even after a long suspension.
    pub fn poll(
        &mut self,
        clock: &impl KernelClock,
        k: &mut Kernel,
        mut dispatch: impl FnMut(&mut Kernel, &mut A),
    ) {
        let now = clock.elapsed();
        self.0.retain_mut(|e| {
            if !k.is_mount_alive(e.mount) {
                return false;
            }
            if now < e.due {
                return true;
            }
            if k.deliver(e.mount).is_none() {
                return false;
            }
            dispatch(k, &mut e.action);
            if e.key.is_none() {
                return false;
            }
            if let Some(next) = e
                .due
                .checked_add(e.period)
                .filter(|next| *next > now)
                .or_else(|| now.checked_add(e.period))
            {
                e.due = next;
                true
            } else {
                false
            }
        });
    }
}
