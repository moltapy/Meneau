//! Application-owned projections, actions and workspace topology.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
mod store;
pub use store::{StateTicket, Store};
mod time;
pub use time::{Subscription, Timers};
mod dock;
pub use dock::*;
use kernel::{DataVersion, Delivery, Kernel, MountId, NodeId, RegionId, WindowKey};
use meneau_core::{DesktopDialogRequest, DesktopDialogResponse, DialogRequestId};
pub use meneau_kernel::{
    self as kernel, DescriptionArena, Node, NodeDesc, ProjectionError, Props, WidgetKind, taffy,
};
use std::{cell::RefCell, collections::VecDeque, future::Future, pin::Pin, time::Duration};

/// Work is dispatched by the host after applying an action.
#[non_exhaustive]
pub enum Command<A> {
    /// Wake a mounted component after the logical duration.
    Timer(MountId, Duration, A),
    /// An interceptable background operation.
    Spawn(MountId, Pin<Box<dyn Future<Output = A> + Send>>),
    /// Parent-bound, single-delivery native dialog.
    Dialog(
        WindowKey,
        MountId,
        DialogRequestId,
        DesktopDialogRequest,
        Box<dyn FnOnce(DesktopDialogResponse) -> A>,
    ),
    /// Write clipboard contents.
    Clipboard(String),
    /// Request native focus without assuming it succeeded.
    RequestFocus(WindowKey),
}
/// Ordered side effects. Tests can inspect or substitute the executor.
pub type CommandQueue<A> = VecDeque<Command<A>>;

/// Convenient host commands on the existing FIFO. Draining and delivery stay unchanged.
pub trait CommandQueueExt<A> {
    /// Copy text after the current action is applied.
    fn copy_text(&mut self, text: impl Into<String>);
    /// Schedule one action for a live mount.
    fn after(&mut self, mount: MountId, delay: Duration, action: A);
    /// Queue a future without manually pinning or boxing it.
    fn spawn(&mut self, mount: MountId, work: impl Future<Output = A> + Send + 'static);
    /// Present a parent-bound dialog and map its single reply to an action.
    fn dialog(
        &mut self,
        window: WindowKey,
        mount: MountId,
        id: DialogRequestId,
        request: DesktopDialogRequest,
        reply: impl FnOnce(DesktopDialogResponse) -> A + 'static,
    );
    /// Request focus on a native window.
    fn request_focus(&mut self, window: WindowKey);
}
impl<A> CommandQueueExt<A> for CommandQueue<A> {
    fn copy_text(&mut self, text: impl Into<String>) {
        self.push_back(Command::Clipboard(text.into()));
    }
    fn after(&mut self, mount: MountId, delay: Duration, action: A) {
        self.push_back(Command::Timer(mount, delay, action));
    }
    fn spawn(&mut self, mount: MountId, work: impl Future<Output = A> + Send + 'static) {
        self.push_back(Command::Spawn(mount, Box::pin(work)));
    }
    fn dialog(
        &mut self,
        window: WindowKey,
        mount: MountId,
        id: DialogRequestId,
        request: DesktopDialogRequest,
        reply: impl FnOnce(DesktopDialogResponse) -> A + 'static,
    ) {
        self.push_back(Command::Dialog(window, mount, id, request, Box::new(reply)));
    }
    fn request_focus(&mut self, window: WindowKey) {
        self.push_back(Command::RequestFocus(window));
    }
}

/// Pure projection plus explicit application mutation.
pub trait AppProjection {
    /// Plain application state.
    type State;
    /// Component or application action.
    type Action: Clone;
    /// Produce a single region's root descriptor.
    fn view(&self, state: &Self::State, ui: &mut ViewBuilder<'_, Self::Action>) -> Node;
    /// Mutation boundary. No UI object store is involved.
    fn apply(
        &mut self,
        state: &mut Self::State,
        action: Self::Action,
        commands: &mut CommandQueue<Self::Action>,
    );
}

enum Binding<A> {
    Fixed(A),
    Fraction(fn(f32) -> A),
}

/// Typed input builder backed by a reusable flat description arena.
pub struct ViewBuilder<'a, A> {
    theme: meneau_theme::Theme,
    arena: &'a RefCell<DescriptionArena>,
    actions: &'a RefCell<Vec<Binding<A>>>,
}
impl<'a, A> ViewBuilder<'a, A> {
    /// Resolve semantic colors from the current region.
    pub fn theme(&self) -> meneau_theme::Theme {
        self.theme
    }
    /// Apply a local component palette for the duration of a subtree.
    pub fn themed<R>(
        &self,
        theme: meneau_theme::Theme,
        build: impl FnOnce(&ViewBuilder<'_, A>) -> R,
    ) -> R {
        build(&ViewBuilder {
            theme,
            arena: self.arena,
            actions: self.actions,
        })
    }
    /// Append a customized primitive.
    pub fn node(&self, desc: NodeDesc, children: impl IntoIterator<Item = Node>) -> Node {
        // Exhaust lazy children before borrowing storage. They can emit more nodes.
        let children = children.into_iter().collect::<Vec<_>>();
        self.arena.borrow_mut().push(desc, children)
    }
    /// Annotate a row with its logical position and optional source key without a wrapper.
    pub fn list_item_at(&self, row: Node, key: Option<u64>, index: usize) -> Node {
        self.arena.borrow_mut().list_item(row, key, index);
        row
    }
    /// A read-only text primitive.
    pub fn label(&self, text: &str) -> Node {
        let mut d = NodeDesc::new(WidgetKind::Text);
        d.props.text = text.into();
        self.node(d, [])
    }
    /// A button with a typed activation binding.
    pub fn keyed_button(&self, key: u64, text: &str, action: A) -> Node {
        let mut d = NodeDesc::new(WidgetKind::Button);
        d.key = Some(key);
        d.props.text = text.into();
        d.props.action = Some(self.bind(action));
        self.node(d, [])
    }
    /// Bind a local action without allocating per-node callbacks.
    pub fn bind(&self, action: A) -> u64 {
        let i = self.actions.borrow().len();
        self.actions.borrow_mut().push(Binding::Fixed(action));
        i as u64
    }
    /// Map a controlled range value into a typed application action at dispatch.
    pub fn bind_fraction(&self, action: fn(f32) -> A) -> u64 {
        let mut actions = self.actions.borrow_mut();
        let index = actions.len();
        actions.push(Binding::Fraction(action));
        index as u64
    }
    /// Lift an action from a nested component.
    pub fn map_action<B>(&self, action: B, map: impl FnOnce(B) -> A) -> u64 {
        self.bind(map(action))
    }
    /// Horizontal or vertical flex container.
    pub fn stack(&self, vertical: bool, children: impl IntoIterator<Item = Node>) -> Node {
        let mut d = NodeDesc::new(WidgetKind::Container);
        if vertical {
            d.style.flex_direction = taffy::FlexDirection::Column;
        }
        self.node(d, children)
    }
}

/// A single application-owned set of action bindings and projection storage.
pub struct Region<A> {
    key: RegionId,
    root: Option<NodeId>,
    theme: meneau_theme::Theme,
    arena: DescriptionArena,
    actions: Vec<Binding<A>>,
    projected_at: Option<kernel::TransactionId>,
    invalid: bool,
}
impl<A> Region<A> {
    /// Mount independently versioned clipped panels under a shared window root.
    /// Each panel's key is its zero-based position. Rebuild after geometry changes.
    pub fn panels(
        k: &mut Kernel,
        bounds: impl IntoIterator<Item = kernel::Rect>,
    ) -> Result<Vec<Self>, ProjectionError> {
        let mut arena = DescriptionArena::default();
        let panels = bounds
            .into_iter()
            .enumerate()
            .map(|(i, rect)| {
                let mut d = NodeDesc::new(WidgetKind::Scroll).at(rect);
                d.key = Some(i as u64);
                arena.push(d, [])
            })
            .collect::<Vec<_>>();
        let root = arena.push(
            NodeDesc::new(WidgetKind::Container).at(k.viewport()),
            panels,
        );
        let root = k.project(&arena, root, true)?;
        Ok(k.node(root)
            .ok_or(ProjectionError::Unmounted)?
            .children
            .iter()
            .enumerate()
            .map(|(i, &id)| Self::new(RegionId(i as u64 + 1), Some(id)))
            .collect())
    }
    /// Initialize a new root or bind an existing placeholder.
    pub fn new(key: RegionId, root: Option<NodeId>) -> Self {
        Self {
            key,
            root,
            theme: meneau_theme::Theme::light(),
            arena: Default::default(),
            actions: vec![],
            projected_at: None,
            invalid: true,
        }
    }
    /// Updating a region palette forces exactly one fresh projection.
    pub fn set_theme(&mut self, theme: meneau_theme::Theme) {
        if self.theme != theme {
            self.theme = theme;
            self.invalidate()
        }
    }
    /// Current mount point.
    pub fn root(&self) -> Option<NodeId> {
        self.root
    }
    /// Force an update independently of revision.
    pub fn invalidate(&mut self) {
        self.invalid = true
    }
    /// Install a new projection. Versioned regions short-circuit before calling build.
    pub fn project(
        &mut self,
        k: &mut Kernel,
        version: Option<DataVersion>,
        build: impl FnOnce(&mut ViewBuilder<'_, A>) -> Node,
    ) -> Result<NodeId, ProjectionError> {
        let bindings = RefCell::new(Vec::new());
        let mut ran = false;
        let render = |a: &mut DescriptionArena| {
            ran = true;
            let arena = RefCell::new(std::mem::take(a));
            let root = build(&mut ViewBuilder {
                theme: self.theme,
                arena: &arena,
                actions: &bindings,
            });
            *a = arena.into_inner();
            root
        };
        let id = if let Some(old) = self.root {
            k.project_region(old, self.key, version, self.invalid, render)?
        } else {
            self.arena.clear();
            let root = render(&mut self.arena);
            let id = k.project(&self.arena, root, true)?;
            k.bind_region(id, self.key, version)?;
            id
        };
        if ran {
            self.projected_at = k.node(id).map(|n| n.projected_at);
            self.actions = bindings.into_inner()
        }
        self.root = Some(id);
        self.invalid = false;
        Ok(id)
    }
    /// Resolve a live binding directly for a host with its own state reducer.
    /// An unversioned region is invalidated just as it is for dispatch.
    pub fn take_action(&mut self, k: &Kernel, delivery: &Delivery) -> Option<A>
    where
        A: Clone,
    {
        let mut node = delivery.target;
        if !k.interactive(node)
            || self.projected_at != Some(delivery.projected_at)
            || k.node(node).is_none_or(|n| {
                n.mount != delivery.mount || n.projected_at != delivery.projected_at
            })
            || k.props(node).is_none_or(|p| {
                p.disabled
                    || (if delivery.context {
                        p.context_action
                    } else {
                        p.action
                    }) != delivery.action
            })
        {
            return None;
        }
        while Some(node) != self.root {
            let n = k.node(node)?;
            if n.region.is_some() {
                return None;
            }
            node = n.parent?;
        }
        let (key, version) = k.node(node)?.region?;
        if key != self.key {
            return None;
        }
        let action = self.actions.get(usize::try_from(delivery.action?).ok()?)?;
        let action = match action {
            Binding::Fixed(action) => action.clone(),
            Binding::Fraction(map) => {
                let value = delivery.value?;
                if delivery.context
                    || k.props(delivery.target)?.slider_step.is_none()
                    || !(0.0..=1.0).contains(&value)
                {
                    return None;
                }
                map(value)
            }
        };
        if version.is_none() {
            self.invalid = true;
        }
        Some(action)
    }
    /// Dispatch within this region, rejecting stale deliveries and nested region bindings.
    pub fn dispatch<P: AppProjection<Action = A>>(
        &mut self,
        k: &Kernel,
        delivery: &Delivery,
        app: &mut P,
        state: &mut P::State,
        commands: &mut CommandQueue<A>,
    ) -> bool
    where
        A: Clone,
    {
        let Some(action) = self.take_action(k, delivery) else {
            return false;
        };
        app.apply(state, action, commands);
        true
    }
    /// Default invalidation mode. Only the originating region is refreshed.
    pub fn refresh<P: AppProjection<Action = A>>(
        &mut self,
        k: &mut Kernel,
        app: &P,
        state: &P::State,
    ) -> Result<NodeId, ProjectionError> {
        if let Some(id) = self.root
            && !self.invalid
            && k.node(id).is_some()
        {
            return Ok(id);
        }
        self.project(k, None, |ui| app.view(state, ui))
    }
}

type Completion<A> = Box<dyn FnOnce(DesktopDialogResponse) -> A>;
/// Single-use registrations for async dialog completions. The host owns this table.
pub struct Dialogs<A> {
    pending: std::collections::HashMap<(WindowKey, MountId, DialogRequestId), Completion<A>>,
}
impl<A> Default for Dialogs<A> {
    fn default() -> Self {
        Self {
            pending: Default::default(),
        }
    }
}
impl<A> Dialogs<A> {
    /// Intercept a dialog command. Preserve unrelated commands and reject duplicate IDs.
    pub fn start(
        &mut self,
        k: &Kernel,
        cmd: Command<A>,
    ) -> Result<(MountId, DialogRequestId, DesktopDialogRequest), Box<Command<A>>> {
        if let Command::Dialog(window, mount, id, request, done) = cmd {
            if window == k.window()
                && k.is_mount_alive(mount)
                && let std::collections::hash_map::Entry::Vacant(slot) =
                    self.pending.entry((window, mount, id))
            {
                slot.insert(done);
                return Ok((mount, id, request));
            }
            Err(Box::new(Command::Dialog(window, mount, id, request, done)))
        } else {
            Err(Box::new(cmd))
        }
    }
    /// Resolve only once and only on the original window and mount.
    pub fn complete(
        &mut self,
        k: &mut Kernel,
        mount: MountId,
        id: DialogRequestId,
        response: DesktopDialogResponse,
    ) -> Option<A> {
        let done = self.pending.remove(&(k.window(), mount, id))?;
        k.deliver(mount)?;
        Some(done(response))
    }
    /// Drop cancelled registrations after reconciliation.
    pub fn prune(&mut self, k: &Kernel) {
        self.pending
            .retain(|&(w, m, _), _| w != k.window() || k.is_mount_alive(m))
    }
    /// Drop all callbacks before a host window is destroyed.
    pub fn close(&mut self, key: WindowKey) {
        self.pending.retain(|&(w, _, _), _| w != key)
    }
}
