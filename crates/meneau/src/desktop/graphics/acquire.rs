//! Single-flight DX12 acquisition. Only touch the swapchain on the worker
//! while the UI thread is not configuring, presenting or acquiring it.
use super::{Arc, Duration, Instant, Window};
use std::sync::{Mutex, mpsc};

// Avoid a thread hop on the normal fast path. Keep overlapping work while
// DXGI exhibits back pressure, then release the worker after 120 fast calls.
const SLOW: Duration = Duration::from_millis(1);
const RECOVERY_FRAMES: u8 = 120;

enum State<T> {
    Idle,
    Running { wake: bool },
    Ready(T),
}

impl<T> State<T> {
    fn begin(&mut self) -> bool {
        if matches!(self, Self::Idle) {
            *self = Self::Running { wake: false };
            true
        } else {
            false
        }
    }
    fn ready(&mut self) -> bool {
        if let Self::Running { wake } = self {
            *wake = true;
            return false;
        }
        true
    }
    fn complete(&mut self, value: T) -> bool {
        matches!(
            std::mem::replace(self, Self::Ready(value)),
            Self::Running { wake: true }
        )
    }
    fn take(&mut self) -> Option<T> {
        match std::mem::replace(self, Self::Idle) {
            Self::Idle => None,
            Self::Ready(value) => Some(value),
            Self::Running { .. } => unreachable!("poll before consuming a texture"),
        }
    }
}

type Frame = (wgpu::CurrentSurfaceTexture, Duration);
type Request = Arc<wgpu::Surface<'static>>;
struct Worker {
    requests: mpsc::Sender<Request>,
    state: Arc<Mutex<State<std::thread::Result<Frame>>>>,
}
impl Worker {
    fn new(window: &Arc<Window>) -> Option<Self> {
        let (requests, jobs) = mpsc::channel::<Request>();
        let state = Arc::new(Mutex::new(State::Idle));
        let result = state.clone();
        let window = Arc::downgrade(window);
        std::thread::Builder::new()
            .name("meneau-acquire".into())
            .spawn(move || {
                for surface in jobs {
                    let frame = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let start = Instant::now();
                        (surface.get_current_texture(), start.elapsed())
                    }));
                    drop(surface);
                    // Arm and complete under the same lock. Never send an extra
                    // WM_PAINT if projection already hid the whole wait.
                    let wake = result.lock().unwrap().complete(frame);
                    if wake && let Some(window) = window.upgrade() {
                        window.request_redraw();
                    }
                }
            })
            .ok()?;
        Some(Self { requests, state })
    }
}

#[derive(Default)]
pub(super) struct Acquisition {
    remaining: u8,
    worker: Option<Worker>,
}
impl Acquisition {
    pub(super) fn observe(&mut self, elapsed: Duration) {
        if elapsed >= SLOW {
            self.remaining = RECOVERY_FRAMES;
        } else {
            self.remaining = self.remaining.saturating_sub(1);
            if self.remaining == 0 {
                self.worker = None;
            }
        }
    }
    pub(super) fn begin(&mut self, surface: &Request, window: &Arc<Window>) {
        if self.remaining == 0 {
            return;
        }
        if self.worker.is_none() {
            self.worker = Worker::new(window);
        }
        if let Some(worker) = &self.worker {
            let start = worker.state.lock().unwrap().begin();
            if !start || worker.requests.send(surface.clone()).is_ok() {
                return;
            }
        }
        // Thread creation failed. The synchronous path is always available.
        *self = Self::default();
    }
    pub(super) fn ready(&self) -> bool {
        self.worker
            .as_ref()
            .is_none_or(|w| w.state.lock().unwrap().ready())
    }
    pub(super) fn take(&mut self) -> Option<Frame> {
        let result = self.worker.as_ref()?.state.lock().unwrap().take()?;
        Some(result.unwrap_or_else(|e| std::panic::resume_unwind(e)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_path_recovers_after_a_quiet_period() {
        let mut acquisition = Acquisition::default();
        acquisition.observe(Duration::from_micros(25));
        assert_eq!(acquisition.remaining, 0);
        acquisition.observe(SLOW);
        for _ in 1..RECOVERY_FRAMES {
            acquisition.observe(Duration::ZERO);
        }
        assert_eq!(acquisition.remaining, 1);
        acquisition.observe(SLOW);
        assert_eq!(acquisition.remaining, RECOVERY_FRAMES);
        for _ in 0..RECOVERY_FRAMES {
            acquisition.observe(Duration::ZERO);
        }
        assert_eq!(acquisition.remaining, 0);
    }

    #[test]
    fn completion_during_projection_does_not_wake_twice() {
        let mut state = State::Idle;
        assert!(state.begin());
        assert!(!state.complete(7));
        assert!(state.ready());
        assert!(!state.begin());
        assert_eq!(state.take(), Some(7));
        assert_eq!(state.take(), None);
    }

    #[test]
    fn redraws_during_a_wait_share_one_request_and_one_wake() {
        let mut state = State::Idle;
        assert!(state.begin());
        for _ in 0..256 {
            assert!(!state.ready());
            assert!(!state.begin());
        }
        assert!(state.complete(8));
        assert_eq!(state.take(), Some(8));
        assert!(state.begin());
    }
}
