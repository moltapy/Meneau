//! Window intent, native acknowledgements and application lifetime.
use meneau_core::identity::WindowKey;
use std::collections::{BTreeMap, HashSet};
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    window::{UserAttentionType, Window},
};

/// The event loop belongs to the application.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AppExitPolicy {
    /// Traditional desktop behavior.
    #[default]
    OnLastWindowClosed,
    /// Tray or background tasks can bring windows back.
    ExplicitOnly,
}
/// Desired long-lived window properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDesc {
    /// Initial physical dimensions. Never reset user resizing on update.
    pub initial_size: (u32, u32),
    /// Native title.
    pub title: String,
    /// Allow resizing.
    pub resizable: bool,
}
impl WindowDesc {
    /// A resizable toplevel.
    pub fn new(title: impl Into<String>, initial_size: (u32, u32)) -> Self {
        Self {
            title: title.into(),
            initial_size,
            resizable: true,
        }
    }
}
/// Desired windows supplied by application state.
pub type WindowSet = BTreeMap<WindowKey, WindowDesc>;
/// Topology differences consumed by the native event loop.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowChange {
    /// Creation must be confirmed by the OS.
    Create(WindowKey, WindowDesc),
    /// Update mutable properties.
    Update(WindowKey, WindowDesc),
    /// Drop presentation resources before the handle.
    Destroy(WindowKey),
}
/// A single request identifier.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct CommandId(pub u64);
/// One-shot requests. Acceptance is separate from observed OS state.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum NativeAction {
    /// Ask the window system to focus this window.
    Focus,
    /// Start moving using native caption behavior.
    Drag,
    /// Ask for user attention.
    Attention(bool),
    /// Desktop coordinates.
    Position(i32, i32),
    /// Physical client area.
    Size(u32, u32),
    /// Set minimized state.
    Minimize(bool),
    /// Set maximized state.
    Maximize(bool),
}
/// Addressed request, correlated with a command receipt.
#[derive(Clone, Copy, Debug)]
pub struct WindowCommand(pub CommandId, pub WindowKey, pub NativeAction);
/// Observations delivered by the event loop.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WindowEvent {
    /// Native window and presentation resources are ready.
    Created(WindowKey, (u32, u32), f64),
    /// Creation failed without transferring application data.
    CreationFailed(WindowKey, String),
    /// Native focus changed.
    FocusChanged(WindowKey, bool),
    /// Native resize.
    Resized(WindowKey, (u32, u32)),
    /// Platform scale changed.
    ScaleFactorChanged(WindowKey, f64),
    /// Close proposed by the platform.
    CloseRequested(WindowKey),
    /// Native resources have been released.
    Destroyed(WindowKey),
    /// Command accepted or rejected.
    CommandFinished(CommandId, Result<(), String>),
}
impl WindowCommand {
    /// Send a request to an already resolved native handle.
    pub fn execute(self, window: Option<&Window>) -> WindowEvent {
        let result = window
            .ok_or_else(|| "closed window".to_string())
            .and_then(|w| {
                match self.2 {
                    NativeAction::Focus => w.focus_window(),
                    NativeAction::Drag => w.drag_window().map_err(|e| e.to_string())?,
                    NativeAction::Attention(critical) => {
                        w.request_user_attention(Some(if critical {
                            UserAttentionType::Critical
                        } else {
                            UserAttentionType::Informational
                        }))
                    }
                    NativeAction::Position(x, y) => {
                        w.set_outer_position(PhysicalPosition::new(x, y))
                    }
                    NativeAction::Size(x, y) => {
                        let _ = w.request_inner_size(PhysicalSize::new(x, y));
                    }
                    NativeAction::Minimize(v) => w.set_minimized(v),
                    NativeAction::Maximize(v) => w.set_maximized(v),
                }
                Ok(())
            });
        WindowEvent::CommandFinished(self.0, result)
    }
}
/// Native lifecycle tracker. Does not store application workspace data.
#[derive(Default)]
pub struct WindowRegistry {
    live: WindowSet,
    pending: WindowSet,
    closing: HashSet<WindowKey>,
    policy: AppExitPolicy,
    exit: bool,
}
impl WindowRegistry {
    /// Set an application-wide policy.
    pub fn new(policy: AppExitPolicy) -> Self {
        Self {
            policy,
            ..Default::default()
        }
    }
    /// Diff desired windows against pending and confirmed handles.
    pub fn changes(&mut self, wanted: &WindowSet) -> Vec<WindowChange> {
        let mut work = Vec::new();
        for &key in self.live.keys() {
            if !wanted.contains_key(&key) && self.closing.insert(key) {
                work.push(WindowChange::Destroy(key))
            }
        }
        for (&key, d) in wanted {
            if self.pending.contains_key(&key) || self.closing.contains(&key) {
                continue;
            }
            if let Some(old) = self.live.get_mut(&key) {
                if old.title != d.title || old.resizable != d.resizable {
                    old.title.clone_from(&d.title);
                    old.resizable = d.resizable;
                    work.push(WindowChange::Update(key, old.clone()));
                }
            } else {
                self.pending.insert(key, d.clone());
                work.push(WindowChange::Create(key, d.clone()))
            }
        }
        work
    }
    /// Only a matching pending operation may change live membership.
    pub fn observe(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::Created(key, _, _) => {
                let Some(d) = self.pending.remove(key) else {
                    return false;
                };
                self.live.insert(*key, d);
            }
            WindowEvent::CreationFailed(key, _) => {
                if self.pending.remove(key).is_none() {
                    return false;
                }
            }
            WindowEvent::Destroyed(key) => {
                self.closing.remove(key);
                if self.live.remove(key).is_none() {
                    return false;
                }
            }
            _ => return true,
        }
        if self.policy == AppExitPolicy::OnLastWindowClosed
            && self.live.is_empty()
            && self.pending.is_empty()
        {
            self.exit = true
        }
        true
    }
    /// Explicit shutdown applies even if windows remain.
    pub fn exit(&mut self) {
        self.exit = true
    }
    /// Returns the application-level termination decision.
    pub fn should_exit(&self) -> bool {
        self.exit
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifetimes_and_receipts() {
        let key = WindowKey(1);
        let set = WindowSet::from([(key, WindowDesc::new("one", (600, 400)))]);
        for policy in [
            AppExitPolicy::ExplicitOnly,
            AppExitPolicy::OnLastWindowClosed,
        ] {
            let mut r = WindowRegistry::new(policy);
            assert_eq!(r.changes(&set).len(), 1);
            assert!(r.changes(&set).is_empty());
            assert!(r.observe(&WindowEvent::Created(key, (600, 400), 1.)));
            assert!(!r.observe(&WindowEvent::Created(key, (600, 400), 1.)));
            assert_eq!(r.changes(&WindowSet::new()), [WindowChange::Destroy(key)]);
            r.observe(&WindowEvent::Destroyed(key));
            assert_eq!(r.should_exit(), policy == AppExitPolicy::OnLastWindowClosed);
            if !r.should_exit() {
                assert_eq!(r.changes(&set).len(), 1);
                r.exit();
                assert!(r.should_exit())
            }
        }
        assert!(matches!(
            WindowCommand(CommandId(7), key, NativeAction::Focus).execute(None),
            WindowEvent::CommandFinished(CommandId(7), Err(_))
        ));
    }
}
