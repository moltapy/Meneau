//! Interactive, theme-aware [`Toolbar`] built on [`UiElement`],
//! [`Entity<ToolbarModel>`], and roving-focus keyboard navigation.
//!
//! Features:
//! - Horizontal (default) or vertical orientation via [`Toolbar::vertical`]
//! - Toggleable active styling, disabled items, and visual separators
//! - Single-tab-stop roving keyboard focus (`ArrowLeft`/`ArrowRight` in horizontal
//!   mode, `ArrowUp`/`ArrowDown` in vertical mode, `Home`/`End`, `Enter`/`Space`)
//! - `Toolbar` and `Button` accessibility roles

use meneau_core::{
    Accessibility, AccessibilityRole, Color, CursorIcon, Element, InputKey, LayoutNode,
    PointerButton, Rect, Scene,
};

use crate::runtime::element::{
    AnyElement, FocusId, InteractKey, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div,
    text,
};
use crate::runtime::store::{AppContext, Entity, EntityContext, EventEmitter, SharedString};
use crate::runtime::transaction::UiAction;

/// One action button or visual separator inside a [`ToolbarModel`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct ToolbarItem {
    id: SharedString,
    label: SharedString,
    active: bool,
    disabled: bool,
    separator: bool,
}

impl ToolbarItem {
    /// Creates an interactive toolbar button with stable `id` and display `label`.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            active: false,
            disabled: false,
            separator: false,
        }
    }

    /// Creates a non-interactive visual separator between toolbar groups.
    pub fn separator() -> Self {
        Self {
            id: SharedString::empty(),
            label: SharedString::empty(),
            active: false,
            disabled: true,
            separator: true,
        }
    }

    /// Marks this item as active/toggled on.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Marks this item disabled and removes it from keyboard navigation and clicks.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Returns the stable item identifier.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// Returns the display label.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// Returns whether this item is marked active.
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Returns whether this item is disabled.
    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Returns whether this entry is a visual separator.
    pub const fn is_separator(&self) -> bool {
        self.separator
    }

    const fn is_interactive(&self) -> bool {
        !self.separator && !self.disabled
    }
}

/// Typed events emitted by [`ToolbarModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolbarEvent {
    /// An enabled toolbar item was activated by click or `Enter`/`Space`.
    Activated(SharedString),
}

/// Stateful roving-focus model for a [`Toolbar`], owned by an [`Entity<ToolbarModel>`].
pub struct ToolbarModel {
    items: Vec<ToolbarItem>,
    focused_index: usize,
    focus: FocusId,
}

impl EventEmitter<ToolbarEvent> for ToolbarModel {}

impl ToolbarModel {
    /// Creates a new toolbar model from `items`, initializing roving focus on the
    /// first interactive item (or `0` when none are interactive).
    pub fn new(items: Vec<ToolbarItem>, _cx: &mut EntityContext<'_, Self>) -> Self {
        let focused_index = items
            .iter()
            .position(ToolbarItem::is_interactive)
            .unwrap_or(0);
        Self {
            items,
            focused_index,
            focus: FocusId::new(),
        }
    }

    /// Returns the stable [`FocusId`] of the toolbar focus group.
    pub const fn focus_id(&self) -> FocusId {
        self.focus
    }

    /// Returns the toolbar items.
    pub fn items(&self) -> &[ToolbarItem] {
        &self.items
    }

    /// Replaces the toolbar items and keeps roving focus on a valid interactive item.
    pub fn set_items(&mut self, items: Vec<ToolbarItem>, cx: &mut EntityContext<'_, Self>) {
        self.items = items;
        if !self
            .items
            .get(self.focused_index)
            .is_some_and(ToolbarItem::is_interactive)
        {
            self.focused_index = self
                .items
                .iter()
                .position(ToolbarItem::is_interactive)
                .unwrap_or(0);
        }
        cx.notify();
    }

    /// Returns the currently focused item index within the toolbar.
    pub const fn focused_index(&self) -> usize {
        self.focused_index
    }

    /// Moves roving focus to the next enabled non-separator item (wrapping).
    pub fn move_next(&mut self, cx: &mut EntityContext<'_, Self>) -> Option<usize> {
        let len = self.items.len();
        if len == 0 {
            return None;
        }
        let mut idx = if self.focused_index < len - 1 {
            self.focused_index + 1
        } else {
            0
        };
        for _ in 0..len {
            if self.items.get(idx).is_some_and(ToolbarItem::is_interactive) {
                self.focused_index = idx;
                cx.notify();
                return Some(idx);
            }
            idx = if idx == len - 1 { 0 } else { idx + 1 };
        }
        None
    }

    /// Moves roving focus to the previous enabled non-separator item (wrapping).
    pub fn move_prev(&mut self, cx: &mut EntityContext<'_, Self>) -> Option<usize> {
        let len = self.items.len();
        if len == 0 {
            return None;
        }
        let cur = self.focused_index.min(len - 1);
        let mut idx = if cur == 0 { len - 1 } else { cur - 1 };
        for _ in 0..len {
            if self.items.get(idx).is_some_and(ToolbarItem::is_interactive) {
                self.focused_index = idx;
                cx.notify();
                return Some(idx);
            }
            idx = if idx == 0 { len - 1 } else { idx - 1 };
        }
        None
    }

    /// Moves roving focus to the first enabled non-separator item.
    pub fn move_first(&mut self, cx: &mut EntityContext<'_, Self>) -> Option<usize> {
        let idx = self.items.iter().position(ToolbarItem::is_interactive)?;
        self.focused_index = idx;
        cx.notify();
        Some(idx)
    }

    /// Moves roving focus to the last enabled non-separator item.
    pub fn move_last(&mut self, cx: &mut EntityContext<'_, Self>) -> Option<usize> {
        let idx = self.items.iter().rposition(ToolbarItem::is_interactive)?;
        self.focused_index = idx;
        cx.notify();
        Some(idx)
    }

    /// Activates the item at `index`, emitting [`ToolbarEvent::Activated`].
    ///
    /// Returns `false` if `index` is out of range, disabled, or a separator.
    pub fn activate(&mut self, index: usize, cx: &mut EntityContext<'_, Self>) -> bool {
        let Some(item) = self.items.get(index) else {
            return false;
        };
        if !item.is_interactive() {
            return false;
        }
        let id = item.id.clone();
        self.focused_index = index;
        cx.emit(ToolbarEvent::Activated(id));
        cx.notify();
        true
    }
}

/// Creates a theme-aware, keyboard-navigable [`Toolbar`] bound to `model`.
pub fn toolbar(model: &Entity<ToolbarModel>) -> Toolbar {
    Toolbar::new(model.clone())
}

/// Interactive toolbar element (`UiElement`).
#[must_use]
pub struct Toolbar {
    key: Option<InteractKey>,
    label: Option<SharedString>,
    model: Entity<ToolbarModel>,
    vertical: bool,
}

impl Toolbar {
    /// Creates a horizontal toolbar bound to `model`.
    pub fn new(model: Entity<ToolbarModel>) -> Self {
        Self {
            key: None,
            label: None,
            model,
            vertical: false,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the accessible name of the toolbar.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Switches the toolbar layout and arrow-key navigation to vertical orientation.
    pub fn vertical(mut self) -> Self {
        self.vertical = true;
        self
    }

    /// Binds a view-scoped [`UiAction`] receiving [`ToolbarEvent`] emissions from the underlying [`ToolbarModel`].
    pub fn on_event(self, action: UiAction<ToolbarEvent>) -> BoundToolbar {
        BoundToolbar {
            inner: self,
            on_event: action,
        }
    }

    fn build_toolbar(&self, window: &WindowContext, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let Some((items, focused_index, focus_id)) = self
            .model
            .read(cx)
            .map(|m| (m.items.clone(), m.focused_index, m.focus))
        else {
            return div().into_any_element();
        };

        let bar_focused = window.is_focused(focus_id);
        let mut children: Vec<AnyElement> = Vec::with_capacity(items.len());

        for (idx, item) in items.iter().enumerate() {
            if item.separator {
                let sep = if self.vertical {
                    div().w_full().h(1.0)
                } else {
                    div().w(1.0).h(18.0)
                }
                .bg(theme.border)
                .accessibility(Accessibility::new(AccessibilityRole::Generic).hidden(true));
                children.push(sep.into_any_element());
                continue;
            }

            let is_roving_target = bar_focused && !item.disabled && focused_index == idx;
            let bg = if item.disabled {
                Color::TRANSPARENT
            } else if item.active {
                theme.selected
            } else {
                Color::TRANSPARENT
            };
            let border_color = if is_roving_target {
                theme.focus
            } else if item.active {
                theme.accent
            } else {
                Color::TRANSPARENT
            };
            let text_color = if item.disabled {
                theme.muted.with_alpha(120)
            } else if item.active {
                theme.on_selected
            } else {
                theme.text
            };

            let mut button = div()
                .interact_key(item.id.as_str())
                .accessibility(
                    Accessibility::new(AccessibilityRole::Button)
                        .label(item.label.as_str())
                        .selected(item.active)
                        .disabled(item.disabled),
                )
                .flex_row()
                .items_center()
                .justify_center()
                .px(10.0)
                .py(5.0)
                .rounded(5.0)
                .bg(bg)
                .border(1.0, border_color)
                .child(text(item.label.clone()).size(13.0).color(text_color));

            if item.disabled {
                button = button.cursor(CursorIcon::NotAllowed);
            } else {
                if !item.active {
                    button = button.hover_bg(theme.hover);
                }
                let click_model = self.model.clone();
                button = button.cursor(CursorIcon::Pointer).on_raw_click(
                    move |ev, control, window, cx| {
                        if ev.button != PointerButton::Left {
                            return;
                        }
                        window.focus(focus_id);
                        click_model.update(cx, |m, cx| {
                            m.activate(idx, cx);
                        });
                        control.stop_propagation();
                    },
                );
            }

            children.push(button.into_any_element());
        }

        let key_model = self.model.clone();
        let vertical = self.vertical;
        let mut semantic = Accessibility::new(AccessibilityRole::Toolbar);
        if let Some(ref label) = self.label {
            semantic = semantic.label(label.as_str());
        }

        let mut root = if self.vertical {
            div().flex_col()
        } else {
            div().flex_row()
        }
        .items_center()
        .gap(4.0)
        .p(4.0)
        .bg(theme.panel)
        .border(1.0, theme.border)
        .rounded(6.0)
        .track_focus(focus_id)
        .key_context("Toolbar")
        .accessibility(semantic)
        .on_raw_key_down(
            move |ev: &KeyDownEvent, control, _window, cx| match ev.key {
                InputKey::ArrowRight if !vertical => {
                    key_model.update(cx, |m, cx| m.move_next(cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::ArrowLeft if !vertical => {
                    key_model.update(cx, |m, cx| m.move_prev(cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::ArrowDown if vertical => {
                    key_model.update(cx, |m, cx| m.move_next(cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::ArrowUp if vertical => {
                    key_model.update(cx, |m, cx| m.move_prev(cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::Home => {
                    key_model.update(cx, |m, cx| m.move_first(cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::End => {
                    key_model.update(cx, |m, cx| m.move_last(cx));
                    control.stop_propagation();
                    control.prevent_default();
                }
                InputKey::Enter | InputKey::Space => {
                    let idx = key_model.read(cx).map(ToolbarModel::focused_index);
                    if let Some(idx) = idx {
                        key_model.update(cx, |m, cx| {
                            m.activate(idx, cx);
                        });
                        control.stop_propagation();
                        control.prevent_default();
                    }
                }
                _ => {}
            },
        )
        .children(children);

        if let Some(key) = self.key.clone() {
            root = root.key(key);
        }

        root.into_any_element()
    }
}

/// Layout state carried by [`Toolbar`].
pub struct ToolbarLayoutState {
    inner: AnyElement,
}

impl UiElement for Toolbar {
    type RequestLayoutState = ToolbarLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_toolbar(window, cx);
        let el = inner.request_layout(window, cx);
        (el, ToolbarLayoutState { inner })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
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

/// Action-bound [`Toolbar`] element returned by [`Toolbar::on_event`].
#[must_use]
pub struct BoundToolbar {
    inner: Toolbar,
    on_event: UiAction<ToolbarEvent>,
}

impl BoundToolbar {
    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.inner = self.inner.key(key);
        self
    }

    /// Sets the accessible name of the toolbar.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.inner = self.inner.label(label);
        self
    }

    /// Switches the toolbar layout and arrow-key navigation to vertical orientation.
    pub fn vertical(mut self) -> Self {
        self.inner = self.inner.vertical();
        self
    }

    /// Replaces the view-scoped [`UiAction`] receiving [`ToolbarEvent`] emissions.
    pub fn on_event(mut self, action: UiAction<ToolbarEvent>) -> Self {
        self.on_event = action;
        self
    }
}

impl UiElement for BoundToolbar {
    type RequestLayoutState = ToolbarLayoutState;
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

    fn sample_toolbar(cx: &mut AppContext) -> Entity<ToolbarModel> {
        let items = vec![
            ToolbarItem::new("bold", "Bold").active(true),
            ToolbarItem::separator(),
            ToolbarItem::new("italic", "Italic").disabled(true),
            ToolbarItem::new("code", "Code"),
        ];
        cx.new_entity(|cx| ToolbarModel::new(items, cx))
    }

    #[test]
    fn roving_navigation_skips_separators_and_disabled_items() {
        let mut cx = AppContext::new();
        let model = sample_toolbar(&mut cx);
        assert_eq!(model.read(&cx).map(ToolbarModel::focused_index), Some(0));

        model.update(&mut cx, |m, cx| m.move_next(cx));
        assert_eq!(model.read(&cx).map(ToolbarModel::focused_index), Some(3));

        model.update(&mut cx, |m, cx| m.move_next(cx));
        assert_eq!(model.read(&cx).map(ToolbarModel::focused_index), Some(0));

        model.update(&mut cx, |m, cx| m.move_prev(cx));
        assert_eq!(model.read(&cx).map(ToolbarModel::focused_index), Some(3));

        let activated_sep = model
            .update(&mut cx, |m, cx| m.activate(1, cx))
            .unwrap_or(false);
        assert!(!activated_sep);
        let activated_code = model
            .update(&mut cx, |m, cx| m.activate(3, cx))
            .unwrap_or(false);
        assert!(activated_code);
    }

    #[test]
    fn toolbar_lays_out_in_horizontal_and_vertical_orientations() {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(360.0, 200.0), 1.0);
        let model = sample_toolbar(&mut cx);

        let mut horiz = toolbar(&model).key("fmt").label("Formatting");
        let (h_el, _) = horiz.request_layout(&mut window, &mut cx);
        assert_eq!(h_el.children.len(), 4);

        let mut vert = toolbar(&model).vertical();
        let (v_el, _) = vert.request_layout(&mut window, &mut cx);
        assert_eq!(v_el.children.len(), 4);
    }

    #[test]
    fn right_click_does_not_activate_toolbar_button() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};
        use meneau_core::{ClickCount, InputEvent, Point, PointerEvent};
        use std::cell::RefCell;
        use std::rc::Rc;

        struct Host {
            model: Entity<ToolbarModel>,
        }
        impl View for Host {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                toolbar(&self.model).into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = sample_toolbar(&mut cx);
        let activated = Rc::new(RefCell::new(Vec::<SharedString>::new()));
        let activated_sub = Rc::clone(&activated);
        let _sub = cx.subscribe(&model, move |ev: &ToolbarEvent, _cx| {
            let ToolbarEvent::Activated(id) = ev;
            activated_sub.borrow_mut().push(id.clone());
        });

        let host = cx.new_entity(|_| Host { model });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(360.0, 120.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let btn = window
            .accessibility()
            .expect("a11y")
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Button && n.label.as_deref() == Some("Code"))
            .expect("code button")
            .clone();
        let pt = Point::new(
            btn.rect.x + btn.rect.width * 0.5,
            btn.rect.y + btn.rect.height * 0.5,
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
        assert!(activated.borrow().is_empty());
    }
}
