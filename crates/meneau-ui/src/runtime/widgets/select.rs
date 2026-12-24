//! Out-of-the-box interactive dropdown [`Select`] built on [`Popover`],
//! [`Menu`], [`Entity<SelectModel>`], and [`Signal<Option<usize>>`].
//!
//! Features:
//! - Trigger button with placeholder, selected label, focus ring, and chevron (`▾`/`▴`)
//! - Deferred overlay dropdown menu that escapes ancestor `.clip()` / `ScrollView`
//!   bounds and flips automatically inside the viewport via `place_popup`
//! - Full keyboard workflow (`Enter`/`Space`/`ArrowDown` opens & focuses menu,
//!   `ArrowUp`/`ArrowDown` navigates skipping disabled options, `Enter` selects,
//!   `Escape` closes and restores focus to trigger)
//! - Fine-grained [`SelectModel::selected_signal`] + typed [`SelectEvent::Changed`]

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    CursorIcon, Element, InputKey, LayoutNode, Pixels, PointerButton, PopupAlign, PopupPlacement,
    PopupSide, Rect, Scene, px,
};

use super::menu::{MenuItemSpec, MenuModel, menu};
use super::popover::popover;
use crate::runtime::element::{
    AnyElement, FocusId, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div, text,
};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, ReadSignal, SharedString, Signal,
};
use crate::runtime::transaction::UiAction;

type SelectChangeCallback =
    Rc<RefCell<dyn FnMut(usize, &SharedString, &mut WindowContext, &mut AppContext)>>;

/// Payload delivered to [`Select::on_change_action`] when a new option is chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SelectChange {
    /// Zero-based index of the chosen option.
    pub index: usize,
    /// Value string of the chosen option.
    pub value: SharedString,
}

impl SelectChange {
    /// Creates a [`SelectChange`] for `index` and `value`.
    #[must_use]
    pub fn new(index: usize, value: impl Into<SharedString>) -> Self {
        Self {
            index,
            value: value.into(),
        }
    }
}

#[derive(Clone)]
enum SelectChangeHandler {
    Legacy(SelectChangeCallback),
    Action(UiAction<SelectChange>),
}

impl SelectChangeHandler {
    fn invoke(
        &self,
        index: usize,
        value: &SharedString,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(index, value, window, cx);
                }
            }
            Self::Action(action) => {
                let change = SelectChange::new(index, value.clone());
                action.dispatch_widget(&change, false, None, window, cx);
            }
        }
    }
}

/// Typed events emitted by [`SelectModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SelectEvent {
    /// Emitted when the user picks a new option.
    Changed {
        /// Zero-based index of the chosen option.
        index: usize,
        /// Value string of the chosen option.
        value: SharedString,
    },
}

/// One selectable option in a [`Select`] dropdown.
#[must_use]
pub struct SelectOption {
    value: SharedString,
    label: SharedString,
    disabled: bool,
}

impl SelectOption {
    /// Creates an option with a machine `value` and display `label`.
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            disabled: false,
        }
    }

    /// Creates an option whose value and display label are identical.
    pub fn label(label: impl Into<SharedString>) -> Self {
        let s: SharedString = label.into();
        Self {
            value: s.clone(),
            label: s,
            disabled: false,
        }
    }

    /// Marks this option disabled (non-selectable and skipped during keyboard navigation).
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Stateful model for a [`Select`], stored in an [`Entity<SelectModel>`].
pub struct SelectModel {
    selected: Option<usize>,
    selected_signal: Signal<Option<usize>>,
    open: bool,
    focus_id: FocusId,
    menu_model: Entity<MenuModel>,
}

impl EventEmitter<SelectEvent> for SelectModel {}

impl SelectModel {
    /// Creates a new select model with optional `initial` selected index.
    pub fn new(initial: Option<usize>, cx: &mut EntityContext<'_, Self>) -> Self {
        let menu_model = cx.app().new_entity(MenuModel::new);
        Self {
            selected: initial,
            selected_signal: cx.signal(initial),
            open: false,
            focus_id: FocusId::new(),
            menu_model,
        }
    }

    /// Returns the trigger button's [`FocusId`].
    pub const fn focus_id(&self) -> FocusId {
        self.focus_id
    }

    /// Returns the dropdown menu's [`FocusId`].
    pub fn menu_focus_id(&self, cx: &AppContext) -> Option<FocusId> {
        self.menu_model.read(cx).map(|m| m.focus_id())
    }

    /// Returns the currently selected option index.
    pub const fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Returns a fine-grained reactive signal tracking the selected option index.
    pub fn selected_signal(&self) -> ReadSignal<Option<usize>> {
        self.selected_signal.read_only()
    }

    /// Returns whether the dropdown popup is currently open.
    ///
    /// A disabled [`Select`] renders no dropdown, and its next layout clears
    /// this flag, so the value always describes what is on screen rather than
    /// a dropdown that was open before the select was disabled.
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the dropdown menu and transfers keyboard focus to it.
    pub fn open(&mut self, window: &mut WindowContext, cx: &mut EntityContext<'_, Self>) {
        if !self.open {
            self.open = true;
            let active = self.selected.or(Some(0));
            let menu_fid = self.menu_model.read(cx.app()).map(|m| m.focus_id());
            self.menu_model
                .update(cx.app(), |m, cx| m.set_active(active, cx));
            if let Some(fid) = menu_fid {
                window.focus(fid);
            }
            cx.notify();
        }
    }

    /// Closes the dropdown menu and restores focus to the trigger button.
    pub fn close(&mut self, window: &mut WindowContext, cx: &mut EntityContext<'_, Self>) {
        if self.open {
            self.open = false;
            window.focus(self.focus_id);
            cx.notify();
        }
    }

    /// Toggles the dropdown menu open or closed.
    pub fn toggle(&mut self, window: &mut WindowContext, cx: &mut EntityContext<'_, Self>) {
        if self.open {
            self.close(window, cx);
        } else {
            self.open(window, cx);
        }
    }

    /// Selects `index` with `value`, closes the dropdown, and emits [`SelectEvent::Changed`].
    pub fn select(
        &mut self,
        index: usize,
        value: SharedString,
        window: &mut WindowContext,
        cx: &mut EntityContext<'_, Self>,
    ) -> bool {
        let changed = self.selected != Some(index);
        self.selected = Some(index);
        self.open = false;
        window.focus(self.focus_id);
        if changed {
            self.selected_signal.set(Some(index), cx.app());
            cx.emit(SelectEvent::Changed { index, value });
        }
        cx.notify();
        changed
    }
}

/// Creates a theme-aware dropdown [`Select`] bound to `model`.
pub fn select(model: &Entity<SelectModel>) -> Select {
    Select::new(model.clone())
}

/// Interactive dropdown select element (`UiElement`).
#[must_use]
pub struct Select {
    key: Option<crate::runtime::InteractKey>,
    model: Entity<SelectModel>,
    options: Vec<SelectOption>,
    placeholder: SharedString,
    width: Option<Pixels>,
    width_full: bool,
    height: Pixels,
    disabled: bool,
    z_index: i32,
    on_change: Option<SelectChangeHandler>,
}

impl Select {
    /// Set a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates a new dropdown select bound to `model`.
    pub fn new(model: Entity<SelectModel>) -> Self {
        Self {
            key: None,
            model,
            options: Vec::new(),
            placeholder: SharedString::from("Select..."),
            width: Some(px(180.0)),
            width_full: false,
            height: px(32.0),
            disabled: false,
            z_index: 90,
            on_change: None,
        }
    }

    /// Appends one [`SelectOption`].
    pub fn option(mut self, option: SelectOption) -> Self {
        self.options.push(option);
        self
    }

    /// Appends an iterator of [`SelectOption`] items.
    pub fn options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// Sets placeholder text displayed when no option is selected.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Sets a fixed logical width for the trigger button (defaults to `180.0` px).
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.width_full = false;
        self
    }

    /// Stretches trigger width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_full = true;
        self
    }

    /// Sets logical height of the trigger button (defaults to `32.0` px).
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.height = height.into();
        self
    }

    /// Disables user interaction.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Sets deferred dropdown `z_index` (defaults to `90`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Registers an inline change callback invoked when a new option is chosen.
    pub fn on_change(
        mut self,
        handler: impl FnMut(usize, &SharedString, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_change = Some(SelectChangeHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked when a new option is chosen.
    pub fn on_change_action(mut self, action: UiAction<SelectChange>) -> Self {
        self.on_change = Some(SelectChangeHandler::Action(action));
        self
    }

    fn build_element(&mut self, window: &mut WindowContext, cx: &mut AppContext) -> AnyElement {
        let theme = cx.theme();
        let (selected, open, focus_id, menu_model) = match self.model.read(cx) {
            Some(m) => (m.selected, m.open, m.focus_id, m.menu_model.clone()),
            None => return div().into_any_element(),
        };

        if self.disabled && open {
            // A disabled select renders no dropdown. Clear the model flag so
            // `is_open` keeps agreeing with what is on screen and re-enabling
            // does not pop open a dropdown the user never opened.
            self.model.update(cx, |m, cx| {
                if m.open {
                    m.open = false;
                    cx.notify();
                }
            });
        }
        let open = open && !self.disabled;

        let focused = !self.disabled && (window.is_focused(focus_id) || open);
        let display_label = selected
            .and_then(|idx| self.options.get(idx))
            .map(|o| (o.label.clone(), false))
            .unwrap_or_else(|| (self.placeholder.clone(), true));

        let mut trigger = div()
            .accessibility(
                meneau_core::Accessibility::new(meneau_core::AccessibilityRole::ComboBox)
                    .label(self.placeholder.as_str())
                    .value(display_label.0.as_str())
                    .disabled(self.disabled)
                    .expanded(open),
            )
            .flex_row()
            .items_center()
            .justify_between()
            .gap(8.0)
            .px(10.0)
            .h(self.height)
            .rounded(6.0)
            .bg(if self.disabled {
                theme.panel
            } else {
                theme.background
            })
            .border(
                if focused { 1.5 } else { 1.0 },
                if focused { theme.focus } else { theme.border },
            )
            .key_context("Select");
        if let Some(key) = self.key.clone() {
            trigger = trigger.key(key);
        }

        if let Some(w) = self.width {
            trigger = trigger.w(w);
        } else if self.width_full {
            trigger = trigger.w_full();
        }

        if self.disabled {
            trigger = trigger.cursor(CursorIcon::NotAllowed);
        } else {
            let disclosure = self.model.clone();
            trigger = trigger.on_raw_accessibility_action(false, move |action, w, cx| {
                use meneau_core::A11yActionKind as Kind;
                match action {
                    Kind::Expand => {
                        disclosure.update(cx, |m, cx| m.open(w, cx));
                    }
                    Kind::Collapse => {
                        disclosure.update(cx, |m, cx| m.close(w, cx));
                    }
                    _ => return false,
                }
                true
            });
            let toggle_model = self.model.clone();
            let key_model = self.model.clone();
            trigger = trigger
                .hover_bg(theme.panel_hover)
                .cursor(CursorIcon::Pointer)
                .track_focus(focus_id)
                .on_raw_click(move |ev, control, window, cx| {
                    if ev.button != PointerButton::Left {
                        return;
                    }
                    toggle_model.update(cx, |m, cx| m.toggle(window, cx));
                    control.stop_propagation();
                })
                .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    match ev.key {
                        InputKey::Enter
                        | InputKey::Space
                        | InputKey::ArrowDown
                        | InputKey::ArrowUp => {
                            key_model.update(cx, |m, cx| m.open(window, cx));
                            control.stop_propagation();
                            control.prevent_default();
                        }
                        _ => {}
                    }
                });
        }

        trigger =
            trigger
                .child(text(display_label.0).size(13.0).color(
                    if self.disabled || display_label.1 {
                        theme.muted
                    } else {
                        theme.text
                    },
                ))
                .child(
                    text(if open { "▴" } else { "▾" })
                        .size(11.0)
                        .color(theme.muted),
                );

        let menu_items: Vec<MenuItemSpec> = self
            .options
            .iter()
            .enumerate()
            .map(|(idx, opt)| {
                let select_model = self.model.clone();
                let value = opt.value.clone();
                let change_cb = self.on_change.clone();
                MenuItemSpec::item(opt.label.clone())
                    .id(opt.value.clone())
                    .checked(selected == Some(idx))
                    .disabled(opt.disabled)
                    .on_select(move |window, cx| {
                        let mut changed = false;
                        select_model.update(cx, |m, cx| {
                            changed = m.select(idx, value.clone(), window, cx);
                        });
                        if changed && let Some(cb) = change_cb.as_ref() {
                            cb.invoke(idx, &value, window, cx);
                        }
                    })
            })
            .collect();

        let close_menu_model = self.model.clone();
        let close_pop_model = self.model.clone();
        let mut dropdown = menu(&menu_model)
            .z_index(self.z_index)
            .items(menu_items)
            .on_close(move |window, cx| {
                close_menu_model.update(cx, |m, cx| m.close(window, cx));
            });
        if let Some(w) = self.width {
            dropdown = dropdown.w(w);
        }

        popover(open, trigger, dropdown)
            .bare(true)
            .match_trigger_width(true)
            .placement(
                PopupPlacement::new(PopupSide::Bottom, PopupAlign::Start)
                    .with_offset(4.0)
                    .with_margin(8.0),
            )
            .z_index(self.z_index)
            .on_close(move |window, cx| {
                close_pop_model.update(cx, |m, cx| m.close(window, cx));
            })
            .into_any_element()
    }
}

/// Layout state carried by [`Select`].
pub struct SelectLayoutState {
    inner: AnyElement,
}

impl UiElement for Select {
    type RequestLayoutState = SelectLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_element(window, cx);
        let el = inner.request_layout(window, cx);
        (el, SelectLayoutState { inner })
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
