use super::{
    AppExitPolicy, Delivery, DesktopProgram, Effects, Kernel, Native, ProjectionError, Refresh,
    RegionId, WindowDesc, WindowEvent, WindowKey, WindowSet,
};
use crate::kernel::accesskit;
use crate::view::{AppProjection, CommandQueue, Region, Subscription};

type Subscriptions<P> =
    fn(&<P as AppProjection>::State) -> Vec<Subscription<<P as AppProjection>::Action>>;

/// One projection with automatic input dispatch, queue draining and subscriptions.
pub struct SingleWindow<P: AppProjection> {
    on_close: fn(&mut P::State, super::CloseRequest) -> super::CloseDecision,
    tray: Option<super::TrayOptions>,
    app: P,
    state: P::State,
    window: Option<WindowDesc>,
    region: Region<P::Action>,
    queue: CommandQueue<P::Action>,
    resolve_theme: Option<fn(&P::State) -> crate::theme::Theme>,
    subscriptions: Subscriptions<P>,
}
impl<P: AppProjection + 'static> SingleWindow<P>
where
    P::Action: Send + 'static,
{
    /// Create a resizable native window around one application-owned state.
    pub fn new(title: impl Into<String>, size: (u32, u32), app: P, state: P::State) -> Self {
        Self {
            on_close: |_, _| super::CloseDecision::Allow,
            tray: None,
            app,
            state,
            window: Some(WindowDesc::new(title, size)),
            region: Region::new(RegionId(1), None),
            queue: CommandQueue::new(),
            resolve_theme: None,
            subscriptions: |_| vec![],
        }
    }
    /// Decide whether to close, cancel, hide or retain a request for confirmation.
    pub fn on_close(
        mut self,
        guard: fn(&mut P::State, super::CloseRequest) -> super::CloseDecision,
    ) -> Self {
        self.on_close = guard;
        self
    }
    /// Register an optional managed icon for hide and restore.
    pub fn with_tray(mut self, tray: super::TrayOptions) -> Self {
        self.tray = Some(tray);
        self
    }
    /// Declare recurring actions for the lifetime of the current root.
    pub fn subscriptions(mut self, declare: Subscriptions<P>) -> Self {
        self.subscriptions = declare;
        self
    }
    /// Resolve control defaults against this theme.
    pub fn theme(mut self, theme: crate::theme::Theme) -> Self {
        self.resolve_theme = None;
        self.region.set_theme(theme);
        self
    }
    /// Resolve the palette and density when application state changes.
    pub fn dynamic_theme(mut self, resolve: fn(&P::State) -> crate::theme::Theme) -> Self {
        self.resolve_theme = Some(resolve);
        self
    }
    /// Run until the native window closes.
    pub fn run(self) -> Result<(), String> {
        super::run(self, AppExitPolicy::OnLastWindowClosed)
    }
    fn dispatch(&mut self, k: &Kernel, d: &Delivery) {
        self.region
            .dispatch(k, d, &mut self.app, &mut self.state, &mut self.queue);
    }
    fn apply(&mut self, _k: &mut Kernel, a: P::Action) -> Refresh {
        self.app.apply(&mut self.state, a, &mut self.queue);
        self.region.invalidate();
        Refresh::Project
    }
}
impl<P: AppProjection + 'static> DesktopProgram for SingleWindow<P>
where
    P::Action: Send + 'static,
{
    fn tray(&self) -> Option<super::TrayOptions> {
        self.tray.clone()
    }
    fn close_requested(&mut self, request: super::CloseRequest) -> super::CloseDecision {
        self.region.invalidate();
        (self.on_close)(&mut self.state, request)
    }
    fn windows(&self) -> WindowSet {
        self.window
            .iter()
            .map(|d| (WindowKey(1), d.clone()))
            .collect()
    }
    fn observe(&mut self, event: WindowEvent) {
        if matches!(
            event,
            WindowEvent::CloseRequested(_)
                | WindowEvent::Destroyed(_)
                | WindowEvent::CreationFailed(..)
        ) {
            self.window = None;
        }
    }
    fn project(&mut self, k: &mut Kernel) -> Result<(), ProjectionError> {
        if let Some(resolve) = self.resolve_theme {
            self.region.set_theme(resolve(&self.state));
        }
        self.region.refresh(k, &self.app, &self.state).map(|_| ())
    }
    fn input(&mut self, k: &mut Kernel, event: &Native, delivery: Option<Delivery>) {
        if let Some(d) = delivery
            && (d.value.is_some()
                || !matches!(event,Native::KeyboardInput{event,..} if event.repeat))
        {
            self.dispatch(k, &d);
        }
    }
    fn accessible(&mut self, k: &mut Kernel, r: &accesskit::ActionRequest, d: Delivery) {
        if d.value.is_some()
            || matches!(
                r.action,
                accesskit::Action::Click
                    | accesskit::Action::Expand
                    | accesskit::Action::Collapse
                    | accesskit::Action::ShowContextMenu
            )
        {
            self.dispatch(k, &d);
        }
    }
    fn effects(&mut self, k: &Kernel, fx: &mut Effects<Self>) {
        if let Some(root) = self.region.root().and_then(|id| k.node(id)) {
            for sub in (self.subscriptions)(&self.state) {
                fx.subscribe(root.mount, sub, Self::apply);
            }
        }
        fx.drain(&mut self.queue, Self::apply);
    }
}
