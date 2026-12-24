//! Out-of-the-box interactive [`Menu`] built on [`UiElement`],
//! [`Entity<MenuModel>`], `SceneCommand::Text`, and optional `place_popup`
//! viewport-clamped anchoring.
//!
//! Features:
//! - First-class text labels, optional checkmarks (`✓`), right-aligned shortcut
//!   hints, separators, and disabled items
//! - Built-in keyboard navigation (`ArrowDown`/`ArrowUp` wrapping & skipping
//!   disabled/separators, `Home`/`End`, `Enter`/`Space` activate, `Escape` close)
//! - Mouse hover syncs active index seamlessly with keyboard navigation
//! - Optional anchored popup positioning via [`meneau_core::place_popup`]

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    BoxShadow, Color, CursorIcon, Element, InputKey, Insets, LayoutNode, Pixels, Point,
    PointerButton, PopupPlacement, Rect, Scene, Size, place_popup, px,
};

use crate::runtime::element::{
    AnyElement, Div, FocusId, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div,
    offset_layout_node, text,
};
use crate::runtime::store::{AppContext, Entity, EntityContext, EventEmitter, SharedString};
use crate::runtime::transaction::UiAction;

type SelectCallback = Rc<RefCell<dyn FnMut(&mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum MenuActionHandler {
    Legacy(SelectCallback),
    Action(UiAction<()>),
}

impl MenuActionHandler {
    fn invoke(
        &self,
        control: Option<&mut crate::runtime::element::EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(window, cx);
                }
            }
            Self::Action(action) => {
                action.dispatch_widget(&(), false, control, window, cx);
            }
        }
    }
}

/// Typed events emitted by [`MenuModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuEvent {
    /// An enabled menu item was activated by click or `Enter`/`Space`.
    Activated {
        /// Zero-based index into the menu's item list (including separators).
        index: usize,
        /// Optional stable identifier attached to the item.
        id: Option<SharedString>,
    },
    /// The menu requested dismissal (for example via `Escape`).
    Closed,
}

/// Stateful focus & keyboard-navigation model for a [`Menu`].
pub struct MenuModel {
    focus_id: FocusId,
    active_index: Option<usize>,
}

impl EventEmitter<MenuEvent> for MenuModel {}

impl MenuModel {
    /// Creates a new menu model with its own [`FocusId`] and no active item.
    pub fn new(_cx: &mut EntityContext<'_, Self>) -> Self {
        Self {
            focus_id: FocusId::new(),
            active_index: None,
        }
    }

    /// Returns the stable [`FocusId`] used for keyboard navigation.
    pub const fn focus_id(&self) -> FocusId {
        self.focus_id
    }

    /// Returns the currently highlighted item index, if any.
    pub const fn active_index(&self) -> Option<usize> {
        self.active_index
    }

    /// Sets the highlighted item index directly.
    pub fn set_active(&mut self, index: Option<usize>, cx: &mut EntityContext<'_, Self>) {
        if self.active_index != index {
            self.active_index = index;
            cx.notify();
        }
    }

    /// Advances the active index to the next enabled item (wrapping).
    pub fn move_next(&mut self, enabled: &[bool], cx: &mut EntityContext<'_, Self>) {
        let len = enabled.len();
        if len == 0 || !enabled.iter().any(|&ok| ok) {
            return;
        }
        let mut idx = match self.active_index.filter(|&i| i < len) {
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
            if enabled.get(idx).copied().unwrap_or(false) {
                self.set_active(Some(idx), cx);
                return;
            }
            idx = if idx == len - 1 { 0 } else { idx + 1 };
        }
    }

    /// Moves the active index to the previous enabled item (wrapping).
    pub fn move_prev(&mut self, enabled: &[bool], cx: &mut EntityContext<'_, Self>) {
        let len = enabled.len();
        if len == 0 || !enabled.iter().any(|&ok| ok) {
            return;
        }
        let mut idx = match self.active_index.filter(|&i| i < len) {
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
            if enabled.get(idx).copied().unwrap_or(false) {
                self.set_active(Some(idx), cx);
                return;
            }
            idx = if idx == 0 { len - 1 } else { idx - 1 };
        }
    }

    /// Moves the active index to the first enabled item.
    pub fn move_first(&mut self, enabled: &[bool], cx: &mut EntityContext<'_, Self>) {
        if let Some(idx) = enabled.iter().position(|&ok| ok) {
            self.set_active(Some(idx), cx);
        }
    }

    /// Moves the active index to the last enabled item.
    pub fn move_last(&mut self, enabled: &[bool], cx: &mut EntityContext<'_, Self>) {
        if let Some(idx) = enabled.iter().rposition(|&ok| ok) {
            self.set_active(Some(idx), cx);
        }
    }
}

enum MenuItemKind {
    Action {
        id: Option<SharedString>,
        label: SharedString,
        shortcut: Option<SharedString>,
        checked: Option<bool>,
        disabled: bool,
        on_select: Option<MenuActionHandler>,
    },
    Separator,
}

/// Declarative entry inside a [`Menu`] (either an interactive action row or a separator).
#[must_use]
pub struct MenuItemSpec {
    kind: MenuItemKind,
}

impl MenuItemSpec {
    /// Creates an interactive menu item with `label`.
    pub fn item(label: impl Into<SharedString>) -> Self {
        Self {
            kind: MenuItemKind::Action {
                id: None,
                label: label.into(),
                shortcut: None,
                checked: None,
                disabled: false,
                on_select: None,
            },
        }
    }

    /// Creates a horizontal visual separator between menu groups.
    pub fn separator() -> Self {
        Self {
            kind: MenuItemKind::Separator,
        }
    }

    /// Assigns an optional stable identifier included in [`MenuEvent::Activated`].
    pub fn id(mut self, id: impl Into<SharedString>) -> Self {
        if let MenuItemKind::Action { id: slot, .. } = &mut self.kind {
            *slot = Some(id.into());
        }
        self
    }

    /// Displays a right-aligned keyboard shortcut hint (e.g. `"Ctrl+T"`).
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        if let MenuItemKind::Action { shortcut: slot, .. } = &mut self.kind {
            *slot = Some(shortcut.into());
        }
        self
    }

    /// Displays a checkmark indicator (`✓`) when `checked` is `true`, or reserves
    /// an aligned blank gutter when `false`.
    pub fn checked(mut self, checked: bool) -> Self {
        if let MenuItemKind::Action { checked: slot, .. } = &mut self.kind {
            *slot = Some(checked);
        }
        self
    }

    /// Disables pointer and keyboard activation for this item.
    pub fn disabled(mut self, disabled: bool) -> Self {
        if let MenuItemKind::Action { disabled: slot, .. } = &mut self.kind {
            *slot = disabled;
        }
        self
    }

    /// Registers an activation callback invoked on click or `Enter`/`Space`.
    ///
    /// Activation also dismisses the menu: the item emits
    /// [`MenuEvent::Closed`] and the menu's [`Menu::on_close`] callback runs,
    /// matching the close-on-select behaviour of
    /// [`Select`](crate::runtime::Select).
    pub fn on_select(
        mut self,
        handler: impl FnMut(&mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        if let MenuItemKind::Action {
            on_select: slot, ..
        } = &mut self.kind
        {
            *slot = Some(MenuActionHandler::Legacy(Rc::new(RefCell::new(handler))));
        }
        self
    }

    /// Registers a view-bound [`UiAction`] invoked on click or `Enter`/`Space`.
    ///
    /// Activation also dismisses the menu and invokes [`Menu::on_close`] /
    /// [`Menu::on_close_action`].
    pub fn on_select_action(mut self, action: UiAction<()>) -> Self {
        if let MenuItemKind::Action {
            on_select: slot, ..
        } = &mut self.kind
        {
            *slot = Some(MenuActionHandler::Action(action));
        }
        self
    }

    pub(crate) fn is_enabled(&self) -> bool {
        matches!(
            self.kind,
            MenuItemKind::Action {
                disabled: false,
                ..
            }
        )
    }

    pub(crate) fn enabled_action_id(&self, index: usize) -> Option<SharedString> {
        match &self.kind {
            MenuItemKind::Action {
                id,
                disabled: false,
                ..
            } => Some(
                id.clone()
                    .unwrap_or_else(|| SharedString::from(index.to_string())),
            ),
            _ => None,
        }
    }

    fn is_checkable(&self) -> bool {
        matches!(
            self.kind,
            MenuItemKind::Action {
                checked: Some(_),
                ..
            }
        )
    }
}

/// Creates a theme-aware, keyboard-navigable [`Menu`] bound to `model`.
pub fn menu(model: &Entity<MenuModel>) -> Menu {
    Menu::new(model.clone())
}

/// Interactive menu element (`UiElement`).
#[must_use]
pub struct Menu {
    key: Option<crate::runtime::InteractKey>,
    model: Entity<MenuModel>,
    items: Vec<MenuItemSpec>,
    width: Option<Pixels>,
    min_width: Pixels,
    radius: f32,
    z_index: i32,
    anchor: Option<(Rect, PopupPlacement)>,
    on_close: Option<MenuActionHandler>,
}

impl Menu {
    /// Set a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates an empty menu bound to `model`.
    pub fn new(model: Entity<MenuModel>) -> Self {
        Self {
            key: None,
            model,
            items: Vec::new(),
            width: None,
            min_width: px(200.0),
            radius: 8.0,
            z_index: 50,
            anchor: None,
            on_close: None,
        }
    }

    /// Appends a [`MenuItemSpec`].
    pub fn item(mut self, item: MenuItemSpec) -> Self {
        self.items.push(item);
        self
    }

    /// Appends multiple [`MenuItemSpec`] entries.
    pub fn items(mut self, items: impl IntoIterator<Item = MenuItemSpec>) -> Self {
        self.items.extend(items);
        self
    }

    /// Appends a horizontal separator.
    pub fn separator(mut self) -> Self {
        self.items.push(MenuItemSpec::separator());
        self
    }

    /// Sets an explicit logical width for the menu panel.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self
    }

    /// Sets minimum logical width (defaults to `200.0` px).
    pub fn min_w(mut self, width: impl Into<Pixels>) -> Self {
        self.min_width = width.into();
        self
    }

    /// Sets corner radius in logical pixels (defaults to `8.0`).
    pub fn rounded(mut self, radius: impl Into<Pixels>) -> Self {
        self.radius = radius.into().get().max(0.0);
        self
    }

    /// Sets stacking order (defaults to `50`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Anchors this menu as a floating popup relative to `anchor`, automatically
    /// flipping and clamping inside the window viewport via [`place_popup`].
    pub fn anchor(mut self, anchor: Rect, placement: PopupPlacement) -> Self {
        self.anchor = Some((anchor, placement));
        self
    }

    /// Registers the dismissal callback.
    ///
    /// It runs on `Escape` and on item activation. `Escape` is consumed even
    /// when this callback is absent, so it cannot bubble into a wrapping
    /// popover.
    pub fn on_close(
        mut self,
        handler: impl FnMut(&mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_close = Some(MenuActionHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked when the menu is dismissed.
    pub fn on_close_action(mut self, action: UiAction<()>) -> Self {
        self.on_close = Some(MenuActionHandler::Action(action));
        self
    }

    fn build_panel(&mut self, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let (focus_id, active_index) = self
            .model
            .read(cx)
            .map(|m| (m.focus_id, m.active_index))
            .unwrap_or_else(|| (FocusId::new(), None));
        let has_checks = self.items.iter().any(MenuItemSpec::is_checkable);
        let enabled_mask: Vec<bool> = self.items.iter().map(MenuItemSpec::is_enabled).collect();

        // Collect per-item activation info for Enter/Space keyboard dispatch.
        let mut item_actions: Vec<Option<(Option<SharedString>, Option<MenuActionHandler>)>> =
            Vec::with_capacity(self.items.len());
        let mut rows: Vec<AnyElement> = Vec::with_capacity(self.items.len());
        // Activation dismisses the menu, exactly like `Select` closes in
        // `on_select`, so both widgets agree on what a choice means.
        let row_close_cb = self.on_close.clone();

        for (index, item) in self.items.iter().enumerate() {
            match &item.kind {
                MenuItemKind::Separator => {
                    item_actions.push(None);
                    rows.push(div().h(1.0).w_full().bg(theme.border).into_any_element());
                }
                MenuItemKind::Action {
                    id,
                    label,
                    shortcut,
                    checked,
                    disabled,
                    on_select,
                } => {
                    let is_active = !*disabled && active_index == Some(index);
                    item_actions.push(if *disabled {
                        None
                    } else {
                        Some((id.clone(), on_select.clone()))
                    });

                    let mut semantic =
                        meneau_core::Accessibility::new(meneau_core::AccessibilityRole::MenuItem)
                            .label(label.as_str())
                            .disabled(*disabled)
                            .selected(is_active);
                    semantic.checked = *checked;
                    let mut row = div()
                        .interact_key(id.as_ref().unwrap_or(label).as_str())
                        .accessibility(semantic)
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(12.0)
                        .px(10.0)
                        .py(6.0)
                        .rounded(5.0)
                        .bg(if is_active {
                            theme.selected
                        } else {
                            Color::TRANSPARENT
                        });

                    if !*disabled {
                        row = row.hover_bg(theme.selected).cursor(CursorIcon::Pointer);

                        let hover_model = self.model.clone();
                        row = row.on_raw_mouse_move(move |_ev, _control, _window, cx| {
                            hover_model.update(cx, |m, cx| {
                                m.set_active(Some(index), cx);
                            });
                        });

                        let click_model = self.model.clone();
                        let click_id = id.clone();
                        let click_cb = on_select.clone();
                        let click_close_cb = row_close_cb.clone();
                        row = row.on_raw_click(move |ev, control, window, cx| {
                            if ev.button != PointerButton::Left {
                                return;
                            }
                            click_model.update(cx, |m, cx| {
                                m.active_index = Some(index);
                                cx.emit(MenuEvent::Activated {
                                    index,
                                    id: click_id.clone(),
                                });
                                cx.notify();
                            });
                            if let Some(cb) = click_cb.as_ref() {
                                cb.invoke(Some(control), window, cx);
                            }
                            click_model.update(cx, |_m, cx| {
                                cx.emit(MenuEvent::Closed);
                                cx.notify();
                            });
                            if let Some(cb) = click_close_cb.as_ref() {
                                cb.invoke(Some(control), window, cx);
                            }
                            control.stop_propagation();
                        });
                    }

                    let mut left = div().flex_row().items_center().gap(8.0);
                    if has_checks {
                        let mark = if *checked == Some(true) { "✓" } else { " " };
                        left = left.child(div().w(14.0).items_center().justify_center().child(
                            text(mark).size(12.0).bold().color(if *disabled {
                                theme.muted
                            } else {
                                theme.accent
                            }),
                        ));
                    }
                    left = left.child(text(label.clone()).size(13.0).color(if *disabled {
                        theme.muted
                    } else if is_active {
                        theme.on_selected
                    } else {
                        theme.text
                    }));
                    row = row.child(left);

                    if let Some(sc) = shortcut {
                        row = row.child(text(sc.clone()).size(11.5).color(theme.muted));
                    }

                    rows.push(row.into_any_element());
                }
            }
        }

        let key_model = self.model.clone();
        let close_cb = self.on_close.clone();

        let mut panel: Div = div()
            .flex_col()
            .gap(2.0)
            .p(6.0)
            .min_w(self.min_width)
            .rounded(self.radius)
            .bg(theme.panel)
            .border(1.0, theme.border)
            .shadow(BoxShadow::new(
                Color::BLACK.with_alpha(96),
                Point::new(0.0, 6.0),
                18.0,
                0.0,
            ))
            .z_index(self.z_index)
            .track_focus(focus_id)
            .accessibility(meneau_core::Accessibility::new(
                meneau_core::AccessibilityRole::Menu,
            ))
            .key_context("Menu")
            .on_raw_mouse_down(|_ev, control, _window, _cx| {
                // Prevent clicks inside the menu from bubbling into backdrop dismiss handlers.
                control.stop_propagation();
            })
            .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| match ev.key {
                InputKey::ArrowDown => {
                    key_model.update(cx, |m, cx| m.move_next(&enabled_mask, cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::ArrowUp => {
                    key_model.update(cx, |m, cx| m.move_prev(&enabled_mask, cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::Home => {
                    key_model.update(cx, |m, cx| m.move_first(&enabled_mask, cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::End => {
                    key_model.update(cx, |m, cx| m.move_last(&enabled_mask, cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::Enter | InputKey::Space => {
                    let active = key_model.read(cx).and_then(|m| m.active_index);
                    if let Some(idx) = active
                        && let Some(Some((id, cb))) = item_actions.get(idx)
                    {
                        let id_clone = id.clone();
                        let cb_clone = cb.clone();
                        key_model.update(cx, |_m, cx| {
                            cx.emit(MenuEvent::Activated {
                                index: idx,
                                id: id_clone,
                            });
                            cx.notify();
                        });
                        if let Some(cb) = cb_clone {
                            cb.invoke(Some(control), window, cx);
                        }
                        // Activation dismisses the menu, matching `Select`.
                        key_model.update(cx, |_m, cx| {
                            cx.emit(MenuEvent::Closed);
                            cx.notify();
                        });
                        if let Some(cb) = close_cb.as_ref() {
                            cb.invoke(Some(control), window, cx);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                }
                InputKey::Escape => {
                    key_model.update(cx, |_m, cx| {
                        cx.emit(MenuEvent::Closed);
                        cx.notify();
                    });
                    if let Some(cb) = close_cb.as_ref() {
                        cb.invoke(Some(control), window, cx);
                    }
                    // Escape always belongs to the menu. Stopping it here keeps a
                    // wrapping popover from closing underneath a menu that has no
                    // `on_close` callback to dismiss itself.
                    control.stop_propagation();
                    control.prevent_default();
                }
                _ => {}
            })
            .children(rows);
        if let Some(key) = self.key.clone() {
            panel = panel.key(key);
        }

        if let Some(w) = self.width {
            panel = panel.w(w);
        }
        if self.anchor.is_some() {
            panel = panel
                .absolute()
                .inset(Insets::new(Some(0.0), None, None, Some(0.0)));
        }

        panel.into_any_element()
    }
}

/// Layout state carried by [`Menu`].
pub struct MenuLayoutState {
    panel: AnyElement,
}

/// Prepaint state carried by [`Menu`].
pub struct MenuPrepaintState {
    placed_node: Option<LayoutNode>,
}

impl UiElement for Menu {
    type RequestLayoutState = MenuLayoutState;
    type PrepaintState = MenuPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut panel = self.build_panel(cx);
        let el = panel.request_layout(window, cx);
        (el, MenuLayoutState { panel })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        if let Some((anchor, placement)) = self.anchor {
            let vp = window.viewport();
            let viewport_rect = Rect::new(0.0, 0.0, vp.width, vp.height);
            let placed = place_popup(
                anchor,
                Size::new(bounds.width, bounds.height),
                viewport_rect,
                placement,
            )
            .map_or(bounds, |g| g.rect);
            let dx = placed.x - bounds.x;
            let dy = placed.y - bounds.y;
            let shifted = offset_layout_node(node, dx, dy);
            layout.panel.prepaint(shifted.rect, &shifted, window, cx);
            MenuPrepaintState {
                placed_node: Some(shifted),
            }
        } else {
            layout.panel.prepaint(bounds, node, window, cx);
            MenuPrepaintState { placed_node: None }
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
        if let Some(ref shifted) = prepaint.placed_node {
            layout.panel.paint(shifted.rect, shifted, window, cx, scene);
        } else {
            layout.panel.paint(bounds, node, window, cx, scene);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
    use crate::runtime::view::{IntoNode, Node, Ui, View};
    use meneau_core::{AccessibilityRole, ClickCount, InputEvent, PointerEvent};

    #[test]
    fn menu_model_navigation_handles_usize_max_active_without_overflow() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(MenuModel::new);
        let enabled = [false, true, true];

        model.update(&mut cx, |m, cx| {
            m.set_active(Some(usize::MAX), cx);
            m.move_next(&enabled, cx);
            assert_eq!(m.active_index(), Some(1));

            m.set_active(Some(usize::MAX), cx);
            m.move_prev(&enabled, cx);
            assert_eq!(m.active_index(), Some(2));
        });
    }

    #[test]
    fn right_click_does_not_activate_menu_item() {
        struct MenuHost {
            model: Entity<MenuModel>,
        }
        impl View for MenuHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                menu(&self.model)
                    .item(MenuItemSpec::item("Copy").id("copy"))
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = cx.new_entity(MenuModel::new);
        let events = Rc::new(RefCell::new(Vec::<MenuEvent>::new()));
        let events_sub = Rc::clone(&events);
        let _sub = cx.subscribe(&model, move |ev: &MenuEvent, _cx| {
            events_sub.borrow_mut().push(ev.clone());
        });

        let host = cx.new_entity(|_| MenuHost { model });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(300.0, 200.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let item = window
            .accessibility()
            .expect("a11y")
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::MenuItem && n.label.as_deref() == Some("Copy"))
            .expect("copy item")
            .clone();
        let pt = Point::new(
            item.rect.x + item.rect.width * 0.5,
            item.rect.y + item.rect.height * 0.5,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: Default::default(),
                position: pt,
                button: PointerButton::Right,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: Default::default(),
                position: pt,
                button: PointerButton::Right,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        assert!(events.borrow().is_empty());
    }
}
