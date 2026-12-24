//! Out-of-the-box interactive [`TabBar`] built on [`UiElement`],
//! [`Entity<TabBarModel>`], [`Signal<usize>`], and `SceneCommand::Text`.
//!
//! Features:
//! - Active tab indicator bar + theme-driven hover/selected/disabled styles
//! - Optional closable tabs (`×` button + `Ctrl+W` shortcut)
//! - Full keyboard navigation (`ArrowLeft`/`ArrowRight` wrapping & skipping
//!   disabled tabs, `Home`/`End`)
//! - Fine-grained [`TabBarModel::active_signal`] + typed [`TabBarEvent`]

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    Color, Corners, CursorIcon, Edges, Element, InputKey, LayoutNode, Pixels, PointerButton, Rect,
    Scene, px,
};

use crate::runtime::element::{
    AnyElement, FocusId, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div, text,
};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, ReadSignal, SharedString, Signal,
};
use crate::runtime::transaction::UiAction;

type TabCallback = Rc<RefCell<dyn FnMut(usize, &mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum TabHandler {
    Legacy(TabCallback),
    Action(UiAction<usize>),
}

impl TabHandler {
    fn invoke(
        &self,
        index: usize,
        control: Option<&mut crate::runtime::element::EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(index, window, cx);
                }
            }
            Self::Action(action) => {
                action.dispatch_widget(&index, false, control, window, cx);
            }
        }
    }
}

/// Typed events emitted by [`TabBarModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TabBarEvent {
    /// Emitted when the active tab changes.
    Selected {
        /// Zero-based index of the newly active tab.
        index: usize,
        /// Optional stable identifier attached to the tab.
        id: Option<SharedString>,
    },
    /// Emitted when the user requests closing a closable tab.
    Closed {
        /// Zero-based index of the tab being closed.
        index: usize,
        /// Optional stable identifier attached to the tab.
        id: Option<SharedString>,
    },
}

/// Stateful model for a [`TabBar`], owned by an [`Entity<TabBarModel>`].
pub struct TabBarModel {
    active_index: usize,
    active_signal: Signal<usize>,
    focus_id: FocusId,
}

impl EventEmitter<TabBarEvent> for TabBarModel {}

impl TabBarModel {
    /// Creates a new tab bar model with `initial_active` selected.
    pub fn new(initial_active: usize, cx: &mut EntityContext<'_, Self>) -> Self {
        Self {
            active_index: initial_active,
            active_signal: cx.signal(initial_active),
            focus_id: FocusId::new(),
        }
    }

    /// Returns the stable [`FocusId`] used for keyboard navigation.
    pub const fn focus_id(&self) -> FocusId {
        self.focus_id
    }

    /// Returns the currently selected tab index.
    pub const fn active_index(&self) -> usize {
        self.active_index
    }

    /// Returns a fine-grained reactive signal tracking the active tab index.
    pub fn active_signal(&self) -> ReadSignal<usize> {
        self.active_signal.read_only()
    }

    /// Selects tab `index`, emitting [`TabBarEvent::Selected`] if changed.
    pub fn select(
        &mut self,
        index: usize,
        id: Option<SharedString>,
        cx: &mut EntityContext<'_, Self>,
    ) -> bool {
        if self.active_index == index {
            return false;
        }
        self.active_index = index;
        self.active_signal.set(index, cx.app());
        cx.emit(TabBarEvent::Selected { index, id });
        cx.notify();
        true
    }

    /// Clamps the active index after tabs are removed.
    pub fn clamp_active(&mut self, len: usize, cx: &mut EntityContext<'_, Self>) {
        let clamped = if len == 0 {
            0
        } else {
            self.active_index.min(len - 1)
        };
        if clamped != self.active_index {
            self.active_index = clamped;
            self.active_signal.set(clamped, cx.app());
            cx.notify();
        }
    }

    fn move_next(
        &mut self,
        enabled: &[bool],
        ids: &[Option<SharedString>],
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<usize> {
        let len = enabled.len();
        if len == 0 || !enabled.iter().any(|&ok| ok) {
            return None;
        }
        let mut idx = if self.active_index < len - 1 {
            self.active_index + 1
        } else {
            0
        };
        for _ in 0..len {
            if enabled.get(idx).copied().unwrap_or(false) {
                let id = ids.get(idx).cloned().flatten();
                if self.select(idx, id, cx) {
                    return Some(idx);
                }
                return None;
            }
            idx = if idx == len - 1 { 0 } else { idx + 1 };
        }
        None
    }

    fn move_prev(
        &mut self,
        enabled: &[bool],
        ids: &[Option<SharedString>],
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<usize> {
        let len = enabled.len();
        if len == 0 || !enabled.iter().any(|&ok| ok) {
            return None;
        }
        let cur = self.active_index.min(len - 1);
        let mut idx = if cur == 0 { len - 1 } else { cur - 1 };
        for _ in 0..len {
            if enabled.get(idx).copied().unwrap_or(false) {
                let id = ids.get(idx).cloned().flatten();
                if self.select(idx, id, cx) {
                    return Some(idx);
                }
                return None;
            }
            idx = if idx == 0 { len - 1 } else { idx - 1 };
        }
        None
    }

    fn move_first(
        &mut self,
        enabled: &[bool],
        ids: &[Option<SharedString>],
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<usize> {
        let idx = enabled.iter().position(|&ok| ok)?;
        let id = ids.get(idx).cloned().flatten();
        if self.select(idx, id, cx) {
            Some(idx)
        } else {
            None
        }
    }

    fn move_last(
        &mut self,
        enabled: &[bool],
        ids: &[Option<SharedString>],
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<usize> {
        let idx = enabled.iter().rposition(|&ok| ok)?;
        let id = ids.get(idx).cloned().flatten();
        if self.select(idx, id, cx) {
            Some(idx)
        } else {
            None
        }
    }
}

/// Declarative specification for one tab inside a [`TabBar`].
#[must_use]
pub struct TabSpec {
    id: Option<SharedString>,
    label: SharedString,
    closable: bool,
    disabled: bool,
}

impl TabSpec {
    /// Creates a new tab entry with `label`.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            id: None,
            label: label.into(),
            closable: false,
            disabled: false,
        }
    }

    /// Assigns an optional stable identifier included in [`TabBarEvent`].
    pub fn id(mut self, id: impl Into<SharedString>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Shows a clickable close (`×`) button on this tab.
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    /// Disables selection and keyboard focus on this tab.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Creates a theme-aware, keyboard-navigable [`TabBar`] bound to `model`.
pub fn tab_bar(model: &Entity<TabBarModel>) -> TabBar {
    TabBar::new(model.clone())
}

/// Interactive horizontal tab strip (`UiElement`).
#[must_use]
pub struct TabBar {
    key: Option<crate::runtime::InteractKey>,
    model: Entity<TabBarModel>,
    tabs: Vec<TabSpec>,
    height: Pixels,
    bg: Option<Color>,
    on_select: Option<TabHandler>,
    on_close: Option<TabHandler>,
}

impl TabBar {
    /// Set a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates an empty tab bar bound to `model`.
    pub fn new(model: Entity<TabBarModel>) -> Self {
        Self {
            key: None,
            model,
            tabs: Vec::new(),
            height: px(36.0),
            bg: None,
            on_select: None,
            on_close: None,
        }
    }

    /// Appends one [`TabSpec`].
    pub fn tab(mut self, tab: TabSpec) -> Self {
        self.tabs.push(tab);
        self
    }

    /// Appends an iterator of [`TabSpec`] items.
    pub fn tabs(mut self, tabs: impl IntoIterator<Item = TabSpec>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    /// Sets the logical height of the tab bar (defaults to `36.0` px).
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.height = height.into();
        self
    }

    /// Overrides the bar strip background color (defaults to `theme.header`).
    pub fn bg(mut self, color: Color) -> Self {
        self.bg = Some(color);
        self
    }

    /// Registers an inline callback invoked whenever a tab is selected.
    pub fn on_select(
        mut self,
        handler: impl FnMut(usize, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_select = Some(TabHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked whenever a tab is selected.
    pub fn on_select_action(mut self, action: UiAction<usize>) -> Self {
        self.on_select = Some(TabHandler::Action(action));
        self
    }

    /// Registers an inline callback invoked whenever a closable tab's close action fires.
    pub fn on_close(
        mut self,
        handler: impl FnMut(usize, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_close = Some(TabHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked whenever a closable tab's close action fires.
    pub fn on_close_action(mut self, action: UiAction<usize>) -> Self {
        self.on_close = Some(TabHandler::Action(action));
        self
    }

    fn build_bar(&mut self, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let (focus_id, active_index) = self
            .model
            .read(cx)
            .map(|m| (m.focus_id, m.active_index))
            .unwrap_or_else(|| (FocusId::new(), 0));

        let enabled_mask: Vec<bool> = self.tabs.iter().map(|t| !t.disabled).collect();
        let closable_mask: Vec<bool> = self
            .tabs
            .iter()
            .map(|t| t.closable && !t.disabled)
            .collect();
        let ids: Vec<Option<SharedString>> = self.tabs.iter().map(|t| t.id.clone()).collect();

        let mut tab_elements: Vec<AnyElement> = Vec::with_capacity(self.tabs.len());
        for (index, tab) in self.tabs.iter().enumerate() {
            let is_active = index == active_index && !tab.disabled;
            let mut item = div()
                .interact_key(tab.id.as_ref().unwrap_or(&tab.label).as_str())
                .accessibility(
                    meneau_core::Accessibility::new(meneau_core::AccessibilityRole::Tab)
                        .label(tab.label.as_str())
                        .disabled(tab.disabled)
                        .selected(is_active),
                )
                .flex_row()
                .items_center()
                .gap(6.0)
                .px(12.0)
                .h_full()
                .rounded_corners(Corners::top(6.0))
                .bg(if is_active {
                    theme.background
                } else {
                    Color::TRANSPARENT
                })
                .border_widths(
                    if is_active {
                        Edges::new(2.0, 0.0, 0.0, 0.0)
                    } else {
                        Edges::ZERO
                    },
                    if is_active {
                        theme.accent
                    } else {
                        Color::TRANSPARENT
                    },
                );

            if tab.disabled {
                item = item.cursor(CursorIcon::NotAllowed);
            } else {
                item = item
                    .hover_bg(if is_active {
                        theme.background
                    } else {
                        theme.hover
                    })
                    .cursor(CursorIcon::Pointer);

                let click_model = self.model.clone();
                let click_id = tab.id.clone();
                let select_cb = self.on_select.clone();
                item = item.on_raw_click(move |ev, control, window, cx| {
                    if ev.button != PointerButton::Left {
                        return;
                    }
                    let mut changed = false;
                    click_model.update(cx, |m, cx| {
                        changed = m.select(index, click_id.clone(), cx);
                    });
                    if changed && let Some(cb) = select_cb.as_ref() {
                        cb.invoke(index, Some(control), window, cx);
                    }
                    control.stop_propagation();
                });
            }

            item = item.child(
                text(tab.label.clone())
                    .size(13.5)
                    .weight(if is_active { 650 } else { 500 })
                    .color(if tab.disabled {
                        theme.muted.with_alpha(120)
                    } else if is_active {
                        theme.text
                    } else {
                        theme.muted
                    }),
            );

            if tab.closable && !tab.disabled {
                let close_model = self.model.clone();
                let close_id = tab.id.clone();
                let close_cb = self.on_close.clone();
                let close_sz = (18.0 * cx.text_scale().clamp(1.0, 1.4)).round();
                item = item.child(
                    div()
                        .w(close_sz)
                        .h(close_sz)
                        .items_center()
                        .justify_center()
                        .rounded(4.0)
                        .bg(Color::TRANSPARENT)
                        .hover_bg(theme.hover)
                        .cursor(CursorIcon::Pointer)
                        .on_raw_click(move |ev, control, window, cx| {
                            if ev.button != PointerButton::Left {
                                return;
                            }
                            close_model.update(cx, |_m, cx| {
                                cx.emit(TabBarEvent::Closed {
                                    index,
                                    id: close_id.clone(),
                                });
                                cx.notify();
                            });
                            if let Some(cb) = close_cb.as_ref() {
                                cb.invoke(index, Some(control), window, cx);
                            }
                            control.stop_propagation();
                        })
                        .child(text("×").size(13.5).color(theme.muted)),
                );
            }

            tab_elements.push(item.into_any_element());
        }

        let key_model = self.model.clone();
        let select_cb_key = self.on_select.clone();
        let close_cb_key = self.on_close.clone();

        let min_bar_h = (13.5 * cx.text_scale() * 1.4 + 14.0).ceil();
        let bar_h = self.height.get().max(min_bar_h);
        let mut bar = div();
        if let Some(key) = self.key.clone() {
            bar = bar.key(key);
        }
        bar.flex_row()
            .items_end()
            .gap(2.0)
            .px(6.0)
            .h(px(bar_h))
            .w_full()
            .bg(self.bg.unwrap_or(theme.header))
            .border_widths(Edges::new(0.0, 0.0, 1.0, 0.0), theme.border)
            .track_focus(focus_id)
            .accessibility(meneau_core::Accessibility::new(
                meneau_core::AccessibilityRole::TabList,
            ))
            .key_context("TabBar")
            .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| {
                if control.is_default_prevented() {
                    return;
                }
                let primary = ev.modifiers.control || ev.modifiers.meta;
                match ev.key {
                    InputKey::ArrowRight => {
                        let mut next = None;
                        key_model.update(cx, |m, cx| {
                            next = m.move_next(&enabled_mask, &ids, cx);
                        });
                        if let (Some(idx), Some(cb)) = (next, select_cb_key.as_ref()) {
                            cb.invoke(idx, Some(control), window, cx);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::ArrowLeft => {
                        let mut prev = None;
                        key_model.update(cx, |m, cx| {
                            prev = m.move_prev(&enabled_mask, &ids, cx);
                        });
                        if let (Some(idx), Some(cb)) = (prev, select_cb_key.as_ref()) {
                            cb.invoke(idx, Some(control), window, cx);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::Home => {
                        let mut first = None;
                        key_model.update(cx, |m, cx| {
                            first = m.move_first(&enabled_mask, &ids, cx);
                        });
                        if let (Some(idx), Some(cb)) = (first, select_cb_key.as_ref()) {
                            cb.invoke(idx, Some(control), window, cx);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::End => {
                        let mut last = None;
                        key_model.update(cx, |m, cx| {
                            last = m.move_last(&enabled_mask, &ids, cx);
                        });
                        if let (Some(idx), Some(cb)) = (last, select_cb_key.as_ref()) {
                            cb.invoke(idx, Some(control), window, cx);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::Character(ch) if primary && ch.eq_ignore_ascii_case(&'w') => {
                        let active = key_model.read(cx).map(|m| m.active_index);
                        if let Some(idx) = active
                            && closable_mask.get(idx).copied().unwrap_or(false)
                        {
                            let id = ids.get(idx).cloned().flatten();
                            key_model.update(cx, |_m, cx| {
                                cx.emit(TabBarEvent::Closed { index: idx, id });
                                cx.notify();
                            });
                            if let Some(cb) = close_cb_key.as_ref() {
                                cb.invoke(idx, Some(control), window, cx);
                            }
                            control.stop_propagation();
                            control.prevent_default();
                        }
                    }
                    _ => {}
                }
            })
            .children(tab_elements)
            .into_any_element()
    }
}

/// Layout state carried by [`TabBar`].
pub struct TabBarLayoutState {
    bar: AnyElement,
}

impl UiElement for TabBar {
    type RequestLayoutState = TabBarLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut bar = self.build_bar(cx);
        let el = bar.request_layout(window, cx);
        (el, TabBarLayoutState { bar })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        layout.bar.prepaint(bounds, node, window, cx);
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        layout.bar.paint(bounds, node, window, cx, scene);
    }
}
