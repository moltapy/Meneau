use super::{EventLoopProxy, Kernel, KernelClock, MountId, Wake, Window, window};
use crate::{
    core::{Clipboard, DialogRequestId},
    view::{Command, CommandQueue, Subscription, Timers},
};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

/// Smallest update needed after applying an effect.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Refresh {
    /// No visual work.
    #[default]
    Idle,
    /// Present changes already patched in the kernel.
    Paint,
    /// Refresh the originating window's regions.
    Project,
    /// Reconcile application windows and shared state.
    Windows,
}

#[derive(Clone, Copy)]
pub(super) struct Clock {
    epoch: Instant,
    now: fn() -> Instant,
}
impl Clock {
    pub(super) fn new(now: fn() -> Instant) -> Self {
        Self { epoch: now(), now }
    }
    pub(super) fn deadline(&self, d: Duration) -> Option<Instant> {
        self.epoch.checked_add(d)
    }
}
impl KernelClock for Clock {
    fn elapsed(&self) -> Duration {
        (self.now)().saturating_duration_since(self.epoch)
    }
}

type Apply<P> = Box<dyn FnMut(&mut P, &mut Kernel) -> Refresh>;
type Receive<P> = Box<dyn FnMut() -> Result<Apply<P>, mpsc::TryRecvError>>;
struct Job<P> {
    mount: MountId,
    dialog: Option<DialogRequestId>,
    receive: Receive<P>,
}
pub(super) struct State<P> {
    timers: Timers<Apply<P>>,
    declarations: Vec<(MountId, Subscription<Apply<P>>)>,
    jobs: Vec<Job<P>>,
}
impl<P> Default for State<P> {
    fn default() -> Self {
        Self {
            timers: Timers::default(),
            declarations: vec![],
            jobs: vec![],
        }
    }
}
impl<P> State<P> {
    pub(super) fn poll(
        &mut self,
        clock: &Clock,
        app: &mut P,
        k: &mut Kernel,
    ) -> (Refresh, Option<Instant>, bool) {
        self.timers.sync(clock, k, self.declarations.drain(..));
        let mut update = Refresh::Idle;
        let mut delivered = false;
        self.timers.poll(clock, k, |k, apply| {
            delivered = true;
            update = update.max(apply(app, k));
        });
        self.jobs.retain_mut(|job| {
            if !k.is_mount_alive(job.mount) {
                k.deliver(job.mount);
                return false;
            }
            match (job.receive)() {
                Ok(mut apply) => {
                    if k.deliver(job.mount).is_some() {
                        delivered = true;
                        update = update.max(apply(app, k));
                    }
                    false
                }
                Err(mpsc::TryRecvError::Empty) => true,
                Err(mpsc::TryRecvError::Disconnected) => false,
            }
        });
        (
            update,
            self.timers.next_deadline().and_then(|d| clock.deadline(d)),
            delivered && update == Refresh::Idle,
        )
    }
}
/// Per-window command sink. All application callbacks run on the host thread.
pub struct Effects<'a, P> {
    pub(super) clock: &'a Clock,
    pub(super) state: &'a mut State<P>,
    pub(super) window: &'a Arc<Window>,
    pub(super) proxy: &'a EventLoopProxy<Wake>,
    pub(super) kernel: &'a Kernel,
}

fn once<P: 'static, A: 'static>(
    action: A,
    apply: fn(&mut P, &mut Kernel, A) -> Refresh,
) -> Apply<P> {
    let mut value = Some(action);
    Box::new(move |app, k| value.take().map_or(Refresh::Idle, |a| apply(app, k, a)))
}
impl<P: 'static> Effects<'_, P> {
    /// Declare on every pass while active. Omission cancels a recurring action.
    pub fn subscribe<A: Clone + 'static>(
        &mut self,
        mount: MountId,
        sub: Subscription<A>,
        apply: fn(&mut P, &mut Kernel, A) -> Refresh,
    ) {
        let sub =
            sub.map(move |a| -> Apply<P> { Box::new(move |app, k| apply(app, k, a.clone())) });
        self.state.declarations.push((mount, sub));
    }
    fn channel<T: Send + 'static, A: 'static, F: FnOnce(T) -> A + 'static>(
        &mut self,
        mount: MountId,
        dialog: Option<DialogRequestId>,
        map: F,
        apply: fn(&mut P, &mut Kernel, A) -> Refresh,
    ) -> impl FnOnce(T) + Send + use<T, A, P, F> {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut map = Some(map);
        self.state.jobs.push(Job {
            mount,
            dialog,
            receive: Box::new(move || {
                let t = rx.try_recv()?;
                let f = map.take().ok_or(mpsc::TryRecvError::Disconnected)?;
                Ok(once((t, f, apply), |app, k, (t, f, apply)| {
                    apply(app, k, f(t))
                }))
            }),
        });
        let proxy = self.proxy.clone();
        move |value| {
            if tx.send(value).is_ok() {
                let _ = proxy.send_event(Wake::Effects);
            }
        }
    }
    /// Run a blocking operation off the UI thread. Unmounting discards its result.
    pub fn spawn<A: Send + 'static>(
        &mut self,
        mount: MountId,
        work: impl FnOnce() -> A + Send + 'static,
        apply: fn(&mut P, &mut Kernel, A) -> Refresh,
    ) -> std::io::Result<()> {
        if !self.kernel.is_mount_alive(mount) {
            return Ok(());
        }
        let complete = self.channel(mount, None, std::convert::identity, apply);
        std::thread::Builder::new().spawn(move || complete(work()))?;
        Ok(())
    }
    /// Drain a window-local queue. Explicitly addressed dialogs and focus commands
    /// for other windows stay queued. Mount-only commands must belong to this window.
    /// Returns the number of rejected or unavailable operations.
    pub fn drain<A: Send + 'static>(
        &mut self,
        queue: &mut CommandQueue<A>,
        apply: fn(&mut P, &mut Kernel, A) -> Refresh,
    ) -> usize {
        let mut rejected = 0;
        for _ in 0..queue.len() {
            let Some(cmd) = queue.pop_front() else { break };
            match cmd {
                Command::Timer(m, d, a) if self.kernel.is_mount_alive(m) => {
                    self.state.timers.after(self.clock, m, d, once(a, apply))
                }
                Command::Spawn(m, f) if self.kernel.is_mount_alive(m) => {
                    rejected +=
                        usize::from(self.spawn(m, move || pollster::block_on(f), apply).is_err())
                }
                Command::Dialog(w, ..) | Command::RequestFocus(w) if w != self.kernel.window() => {
                    queue.push_back(cmd)
                }
                Command::Dialog(_, m, id, request, done)
                    if self.kernel.is_mount_alive(m)
                        && !self
                            .state
                            .jobs
                            .iter()
                            .any(|j| j.mount == m && j.dialog == Some(id)) =>
                {
                    let complete = self.channel(m, Some(id), done, apply);
                    window::dialog::begin_native_dialog(
                        Some(self.window.clone()),
                        request,
                        Box::new(complete),
                    );
                }
                Command::Clipboard(s) => {
                    rejected += usize::from(
                        window::SystemClipboard::new()
                            .write_text_result(&s)
                            .is_err(),
                    )
                }
                Command::RequestFocus(_) => self.window.focus_window(),
                _ => rejected += 1,
            }
        }
        rejected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::{RegionId, Size, WindowKey};
    use crate::view::Region;
    #[test]
    fn completion_is_once_only_and_cancelled_on_replacement() {
        let mut k = Kernel::new(WindowKey(1), Size::new(100., 100.));
        let mut r = Region::<()>::new(RegionId(1), None);
        let root = r
            .project(&mut k, None, |ui| ui.keyed_button(1, "first", ()))
            .unwrap();
        let mount = k.node(root).unwrap().mount;
        let clock = Clock::new(Instant::now);
        let mut state = State::<u64>::default();
        let job = || Job {
            mount,
            dialog: None,
            receive: Box::new(|| {
                Ok(once(1, |n: &mut u64, _, a| {
                    *n += a;
                    Refresh::Paint
                }))
            }),
        };
        let mut value = 0;
        state.jobs.push(job());
        assert_eq!(state.poll(&clock, &mut value, &mut k).0, Refresh::Paint);
        state.poll(&clock, &mut value, &mut k);
        assert_eq!(value, 1);
        state.jobs.push(job());
        r.project(&mut k, None, |ui| ui.keyed_button(2, "second", ()))
            .unwrap();
        assert_eq!(state.poll(&clock, &mut value, &mut k).0, Refresh::Idle);
        assert_eq!(value, 1);
        assert!(state.jobs.is_empty());
        assert_eq!(
            k.prepare_frame().unwrap().trace.diagnostics.rejected,
            [mount]
        );
    }
}
