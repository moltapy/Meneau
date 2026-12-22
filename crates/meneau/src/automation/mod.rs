//! Explicitly bound local JSON-RPC. One UTF-8 request and reply per line.
//! The caller runs [AutomationServer::serve] on the session's UI thread.
//! Loopback clients authenticate with {"method":"authenticate","params":{"token":"…"}}
//! plus standard JSON-RPC 2.0 version and numeric ID fields.
use crate::testing::{TestSession, TestWindowId};
use serde_json::{Value, json};
use std::{
    io,
    net::SocketAddrV4,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

mod protocol;
mod transport;
#[cfg(feature = "window")]
use crate::runtime::FrameToken;
use protocol::{Fault, Host, Reply};
use transport::Request;

/// Available local channels. Neither activates until binding is requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AutomationTransport {
    /// Private stdin/stdout pipes owned by a parent process.
    Stdio,
    /// IPv4 localhost with an ephemeral per-session credential.
    Loopback {
        /// Pass zero to let the OS select a free port.
        port: u16,
    },
}
type Recipient = Box<dyn FnOnce(SocketAddrV4, &str)>;
/// Binding and authentication configuration. Transfer the token only by a
/// trusted channel, never in logs or process arguments.
#[must_use]
pub struct AutomationOptions {
    transport: AutomationTransport,
    credentials: Option<Recipient>,
}
impl AutomationOptions {
    /// Create options without opening a socket or starting a thread.
    pub fn new(transport: AutomationTransport) -> Self {
        Self {
            transport,
            credentials: None,
        }
    }
    /// Required for loopback. Called once on the binding thread.
    pub fn on_bound(mut self, f: impl FnOnce(SocketAddrV4, &str) + 'static) -> Self {
        self.credentials = Some(Box::new(f));
        self
    }
}
/// Binding or transport failure, without request contents.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AutomationError {
    /// No secure way to communicate session credentials was registered.
    #[error("missing credential recipient")]
    MissingRecipient,
    /// Interactive console use is not a parent-process pipe.
    #[error("stdio requires private process pipes")]
    Interactive,
    /// Secure session entropy unavailable.
    #[error("could not create session credential")]
    Entropy,
    /// Local transport failed.
    #[error("local transport I/O failed")]
    Io(#[from] io::Error),
}

/// A single explicitly bound automation session. Dropping it closes the
/// request queue and signals the I/O worker to stop accepting connections.
pub struct AutomationServer {
    queue: mpsc::Receiver<Request>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<io::Result<()>>>,
}
impl Drop for AutomationServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl AutomationServer {
    /// Start one bounded local channel with the system listener factory.
    pub fn bind(options: AutomationOptions) -> Result<Self, AutomationError> {
        transport::bind(options, std::net::TcpListener::bind)
    }
    /// Return a shutdown signal for the loopback worker. Calling it stops
    /// accepting clients and lets [Self::serve] finish after outstanding I/O.
    pub fn stop_handle(&self) -> impl Fn() + Send + Sync + 'static + use<> {
        let stop = self.stop.clone();
        move || stop.store(true, Ordering::Release)
    }
    /// Process requests on this UI thread until stdio EOF or loopback shutdown.
    /// Loopback clients can reconnect until [Self::stop_handle] is invoked.
    pub fn serve(
        mut self,
        session: &mut TestSession,
        window: TestWindowId,
    ) -> Result<(), AutomationError> {
        while let Ok(request) = self.queue.recv() {
            if request.expired() {
                continue;
            }
            let value = execute(session, window, &request.value);
            request.reply(value);
        }
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| io::Error::other("automation worker terminated"))??;
        }
        Ok(())
    }
}

/// Handle one already authenticated RPC request on the UI thread.
pub fn execute(session: &mut TestSession, window: TestWindowId, value: &Value) -> Value {
    let mut host = Host::Test(session, window);
    let answer = protocol::execute(&mut host, value).and_then(|reply| match reply {
        Reply::Ready(v) => Ok(v),
        Reply::AfterFrame(generation) => Ok(protocol::action_receipt(generation, "committed")),
        Reply::Screenshot => session
            .screenshot_png(window)
            .map(|png| protocol::png_value(&png))
            .map_err(Fault::from),
    });
    protocol::response(value, answer)
}

#[cfg(feature = "window")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AutomationPresentation {
    /// The surface presented the committed frame.
    Presented(FrameToken),
    /// The committed frame matched the already-presented surface with no damage.
    Unchanged(FrameToken),
    /// Presentation did not succeed and must not settle pending replies.
    Failed,
}

#[cfg(feature = "window")]
pub(crate) struct DesktopAutomation {
    server: AutomationServer,
    pending: Option<(Request, FrameReply)>,
}

#[cfg(feature = "window")]
enum FrameReply {
    Action(u64),
    Screenshot(Option<(FrameToken, Result<Value, Fault>)>),
}

#[cfg(feature = "window")]
impl FrameReply {
    fn receipt(&mut self, presentation: AutomationPresentation) -> Option<Result<Value, Fault>> {
        match (self, presentation) {
            (Self::Action(generation), AutomationPresentation::Presented(_)) => {
                Some(Ok(protocol::action_receipt(*generation, "presented")))
            }
            (Self::Action(generation), AutomationPresentation::Unchanged(_)) => {
                Some(Ok(protocol::action_receipt(*generation, "unchanged")))
            }
            (Self::Action(_), AutomationPresentation::Failed) => None,
            (
                Self::Screenshot(candidate),
                AutomationPresentation::Presented(token) | AutomationPresentation::Unchanged(token),
            ) => candidate
                .take()
                .filter(|(captured, _)| *captured == token)
                .map(|(_, result)| result),
            (Self::Screenshot(candidate), AutomationPresentation::Failed) => {
                let _ = candidate.take();
                None
            }
        }
    }
}

#[cfg(feature = "window")]
impl DesktopAutomation {
    pub(crate) fn bind(options: AutomationOptions) -> Result<Self, AutomationError> {
        Ok(Self {
            server: AutomationServer::bind(options)?,
            pending: None,
        })
    }
    pub(crate) fn poll(
        &mut self,
        window: &mut crate::runtime::WindowContext,
        app: &mut crate::runtime::AppContext,
        report: &crate::FrameReport,
    ) -> bool {
        if self
            .pending
            .as_ref()
            .is_some_and(|(request, _)| request.expired())
        {
            self.pending = None;
        }
        if self.pending.is_some() {
            return false;
        }
        let Ok(request) = self.server.queue.try_recv() else {
            return false;
        };
        if request.expired() {
            return false;
        }
        let mut host = Host::Desktop(window, app, report);
        let response = match protocol::execute(&mut host, &request.value) {
            Ok(Reply::Ready(value)) => Ok(value),
            Err(e) => Err(e),
            Ok(Reply::AfterFrame(generation)) => {
                self.pending = Some((request, FrameReply::Action(generation)));
                return true;
            }
            Ok(Reply::Screenshot) => {
                self.pending = Some((request, FrameReply::Screenshot(None)));
                return true;
            }
        };
        let value = protocol::response(&request.value, response);
        request.reply(value);
        false
    }

    pub(crate) fn capture(
        &mut self,
        token: Option<FrameToken>,
        scene: &crate::Scene,
        width: u32,
        height: u32,
        fonts: &mut dyn crate::GlyphRasterizer,
    ) {
        if let Some((_, FrameReply::Screenshot(candidate))) = &mut self.pending {
            *candidate = token.map(|token| {
                (
                    token,
                    crate::verification::capture_png(scene, width, height, fonts)
                        .map(|png| protocol::png_value(&png))
                        .map_err(|_| Fault::InternalError),
                )
            });
        }
    }

    pub(crate) fn presentation_outcome(&mut self, presentation: AutomationPresentation) {
        if let Some((_, reply)) = &mut self.pending
            && let Some(result) = reply.receipt(presentation)
            && let Some((request, _)) = self.pending.take()
        {
            let value = protocol::response(&request.value, result);
            request.reply(value);
        }
    }
}

#[cfg(all(test, feature = "window"))]
mod tests {
    use super::*;
    use crate::runtime::*;
    #[test]
    fn screenshots_require_the_exact_successful_presentation() {
        struct Root;
        impl View for Root {
            fn view(&self, _: &Ui<Self>) -> Node {
                div().into_node()
            }
        }
        let mut app = AppContext::new();
        let root = AnyView::from_view(app.new_entity(|_| Root));
        let mut w = WindowContext::new(crate::Size::new(32., 32.), 1.);
        let mut render = || {
            w.render_root_incremental(&root, &mut app, &mut MonospaceEstimateMeasurer)
                .token
        };
        let first = render();
        let next = render();
        let mut reply = FrameReply::Screenshot(Some((first, Ok(json!("stale")))));
        assert_eq!(reply.receipt(AutomationPresentation::Failed), None);
        assert_eq!(
            reply.receipt(AutomationPresentation::Presented(first)),
            None
        );
        reply = FrameReply::Screenshot(Some((first, Ok(json!("stale")))));
        assert_eq!(reply.receipt(AutomationPresentation::Presented(next)), None);
        reply = FrameReply::Screenshot(Some((next, Ok(json!("new")))));
        assert_eq!(
            reply.receipt(AutomationPresentation::Presented(next)),
            Some(Ok(json!("new")))
        );

        let mut action = FrameReply::Action(42);
        assert_eq!(action.receipt(AutomationPresentation::Failed), None);
        assert_eq!(
            action.receipt(AutomationPresentation::Unchanged(next)),
            Some(Ok(
                json!({"generation": 42, "committed": true, "delivery": "unchanged"})
            ))
        );
        assert_eq!(
            action.receipt(AutomationPresentation::Presented(next)),
            Some(Ok(
                json!({"generation": 42, "committed": true, "delivery": "presented"})
            ))
        );
    }
}
