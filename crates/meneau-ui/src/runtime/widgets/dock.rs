//! Interactive split-tree & tabbed-pane [`Dock`] container built natively on
//! [`UiElement`], [`Entity<DockModel>`], [`Signal<DockPaneId>`],
//! [`Splitter`](crate::runtime::Splitter), and [`TabBar`](crate::runtime::TabBar).
//!
//! Features:
//! - Recursive horizontal/vertical resizable split tree powered by live
//!   [`SplitterModel`] entities
//! - Tabbed leaf panes powered by live [`TabBarModel`] entities (tab switch,
//!   close, keyboard navigation, and active-pane focus indicator)
//! - Programmatic pane splitting (`split_pane`), tab switching (`select_tab`),
//!   and tab closing (`close_tab`) with typed [`DockEvent`] notifications

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use meneau_core::{Edges, Element, LayoutNode, PointerButton, Rect, Scene, px};

use super::splitter::{SplitDirection, SplitterModel, splitter};
use super::tab_bar::{TabBarModel, TabSpec, tab_bar};
use crate::runtime::element::{AnyElement, IntoUiElement, UiElement, WindowContext, div};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, ReadSignal, SharedString, Signal,
};
use crate::runtime::transaction::UiAction;

/// Stable identifier for a leaf pane inside a [`DockModel`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DockPaneId(u64);

impl DockPaneId {
    /// Creates a pane identifier from a raw `u64`.
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns the raw numeric identifier.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Tree structure describing docked panes and resizable splits.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DockNode {
    /// A tabbed leaf pane displaying one active tab at a time.
    Pane {
        /// Stable identifier for this pane.
        id: DockPaneId,
        /// Ordered tab titles in this pane.
        tabs: Vec<SharedString>,
        /// Zero-based active tab index.
        active_tab: usize,
        /// Whether tabs in this pane show close buttons.
        closable: bool,
    },
    /// A resizable split dividing two child subtrees.
    Split {
        /// Horizontal (left/right) or vertical (top/bottom) split orientation.
        direction: SplitDirection,
        /// Initial split ratio in `0.05..=0.95`.
        ratio: f32,
        /// First child subtree (left or top).
        first: Box<Self>,
        /// Second child subtree (right or bottom).
        second: Box<Self>,
    },
}

impl DockNode {
    /// Creates a tabbed leaf pane with `tabs` and the first tab active.
    pub fn pane(id: DockPaneId, tabs: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        Self::Pane {
            id,
            tabs: tabs.into_iter().map(Into::into).collect(),
            active_tab: 0,
            closable: true,
        }
    }

    /// Creates a split node dividing `first` and `second`.
    pub fn split(direction: SplitDirection, ratio: f32, first: Self, second: Self) -> Self {
        Self::Split {
            direction,
            ratio: ratio.clamp(0.05, 0.95),
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    /// Returns the first leaf [`DockPaneId`] in pre-order.
    pub fn first_pane_id(&self) -> DockPaneId {
        match self {
            Self::Pane { id, .. } => *id,
            Self::Split { first, .. } => first.first_pane_id(),
        }
    }

    fn max_pane_id(&self) -> u64 {
        match self {
            Self::Pane { id, .. } => id.get(),
            Self::Split { first, second, .. } => first.max_pane_id().max(second.max_pane_id()),
        }
    }

    fn contains_pane(&self, target: DockPaneId) -> bool {
        match self {
            Self::Pane { id, .. } => *id == target,
            Self::Split { first, second, .. } => {
                first.contains_pane(target) || second.contains_pane(target)
            }
        }
    }

    fn find_pane(&self, target: DockPaneId) -> Option<(&[SharedString], usize, bool)> {
        match self {
            Self::Pane {
                id,
                tabs,
                active_tab,
                closable,
            } if *id == target => Some((tabs.as_slice(), *active_tab, *closable)),
            Self::Pane { .. } => None,
            Self::Split { first, second, .. } => {
                first.find_pane(target).or_else(|| second.find_pane(target))
            }
        }
    }

    fn find_pane_mut(
        &mut self,
        target: DockPaneId,
    ) -> Option<(&mut Vec<SharedString>, &mut usize)> {
        match self {
            Self::Pane {
                id,
                tabs,
                active_tab,
                ..
            } if *id == target => Some((tabs, active_tab)),
            Self::Pane { .. } => None,
            Self::Split { first, second, .. } => first
                .find_pane_mut(target)
                .or_else(|| second.find_pane_mut(target)),
        }
    }

    fn split_pane_in_place(
        &mut self,
        target: DockPaneId,
        direction: SplitDirection,
        ratio: f32,
        new_id: DockPaneId,
        new_tabs: Vec<SharedString>,
    ) -> bool {
        match self {
            Self::Pane { id, .. } if *id == target => {
                let placeholder = Self::Pane {
                    id: new_id,
                    tabs: new_tabs,
                    active_tab: 0,
                    closable: true,
                };
                let existing = std::mem::replace(self, placeholder);
                let second = std::mem::replace(
                    self,
                    Self::Pane {
                        id: target,
                        tabs: Vec::new(),
                        active_tab: 0,
                        closable: true,
                    },
                );
                *self = Self::Split {
                    direction,
                    ratio: ratio.clamp(0.05, 0.95),
                    first: Box::new(existing),
                    second: Box::new(second),
                };
                true
            }
            Self::Pane { .. } => false,
            Self::Split { first, second, .. } => {
                first.split_pane_in_place(target, direction, ratio, new_id, new_tabs.clone())
                    || second.split_pane_in_place(target, direction, ratio, new_id, new_tabs)
            }
        }
    }
}

/// Typed events emitted by [`DockModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DockEvent {
    /// Emitted when keyboard/pointer focus moves to another dock pane.
    ActivePaneChanged(DockPaneId),
    /// Emitted when a tab inside a pane becomes active.
    TabSelected {
        /// Pane containing the tab.
        pane: DockPaneId,
        /// Zero-based index of the selected tab.
        index: usize,
        /// Title of the selected tab.
        title: SharedString,
    },
    /// Emitted when a tab is closed.
    TabClosed {
        /// Pane that owned the closed tab.
        pane: DockPaneId,
        /// Former zero-based index of the closed tab.
        index: usize,
        /// Title of the closed tab.
        title: SharedString,
    },
}

/// Stateful model for a [`Dock`], owned by an [`Entity<DockModel>`].
pub struct DockModel {
    root: DockNode,
    active_pane: DockPaneId,
    active_pane_signal: Signal<DockPaneId>,
    next_pane_id: Option<u64>,
    splitters: HashMap<Vec<u8>, Entity<SplitterModel>>,
    tab_bars: HashMap<DockPaneId, Entity<TabBarModel>>,
}

impl EventEmitter<DockEvent> for DockModel {}

impl DockModel {
    /// Creates a new dock model rooted at `root`.
    pub fn new(root: DockNode, cx: &mut EntityContext<'_, Self>) -> Self {
        let active_pane = root.first_pane_id();
        let next_pane_id = root.max_pane_id().checked_add(1);
        Self {
            root,
            active_pane,
            active_pane_signal: cx.signal(active_pane),
            next_pane_id,
            splitters: HashMap::new(),
            tab_bars: HashMap::new(),
        }
    }

    fn next_unused_pane_id(&self) -> Option<DockPaneId> {
        let mut candidate = self.next_pane_id?;
        loop {
            let id = DockPaneId::new(candidate);
            if !self.root.contains_pane(id) {
                return Some(id);
            }
            candidate = candidate.checked_add(1)?;
        }
    }

    /// Returns the current dock tree.
    pub const fn root(&self) -> &DockNode {
        &self.root
    }

    /// Returns the currently focused [`DockPaneId`].
    pub const fn active_pane(&self) -> DockPaneId {
        self.active_pane
    }

    /// Returns a fine-grained reactive signal tracking the active pane.
    pub fn active_pane_signal(&self) -> ReadSignal<DockPaneId> {
        self.active_pane_signal.read_only()
    }

    /// Returns the active tab title of `pane`, if present.
    pub fn active_tab_title(&self, pane: DockPaneId) -> Option<&str> {
        let (tabs, active, _) = self.root.find_pane(pane)?;
        tabs.get(active).map(SharedString::as_str)
    }

    /// Focuses `pane`, emitting [`DockEvent::ActivePaneChanged`] if changed.
    pub fn set_active_pane(&mut self, pane: DockPaneId, cx: &mut EntityContext<'_, Self>) -> bool {
        if self.active_pane == pane || !self.root.contains_pane(pane) {
            return false;
        }
        self.active_pane = pane;
        self.active_pane_signal.set(pane, cx.app());
        cx.emit(DockEvent::ActivePaneChanged(pane));
        cx.notify();
        true
    }

    /// Selects tab `index` inside `pane` and focuses `pane`.
    pub fn select_tab(
        &mut self,
        pane: DockPaneId,
        index: usize,
        cx: &mut EntityContext<'_, Self>,
    ) -> bool {
        let Some((tabs, active_tab)) = self.root.find_pane_mut(pane) else {
            return false;
        };
        if index >= tabs.len() {
            return false;
        }
        let title = tabs[index].clone();
        let tab_changed = *active_tab != index;
        *active_tab = index;
        if let Some(bar) = self.tab_bars.get(&pane).cloned() {
            bar.update(cx.app(), |m, mcx| {
                m.select(index, Some(title.clone()), mcx);
            });
        }
        let pane_changed = self.active_pane != pane;
        if pane_changed {
            self.active_pane = pane;
            self.active_pane_signal.set(pane, cx.app());
            cx.emit(DockEvent::ActivePaneChanged(pane));
        }
        if tab_changed {
            cx.emit(DockEvent::TabSelected { pane, index, title });
        }
        if tab_changed || pane_changed {
            cx.notify();
        }
        tab_changed || pane_changed
    }

    /// Closes tab `index` inside `pane` and clamps the remaining active tab.
    pub fn close_tab(
        &mut self,
        pane: DockPaneId,
        index: usize,
        cx: &mut EntityContext<'_, Self>,
    ) -> bool {
        let Some((tabs, active_tab)) = self.root.find_pane_mut(pane) else {
            return false;
        };
        if index >= tabs.len() {
            return false;
        }
        let title = tabs.remove(index);
        let new_len = tabs.len();
        if new_len == 0 {
            *active_tab = 0;
        } else if index < *active_tab {
            *active_tab -= 1;
        } else if *active_tab >= new_len {
            *active_tab = new_len - 1;
        }
        let next_active = *active_tab;
        let next_title = tabs.get(next_active).cloned();
        if let Some(bar) = self.tab_bars.get(&pane).cloned() {
            bar.update(cx.app(), |m, mcx| {
                if new_len == 0 {
                    m.clamp_active(0, mcx);
                } else {
                    m.select(next_active, next_title, mcx);
                }
            });
        }
        cx.emit(DockEvent::TabClosed { pane, index, title });
        cx.notify();
        true
    }

    /// Splits `target` pane along `direction`, returning the newly created [`DockPaneId`].
    pub fn split_pane(
        &mut self,
        target: DockPaneId,
        direction: SplitDirection,
        ratio: f32,
        new_tabs: impl IntoIterator<Item = impl Into<SharedString>>,
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<DockPaneId> {
        let new_id = self.next_unused_pane_id()?;
        let tabs: Vec<SharedString> = new_tabs.into_iter().map(Into::into).collect();
        if !self
            .root
            .split_pane_in_place(target, direction, ratio, new_id, tabs)
        {
            return None;
        }
        self.next_pane_id = new_id.get().checked_add(1);
        self.active_pane = new_id;
        self.active_pane_signal.set(new_id, cx.app());
        cx.emit(DockEvent::ActivePaneChanged(new_id));
        cx.notify();
        Some(new_id)
    }

    /// Returns the live [`SplitterModel`] entity for a split node at `path`, if created.
    pub fn splitter_entity(&self, path: &[u8]) -> Option<Entity<SplitterModel>> {
        self.splitters.get(path).cloned()
    }

    fn ensure_children(&mut self, cx: &mut EntityContext<'_, Self>) {
        let mut path = Vec::new();
        let root_clone = self.root.clone();
        self.sync_node(&root_clone, &mut path, cx);
    }

    fn sync_node(&mut self, node: &DockNode, path: &mut Vec<u8>, cx: &mut EntityContext<'_, Self>) {
        match node {
            DockNode::Pane { id, active_tab, .. } => {
                if !self.tab_bars.contains_key(id) {
                    let initial = *active_tab;
                    let entity = cx.app().new_entity(|ecx| TabBarModel::new(initial, ecx));
                    self.tab_bars.insert(*id, entity);
                }
            }
            DockNode::Split {
                ratio,
                first,
                second,
                ..
            } => {
                if !self.splitters.contains_key(path) {
                    let r = *ratio;
                    let entity = cx.app().new_entity(|ecx| SplitterModel::new(r, ecx));
                    self.splitters.insert(path.clone(), entity);
                }
                path.push(0);
                self.sync_node(first, path, cx);
                path.pop();
                path.push(1);
                self.sync_node(second, path, cx);
                path.pop();
            }
        }
    }
}

type PaneContentFn = Rc<
    RefCell<dyn FnMut(DockPaneId, usize, &str, &mut WindowContext, &mut AppContext) -> AnyElement>,
>;

/// Layout state for [`Dock`].
pub struct DockLayoutState {
    inner: AnyElement,
}

/// Interactive split-tree & tabbed-pane dock container built on [`UiElement`].
#[must_use]
pub struct Dock {
    key: Option<crate::runtime::InteractKey>,
    model: Entity<DockModel>,
    render_content: PaneContentFn,
    handle_thickness: f32,
    on_event: Option<UiAction<DockEvent>>,
}

/// Creates a new [`Dock`] bound to `model` with a `render_content` builder for
/// each pane's active tab.
pub fn dock(
    model: Entity<DockModel>,
    render_content: impl FnMut(
        DockPaneId,
        usize,
        &str,
        &mut WindowContext,
        &mut AppContext,
    ) -> AnyElement
    + 'static,
) -> Dock {
    Dock::new(model, render_content)
}

impl Dock {
    /// Stable identity within this window.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates a new [`Dock`] element.
    pub fn new(
        model: Entity<DockModel>,
        render_content: impl FnMut(
            DockPaneId,
            usize,
            &str,
            &mut WindowContext,
            &mut AppContext,
        ) -> AnyElement
        + 'static,
    ) -> Self {
        Self {
            key: None,
            model,
            render_content: Rc::new(RefCell::new(render_content)),
            handle_thickness: 5.0,
            on_event: None,
        }
    }

    /// Sets the splitter divider thickness in logical pixels (default `5.0`).
    pub fn handle_thickness(mut self, thickness: f32) -> Self {
        if thickness.is_finite() && thickness > 0.0 {
            self.handle_thickness = thickness;
        }
        self
    }

    /// Binds a view-scoped [`UiAction`] receiving [`DockEvent`] emissions from the underlying [`DockModel`].
    pub fn on_event(mut self, action: UiAction<DockEvent>) -> Self {
        self.on_event = Some(action);
        self
    }

    fn build_node(
        &self,
        node: &DockNode,
        path: &mut Vec<u8>,
        build_ctx: &DockBuildCtx<'_>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> AnyElement {
        match node {
            DockNode::Split {
                direction,
                first,
                second,
                ..
            } => {
                let splitter_model = build_ctx.splitters.get(path).cloned();
                path.push(0);
                let first_el = self.build_node(first, path, build_ctx, window, cx);
                path.pop();
                path.push(1);
                let second_el = self.build_node(second, path, build_ctx, window, cx);
                path.pop();
                if let Some(s_model) = splitter_model {
                    splitter(&s_model, first_el, second_el)
                        .direction(*direction)
                        .size_full()
                        .handle_thickness(self.handle_thickness)
                        .into_any_element()
                } else {
                    div()
                        .size_full()
                        .flex_row()
                        .child(first_el)
                        .child(second_el)
                        .into_any_element()
                }
            }
            DockNode::Pane {
                id,
                tabs,
                active_tab,
                closable,
            } => {
                let theme = cx.theme();
                let pane_id = *id;
                let is_active = pane_id == build_ctx.active_pane;
                let bar_model = build_ctx.tab_bars.get(&pane_id).cloned();

                let mut pane_div = div().size_full().flex_col().bg(theme.background).border(
                    1.0,
                    if is_active {
                        theme.accent
                    } else {
                        theme.border
                    },
                );

                let model_for_focus = self.model.clone();
                pane_div = pane_div.on_raw_mouse_down(move |ev, control, _, cx| {
                    if control.is_default_prevented() || ev.button != PointerButton::Left {
                        return;
                    }
                    model_for_focus.update(cx, |m, mcx| {
                        m.set_active_pane(pane_id, mcx);
                    });
                });

                if let Some(bar_entity) = bar_model {
                    let specs: Vec<TabSpec> = tabs
                        .iter()
                        .map(|title| TabSpec::new(title.clone()).closable(*closable))
                        .collect();
                    let model_for_select = self.model.clone();
                    let model_for_close = self.model.clone();
                    let bar = tab_bar(&bar_entity)
                        .tabs(specs)
                        .h(px(34.0))
                        .on_select(move |idx, _, cx| {
                            model_for_select.update(cx, |m, mcx| {
                                m.select_tab(pane_id, idx, mcx);
                            });
                        })
                        .on_close(move |idx, _, cx| {
                            model_for_close.update(cx, |m, mcx| {
                                m.close_tab(pane_id, idx, mcx);
                            });
                        });
                    pane_div = pane_div.child(
                        div()
                            .h(px(34.0))
                            .flex_row()
                            .bg(theme.header)
                            .border_widths(Edges::new(0.0, 0.0, 1.0, 0.0), theme.border)
                            .child(bar),
                    );
                }

                let body = if let Some(title) = tabs.get(*active_tab)
                    && let Ok(mut render) = self.render_content.try_borrow_mut()
                {
                    render(pane_id, *active_tab, title.as_str(), window, cx)
                } else {
                    div().size_full().into_any_element()
                };

                pane_div
                    .child(div().flex_1().flex_col().clip().child(body))
                    .into_any_element()
            }
        }
    }
}

struct DockBuildCtx<'a> {
    active_pane: DockPaneId,
    splitters: &'a HashMap<Vec<u8>, Entity<SplitterModel>>,
    tab_bars: &'a HashMap<DockPaneId, Entity<TabBarModel>>,
}

impl UiElement for Dock {
    type RequestLayoutState = DockLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        self.model.update(cx, |m, mcx| m.ensure_children(mcx));
        let snapshot = self.model.read(cx).map(|m| {
            (
                m.root.clone(),
                m.active_pane,
                m.splitters.clone(),
                m.tab_bars.clone(),
            )
        });
        let mut inner = if let Some((root, active_pane, splitters, tab_bars)) = snapshot {
            let mut path = Vec::new();
            let build_ctx = DockBuildCtx {
                active_pane,
                splitters: &splitters,
                tab_bars: &tab_bars,
            };
            self.build_node(&root, &mut path, &build_ctx, window, cx)
        } else {
            div().size_full().into_any_element()
        };
        if let Some(key) = self.key.clone() {
            inner = div()
                .size_full()
                .key(key)
                .accessibility(meneau_core::Accessibility::new(
                    meneau_core::AccessibilityRole::Group,
                ))
                .child(inner)
                .into_any_element();
        }
        let el = inner.request_layout(window, cx);
        (el, DockLayoutState { inner })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        state: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        if let Some(ref action) = self.on_event {
            window.bind_model_event(&self.model, self.key.clone(), action.clone(), cx);
        }
        state.inner.prepaint(bounds, node, window, cx);
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        state: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        state.inner.paint(bounds, node, window, cx, scene);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_content_callback_uses_placeholder_then_recovers() {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(meneau_core::Size::new(160., 120.), 1.);
        let model =
            cx.new_entity(|cx| DockModel::new(DockNode::pane(DockPaneId::new(1), ["A"]), cx));
        let calls = Rc::new(std::cell::Cell::new(0));
        let count = calls.clone();
        let mut dock = dock(model, move |_, _, _, _, _| {
            count.set(count.get() + 1);
            div().into_any_element()
        });
        let callback = dock.render_content.clone();
        let busy = callback.borrow_mut();
        let _ = dock.request_layout(&mut window, &mut cx);
        assert_eq!(calls.get(), 0);
        drop(busy);
        let _ = dock.request_layout(&mut window, &mut cx);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn secondary_and_middle_clicks_do_not_switch_active_pane() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};
        use meneau_core::{
            ClickCount, InputEvent, Point, PointerContact, PointerEvent, PointerId, Size,
        };

        struct DockHost {
            model: Entity<DockModel>,
        }
        impl View for DockHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                div()
                    .size_full()
                    .child(dock(self.model.clone(), |_, _, _, _, _| {
                        div().size_full().into_any_element()
                    }))
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let left = DockPaneId::new(1);
        let right = DockPaneId::new(2);
        let model = cx.new_entity(|cx| {
            DockModel::new(
                DockNode::split(
                    SplitDirection::Horizontal,
                    0.5,
                    DockNode::pane(left, ["A"]),
                    DockNode::pane(right, ["B"]),
                ),
                cx,
            )
        });
        let host = cx.new_entity(|_| DockHost {
            model: model.clone(),
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(400.0, 200.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert_eq!(model.read(&cx).map(DockModel::active_pane), Some(left));

        let right_pt = Point::new(320.0, 120.0);
        for btn in [PointerButton::Right, PointerButton::Middle] {
            window.dispatch_input(
                InputEvent::Pointer(PointerEvent::Pressed {
                    pointer_id: PointerId::MOUSE,
                    position: right_pt,
                    button: btn,
                    click_count: ClickCount::SINGLE,
                    contact: PointerContact::NONE,
                }),
                &mut cx,
            );
            window.dispatch_input(
                InputEvent::Pointer(PointerEvent::Released {
                    pointer_id: PointerId::MOUSE,
                    position: right_pt,
                    button: btn,
                    click_count: ClickCount::SINGLE,
                    contact: PointerContact::NONE,
                }),
                &mut cx,
            );
            assert_eq!(
                model.read(&cx).map(DockModel::active_pane),
                Some(left),
                "{btn:?} click must not switch active dock pane"
            );
        }

        // Primary (left) click switches active pane to `right`.
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: right_pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: right_pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        assert_eq!(model.read(&cx).map(DockModel::active_pane), Some(right));
    }

    #[test]
    fn max_pane_id_refuses_colliding_split_gracefully() {
        let mut cx = AppContext::new();
        let max_id = DockPaneId::new(u64::MAX);
        let max_model = cx.new_entity(|cx| DockModel::new(DockNode::pane(max_id, ["Root"]), cx));
        let split_res = max_model
            .update(&mut cx, |m, cx| {
                m.split_pane(max_id, SplitDirection::Horizontal, 0.5, ["Other"], cx)
            })
            .flatten();
        assert_eq!(
            split_res, None,
            "splitting when pane IDs are exhausted at u64::MAX must refuse cleanly without collision"
        );
        assert_eq!(
            max_model.read(&cx).map(DockModel::active_pane),
            Some(max_id)
        );

        // Near-max root (u64::MAX - 1) allows one safe split to u64::MAX, then refuses the next.
        let near_max = DockPaneId::new(u64::MAX - 1);
        let near_model =
            cx.new_entity(|cx| DockModel::new(DockNode::pane(near_max, ["First"]), cx));
        let first_split = near_model
            .update(&mut cx, |m, cx| {
                m.split_pane(near_max, SplitDirection::Horizontal, 0.5, ["Second"], cx)
            })
            .flatten();
        assert_eq!(first_split, Some(max_id));
        let second_split = near_model
            .update(&mut cx, |m, cx| {
                m.split_pane(max_id, SplitDirection::Vertical, 0.5, ["Third"], cx)
            })
            .flatten();
        assert_eq!(second_split, None);
    }

    #[test]
    fn closing_preceding_tab_keeps_active_tab_selected() {
        let mut cx = AppContext::new();
        let pane = DockPaneId::new(1);
        let model = cx.new_entity(|cx| DockModel::new(DockNode::pane(pane, ["A", "B", "C"]), cx));
        model.update(&mut cx, |m, cx| {
            m.ensure_children(cx);
            assert!(m.select_tab(pane, 1, cx));
        });
        assert_eq!(
            model.read(&cx).and_then(|m| m.active_tab_title(pane)),
            Some("B")
        );

        // Closing preceding tab "A" (index 0) must decrement active index to 0 so "B" stays active.
        model.update(&mut cx, |m, cx| {
            assert!(m.close_tab(pane, 0, cx));
        });
        assert_eq!(
            model.read(&cx).and_then(|m| m.active_tab_title(pane)),
            Some("B")
        );
        let bar_active = model
            .read(&cx)
            .and_then(|m| m.tab_bars.get(&pane))
            .and_then(|bar| bar.read(&cx))
            .map(TabBarModel::active_index);
        assert_eq!(bar_active, Some(0));
    }
}
