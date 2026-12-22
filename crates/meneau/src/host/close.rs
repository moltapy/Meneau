use meneau_core::TrayLeaseId;
use meneau_ui::runtime::AppWakeHandle;
#[cfg(feature = "window")]
use meneau_window::TrayEvent;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// A window lifetime. Raw numbers are never reused by the facade.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId {
    /// Process-unique number.
    pub(crate) raw: u64,
    /// Incarnation of this number.
    pub(crate) generation: u32,
}

impl WindowId {
    /// Returns the process-unique numeric identifier for this window.
    pub const fn raw(self) -> u64 {
        self.raw
    }

    /// Returns the incarnation counter for this window identifier.
    pub const fn generation(self) -> u32 {
        self.generation
    }
}

/// Origin of a close request.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseIntent {
    /// Close one window.
    CloseWindow,
    /// Explicit application quit. Hiding is forbidden.
    QuitApp,
}

/// One-shot token issued for a specific request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CloseTicket(u64);

/// The policy callback can save the ticket and resolve it asynchronously.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct CloseRequest {
    /// Target window.
    pub window: WindowId,
    /// Strongest intent received so far.
    pub intent: CloseIntent,
    /// Return Defer with this token to postpone the decision.
    pub ticket: CloseTicket,
    /// Currently usable system tray, if any.
    pub tray: Option<TrayLeaseId>,
}

/// Outcome of a window close request.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseDecision {
    /// Destroy the window.
    Allow,
    /// Cancel the request.
    KeepOpen,
    /// Hide only while this particular lease is live.
    HideToTray(TrayLeaseId),
    /// Wait for an explicit resolution.
    Defer(CloseTicket),
}

pub(super) fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static ID: AtomicU64 = AtomicU64::new(1);
    // Rust 1.89 spelling.
    #[allow(deprecated)]
    ID.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .unwrap_or_else(|_| std::process::abort())
}

#[derive(Default)]
struct Queue {
    windows: BTreeMap<WindowId, Option<Pending>>,
    #[cfg(feature = "window")]
    tray: Vec<TrayEvent>,
}
struct Pending {
    intent: CloseIntent,
    ticket: CloseTicket,
    started: bool,
    decision: Option<CloseDecision>,
}

/// Thread-safe control handle, also available via AppContext::global.
#[derive(Clone)]
pub struct AppHandle {
    queue: Arc<Mutex<Queue>>,
    wake: AppWakeHandle,
}

impl std::fmt::Debug for AppHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppHandle").finish_non_exhaustive()
    }
}
impl AppHandle {
    pub(super) fn new(wake: AppWakeHandle) -> Self {
        Self {
            queue: Default::default(),
            wake,
        }
    }
    pub(super) fn register(&self, id: WindowId) {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .windows
            .insert(id, None);
    }
    pub(super) fn remove(&self, id: WindowId) {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .windows
            .remove(&id);
    }
    #[cfg(feature = "window")]
    pub(super) fn tray_event(&self, event: TrayEvent) {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .tray
            .push(event);
        self.wake.wake();
    }
    #[cfg(feature = "window")]
    pub(super) fn events(&self) -> Vec<TrayEvent> {
        std::mem::take(
            &mut self
                .queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .tray,
        )
    }
    /// Requests an update without requiring a frame.
    pub fn wake_update(&self) {
        self.wake.wake();
    }
    /// Requests close, merging duplicate requests into an outstanding ticket.
    pub fn request_close(&self, id: WindowId) {
        self.enqueue(Some(id));
    }
    /// Escalates pending closes and requests a decision for every other window.
    pub fn quit(&self) {
        self.enqueue(None);
    }
    fn enqueue(&self, target: Option<WindowId>) {
        let mut q = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (id, slot) in &mut q.windows {
            if target.is_some_and(|t| t != *id) {
                continue;
            }
            let p = slot.get_or_insert_with(|| Pending {
                intent: CloseIntent::CloseWindow,
                ticket: CloseTicket(next_id()),
                started: false,
                decision: None,
            });
            if target.is_none() {
                p.intent = CloseIntent::QuitApp;
            }
        }
        drop(q);
        self.wake.wake();
    }
    /// Accepts only the first final answer for an issued, outstanding ticket.
    pub fn resolve_close(&self, ticket: CloseTicket, decision: CloseDecision) -> bool {
        if matches!(decision, CloseDecision::Defer(_)) {
            return false;
        }
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(p) = queue
            .windows
            .values_mut()
            .flatten()
            .find(|p| p.started && p.ticket == ticket && p.decision.is_none())
        else {
            return false;
        };
        p.decision = Some(decision);
        drop(queue);
        self.wake.wake();
        true
    }
    pub(super) fn begin(
        &self,
        window: WindowId,
        tray: Option<TrayLeaseId>,
    ) -> Option<CloseRequest> {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let p = queue.windows.get_mut(&window)?.as_mut()?;
        if p.started {
            return None;
        }
        p.started = true;
        Some(CloseRequest {
            window,
            intent: p.intent,
            ticket: p.ticket,
            tray,
        })
    }
    pub(super) fn finish(&self, id: WindowId, live: Option<TrayLeaseId>) -> Option<CloseDecision> {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let slot = queue.windows.get_mut(&id)?;
        let p = slot.as_ref()?;
        let mut action = p.decision?;
        if let CloseDecision::HideToTray(lease) = action
            && (p.intent == CloseIntent::QuitApp || live != Some(lease))
        {
            action = CloseDecision::KeepOpen;
        }
        *slot = None;
        Some(action)
    }
}
