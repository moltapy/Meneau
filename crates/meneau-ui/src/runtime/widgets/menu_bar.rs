//! Interactive, theme-aware horizontal [`MenuBar`] built on [`UiElement`],
//! [`Entity<MenuBarModel>`], [`Menu`], and deferred [`popover`] overlays.
//!
//! Features:
//! - Top-level menu titles with `MenuBar` and `MenuItem` accessibility roles
//! - Deferred dropdown [`Menu`] overlays that escape ancestor clipping and
//!   clamp inside the viewport via [`Popover`](super::popover::Popover)
//! - Hover-to-switch between top-level menus while any dropdown is open
//! - Full keyboard navigation (`ArrowLeft`/`ArrowRight` between menus,
//!   `ArrowDown`/`ArrowUp`/`Home`/`End`/`Enter`/`Space` inside the open menu,
//!   `Escape` to close and restore focus)

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use meneau_core::{
    Accessibility, AccessibilityRole, Color, CursorIcon, Edges, Element, InputKey, LayoutNode,
    PointerButton, PopupAlign, PopupPlacement, PopupSide, Rect, Scene, px,
};

use super::menu::{Menu, MenuEvent, MenuItemSpec, MenuLayoutState, MenuModel, MenuPrepaintState};
use super::popover::popover;
use crate::runtime::element::{
    AnyElement, FocusId, InteractKey, IntoUiElement, KeyDownEvent, MouseDownEvent, UiElement,
    WindowContext, div, text,
};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, SharedString, Subscription,
};
use crate::runtime::transaction::UiAction;

/// One top-level menu entry in a [`MenuBarModel`].
#[must_use]
pub struct MenuBarItem {
    id: SharedString,
    label: SharedString,
    items: Vec<MenuItemSpec>,
    disabled: bool,
}

impl MenuBarItem {
    /// Creates a top-level menu entry with stable `id`, display `label`, and dropdown `items`.
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        items: Vec<MenuItemSpec>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            items,
            disabled: false,
        }
    }

    /// Disables pointer and keyboard opening for this top-level menu.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Returns the stable identifier of this top-level menu.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// Returns the display title of this top-level menu.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// Returns whether this top-level menu is disabled.
    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }
}

/// Typed events emitted by [`MenuBarModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuBarEvent {
    /// The top-level menu at the given zero-based index was opened.
    Opened(usize),
    /// The currently open dropdown menu was closed.
    Closed,
    /// An action item inside a dropdown menu was activated.
    Selected {
        /// Zero-based index of the parent top-level menu.
        menu: usize,
        /// Stable identifier of the activated menu item.
        item: SharedString,
    },
}

struct MenuSlot {
    first_enabled: Option<usize>,
    enabled_item_ids: HashSet<SharedString>,
    menu_model: Entity<MenuModel>,
    menu_widget: Rc<RefCell<Menu>>,
}

/// Stateful model for a [`MenuBar`], owned by an [`Entity<MenuBarModel>`].
pub struct MenuBarModel {
    menus: Vec<MenuBarItem>,
    slots: Vec<MenuSlot>,
    _subscriptions: Vec<Subscription>,
    open_menu: Option<usize>,
    highlighted_item: Option<usize>,
    focus: FocusId,
}

impl EventEmitter<MenuBarEvent> for MenuBarModel {}

impl MenuBarModel {
    /// Creates a new menu bar model from top-level `menus`.
    pub fn new(menus: Vec<MenuBarItem>, cx: &mut EntityContext<'_, Self>) -> Self {
        let mut stored_menus = Vec::with_capacity(menus.len());
        let mut slots = Vec::with_capacity(menus.len());
        let mut subscriptions = Vec::with_capacity(menus.len() * 2);
        let focus = FocusId::new();

        for (menu_idx, mut item) in menus.into_iter().enumerate() {
            let specs = std::mem::take(&mut item.items);
            let first_enabled = specs.iter().position(MenuItemSpec::is_enabled);
            let enabled_item_ids: HashSet<SharedString> = specs
                .iter()
                .enumerate()
                .filter_map(|(idx, spec)| spec.enabled_action_id(idx))
                .collect();
            let menu_model = cx.new_entity(MenuModel::new);

            if let Some(sub) =
                cx.subscribe(
                    &menu_model,
                    move |bar, _menu, ev: &MenuEvent, cx| match ev {
                        MenuEvent::Activated { index, id } => {
                            let item_id = id
                                .clone()
                                .unwrap_or_else(|| SharedString::from(index.to_string()));
                            bar.activate_item(menu_idx, item_id, cx);
                        }
                        MenuEvent::Closed => {
                            bar.close(cx);
                        }
                    },
                )
            {
                subscriptions.push(sub);
            }

            if let Some(obs) = cx.observe(&menu_model, move |bar, menu, cx| {
                if bar.open_menu == Some(menu_idx) {
                    let active = menu.read(cx.app()).and_then(MenuModel::active_index);
                    if bar.highlighted_item != active {
                        bar.highlighted_item = active;
                        cx.notify();
                    }
                }
            }) {
                subscriptions.push(obs);
            }

            let menu_widget = Rc::new(RefCell::new(
                Menu::new(menu_model.clone())
                    .items(specs)
                    .z_index(90)
                    .on_close(move |window, _cx| {
                        window.focus(focus);
                    }),
            ));

            stored_menus.push(item);
            slots.push(MenuSlot {
                first_enabled,
                enabled_item_ids,
                menu_model,
                menu_widget,
            });
        }

        Self {
            menus: stored_menus,
            slots,
            _subscriptions: subscriptions,
            open_menu: None,
            highlighted_item: None,
            focus,
        }
    }

    /// Returns the stable [`FocusId`] of the menu bar.
    pub const fn focus_id(&self) -> FocusId {
        self.focus
    }

    /// Returns metadata for all top-level menu entries.
    pub fn menus(&self) -> &[MenuBarItem] {
        &self.menus
    }

    /// Returns the index of the currently open top-level menu, if any.
    pub const fn open_menu(&self) -> Option<usize> {
        self.open_menu
    }

    /// Returns the highlighted item index inside the currently open menu, if any.
    pub const fn highlighted_item(&self) -> Option<usize> {
        self.highlighted_item
    }

    /// Returns the [`FocusId`] of the currently open dropdown menu, if any.
    pub fn open_menu_focus_id(&self, cx: &AppContext) -> Option<FocusId> {
        let idx = self.open_menu?;
        self.slots
            .get(idx)?
            .menu_model
            .read(cx)
            .map(MenuModel::focus_id)
    }

    fn can_open(&self, index: usize) -> bool {
        self.menus.get(index).is_some_and(|m| !m.disabled)
            && self
                .slots
                .get(index)
                .and_then(|s| s.first_enabled)
                .is_some()
    }

    /// Opens the top-level menu at `index`, emitting [`MenuBarEvent::Opened`].
    ///
    /// Returns `false` if `index` is out of range, disabled, has no enabled
    /// non-separator items, or is already open.
    pub fn open(&mut self, index: usize, cx: &mut EntityContext<'_, Self>) -> bool {
        let Some(menu) = self.menus.get(index) else {
            return false;
        };
        let Some(slot) = self.slots.get(index) else {
            return false;
        };
        let Some(first_enabled) = slot.first_enabled else {
            return false;
        };
        if menu.disabled || self.open_menu == Some(index) {
            return false;
        }
        self.open_menu = Some(index);
        self.highlighted_item = Some(first_enabled);
        slot.menu_model
            .update(cx.app(), |m, mcx| m.set_active(Some(first_enabled), mcx));
        cx.emit(MenuBarEvent::Opened(index));
        cx.notify();
        true
    }

    /// Closes any open top-level menu, emitting [`MenuBarEvent::Closed`].
    ///
    /// Returns `false` if no menu was open.
    pub fn close(&mut self, cx: &mut EntityContext<'_, Self>) -> bool {
        if self.open_menu.is_none() {
            return false;
        }
        self.open_menu = None;
        self.highlighted_item = None;
        cx.emit(MenuBarEvent::Closed);
        cx.notify();
        true
    }

    /// Opens the next enabled top-level menu (wrapping around).
    pub fn next_menu(&mut self, cx: &mut EntityContext<'_, Self>) -> Option<usize> {
        let len = self.menus.len();
        if len == 0 {
            return None;
        }
        let mut idx = match self.open_menu.filter(|&i| i < len) {
            Some(cur) => {
                if cur == len - 1 {
                    0
                } else {
                    cur + 1
                }
            }
            None => 0,
        };
        for _ in 0..len {
            if self.can_open(idx) {
                self.open(idx, cx);
                return Some(idx);
            }
            idx = if idx == len - 1 { 0 } else { idx + 1 };
        }
        None
    }

    /// Opens the previous enabled top-level menu (wrapping around).
    pub fn prev_menu(&mut self, cx: &mut EntityContext<'_, Self>) -> Option<usize> {
        let len = self.menus.len();
        if len == 0 {
            return None;
        }
        let mut idx = match self.open_menu.filter(|&i| i < len) {
            Some(cur) => {
                if cur == 0 {
                    len - 1
                } else {
                    cur - 1
                }
            }
            None => len - 1,
        };
        for _ in 0..len {
            if self.can_open(idx) {
                self.open(idx, cx);
                return Some(idx);
            }
            idx = if idx == 0 { len - 1 } else { idx - 1 };
        }
        None
    }

    /// Activates `item_id` within top-level menu `menu`, closes the dropdown, and
    /// emits [`MenuBarEvent::Selected`].
    ///
    /// Ignores out-of-range or disabled menus, as well as unknown, disabled, or
    /// separator item identifiers.
    pub fn activate_item(
        &mut self,
        menu: usize,
        item_id: impl Into<SharedString>,
        cx: &mut EntityContext<'_, Self>,
    ) {
        let Some(menu_entry) = self.menus.get(menu) else {
            return;
        };
        if menu_entry.disabled {
            return;
        }
        let item_id = item_id.into();
        let Some(slot) = self.slots.get(menu) else {
            return;
        };
        if !slot.enabled_item_ids.contains(&item_id) {
            return;
        }
        self.open_menu = None;
        self.highlighted_item = None;
        cx.emit(MenuBarEvent::Selected {
            menu,
            item: item_id,
        });
        cx.notify();
    }
}

struct SharedMenu(Rc<RefCell<Menu>>);

struct SharedMenuLayoutState {
    inner: Option<MenuLayoutState>,
}

struct SharedMenuPrepaintState {
    inner: Option<MenuPrepaintState>,
}

impl UiElement for SharedMenu {
    type RequestLayoutState = SharedMenuLayoutState;
    type PrepaintState = SharedMenuPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        if let Ok(mut menu) = self.0.try_borrow_mut() {
            let (el, state) = menu.request_layout(window, cx);
            (el, SharedMenuLayoutState { inner: Some(state) })
        } else {
            let mut fallback = div().into_any_element();
            let el = fallback.request_layout(window, cx);
            (el, SharedMenuLayoutState { inner: None })
        }
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        if let Some(inner) = layout.inner.as_mut()
            && let Ok(mut menu) = self.0.try_borrow_mut()
        {
            let pre = menu.prepaint(bounds, node, inner, window, cx);
            SharedMenuPrepaintState { inner: Some(pre) }
        } else {
            SharedMenuPrepaintState { inner: None }
        }
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if let (Some(inner), Some(pre)) = (layout.inner.as_mut(), prepaint.inner.as_mut())
            && let Ok(mut menu) = self.0.try_borrow_mut()
        {
            menu.paint(bounds, node, inner, pre, window, cx, scene);
        }
    }
}

/// Creates a theme-aware, keyboard-navigable [`MenuBar`] bound to `model`.
pub fn menu_bar(model: &Entity<MenuBarModel>) -> MenuBar {
    MenuBar::new(model.clone())
}

/// Interactive horizontal menu bar element (`UiElement`).
#[must_use]
pub struct MenuBar {
    key: Option<InteractKey>,
    label: Option<SharedString>,
    model: Entity<MenuBarModel>,
    z_index: i32,
}

impl MenuBar {
    /// Creates a new menu bar bound to `model`.
    pub fn new(model: Entity<MenuBarModel>) -> Self {
        Self {
            key: None,
            label: None,
            model,
            z_index: 90,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the accessible name of the menu bar.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets the deferred dropdown overlay `z_index` (defaults to `90`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Binds a view-scoped [`UiAction`] receiving [`MenuBarEvent`] emissions from the underlying [`MenuBarModel`].
    pub fn on_event(self, action: UiAction<MenuBarEvent>) -> BoundMenuBar {
        BoundMenuBar {
            inner: self,
            on_event: action,
        }
    }

    fn build_bar(&self, bar_bounds: &Rc<Cell<Rect>>, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        struct MenuEntryView {
            id: SharedString,
            label: SharedString,
            disabled: bool,
            has_enabled_items: bool,
            menu_widget: Rc<RefCell<Menu>>,
        }
        let Some((entries, open_menu, focus_id)) = self.model.read(cx).map(|m| {
            let entries: Vec<MenuEntryView> = m
                .menus
                .iter()
                .zip(m.slots.iter())
                .map(|(item, slot)| MenuEntryView {
                    id: item.id.clone(),
                    label: item.label.clone(),
                    disabled: item.disabled,
                    has_enabled_items: slot.first_enabled.is_some(),
                    menu_widget: Rc::clone(&slot.menu_widget),
                })
                .collect();
            (entries, m.open_menu, m.focus)
        }) else {
            return div().into_any_element();
        };

        let mut items: Vec<AnyElement> = Vec::with_capacity(entries.len());
        for (
            idx,
            MenuEntryView {
                id,
                label,
                disabled,
                has_enabled_items,
                menu_widget,
            },
        ) in entries.into_iter().enumerate()
        {
            let is_open = !disabled && has_enabled_items && open_menu == Some(idx);

            let mut trigger = div()
                .interact_key(id.as_str())
                .accessibility(
                    Accessibility::new(AccessibilityRole::MenuItem)
                        .label(label.as_str())
                        .disabled(disabled)
                        .expanded(is_open),
                )
                .flex_row()
                .items_center()
                .px(10.0)
                .py(4.0)
                .rounded(4.0)
                .bg(if is_open {
                    theme.selected
                } else {
                    Color::TRANSPARENT
                })
                .child(text(label).size(13.0).color(if disabled {
                    theme.muted.with_alpha(120)
                } else if is_open {
                    theme.on_selected
                } else {
                    theme.text
                }));

            if disabled {
                trigger = trigger.cursor(CursorIcon::NotAllowed);
            } else {
                if !is_open {
                    trigger = trigger.hover_bg(theme.hover);
                }
                let click_model = self.model.clone();
                let hover_model = self.model.clone();
                trigger = trigger
                    .cursor(CursorIcon::Pointer)
                    .on_raw_mouse_down(|ev: &MouseDownEvent, control, _window, _cx| {
                        if ev.button == PointerButton::Left {
                            control.stop_propagation();
                        }
                    })
                    .on_raw_mouse_move(move |_ev, _control, window, cx| {
                        let current_open = hover_model.read(cx).and_then(MenuBarModel::open_menu);
                        if let Some(open_idx) = current_open
                            && open_idx != idx
                        {
                            let switched = hover_model
                                .update(cx, |m, cx| m.open(idx, cx))
                                .unwrap_or(false);
                            if switched
                                && let Some(fid) =
                                    hover_model.read(cx).and_then(|m| m.open_menu_focus_id(cx))
                            {
                                window.focus(fid);
                            }
                        }
                    })
                    .on_raw_click(move |ev, control, window, cx| {
                        if ev.button != PointerButton::Left {
                            return;
                        }
                        let already_open =
                            click_model.read(cx).and_then(MenuBarModel::open_menu) == Some(idx);
                        if already_open {
                            click_model.update(cx, |m, cx| {
                                m.close(cx);
                            });
                            window.focus(focus_id);
                        } else {
                            let opened = click_model
                                .update(cx, |m, cx| m.open(idx, cx))
                                .unwrap_or(false);
                            if opened
                                && let Some(fid) =
                                    click_model.read(cx).and_then(|m| m.open_menu_focus_id(cx))
                            {
                                window.focus(fid);
                            }
                        }
                        control.stop_propagation();
                    });
            }

            let nav_model = self.model.clone();
            let dropdown = div()
                .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| match ev.key {
                    InputKey::ArrowRight => {
                        nav_model.update(cx, |m, cx| {
                            m.next_menu(cx);
                        });
                        if let Some(fid) = nav_model.read(cx).and_then(|m| m.open_menu_focus_id(cx))
                        {
                            window.focus(fid);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::ArrowLeft => {
                        nav_model.update(cx, |m, cx| {
                            m.prev_menu(cx);
                        });
                        if let Some(fid) = nav_model.read(cx).and_then(|m| m.open_menu_focus_id(cx))
                        {
                            window.focus(fid);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::Escape => {
                        nav_model.update(cx, |m, cx| {
                            m.close(cx);
                        });
                        window.focus(focus_id);
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    _ => {}
                })
                .child(SharedMenu(menu_widget));

            let close_model = self.model.clone();
            let item_el = popover(is_open, trigger, dropdown)
                .bare(true)
                .exclude_backdrop_rect(Rc::clone(bar_bounds))
                .placement(
                    PopupPlacement::new(PopupSide::Bottom, PopupAlign::Start)
                        .with_offset(2.0)
                        .with_margin(6.0),
                )
                .z_index(self.z_index)
                .on_close(move |window, cx| {
                    close_model.update(cx, |m, cx| {
                        m.close(cx);
                    });
                    window.focus(focus_id);
                })
                .into_any_element();

            items.push(item_el);
        }

        let key_model = self.model.clone();
        let bar_click_model = self.model.clone();
        let mut semantic = Accessibility::new(AccessibilityRole::MenuBar);
        if let Some(ref label) = self.label {
            semantic = semantic.label(label.as_str());
        }

        let bar_h = (30.0 * cx.text_scale().clamp(1.0, 1.4)).round();
        let mut bar = div()
            .flex_row()
            .items_center()
            .gap(2.0)
            .px(6.0)
            .h(px(bar_h))
            .w_full()
            .bg(theme.header)
            .border_widths(Edges::new(0.0, 0.0, 1.0, 0.0), theme.border)
            .track_focus(focus_id)
            .key_context("MenuBar")
            .accessibility(semantic)
            .on_raw_mouse_down(move |ev: &MouseDownEvent, control, window, cx| {
                if ev.button != PointerButton::Left {
                    return;
                }
                let closed = bar_click_model
                    .update(cx, |m, cx| m.close(cx))
                    .unwrap_or(false);
                if closed {
                    window.focus(focus_id);
                    control.stop_propagation();
                }
            })
            .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| match ev.key {
                InputKey::ArrowRight => {
                    key_model.update(cx, |m, cx| {
                        m.next_menu(cx);
                    });
                    if let Some(fid) = key_model.read(cx).and_then(|m| m.open_menu_focus_id(cx)) {
                        window.focus(fid);
                    }
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::ArrowLeft => {
                    key_model.update(cx, |m, cx| {
                        m.prev_menu(cx);
                    });
                    if let Some(fid) = key_model.read(cx).and_then(|m| m.open_menu_focus_id(cx)) {
                        window.focus(fid);
                    }
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::ArrowDown | InputKey::Enter | InputKey::Space => {
                    let open_idx = key_model.read(cx).and_then(MenuBarModel::open_menu);
                    if open_idx.is_none() {
                        key_model.update(cx, |m, cx| {
                            m.next_menu(cx);
                        });
                    }
                    if let Some(fid) = key_model.read(cx).and_then(|m| m.open_menu_focus_id(cx)) {
                        window.focus(fid);
                    }
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::Escape => {
                    key_model.update(cx, |m, cx| {
                        m.close(cx);
                    });
                    control.stop_propagation();
                    control.prevent_default();
                }
                _ => {}
            })
            .children(items);

        if let Some(key) = self.key.clone() {
            bar = bar.key(key);
        }

        bar.into_any_element()
    }
}

/// Layout state carried by [`MenuBar`].
pub struct MenuBarLayoutState {
    bar_bounds: Rc<Cell<Rect>>,
    inner: AnyElement,
}

impl UiElement for MenuBar {
    type RequestLayoutState = MenuBarLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let bar_bounds = Rc::new(Cell::new(Rect::ZERO));
        let mut inner = self.build_bar(&bar_bounds, cx);
        let el = inner.request_layout(window, cx);
        (el, MenuBarLayoutState { bar_bounds, inner })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        layout.bar_bounds.set(bounds);
        layout.inner.prepaint(bounds, node, window, cx);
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
        layout.inner.paint(bounds, node, window, cx, scene);
    }
}

/// Action-bound [`MenuBar`] element returned by [`MenuBar::on_event`].
#[must_use]
pub struct BoundMenuBar {
    inner: MenuBar,
    on_event: UiAction<MenuBarEvent>,
}

impl BoundMenuBar {
    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.inner = self.inner.key(key);
        self
    }

    /// Sets the accessible name of the menu bar.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.inner = self.inner.label(label);
        self
    }

    /// Sets the deferred dropdown overlay `z_index` (defaults to `90`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.inner = self.inner.z_index(z);
        self
    }

    /// Replaces the view-scoped [`UiAction`] receiving [`MenuBarEvent`] emissions.
    pub fn on_event(mut self, action: UiAction<MenuBarEvent>) -> Self {
        self.on_event = action;
        self
    }
}

impl UiElement for BoundMenuBar {
    type RequestLayoutState = MenuBarLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        self.inner.request_layout(window, cx)
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        window.bind_model_event(
            &self.inner.model,
            self.inner.key.clone(),
            self.on_event.clone(),
            cx,
        );
        self.inner.prepaint(bounds, node, layout, window, cx);
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        self.inner
            .paint(bounds, node, layout, prepaint, window, cx, scene);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau_core::Size;

    fn sample_bar(cx: &mut AppContext) -> Entity<MenuBarModel> {
        let file = MenuBarItem::new(
            "file",
            "File",
            vec![
                MenuItemSpec::item("New").id("file.new").shortcut("Ctrl+N"),
                MenuItemSpec::separator(),
                MenuItemSpec::item("Quit")
                    .id("file.quit")
                    .shortcut("Ctrl+Q"),
            ],
        );
        let disabled =
            MenuBarItem::new("tools", "Tools", vec![MenuItemSpec::item("Lint")]).disabled(true);
        let edit = MenuBarItem::new(
            "edit",
            "Edit",
            vec![MenuItemSpec::item("Undo").id("edit.undo")],
        );
        cx.new_entity(|cx| MenuBarModel::new(vec![file, disabled, edit], cx))
    }

    #[test]
    fn opens_cycles_skipping_disabled_and_closes() {
        let mut cx = AppContext::new();
        let model = sample_bar(&mut cx);
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), None);

        // Opening disabled menu is ignored.
        let opened_disabled = model
            .update(&mut cx, |m, cx| m.open(1, cx))
            .unwrap_or(false);
        assert!(!opened_disabled);

        // Next opens first enabled, then skips disabled to Edit, then wraps to File.
        model.update(&mut cx, |m, cx| m.next_menu(cx));
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), Some(0));
        model.update(&mut cx, |m, cx| m.next_menu(cx));
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), Some(2));
        model.update(&mut cx, |m, cx| m.prev_menu(cx));
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), Some(0));

        // Activating an item closes the open menu.
        model.update(&mut cx, |m, cx| m.activate_item(0, "file.new", cx));
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), None);
    }

    #[test]
    fn menu_bar_lays_out_across_multiple_frames_without_losing_items() {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(640.0, 320.0), 1.0);
        let model = sample_bar(&mut cx);
        model.update(&mut cx, |m, cx| m.open(0, cx));

        for _ in 0..2 {
            let mut bar = menu_bar(&model).key("main_menu").label("Main menu");
            let (el, _state) = bar.request_layout(&mut window, &mut cx);
            assert_eq!(el.children.len(), 3);
        }
    }

    #[test]
    fn menu_bar_rejects_empty_menus_skips_leading_disabled_and_syncs_escape_and_hover() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};
        use meneau_core::{ClickCount, InputEvent, KeyState, Modifiers, Point, PointerEvent};

        struct BarHost {
            model: Entity<MenuBarModel>,
        }
        impl View for BarHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                div()
                    .size_full()
                    .flex_col()
                    .child(menu_bar(&self.model).key("top-bar").label("Main"))
                    .child(div().flex_1().w_full())
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let empty = MenuBarItem::new("empty", "Empty", vec![]);
        let sep_only = MenuBarItem::new(
            "sep_only",
            "SepOnly",
            vec![
                MenuItemSpec::separator(),
                MenuItemSpec::item("Off").disabled(true),
            ],
        );
        let file = MenuBarItem::new(
            "file",
            "File",
            vec![
                MenuItemSpec::separator(),
                MenuItemSpec::item("Disabled").disabled(true),
                MenuItemSpec::item("New").id("file.new"),
                MenuItemSpec::item("Open").id("file.open"),
            ],
        );
        let edit = MenuBarItem::new(
            "edit",
            "Edit",
            vec![MenuItemSpec::item("Undo").id("edit.undo")],
        );
        let model = cx.new_entity(|cx| MenuBarModel::new(vec![empty, sep_only, file, edit], cx));
        let bar_focus = model.read(&cx).expect("model").focus_id();

        // Empty menus and separator/disabled-only menus cannot open.
        assert!(!model.update(&mut cx, |m, cx| m.open(0, cx)).unwrap_or(true));
        assert!(!model.update(&mut cx, |m, cx| m.open(1, cx)).unwrap_or(true));
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), None);

        let host = cx.new_entity(|_| BarHost {
            model: model.clone(),
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(640.0, 320.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let find_trigger = |window: &WindowContext, label: &str| {
            let node = window
                .accessibility()
                .expect("a11y")
                .root
                .iter()
                .find(|n| {
                    n.role == AccessibilityRole::MenuItem && n.label.as_deref() == Some(label)
                })
                .expect("trigger");
            Point::new(
                node.rect.x + node.rect.width * 0.5,
                node.rect.y + node.rect.height * 0.5,
            )
        };

        let file_pt = find_trigger(&window, "File");
        let edit_pt = find_trigger(&window, "Edit");

        // Left-click "File" opens it and highlights index 2 ("New", skipping separator & disabled).
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: Default::default(),
                position: file_pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: Default::default(),
                position: file_pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), Some(2));
        assert_eq!(
            model.read(&cx).and_then(MenuBarModel::highlighted_item),
            Some(2)
        );
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        // ArrowDown inside open menu advances MenuModel AND stays synced to MenuBarModel::highlighted_item.
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::ArrowDown,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(
            model.read(&cx).and_then(MenuBarModel::highlighted_item),
            Some(3)
        );

        // Hovering "Edit" while "File" is open switches cleanly to "Edit" despite the outside-click catcher.
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Moved {
                pointer_id: Default::default(),
                position: edit_pt,
                contact: Default::default(),
            }),
            &mut cx,
        );
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), Some(3));
        assert_eq!(
            model.read(&cx).and_then(MenuBarModel::highlighted_item),
            Some(0)
        );
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        // Pressing Escape closes the open menu and explicitly restores focus to the MenuBar.
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Escape,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), None);
        assert_eq!(window.focused(), Some(bar_focus));
    }

    #[test]
    fn activate_item_validates_enabled_menu_and_enabled_non_separator_item() {
        let mut cx = AppContext::new();
        let file = MenuBarItem::new(
            "file",
            "File",
            vec![
                MenuItemSpec::item("New").id("file.new"),
                MenuItemSpec::separator(),
                MenuItemSpec::item("Disabled")
                    .id("file.disabled")
                    .disabled(true),
                MenuItemSpec::item("AutoId"),
            ],
        );
        let disabled_menu = MenuBarItem::new(
            "tools",
            "Tools",
            vec![MenuItemSpec::item("Lint").id("tools.lint")],
        )
        .disabled(true);
        let model = cx.new_entity(|cx| MenuBarModel::new(vec![file, disabled_menu], cx));

        let events = Rc::new(RefCell::new(Vec::<MenuBarEvent>::new()));
        let log = Rc::clone(&events);
        let _sub = cx.subscribe(&model, move |ev: &MenuBarEvent, _cx| {
            log.borrow_mut().push(ev.clone());
        });

        model.update(&mut cx, |m, cx| {
            assert!(m.open(0, cx));
            // Out-of-range menu, disabled menu, unknown item, separator index, and disabled item
            // must all be rejected without closing the open menu or emitting Selected.
            m.activate_item(99, "file.new", cx);
            m.activate_item(1, "tools.lint", cx);
            m.activate_item(0, "file.unknown", cx);
            m.activate_item(0, "1", cx);
            m.activate_item(0, "file.disabled", cx);
        });
        cx.flush_effects();
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), Some(0));
        assert_eq!(*events.borrow(), vec![MenuBarEvent::Opened(0)]);

        // Valid explicit ID succeeds and closes the open menu.
        model.update(&mut cx, |m, cx| m.activate_item(0, "file.new", cx));
        cx.flush_effects();
        assert_eq!(model.read(&cx).and_then(MenuBarModel::open_menu), None);
        assert_eq!(
            *events.borrow(),
            vec![
                MenuBarEvent::Opened(0),
                MenuBarEvent::Selected {
                    menu: 0,
                    item: SharedString::from("file.new"),
                },
            ]
        );

        // Valid implicit index ID ("3" for "AutoId") also succeeds.
        model.update(&mut cx, |m, cx| m.activate_item(0, "3", cx));
        cx.flush_effects();
        assert_eq!(
            events.borrow().last(),
            Some(&MenuBarEvent::Selected {
                menu: 0,
                item: SharedString::from("3"),
            })
        );
    }
}
