//! Modal [`CommandPalette`] widget and pure [`CommandPaletteModel`] projection
//! over [`CommandRegistry`].
//!
//! [`CommandPaletteModel`] snapshots command metadata from a
//! [`CommandRegistry`], filters commands by query (supporting case-insensitive
//! multi-token substring and fuzzy subsequence matching), skips disabled rows
//! during selection, and executes the selected command through the registry.
//!
//! [`CommandPalette`] renders the filtered results inside a reactive
//! [`Modal`](super::modal::Modal) with `Dialog`, `TextInput`, `List`, and
//! `ListItem` accessibility roles. Callers can either pass a
//! `&CommandPaletteModel` directly to [`command_palette`] or manage open/query
//! state in an [`Entity<CommandPaletteHost>`] via [`CommandPalette::from_host`].

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    Accessibility, AccessibilityRole, Color, CursorIcon, Element, InputKey, LayoutNode, Pixels,
    PointerButton, Rect, Scene, px,
};

use crate::input::command::{CommandId, CommandOutcome, CommandRegistry};
use crate::input::keymap::{KeyConditions, KeyContextStack, Keymap};
use crate::runtime::element::{
    AnyElement, FocusId, ImeUpdate, InteractKey, IntoUiElement, KeyDownEvent, TextInputEvent,
    UiElement, WindowContext, div, text,
};
use crate::runtime::store::{AppContext, Entity, EntityContext, EventEmitter, SharedString};
use crate::runtime::transaction::UiAction;

use super::modal::modal;
use super::scroll_view::{ScrollViewModel, scroll_view};

const DEFAULT_COMMAND_ROW_HEIGHT: f32 = 34.0;
const COMMAND_LIST_GAP: f32 = 2.0;
const COMMAND_LIST_MAX_HEIGHT: f32 = 320.0;

type SelectCallback = Rc<RefCell<dyn FnMut(&CommandId, &mut WindowContext, &mut AppContext)>>;
type DismissCallback = Rc<RefCell<dyn FnMut(&mut WindowContext, &mut AppContext)>>;
type QueryCallback = Rc<RefCell<dyn FnMut(&str, &mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum PaletteSelectHandler {
    Legacy(SelectCallback),
    Action(UiAction<CommandId>),
}

impl PaletteSelectHandler {
    fn invoke(
        &self,
        id: &CommandId,
        control: Option<&mut crate::runtime::element::EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(id, window, cx);
                }
            }
            Self::Action(action) => {
                action.dispatch_widget(id, false, control, window, cx);
            }
        }
    }
}

#[derive(Clone)]
enum PaletteDismissHandler {
    Legacy(DismissCallback),
    Action(UiAction<()>),
}

impl PaletteDismissHandler {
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
enum PaletteQueryHandler {
    Legacy(QueryCallback),
    Action(UiAction<SharedString>),
}

/// One selectable command item inside a [`CommandPalette`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct CommandItem {
    id: CommandId,
    label: SharedString,
    category: Option<SharedString>,
    description: Option<SharedString>,
    shortcut: Option<SharedString>,
    disabled: bool,
}

impl CommandItem {
    /// Creates a command item with stable `id` and display `label`.
    pub fn new(id: impl Into<CommandId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            category: None,
            description: None,
            shortcut: None,
            disabled: false,
        }
    }

    /// Sets the optional grouping category displayed before the title.
    pub fn category(mut self, category: impl Into<SharedString>) -> Self {
        self.category = Some(category.into());
        self
    }

    /// Sets the accessible description of the command.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets the right-aligned keyboard shortcut hint.
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Marks the command disabled and skips it during keyboard navigation.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Returns the stable command identifier.
    pub fn id(&self) -> &CommandId {
        &self.id
    }

    /// Returns the display label.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// Returns the optional category label.
    pub fn category_label(&self) -> Option<&SharedString> {
        self.category.as_ref()
    }

    /// Returns the optional accessible description.
    pub fn description_text(&self) -> Option<&SharedString> {
        self.description.as_ref()
    }

    /// Returns the optional shortcut hint.
    pub fn shortcut_text(&self) -> Option<&SharedString> {
        self.shortcut.as_ref()
    }

    /// Returns whether this command is disabled.
    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }
}

/// Interaction state for a [`CommandPalette`], indexed by visible command row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct CommandPaletteState {
    selected: Option<usize>,
    hovered: Option<usize>,
    pressed: Option<usize>,
    focused: Option<usize>,
}

impl CommandPaletteState {
    /// Creates a state with no selected or transient command.
    pub const fn new() -> Self {
        Self {
            selected: None,
            hovered: None,
            pressed: None,
            focused: None,
        }
    }

    /// Marks one command selected.
    pub const fn selected(mut self, index: usize) -> Self {
        self.selected = Some(index);
        self
    }

    /// Marks one command hovered.
    pub const fn hovered(mut self, index: usize) -> Self {
        self.hovered = Some(index);
        self
    }

    /// Marks one command pressed.
    pub const fn pressed(mut self, index: usize) -> Self {
        self.pressed = Some(index);
        self
    }

    /// Marks one command keyboard-focused.
    pub const fn focused(mut self, index: usize) -> Self {
        self.focused = Some(index);
        self
    }

    /// Returns the selected command index.
    pub const fn selected_index(self) -> Option<usize> {
        self.selected
    }

    /// Returns the hovered command index.
    pub const fn hovered_index(self) -> Option<usize> {
        self.hovered
    }

    /// Returns the pressed command index.
    pub const fn pressed_index(self) -> Option<usize> {
        self.pressed
    }

    /// Returns the keyboard-focused command index.
    pub const fn focused_index(self) -> Option<usize> {
        self.focused
    }

    /// Replaces the selected index in place.
    pub fn set_selected(&mut self, index: Option<usize>) {
        self.selected = index;
    }

    /// Replaces the hovered index in place.
    pub fn set_hovered(&mut self, index: Option<usize>) {
        self.hovered = index;
    }

    /// Replaces the pressed index in place.
    pub fn set_pressed(&mut self, index: Option<usize>) {
        self.pressed = index;
    }

    /// Replaces the keyboard-focused index in place.
    pub fn set_focused(&mut self, index: Option<usize>) {
        self.focused = index;
    }

    /// Moves selection forward or backward, wrapping and skipping rows for which
    /// `enabled` returns `false`.
    pub fn move_selection(
        &mut self,
        len: usize,
        forward: bool,
        mut enabled: impl FnMut(usize) -> bool,
    ) -> Option<usize> {
        if len == 0 {
            self.selected = None;
            return None;
        }

        let mut index = match self.selected.filter(|&i| i < len) {
            Some(cur) if forward => {
                if cur == len - 1 {
                    0
                } else {
                    cur + 1
                }
            }
            Some(cur) => {
                if cur == 0 {
                    len - 1
                } else {
                    cur - 1
                }
            }
            None if forward => 0,
            None => len - 1,
        };
        for _ in 0..len {
            if enabled(index) {
                self.selected = Some(index);
                return Some(index);
            }
            index = if forward {
                if index == len - 1 { 0 } else { index + 1 }
            } else if index == 0 {
                len - 1
            } else {
                index - 1
            };
        }
        self.selected = None;
        None
    }

    /// Clears the selected and all transient command indices.
    pub fn clear(&mut self) {
        *self = Self::new();
    }
}

/// One command projected from a [`CommandRegistry`] for palette display.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct CommandPaletteEntry {
    id: CommandId,
    title: String,
    category: Option<String>,
    description: Option<String>,
    shortcut: Option<String>,
    enabled: bool,
}

impl CommandPaletteEntry {
    /// Creates an enabled palette entry with `id` and `title`.
    pub fn new(id: impl Into<CommandId>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            category: None,
            description: None,
            shortcut: None,
            enabled: true,
        }
    }

    /// Attaches an optional category label.
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    /// Attaches an optional description.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Attaches an optional shortcut hint.
    pub fn with_shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Sets whether this entry is enabled.
    pub const fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Returns the stable command identifier.
    pub fn id(&self) -> &CommandId {
        &self.id
    }

    /// Returns the accessible command title.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the optional grouping label.
    pub fn category(&self) -> Option<&str> {
        self.category.as_deref()
    }

    /// Returns the optional command description.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Returns the optional shortcut hint supplied by the caller.
    pub fn shortcut(&self) -> Option<&str> {
        self.shortcut.as_deref()
    }

    /// Returns whether the command was enabled when this entry was projected.
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Returns whether every whitespace-separated, case-insensitive query token
    /// matches the title, category, description, or identifier (by substring or
    /// ordered fuzzy subsequence).
    ///
    /// An empty or whitespace-only query matches every entry. Shortcut hints are
    /// not searched.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim();
        if query.is_empty() {
            return true;
        }
        let title = self.title.to_lowercase();
        let category = self.category.as_deref().unwrap_or_default().to_lowercase();
        let description = self
            .description
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        let id = self.id.as_str().to_lowercase();
        query.split_whitespace().all(|token| {
            let token = token.to_lowercase();
            fuzzy_contains(&title, &token)
                || fuzzy_contains(&category, &token)
                || fuzzy_contains(&description, &token)
                || fuzzy_contains(&id, &token)
        })
    }

    /// Creates a palette entry from a declarative [`CommandItem`].
    pub fn from_item(item: CommandItem) -> Self {
        Self {
            id: item.id,
            title: item.label.as_str().to_owned(),
            category: item.category.map(|s| s.as_str().to_owned()),
            description: item.description.map(|s| s.as_str().to_owned()),
            shortcut: item.shortcut.map(|s| s.as_str().to_owned()),
            enabled: !item.disabled,
        }
    }

    /// Converts this entry into a declarative [`CommandItem`].
    pub fn into_item(self) -> CommandItem {
        CommandItem::from(self)
    }
}

impl From<CommandItem> for CommandPaletteEntry {
    fn from(item: CommandItem) -> Self {
        Self::from_item(item)
    }
}

impl From<CommandPaletteEntry> for CommandItem {
    fn from(entry: CommandPaletteEntry) -> Self {
        let mut item = CommandItem::new(entry.id, entry.title).disabled(!entry.enabled);
        if let Some(category) = entry.category {
            item = item.category(category);
        }
        if let Some(description) = entry.description {
            item = item.description(description);
        }
        if let Some(shortcut) = entry.shortcut {
            item = item.shortcut(shortcut);
        }
        item
    }
}

fn fuzzy_contains(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.contains(needle) {
        return true;
    }
    let mut chars = needle.chars().peekable();
    for ch in haystack.chars() {
        if chars.peek() == Some(&ch) {
            chars.next();
            if chars.peek().is_none() {
                return true;
            }
        }
    }
    false
}

/// A filtered, selection-aware projection of a [`CommandRegistry`].
#[derive(Clone, Debug, Default)]
pub struct CommandPaletteModel {
    focus: FocusId,
    entries: Vec<CommandPaletteEntry>,
    visible: Vec<CommandPaletteEntry>,
    query: String,
    state: CommandPaletteState,
}

impl CommandPaletteModel {
    /// Creates a palette model from explicit [`CommandPaletteEntry`] items and
    /// selects the first enabled row.
    pub fn new(entries: Vec<CommandPaletteEntry>) -> Self {
        let mut model = Self {
            focus: FocusId::new(),
            entries,
            visible: Vec::new(),
            query: String::new(),
            state: CommandPaletteState::new(),
        };
        model.refilter();
        model
    }

    /// Creates a palette model from declarative [`CommandItem`] values and
    /// selects the first enabled row.
    pub fn from_items(items: impl IntoIterator<Item = CommandItem>) -> Self {
        Self::new(items.into_iter().map(CommandPaletteEntry::from).collect())
    }

    /// Projects every registered command and selects the first enabled row.
    pub fn from_registry<S>(
        registry: &CommandRegistry<S>,
        state: &S,
        mut shortcuts: impl FnMut(&CommandId) -> Option<String>,
    ) -> Self {
        let entries = registry
            .commands()
            .iter()
            .map(|command| CommandPaletteEntry {
                id: command.id().clone(),
                title: command.title().to_owned(),
                category: command.category().map(str::to_owned),
                description: command.description().map(str::to_owned),
                shortcut: shortcuts(command.id()),
                enabled: command.is_enabled(state),
            })
            .collect();
        Self::new(entries)
    }

    /// Projects every registered command and derives shortcut hints from a [`Keymap`].
    pub fn from_registry_with_keymap<S>(
        registry: &CommandRegistry<S>,
        state: &S,
        keymap: &Keymap<CommandId>,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
    ) -> Self {
        Self::from_registry(registry, state, |id| {
            keymap.shortcut_hint(id, contexts, conditions)
        })
    }

    /// Refreshes the shortcut hint of every projected command.
    pub fn refresh_shortcuts(&mut self, mut shortcuts: impl FnMut(&CommandId) -> Option<String>) {
        for entry in &mut self.entries {
            entry.shortcut = shortcuts(&entry.id);
        }
        self.rebuild_visible();
    }

    /// Refreshes the shortcut hint of every projected command from a [`Keymap`].
    pub fn refresh_shortcuts_with_keymap(
        &mut self,
        keymap: &Keymap<CommandId>,
        contexts: &KeyContextStack,
        conditions: &KeyConditions,
    ) {
        self.refresh_shortcuts(|id| keymap.shortcut_hint(id, contexts, conditions));
    }

    /// Returns the current query text.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Replaces the query text and refilters visible rows.
    pub fn set_query(&mut self, query: impl Into<String>) {
        let query = query.into();
        if self.query == query {
            return;
        }
        self.query = query;
        self.state.hovered = None;
        self.state.pressed = None;
        self.state.focused = None;
        self.refilter();
    }

    /// Returns every projected command in registration order, ignoring the current query.
    pub fn entries(&self) -> &[CommandPaletteEntry] {
        &self.entries
    }

    /// Returns the commands matching the current query in registration order.
    pub fn visible(&self) -> &[CommandPaletteEntry] {
        &self.visible
    }

    /// Returns whether the current query has no visible commands.
    pub fn is_empty(&self) -> bool {
        self.visible.is_empty()
    }

    /// Returns the number of visible commands.
    pub fn len(&self) -> usize {
        self.visible.len()
    }

    /// Returns the current selection and transient interaction state.
    pub const fn state(&self) -> CommandPaletteState {
        self.state
    }

    /// Returns mutable interaction state for the visible rows.
    pub fn state_mut(&mut self) -> &mut CommandPaletteState {
        &mut self.state
    }

    /// Returns the selected visible command, if the selection is in range.
    pub fn selected(&self) -> Option<&CommandPaletteEntry> {
        self.state
            .selected
            .and_then(|index| self.visible.get(index))
    }

    /// Moves the selection forward or backward through enabled visible rows.
    pub fn move_selection(&mut self, forward: bool) -> Option<usize> {
        let len = self.visible.len();
        let visible = &self.visible;
        self.state.move_selection(len, forward, |index| {
            visible
                .get(index)
                .is_some_and(CommandPaletteEntry::is_enabled)
        })
    }

    /// Moves selection to the next enabled visible command (wrapping).
    pub fn select_next(&mut self) -> Option<usize> {
        self.move_selection(true)
    }

    /// Moves selection to the previous enabled visible command (wrapping).
    pub fn select_prev(&mut self) -> Option<usize> {
        self.move_selection(false)
    }

    /// Returns the [`CommandId`] of the currently selected enabled command, if any.
    pub fn confirm(&self) -> Option<CommandId> {
        self.selected()
            .filter(|entry| entry.is_enabled())
            .map(|entry| entry.id.clone())
    }

    /// Updates enabled flags and removes commands that are no longer registered.
    pub fn refresh_enabled<S>(&mut self, registry: &CommandRegistry<S>, state: &S) {
        self.entries
            .retain(|entry| registry.contains(entry.id.as_str()));
        for entry in &mut self.entries {
            entry.enabled = registry.enabled(state, entry.id.as_str()).unwrap_or(false);
        }
        self.refilter();
    }

    /// Executes the selected command through `registry`.
    pub fn execute_selected<S>(
        &self,
        registry: &CommandRegistry<S>,
        state: &mut S,
    ) -> Option<CommandOutcome> {
        let id = self.selected()?.id().clone();
        Some(registry.execute(state, id))
    }

    fn refilter(&mut self) {
        let previous = self
            .state
            .selected
            .and_then(|index| self.visible.get(index))
            .map(|entry| entry.id.clone());
        self.rebuild_visible();
        if let Some(previous) = previous
            && let Some(index) = self
                .visible
                .iter()
                .position(|entry| entry.id == previous && entry.enabled)
        {
            self.state.selected = Some(index);
            return;
        }
        self.state.selected = None;
        self.move_selection(true);
    }

    fn rebuild_visible(&mut self) {
        self.visible.clear();
        self.visible.extend(
            self.entries
                .iter()
                .filter(|entry| entry.matches(&self.query))
                .cloned(),
        );
    }
}

/// Typed events emitted by [`CommandPaletteHost`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommandPaletteEvent {
    /// A command was confirmed via `Enter` or pointer click.
    Selected(CommandId),
    /// The command palette was dismissed via `Escape` or backdrop click.
    Dismissed,
}

/// Reactive entity host wrapping a [`CommandPaletteModel`], open flag, and [`FocusId`].
pub struct CommandPaletteHost {
    model: CommandPaletteModel,
    open: bool,
    focus: FocusId,
    scroll: Entity<ScrollViewModel>,
    last_row_height: f32,
    preedit: Option<(String, usize)>,
}

impl EventEmitter<CommandPaletteEvent> for CommandPaletteHost {}

impl CommandPaletteHost {
    /// Creates a closed host wrapping `model`.
    pub fn new(model: CommandPaletteModel, cx: &mut EntityContext<'_, Self>) -> Self {
        let scroll = cx.new_entity(ScrollViewModel::new);
        Self {
            model,
            open: false,
            focus: FocusId::new(),
            scroll,
            last_row_height: DEFAULT_COMMAND_ROW_HEIGHT,
            preedit: None,
        }
    }

    /// Returns the stable [`FocusId`] used for palette keyboard and text input.
    pub const fn focus_id(&self) -> FocusId {
        self.focus
    }

    /// Returns the internal [`ScrollViewModel`] managing the command list viewport.
    pub const fn scroll_model(&self) -> &Entity<ScrollViewModel> {
        &self.scroll
    }

    /// Returns whether the palette overlay is currently open.
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the command palette.
    pub fn open(&mut self, cx: &mut EntityContext<'_, Self>) {
        if !self.open {
            self.open = true;
            self.ensure_selected_visible(cx);
            cx.notify();
        }
    }

    /// Closes the command palette and emits [`CommandPaletteEvent::Dismissed`].
    pub fn dismiss(&mut self, cx: &mut EntityContext<'_, Self>) {
        if self.open {
            self.open = false;
            self.preedit = None;
            cx.emit(CommandPaletteEvent::Dismissed);
            cx.notify();
        }
    }

    /// Returns a shared reference to the underlying [`CommandPaletteModel`].
    pub const fn model(&self) -> &CommandPaletteModel {
        &self.model
    }

    /// Returns a mutable reference to the underlying [`CommandPaletteModel`].
    pub fn model_mut(&mut self) -> &mut CommandPaletteModel {
        &mut self.model
    }

    /// Updates the filter query and notifies observers.
    pub fn set_query(&mut self, query: impl Into<String>, cx: &mut EntityContext<'_, Self>) {
        self.preedit = None;
        self.model.set_query(query);
        self.ensure_selected_visible(cx);
        cx.notify();
    }

    /// Appends committed text to the filter query.
    pub fn push_query(&mut self, text_chunk: &str, cx: &mut EntityContext<'_, Self>) {
        if text_chunk.is_empty() {
            return;
        }
        self.preedit = None;
        let mut next = self.model.query().to_owned();
        next.push_str(text_chunk);
        self.model.set_query(next);
        self.ensure_selected_visible(cx);
        cx.notify();
    }

    /// Removes the last extended grapheme cluster from the filter query.
    pub fn pop_query(&mut self, cx: &mut EntityContext<'_, Self>) {
        let mut next = self.model.query().to_owned();
        if pop_last_grapheme(&mut next) {
            self.model.set_query(next);
            self.ensure_selected_visible(cx);
            cx.notify();
        }
    }

    /// Selects the next enabled visible command and scrolls it into view.
    pub fn select_next(&mut self, cx: &mut EntityContext<'_, Self>) {
        self.model.select_next();
        self.ensure_selected_visible(cx);
        cx.notify();
    }

    /// Selects the previous enabled visible command and scrolls it into view.
    pub fn select_prev(&mut self, cx: &mut EntityContext<'_, Self>) {
        self.model.select_prev();
        self.ensure_selected_visible(cx);
        cx.notify();
    }

    fn ensure_selected_visible(&self, cx: &mut EntityContext<'_, Self>) {
        let Some(selected) = self.model.state().selected_index() else {
            self.scroll.update(cx.app(), |s, scx| s.scroll_to_top(scx));
            return;
        };
        let row_h = self.last_row_height.max(1.0);
        let stride = row_h + COMMAND_LIST_GAP;
        let row_top = (selected as f32) * stride;
        let row_bottom = row_top + row_h;
        let Some((offset_y, vp_h)) = self
            .scroll
            .read(cx.app())
            .map(|s| (s.offset_y(), s.viewport_height()))
        else {
            return;
        };
        let viewport_h = if vp_h > 0.0 {
            vp_h
        } else {
            COMMAND_LIST_MAX_HEIGHT
        };
        if row_top < offset_y {
            self.scroll.update(cx.app(), |s, scx| {
                s.scroll_to(row_top, scx);
            });
        } else if row_bottom > offset_y + viewport_h {
            let target = (row_bottom - viewport_h).max(0.0);
            self.scroll.update(cx.app(), |s, scx| {
                s.scroll_to(target, scx);
            });
        }
    }

    /// Confirms the selected enabled command, closes the palette, and emits
    /// [`CommandPaletteEvent::Selected`].
    pub fn confirm(&mut self, cx: &mut EntityContext<'_, Self>) -> Option<CommandId> {
        if !self.open {
            return None;
        }
        let id = self.model.confirm()?;
        self.open = false;
        self.preedit = None;
        cx.emit(CommandPaletteEvent::Selected(id.clone()));
        cx.notify();
        Some(id)
    }

    /// Selects the visible row at `index` (if enabled), confirms it, closes the
    /// palette, and emits [`CommandPaletteEvent::Selected`].
    pub fn select_and_confirm(
        &mut self,
        index: usize,
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<CommandId> {
        if !self.open {
            return None;
        }
        if !self
            .model
            .visible()
            .get(index)
            .is_some_and(CommandPaletteEntry::is_enabled)
        {
            return None;
        }
        self.model.state_mut().set_selected(Some(index));
        self.confirm(cx)
    }

    /// Selects and confirms the currently visible enabled row matching `id`.
    ///
    /// Returns `None` if the palette is already closed or `id` is no longer in
    /// the current filtered visible list (for example after a same-frame query
    /// update).
    pub fn select_and_confirm_id(
        &mut self,
        id: &CommandId,
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<CommandId> {
        if !self.open {
            return None;
        }
        let index = self
            .model
            .visible()
            .iter()
            .position(|entry| entry.id() == id && entry.is_enabled())?;
        self.select_and_confirm(index, cx)
    }
}

/// Creates a modal [`CommandPalette`] element from a snapshot of `state`.
pub fn command_palette(state: &CommandPaletteModel) -> CommandPalette {
    CommandPalette::new(state)
}

/// Interactive modal command palette element (`UiElement`).
#[must_use]
pub struct CommandPalette {
    key: Option<InteractKey>,
    title: SharedString,
    placeholder: SharedString,
    empty_label: SharedString,
    open: Option<bool>,
    snapshot: Option<CommandPaletteModel>,
    host: Option<Entity<CommandPaletteHost>>,
    width: Pixels,
    z_index: i32,
    focus_id: Option<FocusId>,
    on_select: Option<PaletteSelectHandler>,
    on_dismiss: Option<PaletteDismissHandler>,
    on_query_change: Option<PaletteQueryHandler>,
}

impl CommandPalette {
    /// Creates a command palette element from a [`CommandPaletteModel`] snapshot.
    ///
    /// Defaults to `open = true`; call [`CommandPalette::open`] to toggle visibility.
    pub fn new(state: &CommandPaletteModel) -> Self {
        Self {
            key: None,
            title: SharedString::from("Command Palette"),
            placeholder: SharedString::from("Type a command..."),
            empty_label: SharedString::from("No matching commands"),
            open: Some(true),
            snapshot: Some(state.clone()),
            host: None,
            width: px(560.0),
            z_index: 120,
            focus_id: None,
            on_select: None,
            on_dismiss: None,
            on_query_change: None,
        }
    }

    /// Creates a reactive command palette element bound to an [`Entity<CommandPaletteHost>`].
    pub fn from_host(host: &Entity<CommandPaletteHost>) -> Self {
        Self {
            key: None,
            title: SharedString::from("Command Palette"),
            placeholder: SharedString::from("Type a command..."),
            empty_label: SharedString::from("No matching commands"),
            open: None,
            snapshot: None,
            host: Some(host.clone()),
            width: px(560.0),
            z_index: 120,
            focus_id: None,
            on_select: None,
            on_dismiss: None,
            on_query_change: None,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the accessible dialog title (defaults to `"Command Palette"`).
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }

    /// Overrides whether the modal palette is open.
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    /// Sets the search input placeholder text.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Sets the message displayed when no commands match the current query.
    pub fn empty_label(mut self, label: impl Into<SharedString>) -> Self {
        self.empty_label = label.into();
        self
    }

    /// Sets the logical width of the palette dialog card (defaults to `560.0` px).
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = width.into();
        self
    }

    /// Sets the overlay `z_index` (defaults to `120`).
    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Attaches a [`FocusId`] to the palette overlay.
    pub fn track_focus(mut self, focus_id: FocusId) -> Self {
        self.focus_id = Some(focus_id);
        self
    }

    /// Registers a callback invoked when a command is selected by click or `Enter`.
    pub fn on_select(
        mut self,
        handler: impl FnMut(&CommandId, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_select = Some(PaletteSelectHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked when a command is selected by click or `Enter`.
    pub fn on_select_action(mut self, action: UiAction<CommandId>) -> Self {
        self.on_select = Some(PaletteSelectHandler::Action(action));
        self
    }

    /// Registers a callback invoked when the palette is dismissed via `Escape` or backdrop click.
    pub fn on_dismiss(
        mut self,
        handler: impl FnMut(&mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_dismiss = Some(PaletteDismissHandler::Legacy(Rc::new(RefCell::new(
            handler,
        ))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked when the palette is dismissed via `Escape` or backdrop click.
    pub fn on_dismiss_action(mut self, action: UiAction<()>) -> Self {
        self.on_dismiss = Some(PaletteDismissHandler::Action(action));
        self
    }

    /// Registers a callback invoked when text input edits the query string.
    pub fn on_query_change(
        mut self,
        handler: impl FnMut(&str, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_query_change = Some(PaletteQueryHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked when text input edits the query string.
    pub fn on_query_change_action(mut self, action: UiAction<SharedString>) -> Self {
        self.on_query_change = Some(PaletteQueryHandler::Action(action));
        self
    }

    fn build_palette(&self, window: &WindowContext, cx: &mut AppContext) -> AnyElement {
        let theme = cx.theme();
        let row_h = (DEFAULT_COMMAND_ROW_HEIGHT * cx.text_scale().clamp(1.0, 1.4)).round();
        let (is_open, model, resolved_focus, host_scroll, preedit) =
            if let Some(ref host) = self.host {
                host.update(cx, |h, _hcx| {
                    h.last_row_height = row_h;
                });
                let Some((host_open, host_model, host_focus, scroll, preedit)) =
                    host.read(cx).map(|h| {
                        (
                            h.open,
                            h.model.clone(),
                            h.focus,
                            h.scroll.clone(),
                            h.preedit.clone(),
                        )
                    })
                else {
                    return div().into_any_element();
                };
                (
                    self.open.unwrap_or(host_open),
                    host_model,
                    self.focus_id.unwrap_or(host_focus),
                    Some(scroll),
                    preedit,
                )
            } else {
                let Some(ref snap) = self.snapshot else {
                    return div().into_any_element();
                };
                (
                    self.open.unwrap_or(true),
                    snap.clone(),
                    self.focus_id.unwrap_or(snap.focus),
                    None,
                    window
                        .palette_preedit
                        .as_ref()
                        .filter(|(fid, _, _)| {
                            *fid == self.focus_id.unwrap_or(snap.focus) && window.is_focused(*fid)
                        })
                        .map(|(_, text, cursor)| (text.clone(), *cursor)),
                )
            };

        let query_text = model.query().to_owned();
        let palette_state = model.state();
        let selected_idx = palette_state.selected_index();
        let hovered_idx = palette_state.hovered_index();
        let pressed_idx = palette_state.pressed_index();
        let focused_idx = palette_state
            .focused_index()
            .or_else(|| host_scroll.as_ref().and(selected_idx));
        let (preedit_text, cursor) = preedit.unwrap_or_default();
        let is_composing = !preedit_text.is_empty();

        let search_display: AnyElement = if query_text.is_empty() && !is_composing {
            text(self.placeholder.clone())
                .size(13.5)
                .color(theme.muted)
                .into_any_element()
        } else if is_composing {
            let preedit = &preedit_text;
            let mut row = div().flex_row().items_center();
            if !query_text.is_empty() {
                row = row.child(
                    text(SharedString::from(query_text.clone()))
                        .size(13.5)
                        .color(theme.text),
                );
            }
            row.child(
                div()
                    .flex_col()
                    .child(
                        text(SharedString::from(preedit.to_owned()))
                            .size(13.5)
                            .color(theme.text),
                    )
                    .child(div().w_full().h(px(1.5)).bg(theme.accent)),
            )
            .into_any_element()
        } else {
            text(SharedString::from(query_text.clone()))
                .size(13.5)
                .color(theme.text)
                .into_any_element()
        };

        let ime_host = self.host.clone();
        let query_notifier = QueryNotifier::new(self.on_query_change.clone());
        let ime_query_cb = query_notifier.clone();
        // Share the full snapshot model and open state across listeners so
        // same-frame edits recompute filtered visibility before Enter or row
        // clicks confirm, and closing suppresses duplicate same-frame triggers.
        let live_model = Rc::new(RefCell::new(model.clone()));
        let live_open = Rc::new(std::cell::Cell::new(is_open));
        let ime_model_snapshot = live_model.clone();
        let ime_open = live_open.clone();
        let mut search_box = div()
            .accessibility(
                Accessibility::new(AccessibilityRole::TextInput)
                    .label(self.placeholder.as_str())
                    .value(query_text.as_str()),
            )
            .tab_stop()
            .flex_row()
            .items_center()
            .w_full()
            .h(px(36.0))
            .px(10.0)
            .rounded(6.0)
            .bg(theme.background)
            .border(1.0, theme.focus)
            .on_raw_ime(
                move |update: &ImeUpdate, control, window, cx| match update {
                    ImeUpdate::Preedit { text, cursor } => {
                        let byte = cursor.map_or(text.len(), |(_, end)| end.min(text.len()));
                        let next = (!text.is_empty()).then(|| (text.clone(), byte));
                        if let Some(host) = ime_host.as_ref() {
                            host.update(cx, |h, hcx| {
                                if !h.is_open() {
                                    return;
                                }
                                if h.preedit != next {
                                    h.preedit = next;
                                    hcx.notify();
                                }
                            });
                        } else if ime_open.get() {
                            window.palette_preedit = next.map(|(s, i)| (resolved_focus, s, i));
                            window.invalidate_interaction(cx);
                        }
                        control.stop_propagation();
                    }
                    ImeUpdate::Commit(committed) => {
                        if window.palette_preedit.take().is_some() {
                            window.invalidate_interaction(cx);
                        }
                        if let Some(host) = ime_host.as_ref() {
                            let mut updated = None;
                            host.update(cx, |h, hcx| {
                                if !h.is_open() {
                                    return;
                                }
                                let had_preedit = h.preedit.take().is_some();
                                if !committed.is_empty() {
                                    h.push_query(committed, hcx);
                                    updated = Some(h.model().query().to_owned());
                                } else if had_preedit {
                                    hcx.notify();
                                }
                            });
                            if let Some(updated) = updated {
                                ime_query_cb.notify(updated, Some(control), window, cx);
                            }
                        } else if ime_open.get() && !committed.is_empty() {
                            let updated = {
                                let mut snap = ime_model_snapshot.borrow_mut();
                                let mut next = snap.query().to_owned();
                                next.push_str(committed);
                                snap.set_query(&next);
                                next
                            };
                            ime_query_cb.notify(updated, Some(control), window, cx);
                        }
                        control.stop_propagation();
                    }
                    ImeUpdate::Enabled | ImeUpdate::Disabled => {
                        if window.palette_preedit.take().is_some() {
                            window.invalidate_interaction(cx);
                        }
                        if let Some(host) = ime_host.as_ref() {
                            host.update(cx, |h, hcx| {
                                if h.preedit.take().is_some() {
                                    hcx.notify();
                                }
                            });
                        }
                        control.stop_propagation();
                    }
                },
            )
            .child(search_display);
        // Focus on primary mouse press instead of registering an `on_click`
        // handler so `TextInput` never triggers button Space-to-click synthesis
        // when `KeyDown(Space)` + `InputEvent::Text(" ")` arrive together.
        let search_box_element: AnyElement = {
            let fid = resolved_focus;
            search_box =
                search_box
                    .track_focus(fid)
                    .on_raw_mouse_down(move |ev, control, window, _cx| {
                        if control.is_default_prevented() || ev.button != PointerButton::Left {
                            return;
                        }
                        window.focus(fid);
                        control.stop_propagation();
                    });
            SearchBoxImeAnchor {
                inner: search_box.into_any_element(),
                focus_id: fid,
                composing: is_composing,
                query: query_text,
                preedit: preedit_text,
                cursor,
                font_size: 13.5 * cx.text_scale(),
            }
            .into_any_element()
        };
        let visible = model.visible();
        // In stateless snapshot mode (no host ScrollViewModel), window the rows
        // around `selected_idx` so long lists always reveal the selected row.
        let snapshot_start = if host_scroll.is_none() {
            let stride = row_h + COMMAND_LIST_GAP;
            let max_visible = ((COMMAND_LIST_MAX_HEIGHT + COMMAND_LIST_GAP) / stride)
                .floor()
                .max(1.0) as usize;
            if let Some(sel) = selected_idx
                && sel >= max_visible
            {
                sel.saturating_add(1).saturating_sub(max_visible)
            } else {
                0
            }
        } else {
            0
        };
        let mut rows: Vec<AnyElement> =
            Vec::with_capacity(visible.len().saturating_sub(snapshot_start).max(1));
        if visible.is_empty() {
            rows.push(
                div()
                    .w_full()
                    .px(10.0)
                    .py(12.0)
                    .items_center()
                    .justify_center()
                    .child(text(self.empty_label.clone()).size(13.0).color(theme.muted))
                    .into_any_element(),
            );
        } else {
            for (index, entry) in visible.iter().enumerate().skip(snapshot_start) {
                let disabled = !entry.is_enabled();
                let is_selected = !disabled && selected_idx == Some(index);
                let is_hovered = !disabled && hovered_idx == Some(index);
                let is_pressed = !disabled && pressed_idx == Some(index);
                let is_focused = !disabled && focused_idx == Some(index);

                let mut semantic = Accessibility::new(AccessibilityRole::ListItem)
                    .label(entry.title())
                    .selected(is_selected)
                    .disabled(disabled);
                if let Some(desc) = entry.shortcut().or_else(|| entry.description()) {
                    semantic = semantic.description(desc);
                }

                let row_bg = if is_pressed {
                    theme.accent
                } else if is_selected {
                    theme.selected
                } else if is_hovered {
                    theme.hover
                } else {
                    Color::TRANSPARENT
                };
                let is_accent_text = is_pressed || is_selected;

                let mut left = div().flex_row().items_center().gap(6.0).flex_1().clip();
                if let Some(cat) = entry.category() {
                    left = left.child(
                        text(SharedString::from(format!("{cat}:")))
                            .size(12.5)
                            .color(if disabled {
                                theme.muted.with_alpha(120)
                            } else if is_accent_text {
                                theme.on_selected.with_alpha(200)
                            } else {
                                theme.muted
                            }),
                    );
                }
                left = left.child(
                    text(SharedString::from(entry.title().to_owned()))
                        .size(13.0)
                        .truncate()
                        .color(if disabled {
                            theme.muted.with_alpha(120)
                        } else if is_accent_text {
                            theme.on_selected
                        } else {
                            theme.text
                        }),
                );

                let mut row = div()
                    .interact_key(entry.id().as_str())
                    .accessibility(semantic)
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(12.0)
                    .w_full()
                    .h(px(row_h))
                    .flex_shrink(0.0)
                    .px(10.0)
                    .rounded(5.0)
                    .bg(row_bg)
                    .when(is_focused, |d| d.border(1.0, theme.focus))
                    .child(left);

                if let Some(shortcut) = entry.shortcut() {
                    row = row.child(
                        text(SharedString::from(shortcut.to_owned()))
                            .size(11.5)
                            .color(if is_accent_text {
                                theme.on_selected.with_alpha(210)
                            } else {
                                theme.muted
                            }),
                    );
                }

                if disabled {
                    row = row.cursor(CursorIcon::NotAllowed);
                } else {
                    if !is_selected && !is_pressed {
                        row = row.hover_bg(theme.hover);
                    }
                    let click_id = entry.id().clone();
                    let click_host = self.host.clone();
                    let click_cb = self.on_select.clone();
                    let click_model_snapshot = live_model.clone();
                    let click_open = live_open.clone();
                    row = row.cursor(CursorIcon::Pointer).on_raw_click(
                        move |ev, control, window, cx| {
                            if ev.button != PointerButton::Left {
                                return;
                            }
                            let confirmed = if let Some(host) = click_host.as_ref() {
                                let mut id = None;
                                host.update(cx, |h, hcx| {
                                    id = h.select_and_confirm_id(&click_id, hcx);
                                });
                                id
                            } else if click_open.get()
                                && click_model_snapshot
                                    .borrow()
                                    .visible()
                                    .iter()
                                    .any(|entry| entry.id() == &click_id && entry.is_enabled())
                            {
                                click_open.set(false);
                                Some(click_id.clone())
                            } else {
                                None
                            };
                            if let Some(confirmed_id) = confirmed {
                                if let Some(cb) = click_cb.as_ref() {
                                    cb.invoke(&confirmed_id, Some(control), window, cx);
                                }
                            } else {
                                window.focus(resolved_focus);
                            }
                            control.stop_propagation();
                        },
                    );
                }

                rows.push(row.into_any_element());
            }
        }

        let list = if let Some(scroll_model) = host_scroll {
            div()
                .accessibility(Accessibility::new(AccessibilityRole::List).label("Commands"))
                .w_full()
                .child(
                    scroll_view(&scroll_model)
                        .w_full()
                        .max_h(px(COMMAND_LIST_MAX_HEIGHT))
                        .gap(COMMAND_LIST_GAP)
                        .children(rows),
                )
        } else {
            div()
                .accessibility(Accessibility::new(AccessibilityRole::List).label("Commands"))
                .flex_col()
                .gap(COMMAND_LIST_GAP)
                .w_full()
                .max_h(px(COMMAND_LIST_MAX_HEIGHT))
                .clip()
                .children(rows)
        };

        let key_host = self.host.clone();
        let key_select_cb = self.on_select.clone();
        let key_dismiss_cb = self.on_dismiss.clone();
        let key_query_cb = query_notifier.clone();
        let key_model_snapshot = live_model.clone();
        let key_open = live_open.clone();

        let text_host = self.host.clone();
        let text_query_cb = query_notifier;
        let text_model_snapshot = live_model;
        let text_open = live_open;

        let body = div()
            .flex_col()
            .gap(10.0)
            .w_full()
            .key_context("CommandPalette")
            .on_raw_text_input(move |ev: &TextInputEvent, control, window, cx| {
                if let Some(host) = text_host.as_ref() {
                    let mut updated = None;
                    host.update(cx, |h, hcx| {
                        if !h.is_open() {
                            return;
                        }
                        h.push_query(&ev.text, hcx);
                        updated = Some(h.model().query().to_owned());
                    });
                    if let Some(updated) = updated {
                        text_query_cb.notify(updated, Some(control), window, cx);
                        control.stop_propagation();
                        control.prevent_default();
                    }
                } else if text_open.get() {
                    let updated = {
                        let mut snap = text_model_snapshot.borrow_mut();
                        let mut next = snap.query().to_owned();
                        next.push_str(&ev.text);
                        snap.set_query(&next);
                        next
                    };
                    text_query_cb.notify(updated, Some(control), window, cx);
                    control.stop_propagation();
                    control.prevent_default();
                }
            })
            .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| {
                if control.is_default_prevented() {
                    return;
                }
                let palette_open = if let Some(host) = key_host.as_ref() {
                    host.read(cx).is_some_and(CommandPaletteHost::is_open)
                } else {
                    key_open.get()
                };
                if !palette_open {
                    return;
                }
                let composing_now = if let Some(host) = key_host.as_ref() {
                    host.read(cx).is_some_and(|h| h.preedit.is_some())
                } else {
                    window
                        .palette_preedit
                        .as_ref()
                        .is_some_and(|(fid, text, _)| *fid == resolved_focus && !text.is_empty())
                } || window.is_focus_composing(resolved_focus);
                match ev.key {
                    InputKey::ArrowLeft | InputKey::ArrowRight if composing_now => {
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    InputKey::ArrowDown => {
                        if composing_now {
                            control.stop_propagation();
                            control.prevent_default();
                            return;
                        }
                        if let Some(host) = key_host.as_ref() {
                            host.update(cx, |h, hcx| {
                                h.preedit = None;
                                h.select_next(hcx);
                            });
                            control.stop_propagation();
                            control.prevent_default();
                        } else {
                            key_model_snapshot.borrow_mut().select_next();
                            control.stop_propagation();
                            control.prevent_default();
                        }
                    }
                    InputKey::ArrowUp => {
                        if composing_now {
                            control.stop_propagation();
                            control.prevent_default();
                            return;
                        }
                        if let Some(host) = key_host.as_ref() {
                            host.update(cx, |h, hcx| {
                                h.preedit = None;
                                h.select_prev(hcx);
                            });
                            control.stop_propagation();
                            control.prevent_default();
                        } else {
                            key_model_snapshot.borrow_mut().select_prev();
                            control.stop_propagation();
                            control.prevent_default();
                        }
                    }
                    InputKey::Backspace => {
                        if let Some(host) = key_host.as_ref() {
                            let mut updated = None;
                            let mut cancelled = false;
                            host.update(cx, |h, hcx| {
                                if h.preedit.take().is_some() {
                                    cancelled = true;
                                    hcx.notify();
                                } else {
                                    h.pop_query(hcx);
                                    updated = Some(h.model().query().to_owned());
                                }
                            });
                            if cancelled {
                                window.cancel_active_composition();
                            }
                            if let Some(updated) = updated {
                                key_query_cb.notify(updated, Some(control), window, cx);
                            }
                            control.stop_propagation();
                            control.prevent_default();
                        } else if window.palette_preedit.is_some()
                            || window.is_focus_composing(resolved_focus)
                        {
                            window.cancel_active_composition();
                            window.invalidate_interaction(cx);
                            control.stop_propagation();
                            control.prevent_default();
                        } else {
                            let updated = {
                                let mut snap = key_model_snapshot.borrow_mut();
                                let mut next = snap.query().to_owned();
                                pop_last_grapheme(&mut next);
                                snap.set_query(&next);
                                next
                            };
                            key_query_cb.notify(updated, Some(control), window, cx);
                            control.stop_propagation();
                            control.prevent_default();
                        }
                    }
                    InputKey::Enter => {
                        if composing_now {
                            control.stop_propagation();
                            control.prevent_default();
                            return;
                        }
                        let confirmed = if let Some(host) = key_host.as_ref() {
                            let mut id = None;
                            host.update(cx, |h, hcx| {
                                h.preedit = None;
                                id = h.confirm(hcx);
                            });
                            id
                        } else {
                            let id = key_model_snapshot.borrow().confirm();
                            if id.is_some() {
                                key_open.set(false);
                            }
                            id
                        };
                        if let Some(id) = confirmed {
                            if let Some(cb) = key_select_cb.as_ref() {
                                cb.invoke(&id, Some(control), window, cx);
                            }
                            control.stop_propagation();
                            control.prevent_default();
                        }
                    }
                    InputKey::Escape => {
                        let mut cancelled_preedit = window.palette_preedit.is_some()
                            || window.is_focus_composing(resolved_focus);
                        if let Some(host) = key_host.as_ref() {
                            host.update(cx, |h, hcx| {
                                if h.preedit.take().is_some() {
                                    cancelled_preedit = true;
                                    hcx.notify();
                                } else if !cancelled_preedit {
                                    h.dismiss(hcx);
                                }
                            });
                        }
                        if cancelled_preedit {
                            window.cancel_active_composition();
                            window.invalidate_interaction(cx);
                        } else {
                            key_open.set(false);
                            if let Some(cb) = key_dismiss_cb.as_ref() {
                                cb.invoke(Some(control), window, cx);
                            }
                        }
                        control.stop_propagation();
                        control.prevent_default();
                    }
                    _ => {}
                }
            })
            .child(search_box_element)
            .child(list);

        let close_host = self.host.clone();
        let close_cb = self.on_dismiss.clone();
        let mut dialog = modal(is_open, self.title.clone(), body)
            .w(self.width)
            .z_index(self.z_index)
            .show_close_button(false)
            .on_close(move |window, cx| {
                if let Some(host) = close_host.as_ref() {
                    host.update(cx, |h, hcx| h.dismiss(hcx));
                }
                if let Some(cb) = close_cb.as_ref() {
                    cb.invoke(None, window, cx);
                }
            });

        if let Some(key) = self.key.clone() {
            dialog = dialog.key(key);
        }

        dialog.into_any_element()
    }
}

#[derive(Clone)]
struct QueryNotifier {
    cb: Option<PaletteQueryHandler>,
    pending: Rc<RefCell<std::collections::VecDeque<String>>>,
}

impl QueryNotifier {
    fn new(cb: Option<PaletteQueryHandler>) -> Self {
        Self {
            cb,
            pending: Rc::new(RefCell::new(std::collections::VecDeque::new())),
        }
    }

    fn notify(
        &self,
        query: String,
        control: Option<&mut crate::runtime::element::EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        let Some(handler) = self.cb.as_ref() else {
            return;
        };
        match handler {
            PaletteQueryHandler::Legacy(cb) => {
                let Ok(mut f) = cb.try_borrow_mut() else {
                    self.pending.borrow_mut().push_back(query);
                    return;
                };
                let mut next = Some(query);
                while let Some(q) = next {
                    f(&q, window, cx);
                    next = self.pending.borrow_mut().pop_front();
                }
            }
            PaletteQueryHandler::Action(action) => {
                let shared = SharedString::from(query);
                action.dispatch_widget(&shared, false, control, window, cx);
            }
        }
    }
}

fn pop_last_grapheme(text: &mut String) -> bool {
    let Some((start, _)) = meneau_text::grapheme_indices(text).next_back() else {
        return false;
    };
    text.truncate(start);
    true
}

struct SearchBoxImeAnchor {
    inner: AnyElement,
    focus_id: FocusId,
    composing: bool,
    query: String,
    preedit: String,
    cursor: usize,
    font_size: f32,
}

impl UiElement for SearchBoxImeAnchor {
    type RequestLayoutState = [crate::runtime::element::LineShapeKey; 2];
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let el = self.inner.request_layout(window, cx);
        let keys = [&self.query, &self.preedit].map(|text| {
            window.request_shaped_line(
                text.clone(),
                None,
                self.font_size,
                self.font_size * 1.4,
                400,
                false,
            )
        });
        (el, keys)
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        self.inner.prepaint(bounds, node, window, cx);
        // Query and underlined preedit are separate layout runs.
        let query_x = window.shaped_line(layout[0]).map_or(0., |line| {
            if self.composing {
                line.width.ceil()
            } else {
                line.x_at_byte(&self.query, self.query.len(), meneau_text::Affinity::Before)
            }
        });
        let composing_x = window.shaped_line(layout[1]).map_or(0., |line| {
            line.x_at_byte(&self.preedit, self.cursor, meneau_text::Affinity::Before)
        });
        let caret_x = (bounds.x + 10.0 + query_x + composing_x).clamp(
            bounds.x + 10.0,
            (bounds.right() - 10.0).max(bounds.x + 10.0),
        );
        let caret_h = (self.font_size * 1.4).min((bounds.height - 8.0).max(1.0));
        let caret_y = bounds.y + ((bounds.height - caret_h) * 0.5).max(0.0);
        window.set_ime_client(
            self.focus_id,
            crate::runtime::TextInputClient {
                allowed: true,
                composing: self.composing,
                caret: Some(Rect::new(caret_x, caret_y, 2.0, caret_h.max(1.0))),
            },
        );
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        _layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        self.inner.paint(bounds, node, window, cx, scene);
    }
}

/// Layout state carried by [`CommandPalette`].
pub struct CommandPaletteLayoutState {
    inner: AnyElement,
}

impl UiElement for CommandPalette {
    type RequestLayoutState = CommandPaletteLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        if let Some(ref host) = self.host
            && host.read(cx).is_some_and(|h| {
                let is_open = self.open.unwrap_or(h.open);
                let fid = self.focus_id.unwrap_or(h.focus);
                h.preedit.is_some() && (!is_open || !window.is_focused(fid))
            })
        {
            host.update(cx, |h, hcx| {
                if h.preedit.take().is_some() {
                    hcx.notify();
                }
            });
        }
        let mut inner = self.build_palette(window, cx);
        let el = inner.request_layout(window, cx);
        (el, CommandPaletteLayoutState { inner })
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
    use crate::input::command::Command;
    use meneau_core::Size;

    #[derive(Default)]
    struct AppState {
        ran: Vec<String>,
        can_save: bool,
    }

    fn sample_registry() -> CommandRegistry<AppState> {
        let mut registry = CommandRegistry::new();
        let _ = registry.register(
            Command::new("file.save", "Save file", |s: &mut AppState| {
                s.ran.push("save".into());
            })
            .with_category("File")
            .enabled_when(|s| s.can_save),
        );
        let _ = registry.register(
            Command::new("file.open", "Open file", |s: &mut AppState| {
                s.ran.push("open".into());
            })
            .with_category("File"),
        );
        let _ = registry.register(
            Command::new("view.theme", "Toggle theme", |s: &mut AppState| {
                s.ran.push("theme".into());
            })
            .with_category("View"),
        );
        registry
    }

    #[test]
    fn filters_skips_disabled_and_executes_selected() {
        let registry = sample_registry();
        let mut state = AppState {
            ran: Vec::new(),
            can_save: false,
        };
        let mut model = CommandPaletteModel::from_registry(&registry, &state, |id| {
            (id.as_str() == "file.open").then(|| "Ctrl+O".into())
        });

        // First enabled item is "file.open" (index 1).
        assert_eq!(
            model.confirm().as_ref().map(CommandId::as_str),
            Some("file.open")
        );

        // Fuzzy query "tth" matches "Toggle theme".
        model.set_query("tth");
        assert_eq!(model.len(), 1);
        assert_eq!(
            model.confirm().as_ref().map(CommandId::as_str),
            Some("view.theme")
        );

        // Clear query and cycle selection.
        model.set_query("");
        model.select_next();
        assert_eq!(
            model.confirm().as_ref().map(CommandId::as_str),
            Some("file.open")
        );
        assert_eq!(
            model.execute_selected(&registry, &mut state),
            Some(CommandOutcome::Executed)
        );
        assert_eq!(state.ran, vec!["open"]);
    }

    #[test]
    fn host_and_palette_widget_layout_open_and_closed() {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(800.0, 600.0), 1.0);
        let model = CommandPaletteModel::new(vec![
            CommandPaletteEntry::new("cmd.a", "Alpha").with_shortcut("Ctrl+A"),
            CommandPaletteEntry::new("cmd.b", "Beta").with_enabled(false),
        ]);
        let host = cx.new_entity(|cx| CommandPaletteHost::new(model.clone(), cx));

        let mut closed = CommandPalette::from_host(&host).key("palette");
        let (closed_el, _) = closed.request_layout(&mut window, &mut cx);
        assert!(closed_el.children.is_empty());

        host.update(&mut cx, |h, cx| h.open(cx));
        let mut opened = CommandPalette::from_host(&host).key("palette");
        let (open_el, _) = opened.request_layout(&mut window, &mut cx);
        assert!(!open_el.children.is_empty());

        let mut direct = command_palette(&model)
            .open(true)
            .placeholder("Search...")
            .key("direct_palette");
        let (direct_el, _) = direct.request_layout(&mut window, &mut cx);
        assert!(!direct_el.children.is_empty());
    }

    #[test]
    fn move_selection_handles_usize_max_without_overflow() {
        let mut state = CommandPaletteState::new().selected(0);
        assert_eq!(
            state.move_selection(usize::MAX, false, |idx| idx == usize::MAX - 1),
            Some(usize::MAX - 1)
        );
        assert_eq!(
            state.move_selection(usize::MAX, true, |idx| idx == 0),
            Some(0)
        );
        state.set_selected(Some(usize::MAX));
        assert_eq!(
            state.move_selection(usize::MAX, false, |idx| idx == usize::MAX - 1),
            Some(usize::MAX - 1)
        );
        state.set_selected(Some(usize::MAX));
        assert_eq!(
            state.move_selection(usize::MAX, true, |idx| idx == 0),
            Some(0)
        );
    }

    #[test]
    fn command_items_convert_and_transient_states_render() {
        let mut model = CommandPaletteModel::from_items([
            CommandItem::new("cmd.open", "Open")
                .category("File")
                .shortcut("Ctrl+O"),
            CommandItem::new("cmd.save", "Save").disabled(true),
            CommandItem::new("cmd.close", "Close"),
        ]);
        model.state_mut().set_hovered(Some(2));
        model.state_mut().set_pressed(Some(0));
        model.state_mut().set_focused(Some(2));

        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(800.0, 600.0), 1.0);
        let mut palette = command_palette(&model);
        let (el, _) = palette.request_layout(&mut window, &mut cx);
        assert!(!el.children.is_empty());
        let roundtrip: CommandItem = model.entries()[0].clone().into_item();
        assert_eq!(roundtrip.id().as_str(), "cmd.open");
        assert_eq!(
            roundtrip.category_label().map(SharedString::as_str),
            Some("File")
        );
    }

    #[test]
    fn rendered_scene_shows_distinct_row_fills_focus_border_and_reveals_long_list_selection() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};
        use meneau_core::{InputBatchId, InputEvent, KeyState, Modifiers, SceneCommand};

        struct SnapshotView {
            model: CommandPaletteModel,
        }
        impl View for SnapshotView {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                div()
                    .size_full()
                    .child(command_palette(&self.model).open(true))
                    .into_node()
            }
        }

        // Verify distinct visual fills for pressed, selected, hovered rows and focus border.
        let mut model = CommandPaletteModel::from_items([
            CommandItem::new("cmd.pressed", "Pressed Row"),
            CommandItem::new("cmd.selected", "Selected Row"),
            CommandItem::new("cmd.hovered", "Hovered Row"),
            CommandItem::new("cmd.focused", "Focused Row"),
        ]);
        model.state_mut().set_pressed(Some(0));
        model.state_mut().set_selected(Some(1));
        model.state_mut().set_hovered(Some(2));
        model.state_mut().set_focused(Some(1));

        let mut cx = AppContext::new();
        let theme = cx.theme();
        let view = cx.new_entity(|_| SnapshotView { model });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(800.0, 600.0), 1.0);
        let scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let row = |title: &str| {
            window
                .accessibility()
                .unwrap()
                .iter()
                .find(|n| {
                    n.role == AccessibilityRole::ListItem && n.label.as_deref() == Some(title)
                })
                .unwrap()
                .rect
        };
        let selected = row("Selected Row");
        for (bounds, expected) in [
            (row("Pressed Row"), theme.accent),
            (selected.inset(meneau_core::Edges::all(0.5)), theme.selected),
            (row("Hovered Row"), theme.hover),
        ] {
            assert!(scene.commands().iter().any(|cmd| matches!(cmd,
                SceneCommand::FillRect{rect,color,..} if *rect==bounds && *color==expected)));
        }
        assert!(scene.commands().iter().any(|cmd|matches!(cmd,
            SceneCommand::StrokeEdgesRect{rect,color,..} if *rect==selected && *color==theme.focus)));

        // Verify reactive host handles same-batch Space, ArrowDown/Up, Backspace, and long-list scroll follow.
        struct HostView {
            host: Entity<CommandPaletteHost>,
        }
        impl View for HostView {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                div()
                    .size_full()
                    .child(CommandPalette::from_host(&self.host).key("long-palette"))
                    .into_node()
            }
        }

        let mut entries: Vec<CommandPaletteEntry> = (0..30)
            .map(|i| {
                CommandPaletteEntry::new(format!("cmd.{i:02}"), format!("Command Item {i:02}"))
            })
            .collect();
        entries.push(CommandPaletteEntry::new("file.open", "Open File"));
        let host =
            cx.new_entity(|ecx| CommandPaletteHost::new(CommandPaletteModel::new(entries), ecx));
        host.update(&mut cx, |h, hcx| h.open(hcx));

        let host_view = cx.new_entity(|_| HostView { host: host.clone() });
        let host_root = AnyView::from_view(host_view);
        let mut window = WindowContext::new(Size::new(800.0, 600.0), 1.0);
        let _scene = window.render_root(&host_root, &mut cx, &mut MonospaceEstimateMeasurer);

        // Navigate down 18 times past the 320px list height (~9 rows visible).
        for _ in 0..18 {
            window.dispatch_input(
                InputEvent::Key {
                    key: InputKey::ArrowDown,
                    state: KeyState::Pressed,
                    modifiers: Modifiers::NONE,
                    repeat: false,
                },
                &mut cx,
            );
        }
        assert_eq!(
            host.read(&cx)
                .expect("host")
                .model()
                .confirm()
                .as_ref()
                .map(CommandId::as_str),
            Some("cmd.18")
        );
        let scrolled_scene =
            window.render_root(&host_root, &mut cx, &mut MonospaceEstimateMeasurer);
        let scroll_y = host
            .read(&cx)
            .expect("host")
            .scroll_model()
            .read(&cx)
            .map(|s| s.offset_y())
            .unwrap_or(0.0);
        assert!(
            scroll_y > 0.0,
            "long-list navigation must scroll list viewport down, got offset_y={scroll_y}"
        );
        let viewport = window
            .accessibility()
            .unwrap()
            .iter()
            .find(|n| n.role == AccessibilityRole::ScrollView)
            .unwrap()
            .rect;
        let target = scrolled_scene
            .texts()
            .iter()
            .find(|r| r.text.as_ref() == "Command Item 18")
            .unwrap()
            .bounds;
        assert_eq!(target.intersect(viewport), target);

        // ArrowUp moves back to cmd.17.
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::ArrowUp,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(
            host.read(&cx)
                .expect("host")
                .model()
                .confirm()
                .as_ref()
                .map(CommandId::as_str),
            Some("cmd.17")
        );

        // Same-batch KeyDown(Space) + Text(" ") enters spaces into query ("open file").
        window.dispatch_input(InputEvent::Text("open".into()), &mut cx);
        let batch = InputBatchId(42);
        window.dispatch_input_batch(
            batch,
            InputEvent::Key {
                key: InputKey::Space,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        window.dispatch_input_batch(batch, InputEvent::Text(" ".into()), &mut cx);
        window.dispatch_input(InputEvent::Text("file".into()), &mut cx);
        assert_eq!(host.read(&cx).expect("host").model().query(), "open file");
        assert_eq!(host.read(&cx).expect("host").model().len(), 1);
        assert_eq!(
            host.read(&cx)
                .expect("host")
                .model()
                .confirm()
                .as_ref()
                .map(CommandId::as_str),
            Some("file.open")
        );

        // Backspace trims query cleanly.
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Backspace,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(host.read(&cx).expect("host").model().query(), "open fil");
    }

    #[test]
    fn command_palette_supports_ime_commit_and_zwj_grapheme_backspace() {
        use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
        use crate::runtime::view::{IntoNode, Node, Ui, View};
        use meneau_core::{InputEvent, KeyState, Modifiers};

        struct HostView {
            host: Entity<CommandPaletteHost>,
        }
        impl View for HostView {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                div()
                    .size_full()
                    .child(CommandPalette::from_host(&self.host).key("ime-palette"))
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let entries = vec![
            CommandPaletteEntry::new("cmd.zh", "打开中文文档"),
            CommandPaletteEntry::new("cmd.en", "Open English File"),
        ];
        let host =
            cx.new_entity(|ecx| CommandPaletteHost::new(CommandPaletteModel::new(entries), ecx));
        host.update(&mut cx, |h, hcx| h.open(hcx));
        let focus_id = host.read(&cx).expect("host").focus_id();

        let root = AnyView::from_view(cx.new_entity(|_| HostView { host: host.clone() }));
        let mut window = WindowContext::new(Size::new(800.0, 600.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.focus(focus_id);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        assert!(
            window.ime_allowed(),
            "command palette search box must enable IME"
        );
        assert!(
            window.ime_cursor_rect().is_some(),
            "command palette search box must publish an IME caret rect"
        );

        // Preedit + Commit("中文") updates query and filters matching commands.
        assert!(window.dispatch_ime(
            ImeUpdate::Preedit {
                text: "zhongwen".to_owned(),
                cursor: Some((0, 8)),
            },
            &mut cx,
        ));
        assert_eq!(host.read(&cx).expect("host").model().query(), "");
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert!(
            window.ime_client().is_some_and(|c| c.composing),
            "IME client must report composing during preedit"
        );

        assert!(window.dispatch_ime(ImeUpdate::Commit("中文".to_owned()), &mut cx));
        assert_eq!(host.read(&cx).expect("host").model().query(), "中文");
        assert_eq!(host.read(&cx).expect("host").model().len(), 1);
        assert_eq!(
            host.read(&cx)
                .expect("host")
                .model()
                .confirm()
                .as_ref()
                .map(CommandId::as_str),
            Some("cmd.zh")
        );

        // Appending a ZWJ family emoji and combining mark, then pressing Backspace deletes
        // each extended grapheme cluster in a single keystroke.
        let zwj = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
        window.dispatch_input(InputEvent::Text(format!("e\u{0301}{zwj}")), &mut cx);
        assert_eq!(
            host.read(&cx).expect("host").model().query(),
            format!("中文e\u{0301}{zwj}")
        );

        let backspace = InputEvent::Key {
            key: InputKey::Backspace,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        };
        window.dispatch_input(backspace.clone(), &mut cx);
        assert_eq!(
            host.read(&cx).expect("host").model().query(),
            "中文e\u{0301}",
            "Backspace must delete the entire ZWJ emoji cluster at once"
        );
        window.dispatch_input(backspace, &mut cx);
        assert_eq!(
            host.read(&cx).expect("host").model().query(),
            "中文",
            "Backspace must delete base + combining mark cluster at once"
        );
    }

    #[cfg(not(miri))]
    #[test]
    fn snapshot_keeps_focus_and_composes_consecutive_edits() {
        use crate::runtime::{AnyView, IntoNode, Node, TextMeasurer, Ui, View};
        use meneau_core::{InputEvent, KeyState, Modifiers};
        struct Snapshot(CommandPaletteModel);
        impl View for Snapshot {
            fn view(&self, ui: &Ui<Self>) -> Node {
                let action = ui.action_with(|m, q: &String, tx| {
                    m.0.set_query(q);
                    tx.notify();
                });
                div()
                    .size_full()
                    .child(command_palette(&self.0).on_query_change(move |q, w, cx| {
                        action.dispatch(&q.to_owned(), w, cx).unwrap();
                    }))
                    .into_node()
            }
        }
        let mut app = AppContext::new();
        let model = app.new_entity(|_| Snapshot(CommandPaletteModel::default()));
        let root = AnyView::from_view(model.clone());
        let mut w = WindowContext::new(Size::new(800., 600.), 1.);
        let mut fonts = meneau_text::CosmicTextEngine::new();
        let _ = w.render_root(&root, &mut app, &mut fonts);
        let focus = w.focused().unwrap();
        assert!(w.ime_allowed());
        for text in ["W", "i", "x"] {
            assert!(w.dispatch_input(InputEvent::Text(text.into()), &mut app));
        }
        w.dispatch_input(
            InputEvent::Key {
                key: InputKey::Backspace,
                state: KeyState::Pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            &mut app,
        );
        w.dispatch_ime(ImeUpdate::Commit("!".into()), &mut app);
        assert_eq!(model.read(&app).unwrap().0.query(), "Wi!");
        let _ = w.render_root(&root, &mut app, &mut fonts);
        assert_eq!(w.focused(), Some(focus));
        let text = "\u{4e2d}\u{6587}\u{1f642}e\u{301}";
        let line = fonts
            .shape_text_line(text, None, 13.5, 13.5 * 1.4, 400, false)
            .unwrap();
        let mut origin = 0.;
        for byte in [0, 3, 6, text.len()] {
            assert!(w.dispatch_ime(
                ImeUpdate::Preedit {
                    text: text.into(),
                    cursor: Some((0, byte))
                },
                &mut app
            ));
            let _ = w.render_root(&root, &mut app, &mut fonts);
            assert!(w.ime_client().unwrap().composing);
            let x = w.ime_cursor_rect().unwrap().x;
            if byte == 0 {
                origin = x;
            }
            let expected = line.x_at_byte(text, byte, meneau_text::Affinity::Before);
            assert!(
                (x - origin - expected).abs() < 0.01,
                "{x} {origin} {expected}"
            );
        }
        assert!(w.dispatch_ime(ImeUpdate::Commit(text.into()), &mut app));
        assert_eq!(model.read(&app).unwrap().0.query(), format!("Wi!{text}"));
    }

    #[test]
    fn snapshot_same_frame_query_enter_ime_cancel_and_reentrancy() {
        use crate::runtime::{AnyView, IntoNode, Node, Ui, View};
        use meneau_core::{InputEvent, KeyState, Modifiers};
        let initial = CommandPaletteModel::new(vec![
            CommandItem::new("cmd.delete", "Delete All").into(),
            CommandItem::new("cmd.open", "Open File").into(),
        ]);

        let confirmed = Rc::new(RefCell::new(Vec::<CommandId>::new()));
        let confirmed_ref = confirmed.clone();
        let queries = Rc::new(RefCell::new(Vec::<String>::new()));
        let queries_ref = queries.clone();

        struct PaletteView {
            model: CommandPaletteModel,
            confirmed: Rc<RefCell<Vec<CommandId>>>,
            queries: Rc<RefCell<Vec<String>>>,
        }
        impl View for PaletteView {
            fn view(&self, _ui: &Ui<Self>) -> Node {
                let confirmed = self.confirmed.clone();
                let queries = self.queries.clone();
                div()
                    .size_full()
                    .child(
                        command_palette(&self.model)
                            .on_query_change(move |q, w, cx| {
                                queries.borrow_mut().push(q.to_owned());
                                // Re-entrantly dispatch a key event from inside the callback:
                                // must never panic on RefCell::borrow_mut.
                                if q == "reenter" {
                                    let _ = w.dispatch_input(
                                        InputEvent::Key {
                                            key: InputKey::ArrowDown,
                                            state: KeyState::Pressed,
                                            repeat: false,
                                            modifiers: Modifiers::NONE,
                                        },
                                        cx,
                                    );
                                }
                            })
                            .on_select(move |id, _, _| {
                                confirmed.borrow_mut().push(id.clone());
                            }),
                    )
                    .into_node()
            }
        }

        let mut app = AppContext::new();
        let view = app.new_entity(|_| PaletteView {
            model: initial,
            confirmed: confirmed_ref,
            queries: queries_ref,
        });
        let root = AnyView::from_view(view.clone());
        let mut w = WindowContext::new(Size::new(800., 600.), 1.);
        let mut fonts = crate::runtime::MonospaceEstimateMeasurer;
        let _ = w.render_root(&root, &mut app, &mut fonts);

        // 1. IME Preedit active: Enter must NOT confirm a command, and Escape
        //    must invalidate the active composition so a late Commit is ignored.
        assert!(w.dispatch_ime(
            ImeUpdate::Preedit {
                text: "zhong".into(),
                cursor: Some((0, 5)),
            },
            &mut app
        ));
        w.dispatch_input(
            InputEvent::Key {
                key: InputKey::Enter,
                state: KeyState::Pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            &mut app,
        );
        assert!(confirmed.borrow().is_empty());

        w.dispatch_input(
            InputEvent::Key {
                key: InputKey::Escape,
                state: KeyState::Pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            &mut app,
        );
        assert!(!w.dispatch_ime(ImeUpdate::Commit("中".into()), &mut app));
        assert!(queries.borrow().is_empty());

        // 2. Re-entrant callback during TextInput must not panic on RefMut.
        assert!(w.dispatch_input(InputEvent::Text("reenter".into()), &mut app));
        for _ in 0..7 {
            w.dispatch_input(
                InputEvent::Key {
                    key: InputKey::Backspace,
                    state: KeyState::Pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
                &mut app,
            );
        }

        // 3. Same-frame query update ("open") followed immediately by Enter must
        //    confirm "cmd.open", NOT the previous frame's "cmd.delete".
        assert!(w.dispatch_input(InputEvent::Text("open".into()), &mut app));
        w.dispatch_input(
            InputEvent::Key {
                key: InputKey::Enter,
                state: KeyState::Pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            &mut app,
        );
        assert_eq!(
            confirmed.borrow().as_slice(),
            &[CommandId::from("cmd.open")]
        );
        // 4. After confirming closed, a second same-frame Enter must not confirm again.
        w.dispatch_input(
            InputEvent::Key {
                key: InputKey::Enter,
                state: KeyState::Pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            &mut app,
        );
        assert_eq!(
            confirmed.borrow().as_slice(),
            &[CommandId::from("cmd.open")]
        );
    }

    #[test]
    fn host_same_frame_stale_row_click_closed_enter_reentrant_query_and_ime_empty_commit() {
        use crate::runtime::{AnyView, IntoNode, Node, Ui, View};
        use meneau_core::{
            ClickCount, InputBatchId, InputEvent, KeyState, Modifiers, Point, PointerButton,
            PointerContact, PointerEvent, PointerId,
        };

        let events = Rc::new(RefCell::new(Vec::<CommandPaletteEvent>::new()));
        let cb_selected = Rc::new(RefCell::new(Vec::<CommandId>::new()));
        let queries = Rc::new(RefCell::new(Vec::<String>::new()));

        let mut app = AppContext::new();
        let host = app.new_entity(|cx| {
            let mut h = CommandPaletteHost::new(
                CommandPaletteModel::new(vec![
                    CommandItem::new("cmd.delete", "Delete All").into(),
                    CommandItem::new("cmd.open", "Open File").into(),
                ]),
                cx,
            );
            h.open(cx);
            h
        });
        let ev_clone = events.clone();
        let _sub = app.subscribe(&host, move |ev: &CommandPaletteEvent, _| {
            ev_clone.borrow_mut().push(ev.clone());
        });

        struct HostView {
            host: Entity<CommandPaletteHost>,
            cb_selected: Rc<RefCell<Vec<CommandId>>>,
            queries: Rc<RefCell<Vec<String>>>,
        }
        impl View for HostView {
            fn view(&self, _ui: &Ui<Self>) -> Node {
                let cb_selected = self.cb_selected.clone();
                let queries = self.queries.clone();
                div()
                    .size_full()
                    .child(
                        CommandPalette::from_host(&self.host)
                            .on_query_change(move |q, w, cx| {
                                queries.borrow_mut().push(q.to_owned());
                                if q == "a" {
                                    let _ = w.dispatch_ime(ImeUpdate::Commit("b".into()), cx);
                                }
                            })
                            .on_select(move |id, _, _| {
                                cb_selected.borrow_mut().push(id.clone());
                            }),
                    )
                    .into_node()
            }
        }

        let view = app.new_entity(|_| HostView {
            host: host.clone(),
            cb_selected: cb_selected.clone(),
            queries: queries.clone(),
        });
        let root = AnyView::from_view(view);
        let mut w = WindowContext::new(Size::new(800., 600.), 1.);
        let mut fonts = crate::runtime::MonospaceEstimateMeasurer;
        let _ = w.render_root(&root, &mut app, &mut fonts);

        // 1. IME Escape followed by Commit("") then late Commit("中") must reject both.
        assert!(w.dispatch_ime(
            ImeUpdate::Preedit {
                text: "zhong".into(),
                cursor: Some((0, 5)),
            },
            &mut app
        ));
        // ArrowLeft while composing must prevent_default so same-batch Text is suppressed.
        let batch = InputBatchId(1);
        w.dispatch_input_batch(
            batch,
            InputEvent::Key {
                key: InputKey::ArrowLeft,
                state: KeyState::Pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            &mut app,
        );
        w.dispatch_input_batch(batch, InputEvent::Text("X".into()), &mut app);
        assert_eq!(host.read(&app).unwrap().model().query(), "");

        w.dispatch_input(
            InputEvent::Key {
                key: InputKey::Escape,
                state: KeyState::Pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            &mut app,
        );
        assert!(!w.dispatch_ime(ImeUpdate::Commit(String::new()), &mut app));
        assert!(!w.dispatch_ime(ImeUpdate::Commit("中".into()), &mut app));
        assert_eq!(host.read(&app).unwrap().model().query(), "");

        // 2. Re-entrant on_query_change ("a" -> dispatches "b") must deliver BOTH "a" and "ab".
        w.dispatch_input(InputEvent::Text("a".into()), &mut app);
        assert_eq!(host.read(&app).unwrap().model().query(), "ab");
        assert_eq!(queries.borrow().as_slice(), &["a", "ab"]);

        // Reset query and render fresh frame so "cmd.delete" row is at index 0.
        host.update(&mut app, |h, hcx| h.set_query("", hcx));
        let scene = w.render_root(&root, &mut app, &mut fonts);
        let delete_bounds = scene
            .texts()
            .iter()
            .find(|t| t.text.as_ref() == "Delete All")
            .expect("Delete All row")
            .bounds;

        // 3. Same-frame filter to "open", then click old Delete All coordinates:
        //    must NOT confirm "cmd.delete" or mismatch Selected("open") vs callback("delete").
        w.dispatch_input(InputEvent::Text("open".into()), &mut app);
        let cx_pt = Point::new(
            delete_bounds.x + delete_bounds.width * 0.5,
            delete_bounds.y + delete_bounds.height * 0.5,
        );
        w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: cx_pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::default(),
            }),
            &mut app,
        );
        w.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: cx_pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::default(),
            }),
            &mut app,
        );
        assert!(events.borrow().is_empty());
        assert!(cb_selected.borrow().is_empty());
        assert!(host.read(&app).unwrap().is_open());

        // 4. Enter confirms "cmd.open" once; a second same-frame Enter must NOT confirm again.
        let enter = InputEvent::Key {
            key: InputKey::Enter,
            state: KeyState::Pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        w.dispatch_input(enter.clone(), &mut app);
        w.dispatch_input(enter, &mut app);
        assert_eq!(
            events.borrow().as_slice(),
            &[CommandPaletteEvent::Selected(CommandId::from("cmd.open"))]
        );
        assert_eq!(
            cb_selected.borrow().as_slice(),
            &[CommandId::from("cmd.open")]
        );
    }
}
