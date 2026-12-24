//! Interactive, theme-aware hierarchical [`Tree`] built on [`UiElement`],
//! [`Entity<TreeModel>`], and `Tree` / `TreeItem` accessibility semantics.
//!
//! Features:
//! - Flat depth-annotated items with automatic descendant hiding when collapsed
//! - Expand/collapse disclosure chevrons (`▾`/`▸`) + assistive `Expand`/`Collapse` actions
//! - Full keyboard navigation (`ArrowDown`/`ArrowUp`, `ArrowRight` expand/descend,
//!   `ArrowLeft` collapse/ascend, `Home`/`End`, `Enter`/`Space`)
//! - Typed [`TreeEvent`] notifications for selection, expansion toggles, and activation

use std::collections::HashMap;

use meneau_core::{
    A11yActionKind, Accessibility, AccessibilityRole, Color, CursorIcon, Element, InputKey,
    LayoutNode, Pixels, PointerButton, Rect, Scene,
};

use crate::runtime::element::{
    AnyElement, FocusId, InteractKey, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div,
    text,
};
use crate::runtime::store::{AppContext, Entity, EntityContext, EventEmitter, SharedString};
use crate::runtime::transaction::UiAction;

const DEFAULT_INDENT: f32 = 16.0;

/// One row item inside a [`TreeModel`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct TreeItem {
    id: SharedString,
    label: SharedString,
    depth: usize,
    expandable: bool,
    expanded: bool,
    disabled: bool,
}

impl TreeItem {
    /// Creates a leaf tree item at depth `0` with stable identifier `id` and display `label`.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            depth: 0,
            expandable: false,
            expanded: false,
            disabled: false,
        }
    }

    /// Sets the zero-based nesting depth of this item.
    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    /// Marks whether this item can be expanded to reveal nested descendants.
    pub fn expandable(mut self, expandable: bool) -> Self {
        self.expandable = expandable;
        self
    }

    /// Sets whether this item's children are currently expanded.
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Disables selection and interaction for this item.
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

    /// Returns the zero-based nesting depth.
    pub const fn item_depth(&self) -> usize {
        self.depth
    }

    /// Returns whether this item has expandable children.
    pub const fn is_expandable(&self) -> bool {
        self.expandable
    }

    /// Returns whether this item is currently expanded.
    pub const fn is_expanded(&self) -> bool {
        self.expanded
    }

    /// Returns whether this item is disabled.
    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }
}

/// Typed events emitted by [`TreeModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TreeEvent {
    /// The selected item changed to the item with the given identifier.
    Selected(SharedString),
    /// An expandable item was expanded or collapsed.
    Toggled {
        /// Identifier of the toggled item.
        id: SharedString,
        /// New expansion state (`true` when expanded).
        expanded: bool,
    },
    /// An item was activated via `Enter` or double-click.
    Activated(SharedString),
}

/// Stateful model for a [`Tree`], owned by an [`Entity<TreeModel>`].
pub struct TreeModel {
    items: Vec<TreeItem>,
    cached_visible: Vec<usize>,
    visible_indices_by_id: HashMap<String, Vec<usize>>,
    visible_occurrence_rank: Vec<usize>,
    selected: Option<usize>,
    selected_id: Option<SharedString>,
    focus: FocusId,
}

impl EventEmitter<TreeEvent> for TreeModel {}

impl TreeModel {
    /// Creates a new tree model with `items` and no initial selection.
    pub fn new(items: Vec<TreeItem>, _cx: &mut EntityContext<'_, Self>) -> Self {
        let mut model = Self {
            items,
            cached_visible: Vec::new(),
            visible_indices_by_id: HashMap::new(),
            visible_occurrence_rank: Vec::new(),
            selected: None,
            selected_id: None,
            focus: FocusId::new(),
        };
        model.rebuild_visible_cache();
        model
    }

    fn rebuild_visible_cache(&mut self) {
        self.cached_visible.clear();
        self.visible_indices_by_id.clear();
        self.visible_occurrence_rank.clear();
        self.visible_occurrence_rank.resize(self.items.len(), 0);

        let mut collapsed_depth: Option<usize> = None;
        for (idx, item) in self.items.iter().enumerate() {
            if let Some(cd) = collapsed_depth {
                if item.depth > cd {
                    continue;
                }
                collapsed_depth = None;
            }
            self.cached_visible.push(idx);
            let entry = if let Some(entry) = self.visible_indices_by_id.get_mut(item.id.as_str()) {
                entry
            } else {
                self.visible_indices_by_id
                    .entry(item.id.as_str().to_owned())
                    .or_default()
            };
            let rank = entry.len();
            entry.push(idx);
            if let Some(slot) = self.visible_occurrence_rank.get_mut(idx) {
                *slot = rank;
            }
            if item.expandable && !item.expanded {
                collapsed_depth = Some(item.depth);
            }
        }
    }

    /// Returns the stable [`FocusId`] used for keyboard navigation.
    pub const fn focus_id(&self) -> FocusId {
        self.focus
    }

    /// Replaces the tree items and reconciles selection by stable node ID
    /// against currently visible, enabled items.
    pub fn set_items(&mut self, items: Vec<TreeItem>, cx: &mut EntityContext<'_, Self>) {
        let prev_rank = self
            .selected
            .and_then(|idx| self.visible_occurrence_rank.get(idx).copied())
            .unwrap_or(0);
        let prev_id = self.selected_id.clone().or_else(|| {
            self.selected
                .and_then(|idx| self.items.get(idx))
                .map(|item| item.id.clone())
        });
        self.items = items;
        self.rebuild_visible_cache();
        let resolved = prev_id.as_ref().and_then(|id| {
            self.resolve_visible_index(id.as_str(), prev_rank)
                .filter(|&idx| self.items.get(idx).is_some_and(|i| !i.disabled))
                .or_else(|| {
                    self.visible_indices_by_id
                        .get(id.as_str())
                        .and_then(|indices| {
                            indices
                                .iter()
                                .copied()
                                .find(|&idx| self.items.get(idx).is_some_and(|i| !i.disabled))
                        })
                })
        });
        if let (Some(id), Some(new_idx)) = (prev_id, resolved) {
            self.selected = Some(new_idx);
            self.selected_id = Some(id);
        } else {
            self.selected = None;
            self.selected_id = None;
        }
        cx.notify();
    }

    /// Returns all items (including collapsed descendants).
    pub fn items(&self) -> &[TreeItem] {
        &self.items
    }

    /// Returns the indices of all currently visible items (excluding descendants
    /// of collapsed ancestors).
    pub fn visible_indices(&self) -> Vec<usize> {
        self.cached_visible.clone()
    }

    /// Returns the currently selected item index, if any.
    pub const fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Returns the identifier of the currently selected item, if any.
    pub fn selected_id(&self) -> Option<&SharedString> {
        self.selected
            .and_then(|idx| self.items.get(idx))
            .map(|item| &item.id)
    }

    /// Resolves the live index of the currently visible item with identifier `id`.
    ///
    /// Returns `None` if no item matches `id` or if the matching item is hidden
    /// beneath a collapsed ancestor.
    pub fn visible_index_by_id(&self, id: &str) -> Option<usize> {
        self.visible_indices_by_id
            .get(id)
            .and_then(|indices| indices.first().copied())
    }

    fn resolve_visible_index(&self, id: &str, occurrence_rank: usize) -> Option<usize> {
        self.visible_indices_by_id
            .get(id)
            .and_then(|indices| indices.get(occurrence_rank).copied())
    }

    fn is_visible(&self, index: usize) -> bool {
        self.cached_visible.binary_search(&index).is_ok()
    }

    /// Selects the item at `index`, emitting [`TreeEvent::Selected`] when changed.
    ///
    /// Ignores out-of-range, hidden, or disabled items.
    pub fn select(&mut self, index: usize, cx: &mut EntityContext<'_, Self>) -> bool {
        let Some(item) = self.items.get(index) else {
            return false;
        };
        if item.disabled || self.selected == Some(index) || !self.is_visible(index) {
            return false;
        }
        let id = item.id.clone();
        self.selected = Some(index);
        self.selected_id = Some(id.clone());
        cx.emit(TreeEvent::Selected(id));
        cx.notify();
        true
    }

    /// Toggles expansion for an expandable item at `index`, emitting [`TreeEvent::Toggled`].
    ///
    /// If collapsing hides the currently selected descendant, selection moves up to `index`.
    pub fn toggle(&mut self, index: usize, cx: &mut EntityContext<'_, Self>) -> bool {
        if !self.is_visible(index) {
            return false;
        }
        let Some(item) = self.items.get_mut(index) else {
            return false;
        };
        if !item.expandable || item.disabled {
            return false;
        }
        item.expanded = !item.expanded;
        let expanded = item.expanded;
        let id = item.id.clone();
        self.rebuild_visible_cache();
        cx.emit(TreeEvent::Toggled {
            id: id.clone(),
            expanded,
        });
        if !expanded
            && let Some(sel) = self.selected
            && !self.is_visible(sel)
        {
            self.selected = Some(index);
            self.selected_id = Some(id.clone());
            cx.emit(TreeEvent::Selected(id));
        }
        cx.notify();
        true
    }

    /// Activates the item at `index`, selecting it first if needed and emitting [`TreeEvent::Activated`].
    ///
    /// Ignores out-of-range, hidden, or disabled items.
    pub fn activate(&mut self, index: usize, cx: &mut EntityContext<'_, Self>) {
        let Some(item) = self.items.get(index) else {
            return;
        };
        if item.disabled || !self.is_visible(index) {
            return;
        }
        let id = item.id.clone();
        if self.selected != Some(index) {
            self.selected = Some(index);
            self.selected_id = Some(id.clone());
            cx.emit(TreeEvent::Selected(id.clone()));
        }
        cx.emit(TreeEvent::Activated(id));
        cx.notify();
    }

    /// Moves selection to the next enabled visible item.
    pub fn select_next(&mut self, cx: &mut EntityContext<'_, Self>) {
        if self.cached_visible.is_empty() {
            return;
        }
        let start = match self
            .selected
            .and_then(|sel| self.cached_visible.binary_search(&sel).ok())
        {
            Some(pos) => pos + 1,
            None => 0,
        };
        if let Some(&idx) = self
            .cached_visible
            .iter()
            .skip(start)
            .find(|&&idx| self.items.get(idx).is_some_and(|item| !item.disabled))
        {
            self.select(idx, cx);
        }
    }

    /// Moves selection to the previous enabled visible item.
    pub fn select_prev(&mut self, cx: &mut EntityContext<'_, Self>) {
        if self.cached_visible.is_empty() {
            return;
        }
        let end = match self
            .selected
            .and_then(|sel| self.cached_visible.binary_search(&sel).ok())
        {
            Some(pos) => pos,
            None => self.cached_visible.len(),
        };
        if let Some(&idx) = self
            .cached_visible
            .get(..end)
            .into_iter()
            .flatten()
            .rev()
            .find(|&&idx| self.items.get(idx).is_some_and(|item| !item.disabled))
        {
            self.select(idx, cx);
        }
    }

    /// Selects the first enabled visible item.
    pub fn select_first(&mut self, cx: &mut EntityContext<'_, Self>) {
        if let Some(&idx) = self
            .cached_visible
            .iter()
            .find(|&&idx| self.items.get(idx).is_some_and(|item| !item.disabled))
        {
            self.select(idx, cx);
        }
    }

    /// Selects the last enabled visible item.
    pub fn select_last(&mut self, cx: &mut EntityContext<'_, Self>) {
        if let Some(&idx) = self
            .cached_visible
            .iter()
            .rev()
            .find(|&&idx| self.items.get(idx).is_some_and(|item| !item.disabled))
        {
            self.select(idx, cx);
        }
    }

    /// Expands the selected item when collapsed, or descends to its first visible child
    /// when already expanded.
    pub fn expand_or_descend(&mut self, cx: &mut EntityContext<'_, Self>) {
        let Some(sel) = self.selected else {
            self.select_first(cx);
            return;
        };
        let Some((expandable, expanded, depth)) = self
            .items
            .get(sel)
            .map(|i| (i.expandable, i.expanded, i.depth))
        else {
            return;
        };
        if expandable && !expanded {
            self.toggle(sel, cx);
            return;
        }
        if expandable
            && expanded
            && let Ok(pos) = self.cached_visible.binary_search(&sel)
            && let Some(&next_idx) = self.cached_visible.get(pos + 1)
            && self
                .items
                .get(next_idx)
                .is_some_and(|child| child.depth > depth && !child.disabled)
        {
            self.select(next_idx, cx);
        }
    }

    /// Collapses the selected item when expanded, or ascends to its nearest parent item.
    pub fn collapse_or_ascend(&mut self, cx: &mut EntityContext<'_, Self>) {
        let Some(sel) = self.selected else {
            return;
        };
        let Some((expandable, expanded, depth)) = self
            .items
            .get(sel)
            .map(|i| (i.expandable, i.expanded, i.depth))
        else {
            return;
        };
        if expandable && expanded {
            self.toggle(sel, cx);
            return;
        }
        if depth > 0 {
            for parent_idx in (0..sel).rev() {
                if let Some(candidate) = self.items.get(parent_idx)
                    && candidate.depth < depth
                    && !candidate.disabled
                {
                    self.select(parent_idx, cx);
                    return;
                }
            }
        }
    }
}

/// Creates a theme-aware, keyboard-navigable [`Tree`] bound to `model`.
pub fn tree(model: &Entity<TreeModel>) -> Tree {
    Tree::new(model.clone())
}

/// Interactive hierarchical tree element (`UiElement`).
#[must_use]
pub struct Tree {
    key: Option<InteractKey>,
    label: Option<SharedString>,
    model: Entity<TreeModel>,
    indent: f32,
    width: Option<Pixels>,
    height: Option<Pixels>,
    width_full: bool,
    height_full: bool,
}

impl Tree {
    /// Creates a new tree bound to `model`.
    pub fn new(model: Entity<TreeModel>) -> Self {
        Self {
            key: None,
            label: None,
            model,
            indent: DEFAULT_INDENT,
            width: None,
            height: None,
            width_full: false,
            height_full: false,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the accessible name of the tree.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets horizontal indentation per nesting level in logical pixels (defaults to `16.0`).
    pub fn indent(mut self, indent: f32) -> Self {
        self.indent = if indent.is_finite() {
            indent.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Sets a fixed logical width for the tree.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.width_full = false;
        self
    }

    /// Sets a fixed logical height for the tree.
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.height = Some(height.into());
        self.height_full = false;
        self
    }

    /// Stretches tree width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_full = true;
        self
    }

    /// Stretches tree height to 100% of parent.
    pub fn h_full(mut self) -> Self {
        self.height = None;
        self.height_full = true;
        self
    }

    /// Stretches tree width and height to 100% of parent.
    pub fn size_full(self) -> Self {
        self.w_full().h_full()
    }

    /// Binds a view-scoped [`UiAction`] receiving [`TreeEvent`] emissions from the underlying [`TreeModel`].
    pub fn on_event(self, action: UiAction<TreeEvent>) -> BoundTree {
        BoundTree {
            inner: self,
            on_event: action,
        }
    }

    fn build_tree(&self, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let Some((items, selected, focus_id, visible_indices, occurrence_ranks)) =
            self.model.read(cx).map(|m| {
                (
                    m.items.clone(),
                    m.selected,
                    m.focus,
                    m.cached_visible.clone(),
                    m.visible_occurrence_rank.clone(),
                )
            })
        else {
            return div().into_any_element();
        };

        let mut rows: Vec<AnyElement> = Vec::with_capacity(visible_indices.len());
        for idx in visible_indices {
            let Some(item) = items.get(idx) else {
                continue;
            };
            let item_rank = occurrence_ranks.get(idx).copied().unwrap_or(0);
            let is_selected = selected == Some(idx) && !item.disabled;
            let mut semantic = Accessibility::new(AccessibilityRole::TreeItem)
                .label(item.label.as_str())
                .selected(is_selected)
                .disabled(item.disabled);
            if item.expandable {
                semantic = semantic.expanded(item.expanded);
            }

            let left_pad = 8.0 + self.indent * (item.depth as f32);
            let chevron_glyph = if !item.expandable {
                " "
            } else if item.expanded {
                "▾"
            } else {
                "▸"
            };

            let mut chevron = div()
                .w(16.0)
                .h(16.0)
                .items_center()
                .justify_center()
                .rounded(3.0)
                .child(text(chevron_glyph).size(11.0).color(if item.disabled {
                    theme.muted.with_alpha(120)
                } else if is_selected {
                    theme.on_selected
                } else {
                    theme.muted
                }));

            if item.expandable && !item.disabled {
                let toggle_model = self.model.clone();
                let toggle_id = item.id.clone();
                chevron = chevron
                    .cursor(CursorIcon::Pointer)
                    .hover_bg(theme.hover)
                    .on_raw_click(move |ev, control, window, cx| {
                        if ev.button != PointerButton::Left {
                            return;
                        }
                        window.focus(focus_id);
                        toggle_model.update(cx, |m, cx| {
                            if let Some(live_idx) =
                                m.resolve_visible_index(toggle_id.as_str(), item_rank)
                            {
                                m.toggle(live_idx, cx);
                            }
                        });
                        control.stop_propagation();
                    });
            }

            let mut row =
                div()
                    .interact_key(item.id.as_str())
                    .accessibility(semantic)
                    .flex_row()
                    .items_center()
                    .gap(4.0)
                    .padding(meneau_core::Edges::new(4.0, 8.0, 4.0, left_pad))
                    .rounded(4.0)
                    .bg(if is_selected {
                        theme.selected
                    } else {
                        Color::TRANSPARENT
                    })
                    .child(chevron)
                    .child(text(item.label.clone()).size(13.0).truncate().color(
                        if item.disabled {
                            theme.muted.with_alpha(120)
                        } else if is_selected {
                            theme.on_selected
                        } else {
                            theme.text
                        },
                    ));

            if item.disabled {
                row = row.cursor(CursorIcon::NotAllowed);
            } else {
                if !is_selected {
                    row = row.hover_bg(theme.hover);
                }
                let click_model = self.model.clone();
                let click_id = item.id.clone();
                let a11y_model = self.model.clone();
                let a11y_id = item.id.clone();
                row = row
                    .cursor(CursorIcon::Pointer)
                    .on_raw_accessibility_action(false, move |action, _w, cx| match action {
                        A11yActionKind::Expand => {
                            let mut handled = false;
                            a11y_model.update(cx, |m, cx| {
                                if let Some(live_idx) =
                                    m.resolve_visible_index(a11y_id.as_str(), item_rank)
                                    && m.items
                                        .get(live_idx)
                                        .is_some_and(|i| i.expandable && !i.expanded && !i.disabled)
                                {
                                    handled = m.toggle(live_idx, cx);
                                }
                            });
                            handled
                        }
                        A11yActionKind::Collapse => {
                            let mut handled = false;
                            a11y_model.update(cx, |m, cx| {
                                if let Some(live_idx) =
                                    m.resolve_visible_index(a11y_id.as_str(), item_rank)
                                    && m.items
                                        .get(live_idx)
                                        .is_some_and(|i| i.expandable && i.expanded && !i.disabled)
                                {
                                    handled = m.toggle(live_idx, cx);
                                }
                            });
                            handled
                        }
                        _ => false,
                    })
                    .on_raw_click(move |ev, control, window, cx| {
                        if ev.button != PointerButton::Left {
                            return;
                        }
                        window.focus(focus_id);
                        if ev.click_count.is_double() {
                            click_model.update(cx, |m, cx| {
                                if let Some(live_idx) =
                                    m.resolve_visible_index(click_id.as_str(), item_rank)
                                {
                                    let is_expandable = m
                                        .items
                                        .get(live_idx)
                                        .is_some_and(|i| i.expandable && !i.disabled);
                                    if is_expandable {
                                        m.toggle(live_idx, cx);
                                    }
                                    if let Some(after_idx) =
                                        m.resolve_visible_index(click_id.as_str(), item_rank)
                                    {
                                        m.activate(after_idx, cx);
                                    }
                                }
                            });
                        } else {
                            click_model.update(cx, |m, cx| {
                                if let Some(live_idx) =
                                    m.resolve_visible_index(click_id.as_str(), item_rank)
                                {
                                    m.select(live_idx, cx);
                                }
                            });
                        }
                        control.stop_propagation();
                    });
            }

            rows.push(row.into_any_element());
        }

        let key_model = self.model.clone();
        let mut tree_semantic = Accessibility::new(AccessibilityRole::Tree);
        if let Some(ref label) = self.label {
            tree_semantic = tree_semantic.label(label.as_str());
        }

        let mut root = div()
            .flex_col()
            .gap(2.0)
            .p(4.0)
            .bg(theme.background)
            .border(1.0, theme.border)
            .rounded(6.0)
            .track_focus(focus_id)
            .key_context("Tree")
            .accessibility(tree_semantic)
            .on_raw_key_down(
                move |ev: &KeyDownEvent, control, _window, cx| match ev.key {
                    InputKey::ArrowDown => {
                        key_model.update(cx, |m, cx| m.select_next(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::ArrowUp => {
                        key_model.update(cx, |m, cx| m.select_prev(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::ArrowRight => {
                        key_model.update(cx, |m, cx| m.expand_or_descend(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::ArrowLeft => {
                        key_model.update(cx, |m, cx| m.collapse_or_ascend(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::Home => {
                        key_model.update(cx, |m, cx| m.select_first(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::End => {
                        key_model.update(cx, |m, cx| m.select_last(cx));
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::Enter => {
                        let sel = key_model.read(cx).and_then(|m| m.selected);
                        if let Some(idx) = sel {
                            key_model.update(cx, |m, cx| m.activate(idx, cx));
                            control.stop_propagation();
                            control.prevent_default();
                        }
                    }
                    InputKey::Space => {
                        let sel = key_model.read(cx).and_then(|m| {
                            m.selected
                                .and_then(|idx| m.items.get(idx).map(|i| (idx, i.expandable)))
                        });
                        if let Some((idx, expandable)) = sel {
                            key_model.update(cx, |m, cx| {
                                if expandable {
                                    m.toggle(idx, cx);
                                } else {
                                    m.activate(idx, cx);
                                }
                            });
                            control.stop_propagation();
                            control.prevent_default();
                        }
                    }
                    _ => {}
                },
            )
            .children(rows);

        if let Some(key) = self.key.clone() {
            root = root.key(key);
        }
        if let Some(w) = self.width {
            root = root.w(w);
        } else if self.width_full {
            root = root.w_full();
        }
        if let Some(h) = self.height {
            root = root.h(h);
        } else if self.height_full {
            root = root.h_full();
        }

        root.into_any_element()
    }
}

/// Layout state carried by [`Tree`].
pub struct TreeLayoutState {
    inner: AnyElement,
}

impl UiElement for Tree {
    type RequestLayoutState = TreeLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_tree(cx);
        let el = inner.request_layout(window, cx);
        (el, TreeLayoutState { inner })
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

/// Action-bound [`Tree`] element returned by [`Tree::on_event`].
#[must_use]
pub struct BoundTree {
    inner: Tree,
    on_event: UiAction<TreeEvent>,
}

impl BoundTree {
    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.inner = self.inner.key(key);
        self
    }

    /// Sets the accessible name of the tree.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.inner = self.inner.label(label);
        self
    }

    /// Sets horizontal indentation per nesting level in logical pixels (defaults to `16.0`).
    pub fn indent(mut self, indent: f32) -> Self {
        self.inner = self.inner.indent(indent);
        self
    }

    /// Sets a fixed logical width for the tree.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.inner = self.inner.w(width);
        self
    }

    /// Sets a fixed logical height for the tree.
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.inner = self.inner.h(height);
        self
    }

    /// Stretches tree width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.inner = self.inner.w_full();
        self
    }

    /// Stretches tree height to 100% of parent.
    pub fn h_full(mut self) -> Self {
        self.inner = self.inner.h_full();
        self
    }

    /// Stretches tree width and height to 100% of parent.
    pub fn size_full(mut self) -> Self {
        self.inner = self.inner.size_full();
        self
    }

    /// Replaces the view-scoped [`UiAction`] receiving [`TreeEvent`] emissions.
    pub fn on_event(mut self, action: UiAction<TreeEvent>) -> Self {
        self.on_event = action;
        self
    }
}

impl UiElement for BoundTree {
    type RequestLayoutState = TreeLayoutState;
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

    fn sample_tree(cx: &mut AppContext) -> Entity<TreeModel> {
        let items = vec![
            TreeItem::new("src", "src")
                .depth(0)
                .expandable(true)
                .expanded(false),
            TreeItem::new("main", "main.rs").depth(1),
            TreeItem::new("lib", "lib.rs").depth(1),
            TreeItem::new("cargo", "Cargo.toml").depth(0),
        ];
        cx.new_entity(|cx| TreeModel::new(items, cx))
    }

    #[test]
    fn collapsed_descendants_are_hidden_until_expanded() {
        let mut cx = AppContext::new();
        let model = sample_tree(&mut cx);
        let visible = model
            .read(&cx)
            .map(TreeModel::visible_indices)
            .unwrap_or_default();
        assert_eq!(visible, vec![0, 3]);

        model.update(&mut cx, |m, cx| {
            m.select(0, cx);
            m.expand_or_descend(cx);
        });
        let visible = model
            .read(&cx)
            .map(TreeModel::visible_indices)
            .unwrap_or_default();
        assert_eq!(visible, vec![0, 1, 2, 3]);

        // Second expand_or_descend moves into first child.
        model.update(&mut cx, |m, cx| m.expand_or_descend(cx));
        assert_eq!(
            model
                .read(&cx)
                .and_then(TreeModel::selected_id)
                .map(SharedString::as_str),
            Some("main")
        );

        // collapse_or_ascend from a leaf ascends to its parent.
        model.update(&mut cx, |m, cx| m.collapse_or_ascend(cx));
        assert_eq!(model.read(&cx).and_then(TreeModel::selected), Some(0));

        // Second collapse_or_ascend collapses the parent.
        model.update(&mut cx, |m, cx| m.collapse_or_ascend(cx));
        let visible = model
            .read(&cx)
            .map(TreeModel::visible_indices)
            .unwrap_or_default();
        assert_eq!(visible, vec![0, 3]);
    }

    #[test]
    fn tree_element_builds_only_visible_rows() {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(260.0, 200.0), 1.0);
        let model = sample_tree(&mut cx);
        let mut widget = tree(&model).key("project").label("Project").indent(14.0);
        let (el, _state) = widget.request_layout(&mut window, &mut cx);
        assert_eq!(el.children.len(), 2);
    }

    #[test]
    fn set_items_reconciles_by_id_and_hidden_descendants_cannot_be_selected_or_activated() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut cx = AppContext::new();
        let model = sample_tree(&mut cx);
        let events = Rc::new(RefCell::new(Vec::<TreeEvent>::new()));
        let events_sub = Rc::clone(&events);
        let _sub = cx.subscribe(&model, move |ev: &TreeEvent, _cx| {
            events_sub.borrow_mut().push(ev.clone());
        });

        // Hidden child index 1 ("main") cannot be selected or activated while "src" is collapsed.
        model.update(&mut cx, |m, cx| {
            assert!(!m.select(1, cx));
            m.activate(1, cx);
        });
        assert_eq!(model.read(&cx).and_then(TreeModel::selected), None);
        assert!(events.borrow().is_empty());

        // Expand "src" and select "lib" (index 2).
        model.update(&mut cx, |m, cx| {
            assert!(m.toggle(0, cx));
            assert!(m.select(2, cx));
        });
        assert_eq!(
            model
                .read(&cx)
                .and_then(TreeModel::selected_id)
                .map(SharedString::as_str),
            Some("lib")
        );

        // Updating items with "lib" moved to a new index keeps "lib" selected by stable ID.
        model.update(&mut cx, |m, cx| {
            m.set_items(
                vec![
                    TreeItem::new("readme", "README.md").depth(0),
                    TreeItem::new("src", "src")
                        .depth(0)
                        .expandable(true)
                        .expanded(true),
                    TreeItem::new("main", "main.rs").depth(1),
                    TreeItem::new("lib", "lib.rs").depth(1),
                ],
                cx,
            );
        });
        assert_eq!(model.read(&cx).and_then(TreeModel::selected), Some(3));
        assert_eq!(
            model
                .read(&cx)
                .and_then(TreeModel::selected_id)
                .map(SharedString::as_str),
            Some("lib")
        );

        // Updating items with "src" collapsed clears selection rather than leaving hidden "lib" selected.
        model.update(&mut cx, |m, cx| {
            m.set_items(
                vec![
                    TreeItem::new("readme", "README.md").depth(0),
                    TreeItem::new("src", "src")
                        .depth(0)
                        .expandable(true)
                        .expanded(false),
                    TreeItem::new("main", "main.rs").depth(1),
                    TreeItem::new("lib", "lib.rs").depth(1),
                ],
                cx,
            );
        });
        assert_eq!(model.read(&cx).and_then(TreeModel::selected), None);
        assert_eq!(model.read(&cx).and_then(TreeModel::selected_id), None);
    }

    #[test]
    fn row_closures_resolve_by_stable_id_after_reordering_or_removal() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};
        use meneau_core::{
            A11yAction, ClickCount, InputEvent, Point, PointerContact, PointerEvent, PointerId,
        };

        struct TreeHost {
            model: Entity<TreeModel>,
        }
        impl View for TreeHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                tree(&self.model).w(240.0).h(200.0).into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| {
            TreeModel::new(
                vec![
                    TreeItem::new("alpha", "Alpha")
                        .depth(0)
                        .expandable(true)
                        .expanded(false),
                    TreeItem::new("alpha_child", "Alpha Child").depth(1),
                    TreeItem::new("beta", "Beta").depth(0),
                ],
                cx,
            )
        });
        let host = cx.new_entity(|_| TreeHost {
            model: model.clone(),
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(260.0, 220.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y").clone();
        let alpha_node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::TreeItem && n.label.as_deref() == Some("Alpha"))
            .expect("Alpha node")
            .clone();
        let beta_node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::TreeItem && n.label.as_deref() == Some("Beta"))
            .expect("Beta node")
            .clone();

        // Reorder items BEFORE re-rendering so "beta" moves from index 2 to index 0,
        // and "alpha" moves from index 0 to index 1.
        model.update(&mut cx, |m, cx| {
            m.set_items(
                vec![
                    TreeItem::new("beta", "Beta").depth(0),
                    TreeItem::new("alpha", "Alpha")
                        .depth(0)
                        .expandable(true)
                        .expanded(false),
                    TreeItem::new("alpha_child", "Alpha Child").depth(1),
                ],
                cx,
            );
        });

        // Clicking the previously rendered "Beta" row hits its captured closure ->
        // must select "beta" at its NEW index 0, not index 2 ("alpha_child").
        let beta_pt = Point::new(
            beta_node.rect.x + beta_node.rect.width * 0.5,
            beta_node.rect.y + beta_node.rect.height * 0.5,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: beta_pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: beta_pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        assert_eq!(
            model
                .read(&cx)
                .and_then(TreeModel::selected_id)
                .map(SharedString::as_str),
            Some("beta")
        );
        assert_eq!(model.read(&cx).and_then(TreeModel::selected), Some(0));

        // Dispatching A11y Expand on the previously rendered "Alpha" node must expand
        // "alpha" at its NEW index 1 instead of touching index 0 ("beta").
        assert!(window.accessibility_action(
            A11yAction {
                target: alpha_node.id,
                kind: A11yActionKind::Expand,
            },
            &mut cx,
        ));
        assert!(
            model
                .read(&cx)
                .and_then(|m| m.items().get(1))
                .is_some_and(TreeItem::is_expanded)
        );

        // Removing "alpha" before re-rendering makes the old A11y Collapse closure safely no-op.
        model.update(&mut cx, |m, cx| {
            m.set_items(vec![TreeItem::new("beta", "Beta").depth(0)], cx);
        });
        assert!(!window.accessibility_action(
            A11yAction {
                target: alpha_node.id,
                kind: A11yActionKind::Collapse,
            },
            &mut cx,
        ));
        assert_eq!(
            model
                .read(&cx)
                .and_then(TreeModel::selected_id)
                .map(SharedString::as_str),
            Some("beta")
        );
    }

    #[test]
    fn cached_visible_lookup_and_duplicate_ids_select_exact_item() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};
        use meneau_core::{ClickCount, InputEvent, Point, PointerContact, PointerEvent, PointerId};

        struct TreeHost {
            model: Entity<TreeModel>,
        }
        impl View for TreeHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                tree(&self.model).w(240.0).h(200.0).into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| {
            TreeModel::new(
                vec![
                    TreeItem::new("dup", "Dup First").depth(0),
                    TreeItem::new("dup", "Dup Second").depth(0),
                ],
                cx,
            )
        });
        assert_eq!(
            model.read(&cx).and_then(|m| m.visible_index_by_id("dup")),
            Some(0)
        );
        let host = cx.new_entity(|_| TreeHost {
            model: model.clone(),
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(260.0, 220.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let nodes: Vec<_> = window
            .accessibility()
            .expect("a11y")
            .root
            .iter()
            .filter(|n| n.role == AccessibilityRole::TreeItem)
            .cloned()
            .collect();
        assert_eq!(nodes.len(), 2);

        for (expected_idx, node) in nodes.iter().enumerate().rev() {
            let pt = Point::new(
                node.rect.x + node.rect.width * 0.5,
                node.rect.y + node.rect.height * 0.5,
            );
            window.dispatch_input(
                InputEvent::Pointer(PointerEvent::Pressed {
                    pointer_id: PointerId::MOUSE,
                    position: pt,
                    button: PointerButton::Left,
                    click_count: ClickCount::SINGLE,
                    contact: PointerContact::NONE,
                }),
                &mut cx,
            );
            window.dispatch_input(
                InputEvent::Pointer(PointerEvent::Released {
                    pointer_id: PointerId::MOUSE,
                    position: pt,
                    button: PointerButton::Left,
                    click_count: ClickCount::SINGLE,
                    contact: PointerContact::NONE,
                }),
                &mut cx,
            );
            assert_eq!(
                model.read(&cx).and_then(TreeModel::selected),
                Some(expected_idx)
            );
        }
    }
}
