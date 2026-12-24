use crate::{
    AppHandle, CloseDecision, CloseRequest, CloseTicket, CosmicTextEngine, FrameReport,
    MemoryClipboard, Rect, Size, WindowId, close::next_id, frame_pipeline::FramePipeline,
    session::Session,
};
use meneau_ui::runtime::{
    AnyView, AppContext, DriveError, Entity, MonospaceEstimateMeasurer, View, VirtualClock,
    WindowContext, WindowScope,
};
use std::{
    collections::{BTreeMap, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// A real session window identity, not an index into a test array.
pub type TestWindowId = WindowId;

/// Inputs for repeatable UI snapshots.
#[derive(Clone, Debug)]
#[must_use]
#[non_exhaustive]
pub struct TestOptions {
    /// Logical viewport.
    pub viewport: Size,
    /// Physical pixels per logical point.
    pub scale_factor: f32,
    /// Virtual time origin. Cloning options gives independent clocks.
    pub origin: Instant,
    /// Optional application-supplied fonts. Empty uses deterministic glyph masks.
    pub fonts: Vec<Vec<u8>>,
    /// Root for offline failure reports.
    pub report_dir: PathBuf,
    /// One directory per run.
    pub run_id: String,
}

impl TestOptions {
    /// Creates deterministic test session options with default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the logical viewport size.
    pub fn with_viewport(mut self, viewport: Size) -> Self {
        self.viewport = viewport;
        self
    }

    /// Sets the physical-pixels-per-logical-point scale factor.
    pub fn with_scale_factor(mut self, scale_factor: f32) -> Self {
        self.scale_factor = scale_factor;
        self
    }

    /// Sets the virtual clock origin.
    pub fn with_origin(mut self, origin: Instant) -> Self {
        self.origin = origin;
        self
    }

    /// Sets the application-supplied font byte buffers.
    pub fn with_fonts(mut self, fonts: Vec<Vec<u8>>) -> Self {
        self.fonts = fonts;
        self
    }

    /// Sets the root directory for offline failure reports.
    pub fn with_report_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.report_dir = dir.into();
        self
    }

    /// Sets the directory identifier for this test run.
    pub fn with_run_id(mut self, run_id: impl Into<String>) -> Self {
        self.run_id = run_id.into();
        self
    }
}
impl Default for TestOptions {
    fn default() -> Self {
        Self {
            viewport: Size::new(640., 480.),
            scale_factor: 1.,
            origin: Instant::now(),
            fonts: Vec::new(),
            report_dir: "target/meneau-reports".into(),
            run_id: format!("{}-{}", std::process::id(), next_id()),
        }
    }
}

/// Session errors preserve the original assertion even if report output fails.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TestError {
    /// The supplied geometry or report directory identifier was invalid.
    #[error("invalid test options")]
    InvalidOptions,
    /// Font input was supplied but no face could be loaded.
    #[error("no usable font in the supplied test font data")]
    InvalidFonts,
    /// The target has been closed or belongs to a different session.
    #[error("window closed")]
    WindowClosed,
    /// The frame could not be committed.
    #[error("frame not committed")]
    FrameUnavailable,
    /// The update limit was reached with pending work.
    #[error("session failed to settle")]
    NotIdle,
    /// Semantic lookup or interaction failed.
    #[error(transparent)]
    Drive(#[from] DriveError),
    /// CPU rendering or encoding failed.
    #[error(transparent)]
    Capture(#[from] super::CaptureError),
    /// A desktop dialog request or injected response failed validation.
    #[error(transparent)]
    Dialog(#[from] meneau_core::desktop::DesktopError),
    /// A direct text or frame-counter assertion failed.
    #[error("assertion failed: {0}")]
    CheckFailed(String),
    /// A visual or semantic comparison failed.
    #[error("{reason}; report: {report:?}")]
    Assertion {
        /// The original comparison failure.
        reason: String,
        /// Written report, or cause of the independent I/O failure.
        report: Result<PathBuf, std::io::Error>,
    },
}

pub(super) struct TestWindow {
    pub context: WindowContext,
    pub(super) scope: WindowScope,
    root: AnyView,
    pub pipeline: FramePipeline,
    pub serial: u64,
    pub presented: bool,
    pub(super) title: Option<String>,
    pub(super) active_dialog: Option<super::dialog::TestDialogRequest>,
    pub(super) queued_dialog_responses: VecDeque<meneau_core::desktop::DesktopDialogResponse>,
}

/// Deterministic adapter over the production app, scheduler and frame pipeline.
pub struct TestSession {
    pub(super) core: Session,
    pub(super) windows: BTreeMap<TestWindowId, TestWindow>,
    pub(super) options: TestOptions,
    pub(super) fonts: Option<Box<CosmicTextEngine>>,
    pub(super) fingerprint: String,
    pub(super) pixels: (u32, u32),
    clock: VirtualClock,
    wake: Arc<AtomicBool>,
    close_policy: Box<dyn FnMut(CloseRequest) -> CloseDecision>,
    pub(super) dialog_error: Option<meneau_core::desktop::DesktopError>,
}

impl TestSession {
    /// Creates a session without a desktop adapter, system clipboard or font scan.
    pub fn with_options(mut options: TestOptions) -> Result<Self, TestError> {
        let width = options.viewport.width * options.scale_factor;
        let height = options.viewport.height * options.scale_factor;
        if !options.scale_factor.is_finite()
            || options.scale_factor <= 0.
            || !(1.0..=16384.).contains(&width)
            || !(1.0..=16384.).contains(&height)
            || width * height > 16_777_216.
            || options.run_id.is_empty()
            || !options
                .run_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(TestError::InvalidOptions);
        }
        let clock = VirtualClock::new(options.origin);
        let mut app = AppContext::with_clock(clock.clone());
        app.enable_manual_background();
        let wake = Arc::new(AtomicBool::new(false));
        let signal = wake.clone();
        app.set_update_waker(move || signal.store(true, Ordering::Release));
        let (fonts, fingerprint) = if options.fonts.is_empty() {
            (None, "fixed-mask-v1".into())
        } else {
            let mut engine = CosmicTextEngine::new_empty();
            let mut hash = DefaultHasher::new();
            options.fonts.hash(&mut hash);
            for bytes in std::mem::take(&mut options.fonts) {
                engine.load_font_data(bytes);
            }
            if !engine.has_fonts() {
                return Err(TestError::InvalidFonts);
            }
            (
                Some(Box::new(engine)),
                format!("cosmic-{:016x}", hash.finish()),
            )
        };
        Ok(Self {
            core: Session::new(app),
            windows: BTreeMap::new(),
            options,
            fonts,
            fingerprint,
            pixels: (width.round() as u32, height.round() as u32),
            clock,
            wake,
            close_policy: Box::new(|_| CloseDecision::Allow),
            dialog_error: None,
        })
    }

    /// Creates a session with the standard deterministic options.
    pub fn new() -> Result<Self, TestError> {
        Self::with_options(TestOptions::default())
    }

    /// Runs an application update against the shared store.
    pub fn update<R>(&mut self, f: impl FnOnce(&mut AppContext) -> R) -> R {
        f(&mut self.core.app)
    }

    /// Number of currently mounted windows.
    pub fn window_count(&self) -> usize {
        self.windows.len()
    }

    /// Control handle for the same close queue used by native windows.
    pub fn handle(&self) -> AppHandle {
        self.core.handle.clone()
    }

    /// Mounts an existing model.
    pub fn mount<V: View>(&mut self, view: V) -> Result<TestWindowId, TestError> {
        self.open_view(|app| app.new_entity(|_| view))
    }

    /// Creates a root and commits its initial frame before returning.
    pub fn open_view<V: View>(
        &mut self,
        build: impl FnOnce(&mut AppContext) -> Entity<V>,
    ) -> Result<TestWindowId, TestError> {
        let id = WindowId {
            raw: next_id(),
            generation: 1,
        };
        let mut context = WindowContext::new(self.options.viewport, self.options.scale_factor);
        let scope = self.core.open(id);
        self.core.app.attach_desktop_window(scope);
        context.bind_scope(scope);
        context.set_clipboard(Box::new(MemoryClipboard::new()));
        let root = AnyView::from_view(build(&mut self.core.app));
        self.windows.insert(
            id,
            TestWindow {
                context,
                scope,
                root,
                pipeline: FramePipeline::default(),
                serial: 0,
                presented: false,
                title: None,
                active_dialog: None,
                queued_dialog_responses: VecDeque::new(),
            },
        );
        if let Err(error) = self.pump(id) {
            self.remove(id);
            return Err(error);
        }
        Ok(id)
    }

    pub(super) fn window(&self, id: TestWindowId) -> Result<&TestWindow, TestError> {
        self.windows.get(&id).ok_or(TestError::WindowClosed)
    }

    /// Advance only virtual time, without sleeping.
    pub fn advance(&mut self, delta: Duration) {
        self.clock.advance(delta);
        self.tick();
    }

    /// Manually runnable background jobs.
    pub fn pending_background(&self) -> usize {
        self.core.app.pending_background()
    }

    /// Completes the requested job and delivers its result on the foreground.
    pub fn complete_background(&mut self, index: usize) -> bool {
        let ran = self.core.app.complete_background(index);
        self.tick();
        ran
    }

    /// Sets the application close policy. Defer by returning the supplied ticket.
    pub fn on_close_requested(&mut self, f: impl FnMut(CloseRequest) -> CloseDecision + 'static) {
        self.close_policy = Box::new(f);
    }

    /// Requests closure, respecting the current close policy.
    pub fn close(&mut self, id: TestWindowId) -> Result<(), TestError> {
        self.window(id)?;
        self.core.handle.request_close(id);
        self.tick();
        Ok(())
    }

    /// Accepts only the first final answer for a live deferred ticket.
    pub fn resolve_close(&mut self, ticket: CloseTicket, decision: CloseDecision) -> bool {
        let accepted = self.core.handle.resolve_close(ticket, decision);
        self.tick();
        accepted
    }

    pub(super) fn clock_now(&self) -> Instant {
        self.clock.now()
    }

    fn remove(&mut self, id: TestWindowId) {
        if let Some(mut window) = self.windows.remove(&id) {
            self.core.close(id, window.scope, &mut window.context);
        }
    }
    pub(super) fn tick(&mut self) {
        self.wake.store(false, Ordering::Release);
        if let Err(TestError::Dialog(err)) = self.drain_desktop_commands()
            && self.dialog_error.is_none()
        {
            self.dialog_error = Some(err);
        }
        for id in self.windows.keys().copied().collect::<Vec<_>>() {
            if let Some(request) = self.core.handle.begin(id, None) {
                let decision = (self.close_policy)(request);
                self.core.handle.resolve_close(request.ticket, decision);
            }
            if matches!(
                self.core.handle.finish(id, None),
                Some(CloseDecision::Allow)
            ) {
                self.remove(id);
            }
        }
        self.core.app.update_foreground(self.clock.now());
        if let Err(TestError::Dialog(err)) = self.drain_desktop_commands()
            && self.dialog_error.is_none()
        {
            self.dialog_error = Some(err);
        }
        for id in self.windows.keys().copied().collect::<Vec<_>>() {
            if let Some(request) = self.core.handle.begin(id, None) {
                let decision = (self.close_policy)(request);
                self.core.handle.resolve_close(request.ticket, decision);
            }
            if matches!(
                self.core.handle.finish(id, None),
                Some(CloseDecision::Allow)
            ) {
                self.remove(id);
            }
        }
    }

    /// Access the live task scope for window-bound test work.
    pub fn task_scope(&self, id: TestWindowId) -> Result<meneau_ui::runtime::TaskScope, TestError> {
        Ok(meneau_ui::runtime::TaskScope::Window(
            self.window(id)?.scope,
        ))
    }

    /// One update, prepare and successful presentation.
    pub fn pump(&mut self, window: TestWindowId) -> Result<FrameReport, TestError> {
        self.present(window, true)
    }

    /// Simulates either presentation or a failed acquisition that must retry.
    pub fn present(&mut self, id: TestWindowId, success: bool) -> Result<FrameReport, TestError> {
        self.tick();
        self.take_dialog_error()?;
        let window = self.windows.get_mut(&id).ok_or(TestError::WindowClosed)?;
        let mut fixed = MonospaceEstimateMeasurer;
        let fonts: &mut dyn meneau_ui::runtime::TextMeasurer = match self.fonts.as_deref_mut() {
            Some(fonts) => fonts,
            None => &mut fixed,
        };
        window.presented = false;
        self.core.prepare(
            &mut window.context,
            &window.root,
            fonts,
            &mut window.pipeline,
            Rect::new(0., 0., self.pixels.0 as f32, self.pixels.1 as f32),
        );
        if window.pipeline.token.is_none() {
            return Err(TestError::FrameUnavailable);
        }
        let committed = self
            .core
            .present(&mut window.context, &mut window.pipeline, success);
        if committed {
            window.serial += 1;
            window.presented = true;
        }
        let report = window.pipeline.report.clone();
        if committed {
            self.prune_and_pull_desktop_commands();
        }
        Ok(report)
    }

    /// Last report without running another frame.
    pub fn frame_report(&self, id: TestWindowId) -> Result<&FrameReport, TestError> {
        Ok(&self.window(id)?.pipeline.report)
    }

    /// Runs ready work without advancing the clock or completing background jobs.
    pub fn run_until_idle(&mut self, max_steps: usize) -> Result<(), TestError> {
        for _ in 0..max_steps {
            self.tick();
            self.take_dialog_error()?;
            let pending: Vec<_> = self
                .windows
                .iter()
                .filter_map(|(&id, w)| self.core.app.window_needs_redraw(w.scope).then_some(id))
                .collect();
            if pending.is_empty() && !self.wake.load(Ordering::Acquire) {
                return Ok(());
            }
            for id in pending {
                if self.windows.contains_key(&id) {
                    self.pump(id)?;
                }
            }
        }
        Err(TestError::NotIdle)
    }
}

impl Drop for TestSession {
    fn drop(&mut self) {
        for id in self.windows.keys().copied().collect::<Vec<_>>() {
            self.remove(id);
        }
    }
}
