//! Interactive radio button ([`Radio`]) and mutually exclusive [`RadioGroup`]
//! built on [`UiElement`], [`Entity<RadioGroupModel>`], and [`Theme`](meneau_theme::Theme).
//!
//! Features:
//! - Standalone [`Radio`] control with [`AccessibilityRole::RadioButton`] and
//!   checked/disabled/focused visual states
//! - Managed [`RadioGroup`] bound to [`RadioGroupModel`] with
//!   [`AccessibilityRole::RadioGroup`] semantics and mutual exclusion
//! - Keyboard navigation (`ArrowUp`/`ArrowDown`/`ArrowLeft`/`ArrowRight`,
//!   `Home`/`End`) wrapping and skipping disabled options
//! - Typed [`RadioGroupEvent::Changed`] notifications and fine-grained
//!   [`RadioGroupModel::selected_signal`] tracking

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    Accessibility, AccessibilityRole, CursorIcon, Element, InputKey, LayoutNode, Pixels,
    PointerButton, Rect, Scene, px,
};

use crate::runtime::element::{
    AnyElement, FocusId, InteractKey, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div,
    text,
};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, ReadSignal, SharedString, Signal,
};
use crate::runtime::transaction::UiAction;

type RadioClickCallback = Rc<RefCell<dyn FnMut(&mut WindowContext, &mut AppContext)>>;
type RadioGroupChangeCallback = Rc<RefCell<dyn FnMut(usize, &mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum RadioClickHandler {
    Legacy(RadioClickCallback),
    Action(UiAction<()>),
}

impl RadioClickHandler {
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

#[derive(Clone)]
enum RadioGroupChangeHandler {
    Legacy(RadioGroupChangeCallback),
    Action(UiAction<usize>),
}

impl RadioGroupChangeHandler {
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

/// Typed events emitted by [`RadioGroupModel`] via [`EventEmitter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RadioGroupEvent {
    /// Emitted when the selected option index changes.
    Changed(usize),
}

/// Stateful selection model for a [`RadioGroup`], owned by an [`Entity<RadioGroupModel>`].
#[must_use]
pub struct RadioGroupModel {
    selected: Option<usize>,
    selected_signal: Signal<Option<usize>>,
    count: usize,
    focus: FocusId,
}

impl EventEmitter<RadioGroupEvent> for RadioGroupModel {}

impl RadioGroupModel {
    /// Creates a new radio group model with an optional `selected` index.
    pub fn new(selected: Option<usize>, cx: &mut EntityContext<'_, Self>) -> Self {
        Self {
            selected,
            selected_signal: cx.signal(selected),
            count: 0,
            focus: FocusId::new(),
        }
    }

    /// Configures the known option count for standalone navigation before layout.
    pub fn with_count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    /// Returns the group's stable [`FocusId`].
    pub const fn focus_id(&self) -> FocusId {
        self.focus
    }

    /// Returns the currently selected option index, if any.
    pub const fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Returns a fine-grained reactive signal tracking the selected option index.
    pub fn selected_signal(&self) -> ReadSignal<Option<usize>> {
        self.selected_signal.read_only()
    }

    /// Returns the number of options currently known to this group.
    pub const fn count(&self) -> usize {
        self.count
    }

    /// Updates the known option count without triggering a redraw.
    pub fn set_count(&mut self, count: usize) {
        self.count = count;
    }

    /// Selects `index`, emitting [`RadioGroupEvent::Changed`] when the selection changes.
    ///
    /// When `count` is non-zero, out-of-range indices are ignored and return `false`.
    pub fn select(&mut self, index: usize, cx: &mut EntityContext<'_, Self>) -> bool {
        if self.count > 0 && index >= self.count {
            return false;
        }
        if self.selected == Some(index) {
            return false;
        }
        self.selected = Some(index);
        self.selected_signal.set(Some(index), cx.app());
        cx.emit(RadioGroupEvent::Changed(index));
        cx.notify();
        true
    }

    /// Clears the current selection, returning `true` if a selection was present.
    pub fn clear(&mut self, cx: &mut EntityContext<'_, Self>) -> bool {
        if self.selected.is_none() {
            return false;
        }
        self.selected = None;
        self.selected_signal.set(None, cx.app());
        cx.notify();
        true
    }

    /// Advances selection to the next option (wrapping), returning the newly selected index.
    pub fn select_next(&mut self, cx: &mut EntityContext<'_, Self>) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        let next = match self.selected {
            Some(idx) if idx < self.count - 1 => idx + 1,
            Some(_) | None => 0,
        };
        if self.select(next, cx) {
            Some(next)
        } else {
            None
        }
    }

    /// Moves selection to the previous option (wrapping), returning the newly selected index.
    pub fn select_prev(&mut self, cx: &mut EntityContext<'_, Self>) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        let prev = match self.selected {
            Some(idx) => {
                let cur = idx.min(self.count - 1);
                if cur == 0 { self.count - 1 } else { cur - 1 }
            }
            None => self.count - 1,
        };
        if self.select(prev, cx) {
            Some(prev)
        } else {
            None
        }
    }

    fn select_in_range(
        &mut self,
        index: usize,
        limit: usize,
        cx: &mut EntityContext<'_, Self>,
    ) -> bool {
        if index >= limit || self.selected == Some(index) {
            return false;
        }
        self.selected = Some(index);
        self.selected_signal.set(Some(index), cx.app());
        cx.emit(RadioGroupEvent::Changed(index));
        cx.notify();
        true
    }

    fn select_next_enabled(
        &mut self,
        enabled: &[bool],
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<usize> {
        let len = enabled.len();
        if len == 0 || !enabled.iter().any(|&ok| ok) {
            return None;
        }
        let mut idx = match self.selected.filter(|&i| i < len) {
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
                if self.select_in_range(idx, len, cx) {
                    return Some(idx);
                }
                return None;
            }
            idx = if idx == len - 1 { 0 } else { idx + 1 };
        }
        None
    }

    fn select_prev_enabled(
        &mut self,
        enabled: &[bool],
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<usize> {
        let len = enabled.len();
        if len == 0 || !enabled.iter().any(|&ok| ok) {
            return None;
        }
        let mut idx = match self.selected.filter(|&i| i < len) {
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
                if self.select_in_range(idx, len, cx) {
                    return Some(idx);
                }
                return None;
            }
            idx = if idx == 0 { len - 1 } else { idx - 1 };
        }
        None
    }

    fn select_first_enabled(
        &mut self,
        enabled: &[bool],
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<usize> {
        let idx = enabled.iter().position(|&ok| ok)?;
        if self.select_in_range(idx, enabled.len(), cx) {
            Some(idx)
        } else {
            None
        }
    }

    fn select_last_enabled(
        &mut self,
        enabled: &[bool],
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<usize> {
        let idx = enabled.iter().rposition(|&ok| ok)?;
        if self.select_in_range(idx, enabled.len(), cx) {
            Some(idx)
        } else {
            None
        }
    }
}

/// Creates a theme-aware [`Radio`] button with `label` and `selected` state.
pub fn radio(label: impl Into<SharedString>, selected: bool) -> Radio {
    Radio::new(label, selected)
}

/// Interactive single radio button element (`UiElement`).
#[must_use]
pub struct Radio {
    key: Option<InteractKey>,
    label: SharedString,
    description: Option<SharedString>,
    selected: bool,
    disabled: bool,
    focus_id: Option<FocusId>,
    on_select: Option<UiAction<()>>,
    on_click: Option<RadioClickHandler>,
}

impl Radio {
    /// Creates a radio button with `label` and `selected` state.
    pub fn new(label: impl Into<SharedString>, selected: bool) -> Self {
        Self {
            key: None,
            label: label.into(),
            description: None,
            selected,
            disabled: false,
            focus_id: None,
            on_select: None,
            on_click: None,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets an optional accessible description.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Marks the radio button disabled.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Binds an explicit [`FocusId`] to this radio button.
    pub fn track_focus(mut self, focus_id: FocusId) -> Self {
        self.focus_id = Some(focus_id);
        self
    }

    /// Registers a [`UiAction`] invoked when this radio button is selected.
    pub fn on_select(mut self, action: UiAction<()>) -> Self {
        self.on_select = Some(action);
        self
    }

    /// Registers a callback invoked when this radio button is clicked or activated.
    pub fn on_click(
        mut self,
        handler: impl FnMut(&mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_click = Some(RadioClickHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked when this radio button is clicked or activated.
    pub fn on_click_action(mut self, action: UiAction<()>) -> Self {
        self.on_click = Some(RadioClickHandler::Action(action));
        self
    }

    fn build_element(&self, window: &WindowContext, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let focused = !self.disabled && self.focus_id.is_some_and(|fid| window.is_focused(fid));

        let ring_border = if self.disabled {
            theme.muted.with_alpha(120)
        } else if focused {
            theme.focus
        } else if self.selected {
            theme.accent
        } else {
            theme.border
        };

        let ring_bg = if self.disabled {
            theme.panel
        } else {
            theme.background
        };

        let mut ring = div()
            .w(18.0)
            .h(18.0)
            .rounded(9.0)
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .bg(ring_bg)
            .border(2.0, ring_border);

        if self.selected {
            let dot_color = if self.disabled {
                theme.muted
            } else {
                theme.accent
            };
            ring = ring.child(
                div()
                    .w(8.0)
                    .h(8.0)
                    .rounded(4.0)
                    .flex_shrink(0.0)
                    .bg(dot_color),
            );
        }

        let mut semantic = Accessibility::new(AccessibilityRole::RadioButton)
            .checked(self.selected)
            .disabled(self.disabled);
        if !self.label.is_empty() {
            semantic = semantic.label(self.label.as_str());
        }
        if let Some(desc) = self.description.as_ref() {
            semantic = semantic.description(desc.as_str());
        }

        let mut root = div()
            .flex_row()
            .items_center()
            .gap(8.0)
            .accessibility(semantic)
            .key_context("Radio");

        if let Some(key) = self.key.clone() {
            root = root.key(key);
        }

        if self.disabled {
            root = root.cursor(CursorIcon::NotAllowed);
        } else {
            root = root.cursor(CursorIcon::Pointer);
            if let Some(fid) = self.focus_id {
                root = root.track_focus(fid);
            } else {
                root = root.tab_stop();
            }

            let click_action = self.on_select.clone();
            let click_cb = self.on_click.clone();
            let key_action = self.on_select.clone();
            let key_cb = self.on_click.clone();

            root = root
                .on_raw_click(move |ev, control, window, cx| {
                    if ev.button != PointerButton::Left {
                        return;
                    }
                    if let Some(action) = click_action.as_ref() {
                        action.dispatch_widget(&(), false, Some(control), window, cx);
                    }
                    if let Some(cb) = click_cb.as_ref() {
                        cb.invoke(Some(control), window, cx);
                    }
                    control.stop_propagation();
                })
                .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    if matches!(ev.key, InputKey::Space | InputKey::Enter) {
                        if let Some(action) = key_action.as_ref() {
                            action.dispatch_widget(&(), false, Some(control), window, cx);
                        }
                        if let Some(cb) = key_cb.as_ref() {
                            cb.invoke(Some(control), window, cx);
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                });
        }

        root = root.child(ring);
        if !self.label.is_empty() {
            root = root.child(text(self.label.clone()).size(13.5).color(if self.disabled {
                theme.muted
            } else {
                theme.text
            }));
        }

        root.into_any_element()
    }
}

/// Layout state carried by [`Radio`].
pub struct RadioLayoutState {
    inner: AnyElement,
}

impl UiElement for Radio {
    type RequestLayoutState = RadioLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_element(window, cx);
        let el = inner.request_layout(window, cx);
        (el, RadioLayoutState { inner })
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

/// Declarative option entry inside a [`RadioGroup`].
#[must_use]
pub struct RadioOption {
    label: SharedString,
    disabled: bool,
    key: Option<InteractKey>,
}

impl RadioOption {
    /// Creates an enabled radio option with `label`.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            disabled: false,
            key: None,
        }
    }

    /// Marks this individual option disabled.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Sets a stable identity key for this option.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }
}

impl From<&str> for RadioOption {
    fn from(label: &str) -> Self {
        Self::new(label)
    }
}

impl From<String> for RadioOption {
    fn from(label: String) -> Self {
        Self::new(label)
    }
}

impl From<SharedString> for RadioOption {
    fn from(label: SharedString) -> Self {
        Self::new(label)
    }
}

/// Creates a theme-aware, keyboard-navigable [`RadioGroup`] bound to `model`.
pub fn radio_group(model: &Entity<RadioGroupModel>) -> RadioGroup {
    RadioGroup::new(model.clone())
}

/// Mutually exclusive group of radio buttons (`UiElement`).
#[must_use]
pub struct RadioGroup {
    key: Option<InteractKey>,
    model: Entity<RadioGroupModel>,
    label: Option<SharedString>,
    options: Vec<RadioOption>,
    horizontal: bool,
    gap: Pixels,
    disabled: bool,
    on_change: Option<RadioGroupChangeHandler>,
}

impl RadioGroup {
    /// Creates an empty vertical radio group bound to `model`.
    pub fn new(model: Entity<RadioGroupModel>) -> Self {
        Self {
            key: None,
            model,
            label: None,
            options: Vec::new(),
            horizontal: false,
            gap: px(8.0),
            disabled: false,
            on_change: None,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets an accessible name for the group container.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Appends one option (string or [`RadioOption`]).
    pub fn option(mut self, option: impl Into<RadioOption>) -> Self {
        self.options.push(option.into());
        self
    }

    /// Appends an iterator of options (strings or [`RadioOption`] values).
    pub fn options<I, O>(mut self, options: I) -> Self
    where
        I: IntoIterator<Item = O>,
        O: Into<RadioOption>,
    {
        self.options.extend(options.into_iter().map(Into::into));
        self
    }

    /// Arranges radio options in a horizontal row instead of a vertical column.
    pub fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }

    /// Sets spacing between radio options (defaults to `8.0` px).
    pub fn gap(mut self, gap: impl Into<Pixels>) -> Self {
        self.gap = gap.into();
        self
    }

    /// Disables all options and keyboard interaction in the group.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Registers an inline callback invoked when the selected option changes.
    pub fn on_change(
        mut self,
        handler: impl FnMut(usize, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_change = Some(RadioGroupChangeHandler::Legacy(Rc::new(RefCell::new(
            handler,
        ))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked when the selected option changes.
    pub fn on_change_action(mut self, action: UiAction<usize>) -> Self {
        self.on_change = Some(RadioGroupChangeHandler::Action(action));
        self
    }

    fn build_element(&mut self, window: &WindowContext, cx: &AppContext) -> AnyElement {
        let count = self.options.len();

        let (selected, focus_id) = self
            .model
            .read(cx)
            .map(|m| (m.selected, m.focus))
            .unwrap_or_else(|| (None, FocusId::new()));

        let theme = cx.theme();
        let group_focused = !self.disabled && window.is_focused(focus_id);
        let enabled_mask: Vec<bool> = self
            .options
            .iter()
            .map(|o| !self.disabled && !o.disabled)
            .collect();

        let mut children: Vec<AnyElement> = Vec::with_capacity(count);
        for (index, opt) in self.options.iter().enumerate() {
            let opt_disabled = self.disabled || opt.disabled;
            let is_selected = selected == Some(index);

            let ring_border = if opt_disabled {
                theme.muted.with_alpha(120)
            } else if group_focused && is_selected {
                theme.focus
            } else if is_selected {
                theme.accent
            } else {
                theme.border
            };

            let mut ring = div()
                .w(18.0)
                .h(18.0)
                .rounded(9.0)
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .bg(if opt_disabled {
                    theme.panel
                } else {
                    theme.background
                })
                .border(2.0, ring_border);

            if is_selected {
                ring = ring.child(div().w(8.0).h(8.0).rounded(4.0).flex_shrink(0.0).bg(
                    if opt_disabled {
                        theme.muted
                    } else {
                        theme.accent
                    },
                ));
            }

            let mut item = div()
                .flex_row()
                .items_center()
                .gap(8.0)
                .accessibility(
                    Accessibility::new(AccessibilityRole::RadioButton)
                        .label(opt.label.as_str())
                        .checked(is_selected)
                        .disabled(opt_disabled),
                )
                .child(ring)
                .child(text(opt.label.clone()).size(13.5).color(if opt_disabled {
                    theme.muted
                } else {
                    theme.text
                }));

            if let Some(key) = opt.key.clone() {
                item = item.key(key);
            }

            if opt_disabled {
                item = item.cursor(CursorIcon::NotAllowed);
            } else {
                let click_model = self.model.clone();
                let change_cb = self.on_change.clone();
                item = item.cursor(CursorIcon::Pointer).on_raw_click(
                    move |ev, control, window, cx| {
                        if ev.button != PointerButton::Left {
                            return;
                        }
                        window.focus(focus_id);
                        let mut changed = false;
                        click_model.update(cx, |m, cx| {
                            changed = m.select_in_range(index, count, cx);
                        });
                        if changed && let Some(cb) = change_cb.as_ref() {
                            cb.invoke(index, Some(control), window, cx);
                        }
                        control.stop_propagation();
                    },
                );
            }

            children.push(item.into_any_element());
        }

        let mut semantic =
            Accessibility::new(AccessibilityRole::RadioGroup).disabled(self.disabled);
        if let Some(label) = self.label.as_ref() {
            semantic = semantic.label(label.as_str());
        }

        let mut group = if self.horizontal {
            div().flex_row().items_center()
        } else {
            div().flex_col().items_start()
        }
        .gap(self.gap)
        .accessibility(semantic)
        .key_context("RadioGroup");

        if let Some(key) = self.key.clone() {
            group = group.key(key);
        }

        if !self.disabled {
            let key_model = self.model.clone();
            let key_change_cb = self.on_change.clone();
            group = group.track_focus(focus_id).on_raw_key_down(
                move |ev: &KeyDownEvent, control, window, cx| {
                    let next = match ev.key {
                        InputKey::ArrowDown | InputKey::ArrowRight => {
                            let mut picked = None;
                            key_model.update(cx, |m, cx| {
                                picked = m.select_next_enabled(&enabled_mask, cx);
                            });
                            picked
                        }
                        InputKey::ArrowUp | InputKey::ArrowLeft => {
                            let mut picked = None;
                            key_model.update(cx, |m, cx| {
                                picked = m.select_prev_enabled(&enabled_mask, cx);
                            });
                            picked
                        }
                        InputKey::Home => {
                            let mut picked = None;
                            key_model.update(cx, |m, cx| {
                                picked = m.select_first_enabled(&enabled_mask, cx);
                            });
                            picked
                        }
                        InputKey::End => {
                            let mut picked = None;
                            key_model.update(cx, |m, cx| {
                                picked = m.select_last_enabled(&enabled_mask, cx);
                            });
                            picked
                        }
                        _ => return,
                    };
                    if let (Some(idx), Some(cb)) = (next, key_change_cb.as_ref()) {
                        cb.invoke(idx, Some(control), window, cx);
                    }
                    control.stop_propagation();
                    control.prevent_default();
                },
            );
        }

        group.children(children).into_any_element()
    }
}

/// Layout state carried by [`RadioGroup`].
pub struct RadioGroupLayoutState {
    inner: AnyElement,
}

impl UiElement for RadioGroup {
    type RequestLayoutState = RadioGroupLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_element(window, cx);
        let el = inner.request_layout(window, cx);
        (el, RadioGroupLayoutState { inner })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
    use crate::runtime::view::{IntoNode, Node, Ui, View};
    use meneau_core::{InputEvent, KeyState, Modifiers, Size};

    #[test]
    fn model_navigation_wraps_and_emits_events() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| RadioGroupModel::new(None, cx).with_count(3));
        let events = cx.new_entity(|cx| {
            cx.subscribe(&model, |log: &mut Vec<RadioGroupEvent>, _, ev, _| {
                log.push(*ev);
            })
            .expect("radio group subscription")
            .detach();
            Vec::<RadioGroupEvent>::new()
        });

        model.update(&mut cx, |m, cx| {
            assert_eq!(m.select_next(cx), Some(0));
            assert_eq!(m.select_next(cx), Some(1));
            assert_eq!(m.select_next(cx), Some(2));
            assert_eq!(m.select_next(cx), Some(0));
            assert_eq!(m.select_prev(cx), Some(2));
            assert!(!m.select(2, cx));
            assert!(!m.select(99, cx));
        });

        assert_eq!(model.read(&cx).and_then(|m| m.selected()), Some(2));
        assert_eq!(
            events.read(&cx).map(Vec::as_slice),
            Some(
                &[
                    RadioGroupEvent::Changed(0),
                    RadioGroupEvent::Changed(1),
                    RadioGroupEvent::Changed(2),
                    RadioGroupEvent::Changed(0),
                    RadioGroupEvent::Changed(2),
                ][..]
            )
        );
    }

    #[test]
    fn radio_group_renders_semantics_and_handles_keyboard_navigation() {
        struct RadioHost {
            model: Entity<RadioGroupModel>,
            standalone_selected: bool,
        }

        impl View for RadioHost {
            fn view(&self, ui: &Ui<'_, Self>) -> Node {
                let on_pick = ui.action(|this, tx| {
                    this.standalone_selected = true;
                    tx.notify();
                });
                div()
                    .flex_col()
                    .gap(8.0)
                    .child(
                        radio_group(&self.model)
                            .key("theme-group")
                            .label("Theme")
                            .options(["Light", "Dark", "System"]),
                    )
                    .child(
                        radio("Standalone", self.standalone_selected)
                            .key("standalone")
                            .on_select(on_pick),
                    )
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| RadioGroupModel::new(Some(0), cx));
        let focus = model.read(&cx).expect("model").focus_id();
        let host = cx.new_entity(|_| RadioHost {
            model: model.clone(),
            standalone_selected: false,
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(320.0, 240.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let group_node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::RadioGroup)
            .expect("radio group node");
        assert_eq!(group_node.label.as_deref(), Some("Theme"));
        let radios: Vec<_> = group_node
            .iter()
            .filter(|n| n.role == AccessibilityRole::RadioButton)
            .collect();
        assert_eq!(radios.len(), 3);
        assert_eq!(radios[0].checked, Some(true));
        assert_eq!(radios[1].checked, Some(false));

        window.focus(focus);
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::ArrowDown,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).and_then(|m| m.selected()), Some(1));

        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::ArrowUp,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).and_then(|m| m.selected()), Some(0));
    }

    #[test]
    fn radio_group_model_handles_usize_max_without_overflow() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| RadioGroupModel::new(Some(0), cx).with_count(usize::MAX));
        model.update(&mut cx, |m, cx| {
            assert_eq!(m.select_prev(cx), Some(usize::MAX - 1));
            assert_eq!(m.select_next(cx), Some(0));
            assert_eq!(m.select_next(cx), Some(1));
            assert_eq!(m.select_prev(cx), Some(0));
        });
        let sig = model.read(&cx).expect("model").selected_signal();
        assert_eq!(sig.get(&cx), Some(Some(0)));
    }

    #[test]
    fn radio_group_build_does_not_clobber_model_count_and_ignores_right_click() {
        use meneau_core::{ClickCount, Point, PointerEvent};

        struct Host {
            model: Entity<RadioGroupModel>,
            standalone_clicks: usize,
        }
        impl View for Host {
            fn view(&self, ui: &Ui<'_, Self>) -> Node {
                let on_pick = ui.action(|this, tx| {
                    this.standalone_clicks += 1;
                    tx.notify();
                });
                div()
                    .flex_col()
                    .gap(8.0)
                    .child(radio_group(&self.model).options(["A", "B"]))
                    .child(radio("Solo", false).on_select(on_pick))
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| RadioGroupModel::new(Some(0), cx).with_count(5));
        let host = cx.new_entity(|_| Host {
            model: model.clone(),
            standalone_clicks: 0,
        });
        let root = AnyView::from_view(host.clone());
        let mut window = WindowContext::new(Size::new(320.0, 200.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        // Building a 2-option RadioGroup must NOT clobber model.count() (5).
        assert_eq!(model.read(&cx).map(RadioGroupModel::count), Some(5));

        // Right-clicking option "B" and standalone "Solo" must NOT select them.
        let a11y = window.accessibility().expect("a11y").clone();
        for label in ["B", "Solo"] {
            let btn = a11y
                .root
                .iter()
                .find(|n| {
                    n.role == AccessibilityRole::RadioButton && n.label.as_deref() == Some(label)
                })
                .expect("radio button");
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
        }
        assert_eq!(model.read(&cx).and_then(RadioGroupModel::selected), Some(0));
        assert_eq!(host.read(&cx).expect("host").standalone_clicks, 0);
    }
}
