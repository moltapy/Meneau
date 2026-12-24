//! Out-of-the-box interactive single-line [`TextField`] built on [`UiElement`],
//! [`Entity<TextFieldModel>`], [`Signal<SharedString>`], and `SceneCommand::Text`.
//!
//! Features:
//! - Grapheme-safe editing, word navigation (`Ctrl+Left`/`Right`), `Shift`
//!   selection, `Home`/`End`, `Ctrl+A`, `Ctrl+Backspace`/`Delete`
//! - Undo / Redo (`Ctrl+Z`, `Ctrl+Y`, `Ctrl+Shift+Z`)
//! - Clipboard (`Ctrl+C`/`X`/`V`) via [`WindowContext`]
//! - Click-to-caret, double-click word select, triple-click select all, and
//!   drag selection with [`WindowContext::capture_pointer`]
//! - IME preedit underline rendering + automatic `window.set_ime(true, Some(caret_rect))`
//! - Fine-grained reactive [`TextFieldModel::value_signal`] + typed [`TextFieldEvent`]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use meneau_core::{
    ClickCount, Color, Corners, CursorIcon, Edges, Element, InputKey, LayoutNode, Length,
    Modifiers, Pixels, Point, PointerButton, Rect, Scene, SceneCommand, SceneTextRun, Size,
};
use meneau_text::{Affinity, ShapedLine, TextEdit, TextSelection};

use crate::runtime::element::{
    FocusId, HitNode, ImeUpdate, KeyDownEvent, LineShapeKey, MouseDownEvent, TextInputEvent,
    UiElement, WindowContext,
};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, ReadSignal, SharedString, Signal,
};
use crate::runtime::transaction::UiAction;

/// Typed events emitted by [`TextFieldModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextFieldEvent {
    /// The clipboard rejected a copy or cut. The selection is intact.
    ClipboardError(meneau_core::DesktopError),
    /// Emitted whenever the field's text changes.
    Changed(SharedString),
    /// Emitted when the user presses `Enter` while focused.
    Submitted(SharedString),
}

type FieldCallback = Rc<RefCell<dyn FnMut(&SharedString, &mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum FieldHandler {
    Legacy(FieldCallback),
    Action(UiAction<SharedString>),
}

impl FieldHandler {
    fn invoke(
        &self,
        value: &SharedString,
        control: Option<&mut crate::runtime::element::EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(value, window, cx);
                }
            }
            Self::Action(action) => {
                action.dispatch_widget(value, false, control, window, cx);
            }
        }
    }
}

/// Stateful model for a [`TextField`], stored in an [`Entity<TextFieldModel>`].
///
/// The entity owns the editing state machine, undo history, focus handle, and
/// typed events; [`TextFieldModel::value_signal`] exposes a fine-grained
/// reactive [`Signal<SharedString>`] leaf for direct text bindings without
/// re-rendering parent views.
pub struct TextFieldModel {
    edit: TextEdit,
    value: Signal<SharedString>,
    focus_id: FocusId,
    scroll_x: f32,
    last_shaped: Option<Arc<ShapedLine>>,
    last_text_rect: Rect,
    last_font_size: f32,
    last_password: bool,
}

impl EventEmitter<TextFieldEvent> for TextFieldModel {}

impl TextFieldModel {
    /// Creates a new single-line text field model with `initial` text.
    pub fn new(initial: impl Into<String>, cx: &mut EntityContext<'_, Self>) -> Self {
        let edit = TextEdit::new(initial);
        let value = cx.signal(SharedString::from(edit.text().to_owned()));
        Self {
            edit,
            value,
            focus_id: FocusId::new(),
            scroll_x: 0.0,
            last_shaped: None,
            last_text_rect: Rect::ZERO,
            last_font_size: 13.0,
            last_password: false,
        }
    }

    /// Returns the stable [`FocusId`] associated with this text field.
    pub const fn focus_id(&self) -> FocusId {
        self.focus_id
    }

    /// Returns a fine-grained read-only reactive [`ReadSignal<SharedString>`] tracking the current value.
    pub fn value_signal(&self) -> ReadSignal<SharedString> {
        self.value.read_only()
    }

    /// Returns the current text content.
    pub fn text(&self) -> &str {
        self.edit.text()
    }

    /// Returns the current byte selection.
    pub const fn selection(&self) -> TextSelection {
        self.edit.selection()
    }

    /// Returns whether an IME composition preedit is active.
    pub fn is_composing(&self) -> bool {
        self.edit.is_composing()
    }

    /// Replaces the text content, placing the caret at the end and emitting [`TextFieldEvent::Changed`].
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut EntityContext<'_, Self>) {
        self.edit.set_text(text);
        self.scroll_x = 0.0;
        self.sync_value_and_emit(cx);
    }

    /// Clears the text content.
    pub fn clear(&mut self, cx: &mut EntityContext<'_, Self>) {
        if !self.edit.is_empty() || self.edit.is_composing() {
            self.edit.set_text("");
            self.scroll_x = 0.0;
            self.sync_value_and_emit(cx);
        }
    }

    /// Selects the entire field content.
    pub fn select_all(&mut self, cx: &mut EntityContext<'_, Self>) {
        self.abort_preedit();
        self.edit.select_all();
        cx.notify();
    }

    fn sync_value_and_emit(&mut self, cx: &mut EntityContext<'_, Self>) -> SharedString {
        let shared = SharedString::from(self.edit.text().to_owned());
        self.value.set(shared.clone(), cx.app());
        cx.emit(TextFieldEvent::Changed(shared.clone()));
        cx.notify();
        shared
    }

    fn display_text(&self, password: bool) -> String {
        if !password {
            return self.edit.text().to_owned();
        }
        let count = self.edit.text().chars().count();
        "•".repeat(count)
    }

    /// Maps a byte offset in `self.edit.text()` to the corresponding byte offset
    /// in the masked display string when `password` is enabled.
    fn doc_byte_to_display_byte(&self, doc_byte: usize, password: bool) -> usize {
        if !password {
            return doc_byte.min(self.edit.text().len());
        }
        let clamped = doc_byte.min(self.edit.text().len());
        let mut chars = 0usize;
        for (idx, _) in self.edit.text().char_indices() {
            if idx >= clamped {
                break;
            }
            chars += 1;
        }
        chars * "•".len()
    }

    /// Maps a display byte offset back to a document byte offset when `password` is enabled.
    fn display_byte_to_doc_byte(&self, display_byte: usize, password: bool) -> usize {
        if !password {
            return display_byte.min(self.edit.text().len());
        }
        let bullet_len = "•".len();
        let char_idx = display_byte / bullet_len;
        self.edit
            .text()
            .char_indices()
            .nth(char_idx)
            .map_or(self.edit.text().len(), |(idx, _)| idx)
    }

    fn byte_to_x(&self, doc_byte: usize, password: bool, font_size: f32) -> f32 {
        let text = self.display_text(password);
        let disp_byte = self.doc_byte_to_display_byte(doc_byte, password);
        if let Some(shaped) = self.last_shaped.as_ref() {
            shaped.x_at_byte(&text, disp_byte, Affinity::Before)
        } else {
            let prefix = text.get(..disp_byte).unwrap_or(&text);
            prefix.chars().count() as f32 * font_size.max(1.0) * 0.6
        }
    }

    fn x_to_byte(&self, local_x: f32) -> usize {
        let content_x = (local_x + self.scroll_x).max(0.0);
        let text = self.display_text(self.last_password);
        let disp_byte = if let Some(shaped) = self.last_shaped.as_ref() {
            shaped.hit_test(&text, content_x).byte
        } else {
            let char_w = (self.last_font_size.max(1.0)) * 0.6;
            let idx = (content_x / char_w).round().max(0.0) as usize;
            text.char_indices()
                .nth(idx)
                .map_or(text.len(), |(byte, _)| byte)
        };
        self.display_byte_to_doc_byte(disp_byte, self.last_password)
    }

    fn active_caret_byte(&self) -> usize {
        self.edit
            .composition()
            .and_then(|comp| comp.cursor().map(|cursor| comp.range().start + cursor.end))
            .unwrap_or_else(|| self.edit.selection().focus())
    }

    fn ensure_caret_visible(&mut self, viewport_width: f32, password: bool, font_size: f32) {
        if viewport_width <= 1.0 {
            self.scroll_x = 0.0;
            return;
        }
        let caret_x = self.byte_to_x(self.active_caret_byte(), password, font_size);
        let margin = 4.0f32.min(viewport_width * 0.25);
        if caret_x < self.scroll_x + margin {
            self.scroll_x = (caret_x - margin).max(0.0);
        } else if caret_x > self.scroll_x + viewport_width - margin {
            self.scroll_x = (caret_x - viewport_width + margin).max(0.0);
        }
        let total_w = self.byte_to_x(self.edit.len(), password, font_size);
        let max_scroll = (total_w - viewport_width + margin).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_scroll);
    }

    fn abort_preedit(&mut self) -> bool {
        if self.edit.abort_composition() {
            self.last_shaped = None;
            return true;
        }
        false
    }

    fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        read_only: bool,
        password: bool,
        window: &mut WindowContext,
        cx: &mut EntityContext<'_, Self>,
    ) -> (bool, Option<SharedString>, bool) {
        let primary = if cfg!(target_os = "macos") {
            ev.modifiers.meta && !ev.modifiers.control
        } else {
            ev.modifiers.control || ev.modifiers.meta
        };
        let word_mod = if cfg!(target_os = "macos") {
            ev.modifiers.alt && !ev.modifiers.meta && !ev.modifiers.control
        } else {
            primary && !ev.modifiers.alt
        };
        let mac_ctrl = cfg!(target_os = "macos")
            && ev.modifiers.control
            && !ev.modifiers.meta
            && !ev.modifiers.alt;
        let shift = ev.modifiers.shift;
        let mut changed = false;
        let mut submitted = false;
        let mut handled = true;

        let navigation = match ev.key {
            InputKey::ArrowLeft | InputKey::ArrowRight | InputKey::Home | InputKey::End => true,
            InputKey::Character(ch) => {
                (primary && !ev.modifiers.alt && ch.eq_ignore_ascii_case(&'a'))
                    || (mac_ctrl && matches!(ch.to_ascii_lowercase(), 'a' | 'e' | 'b' | 'f'))
            }
            _ => false,
        };
        if navigation {
            self.abort_preedit();
        }

        match ev.key {
            InputKey::ArrowLeft => {
                if cfg!(target_os = "macos") && primary {
                    self.edit.move_home(shift);
                } else if word_mod {
                    self.edit.move_word_left(shift);
                } else {
                    self.edit.move_left(shift);
                }
            }
            InputKey::ArrowRight => {
                if cfg!(target_os = "macos") && primary {
                    self.edit.move_end(shift);
                } else if word_mod {
                    self.edit.move_word_right(shift);
                } else {
                    self.edit.move_right(shift);
                }
            }
            InputKey::Home => {
                self.edit.move_home(shift);
            }
            InputKey::End => {
                self.edit.move_end(shift);
            }
            InputKey::Backspace if !read_only => {
                if self.abort_preedit() {
                    // Restoring pre-composition text leaves committed value unchanged.
                } else {
                    changed = if cfg!(target_os = "macos") && primary {
                        self.edit.delete_to_line_start()
                    } else if word_mod {
                        self.edit.delete_word_backward()
                    } else {
                        self.edit.backspace()
                    };
                }
            }
            InputKey::Delete if !read_only => {
                if self.abort_preedit() {
                    // Restoring pre-composition text leaves committed value unchanged.
                } else {
                    changed = if word_mod {
                        self.edit.delete_word_forward()
                    } else {
                        self.edit.delete()
                    };
                }
            }
            InputKey::Enter => {
                submitted = !self.abort_preedit();
            }
            InputKey::Escape => {
                if self.abort_preedit() {
                    // Restoring pre-composition text leaves committed value unchanged.
                } else {
                    handled = false;
                }
            }
            InputKey::Character(ch) if mac_ctrl => match ch.to_ascii_lowercase() {
                'a' => self.edit.move_home(shift),
                'e' => self.edit.move_end(shift),
                'b' => self.edit.move_left(shift),
                'f' => self.edit.move_right(shift),
                'h' if !read_only => {
                    if !self.abort_preedit() {
                        changed = self.edit.backspace();
                    }
                }
                'd' if !read_only => {
                    if !self.abort_preedit() {
                        changed = self.edit.delete();
                    }
                }
                'k' if !read_only => {
                    if !self.abort_preedit() {
                        changed = self.edit.delete_to_line_end();
                    }
                }
                _ => handled = false,
            },
            InputKey::Character(ch) if primary && !ev.modifiers.alt => {
                match ch.to_ascii_lowercase() {
                    'a' => {
                        self.edit.select_all();
                    }
                    'c' => {
                        self.abort_preedit();
                        if !password
                            && let Some(sel) = self.edit.copy_selection()
                            && let Err(e) = window.write_clipboard_text_result(sel)
                        {
                            cx.emit(TextFieldEvent::ClipboardError(e));
                        }
                    }
                    'x' if !read_only => {
                        self.abort_preedit();
                        if !password && let Some(cut) = self.edit.copy_selection() {
                            // Exclusive access keeps the revision fixed throughout this synchronous write.
                            let selection = self.edit.selection();
                            match window.write_clipboard_text_result(cut) {
                                Ok(()) if self.edit.selection() == selection => {
                                    changed = self.edit.cut_selection().is_some()
                                }
                                Ok(()) => {}
                                Err(e) => cx.emit(TextFieldEvent::ClipboardError(e)),
                            }
                        }
                    }
                    'v' if !read_only => {
                        self.abort_preedit();
                        if let Some(clip) = window.read_clipboard_text() {
                            changed = self.edit.paste(&clip);
                        }
                    }
                    'z' if !read_only => {
                        self.abort_preedit();
                        changed = if shift {
                            self.edit.redo()
                        } else {
                            self.edit.undo()
                        };
                    }
                    'y' if !read_only => {
                        self.abort_preedit();
                        changed = self.edit.redo();
                    }
                    _ => {
                        handled = false;
                    }
                }
            }
            _ => {
                handled = false;
            }
        }

        if handled {
            self.ensure_caret_visible(
                self.last_text_rect.width,
                self.last_password,
                self.last_font_size,
            );
            let emitted_val = if changed {
                Some(self.sync_value_and_emit(cx))
            } else {
                cx.notify();
                None
            };
            if submitted {
                let current = SharedString::from(self.edit.text().to_owned());
                cx.emit(TextFieldEvent::Submitted(current));
            }
            (true, emitted_val, submitted)
        } else {
            (false, None, false)
        }
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        read_only: bool,
        cx: &mut EntityContext<'_, Self>,
    ) -> Option<SharedString> {
        if read_only || text.is_empty() {
            return None;
        }
        // Ignore control-only sequences (e.g. Ctrl+C/V arriving as ASCII control chars).
        if text.chars().all(|c| c.is_control()) {
            return None;
        }
        self.abort_preedit();
        if self.edit.insert_text(text) {
            self.ensure_caret_visible(
                self.last_text_rect.width,
                self.last_password,
                self.last_font_size,
            );
            Some(self.sync_value_and_emit(cx))
        } else {
            None
        }
    }

    fn cancel_preedit(&mut self, cx: &mut EntityContext<'_, Self>) -> bool {
        if self.edit.abort_composition() {
            self.ensure_caret_visible(
                self.last_text_rect.width,
                self.last_password,
                self.last_font_size,
            );
            cx.notify();
            true
        } else {
            false
        }
    }

    fn handle_ime(
        &mut self,
        update: &ImeUpdate,
        read_only: bool,
        cx: &mut EntityContext<'_, Self>,
    ) -> (bool, Option<SharedString>) {
        if matches!(update, ImeUpdate::Disabled) {
            if self.edit.abort_composition() {
                self.ensure_caret_visible(
                    self.last_text_rect.width,
                    self.last_password,
                    self.last_font_size,
                );
                cx.notify();
            }
            return (true, None);
        }
        if read_only {
            return (false, None);
        }
        match update {
            ImeUpdate::Enabled => (true, None),
            ImeUpdate::Preedit { text, cursor } => {
                let updated = if text.is_empty() {
                    self.edit.abort_composition()
                } else {
                    self.edit.set_composition(text, *cursor)
                };
                if updated {
                    self.ensure_caret_visible(
                        self.last_text_rect.width,
                        self.last_password,
                        self.last_font_size,
                    );
                    cx.notify();
                }
                (true, None)
            }
            ImeUpdate::Commit(text) => {
                if text.is_empty() {
                    if self.edit.abort_composition() {
                        self.ensure_caret_visible(
                            self.last_text_rect.width,
                            self.last_password,
                            self.last_font_size,
                        );
                        cx.notify();
                    }
                    return (true, None);
                }
                if self.edit.commit(text) {
                    self.ensure_caret_visible(
                        self.last_text_rect.width,
                        self.last_password,
                        self.last_font_size,
                    );
                    (true, Some(self.sync_value_and_emit(cx)))
                } else {
                    (false, None)
                }
            }
            ImeUpdate::Disabled => (true, None),
        }
    }

    fn handle_pointer_press(
        &mut self,
        position: Point,
        click_count: ClickCount,
        modifiers: Modifiers,
        cx: &mut EntityContext<'_, Self>,
    ) {
        self.abort_preedit();
        let local_x = position.x - self.last_text_rect.x;
        let byte = self.x_to_byte(local_x);
        match click_count.get() {
            1 => {
                self.edit.move_to(byte, modifiers.shift);
            }
            2 => {
                self.edit.select_word_at(byte);
            }
            _ => {
                self.edit.select_all();
            }
        }
        self.ensure_caret_visible(
            self.last_text_rect.width,
            self.last_password,
            self.last_font_size,
        );
        cx.notify();
    }

    fn handle_pointer_drag(&mut self, position: Point, cx: &mut EntityContext<'_, Self>) {
        self.abort_preedit();
        let local_x = position.x - self.last_text_rect.x;
        let byte = self.x_to_byte(local_x);
        self.edit.move_to(byte, true);
        self.ensure_caret_visible(
            self.last_text_rect.width,
            self.last_password,
            self.last_font_size,
        );
        cx.notify();
    }
}

/// Creates a theme-aware, out-of-the-box interactive [`TextField`] bound to `model`.
pub fn text_field(model: &Entity<TextFieldModel>) -> TextField {
    TextField::new(model.clone())
}

/// Interactive single-line text input element (`UiElement`).
#[must_use]
pub struct TextField {
    key: Option<crate::runtime::InteractKey>,
    model: Entity<TextFieldModel>,
    placeholder: SharedString,
    font_size: f32,
    weight: u16,
    font_family: Option<String>,
    password: bool,
    read_only: bool,
    disabled: bool,
    width: Option<Pixels>,
    width_full: bool,
    flex_grow: f32,
    height: Option<Pixels>,
    radius: f32,
    bg: Option<Color>,
    border_color: Option<Color>,
    focus_ring_color: Option<Color>,
    on_change: Option<FieldHandler>,
    on_submit: Option<FieldHandler>,
}

impl TextField {
    /// Set a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates a new text field element bound to `model`.
    pub fn new(model: Entity<TextFieldModel>) -> Self {
        Self {
            key: None,
            model,
            placeholder: SharedString::empty(),
            font_size: 13.0,
            weight: 400,
            font_family: None,
            password: false,
            read_only: false,
            disabled: false,
            width: None,
            width_full: false,
            flex_grow: 0.0,
            height: None,
            radius: 6.0,
            bg: None,
            border_color: None,
            focus_ring_color: None,
            on_change: None,
            on_submit: None,
        }
    }

    /// Sets placeholder text shown when the field is empty.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Sets logical font size.
    pub fn font_size(mut self, size: impl Into<Pixels>) -> Self {
        self.font_size = size.into().get().max(6.0);
        self
    }

    /// Sets CSS-style numeric font weight (`100..=900`, defaults to `400`).
    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = weight.clamp(100, 900);
        self
    }

    /// Sets medium font weight (`500`).
    pub fn medium(mut self) -> Self {
        self.weight = 500;
        self
    }

    /// Sets explicit font family name.
    pub fn font_family(mut self, family: impl Into<String>) -> Self {
        self.font_family = Some(family.into());
        self
    }

    /// Uses a monospace font family.
    pub fn monospace(mut self) -> Self {
        self.font_family = Some("monospace".to_owned());
        self
    }

    /// Enables or disables password masking (`•`).
    pub fn password(mut self, password: bool) -> Self {
        self.password = password;
        self
    }

    /// Makes the field read-only (selectable and copyable, but not editable).
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Disables focus, pointer interaction, and editing.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Sets a fixed logical width.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.width_full = false;
        self
    }

    /// Stretches width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_full = true;
        self
    }

    /// Sets `flex_grow = 1.0`.
    pub fn flex_1(mut self) -> Self {
        self.flex_grow = 1.0;
        self
    }

    /// Sets a fixed logical height.
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.height = Some(height.into());
        self
    }

    /// Sets uniform corner radius in logical pixels.
    pub fn rounded(mut self, radius: impl Into<Pixels>) -> Self {
        self.radius = radius.into().get().max(0.0);
        self
    }

    /// Overrides the background color (defaults to `theme.background`).
    pub fn bg(mut self, color: Color) -> Self {
        self.bg = Some(color);
        self
    }

    /// Overrides the unfocused border color (defaults to `theme.border`).
    pub fn border_color(mut self, color: Color) -> Self {
        self.border_color = Some(color);
        self
    }

    /// Overrides the focused border color (defaults to `theme.focus`).
    pub fn focus_ring_color(mut self, color: Color) -> Self {
        self.focus_ring_color = Some(color);
        self
    }

    /// Registers an inline change callback invoked whenever the field text changes.
    pub fn on_change(
        mut self,
        handler: impl FnMut(&SharedString, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_change = Some(FieldHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked whenever the committed field text changes.
    pub fn on_change_action(mut self, action: UiAction<SharedString>) -> Self {
        self.on_change = Some(FieldHandler::Action(action));
        self
    }

    /// Registers an inline submit callback invoked when the user presses `Enter`.
    pub fn on_submit(
        mut self,
        handler: impl FnMut(&SharedString, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_submit = Some(FieldHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked when the user presses `Enter`.
    pub fn on_submit_action(mut self, action: UiAction<SharedString>) -> Self {
        self.on_submit = Some(FieldHandler::Action(action));
        self
    }
}

/// Layout state carried by [`TextField`].
pub struct TextFieldLayoutState {
    shape_key: LineShapeKey,
    display_text: String,
    font_size: f32,
    line_height: f32,
}

/// Prepaint state carried by [`TextField`].
pub struct TextFieldPrepaintState {
    focus_id: Option<FocusId>,
    inner_rect: Rect,
    scroll_x: f32,
    selection_x: Option<(f32, f32)>,
    composition_x: Option<(f32, f32)>,
    caret_x: f32,
}

impl UiElement for TextField {
    type RequestLayoutState = TextFieldLayoutState;
    type PrepaintState = TextFieldPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        if self.model.read(cx).is_some_and(|m| {
            m.is_composing() && (self.disabled || self.read_only || !window.is_focused(m.focus_id))
        }) {
            self.model.update(cx, |m, cx| {
                m.cancel_preedit(cx);
            });
        }
        let font_size = self.font_size * cx.text_scale();
        let line_height = (font_size * 1.4).ceil();
        let display_text = self
            .model
            .read(cx)
            .map(|m| m.display_text(self.password))
            .unwrap_or_default();
        let shape_key = window.request_shaped_line(
            display_text.clone(),
            self.font_family.clone(),
            font_size,
            line_height,
            self.weight,
            false,
        );

        let min_h = (line_height + 12.0).max(30.0);
        let mut el = Element::row();
        if let Some(w) = self.width {
            el = el.width(w.get());
        } else if self.width_full {
            el.style.width = Length::Percent(1.0);
        }
        el = el.height(self.height.map_or(min_h, |h| h.get().max(min_h)));
        el.style.flex_grow = self.flex_grow;
        el.style.flex_shrink = 1.0;
        el.style.padding = Edges::new(6.0, 10.0, 6.0, 10.0);

        (
            el,
            TextFieldLayoutState {
                shape_key,
                display_text,
                font_size,
                line_height,
            },
        )
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        _node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        let pad_x = 10.0;
        let text_y = bounds.y + ((bounds.height - layout.line_height) * 0.5).max(0.0);
        let inner_rect = Rect::new(
            bounds.x + pad_x,
            text_y,
            (bounds.width - pad_x * 2.0).max(0.0),
            layout.line_height.min(bounds.height),
        );

        let shaped = window.shaped_line(layout.shape_key);
        let password = self.password;
        let font_size = layout.font_size;
        let mut focus_id = None;
        let mut scroll_x = 0.0;
        let mut selection_x = None;
        let mut composition_x = None;
        let mut caret_x = 0.0;

        self.model.update(cx, |m, _cx| {
            m.last_shaped = shaped;
            m.last_text_rect = inner_rect;
            m.last_font_size = font_size;
            m.last_password = password;
            m.ensure_caret_visible(inner_rect.width, password, font_size);
            focus_id = Some(m.focus_id);
            scroll_x = m.scroll_x;
            let sel = m.edit.selection();
            caret_x = m.byte_to_x(m.active_caret_byte(), password, font_size);
            if !sel.is_empty() {
                let x0 = m.byte_to_x(sel.start(), password, font_size);
                let x1 = m.byte_to_x(sel.end(), password, font_size);
                selection_x = Some((x0.min(x1), x0.max(x1)));
            }
            if let Some(comp) = m.edit.composition() {
                let r = comp.range();
                let x0 = m.byte_to_x(r.start, password, font_size);
                let x1 = m.byte_to_x(r.end, password, font_size);
                composition_x = Some((x0.min(x1), x0.max(x1)));
            }
        });

        if let Some(id) = focus_id
            && !self.disabled
        {
            let caret_screen_x =
                (inner_rect.x + caret_x - scroll_x).clamp(inner_rect.x, inner_rect.right());
            window.set_ime_client(
                id,
                crate::runtime::TextInputClient {
                    allowed: !self.read_only,
                    composing: self.model.read(cx).is_some_and(|m| m.is_composing()),
                    caret: Some(Rect::new(
                        caret_screen_x,
                        inner_rect.y,
                        2.0,
                        inner_rect.height.max(1.0),
                    )),
                },
            );
        }

        let parent = window.hit_parent();
        let active_clip = window.current_clip();
        let disabled = self.disabled;
        let read_only = self.read_only;

        let model_down = self.model.clone();
        let model_key = self.model.clone();
        let model_text = self.model.clone();
        let model_ime = self.model.clone();
        let on_change_key = self.on_change.clone();
        let on_submit_key = self.on_submit.clone();
        let on_change_text = self.on_change.clone();
        let on_change_ime = self.on_change.clone();

        let hit_node = HitNode {
            meta: {
                let model = self.model.clone();
                let change = self.on_change.clone();
                let value = model
                    .read(cx)
                    .map(|m| {
                        if password {
                            String::new()
                        } else {
                            m.text().to_owned()
                        }
                    })
                    .unwrap_or_default();
                let info =
                    meneau_core::Accessibility::new(meneau_core::AccessibilityRole::TextInput)
                        .label(self.placeholder.as_str())
                        .disabled(disabled)
                        .value(value);
                crate::runtime::element::NodeMeta::model(model.id())
                    .key(self.key.clone())
                    .semantic(info)
                    .action(!read_only && !disabled, move |action, w, cx| {
                        let meneau_core::A11yActionKind::SetValue(text) = action else {
                            return false;
                        };
                        if disabled || read_only {
                            return false;
                        }
                        let normalized = TextEdit::new(text.as_str());
                        if model
                            .read(cx)
                            .is_some_and(|m| !m.is_composing() && m.text() == normalized.text())
                        {
                            return false;
                        }
                        let before = model
                            .read(cx)
                            .map(|m| m.text().to_owned())
                            .unwrap_or_default();
                        model.update(cx, |m, cx| m.set_text(text, cx));
                        let committed = model
                            .read(cx)
                            .map(|m| SharedString::from(m.text().to_owned()));
                        if let Some(committed) = committed
                            && committed.as_str() != before.as_str()
                            && let Some(cb) = &change
                        {
                            cb.invoke(&committed, None, w, cx);
                        }
                        true
                    })
            },
            parent,
            bounds,
            clip: active_clip,
            cursor: Some(if disabled {
                CursorIcon::Default
            } else {
                CursorIcon::Text
            }),
            focus_id: if disabled { None } else { focus_id },
            key_context: Some("TextField".to_owned()),
            on_mouse_down_capture: None,
            on_mouse_down: if disabled {
                None
            } else {
                Some(Box::new(move |ev: &MouseDownEvent, control, window, cx| {
                    if control.is_default_prevented() || ev.button != PointerButton::Left {
                        return;
                    }
                    if let Some(fid) = model_down.read(cx).map(|m| m.focus_id) {
                        window.focus(fid);
                    }
                    model_down.update(cx, |m, cx| {
                        m.handle_pointer_press(ev.position, ev.click_count, ev.modifiers, cx);
                    });
                    if ev.click_count.get() == 1 {
                        let drag_model = model_down.clone();
                        window.capture_drag(
                            move |move_ev, _window, cx| {
                                drag_model.update(cx, |m, cx| {
                                    m.handle_pointer_drag(move_ev.position, cx);
                                });
                            },
                            |_reason, _cx| {},
                        );
                    }
                    control.stop_propagation();
                    control.prevent_default();
                }))
            },
            on_mouse_move: None,
            on_mouse_up: None,
            on_click: None,
            on_scroll: None,
            on_key_down_capture: None,
            on_key_down: if disabled {
                None
            } else {
                Some(Box::new(move |ev: &KeyDownEvent, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    let mut result = (false, None, false);
                    model_key.update(cx, |m, cx| {
                        result = m.handle_key_down(ev, read_only, password, window, cx);
                    });
                    if result.0 {
                        control.stop_propagation();
                        control.prevent_default();
                        if let (Some(val), Some(cb)) = (result.1.as_ref(), on_change_key.as_ref()) {
                            cb.invoke(val, Some(control), window, cx);
                        }
                        if result.2
                            && let Some(cb) = on_submit_key.as_ref()
                        {
                            let current = model_key
                                .read(cx)
                                .map(|m| SharedString::from(m.text().to_owned()))
                                .unwrap_or_default();
                            cb.invoke(&current, Some(control), window, cx);
                        }
                    }
                }))
            },
            on_text_input: if disabled {
                None
            } else {
                Some(Box::new(move |ev: &TextInputEvent, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    let mut changed_val = None;
                    model_text.update(cx, |m, cx| {
                        changed_val = m.handle_text_input(&ev.text, read_only, cx);
                    });
                    if let Some(val) = changed_val {
                        control.stop_propagation();
                        if let Some(cb) = on_change_text.as_ref() {
                            cb.invoke(&val, Some(control), window, cx);
                        }
                    }
                }))
            },
            on_ime: if disabled {
                None
            } else {
                Some(Box::new(move |update: &ImeUpdate, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    let mut result = (false, None);
                    model_ime.update(cx, |m, cx| {
                        result = m.handle_ime(update, read_only, cx);
                    });
                    if result.0 {
                        control.stop_propagation();
                        if let (Some(val), Some(cb)) = (result.1.as_ref(), on_change_ime.as_ref()) {
                            cb.invoke(val, Some(control), window, cx);
                        }
                    }
                }))
            },
            action_handlers: HashMap::new(),
        };
        window.push_hit_node(hit_node);
        window.pop_hit_node();

        TextFieldPrepaintState {
            focus_id,
            inner_rect,
            scroll_x,
            selection_x,
            composition_x,
            caret_x,
        }
    }

    fn paint(
        &mut self,
        bounds: Rect,
        _node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if bounds.is_empty() {
            return;
        }
        let focused = !self.disabled && prepaint.focus_id.is_some_and(|id| window.is_focused(id));
        let theme = cx.theme();
        let radii = Corners::all(self.radius).clamped(Size::new(bounds.width, bounds.height));
        let r = radii.uniform_radius().unwrap_or(self.radius);

        let bg = self.bg.unwrap_or(if self.disabled {
            theme.panel
        } else {
            theme.background
        });
        scene.push(SceneCommand::FillRect {
            rect: bounds,
            color: bg,
            radius: [r, r],
        });

        let (border_w, border_color) = if focused {
            (1.5, self.focus_ring_color.unwrap_or(theme.focus))
        } else {
            (1.0, self.border_color.unwrap_or(theme.border))
        };
        scene.push(SceneCommand::StrokeEdgesRect {
            rect: bounds,
            color: border_color,
            widths: Edges::all(border_w),
            radii,
        });

        let inner = prepaint.inner_rect;
        if inner.is_empty() {
            return;
        }
        scene.push_clip(inner);

        if layout.display_text.is_empty() {
            if !self.placeholder.is_empty() {
                let mut run =
                    SceneTextRun::new(inner, Arc::from(self.placeholder.as_str()), theme.muted);
                run.font_family = self.font_family.clone();
                run.font_size = layout.font_size;
                run.line_height = layout.line_height;
                run.weight = self.weight;
                scene.push_text(run);
            }
        } else {
            if let Some((x0, x1)) = prepaint.selection_x
                && x1 > x0
            {
                let sel_rect = Rect::new(
                    inner.x + x0 - prepaint.scroll_x,
                    inner.y,
                    x1 - x0,
                    inner.height,
                );
                scene.push(SceneCommand::FillRect {
                    rect: sel_rect,
                    color: theme.accent.with_alpha(96),
                    radius: [2.0, 2.0],
                });
            }

            let text_bounds = Rect::new(
                inner.x - prepaint.scroll_x,
                inner.y,
                (inner.width + prepaint.scroll_x + 4096.0).max(inner.width),
                inner.height,
            );
            let mut run = SceneTextRun::new(
                text_bounds,
                Arc::from(layout.display_text.as_str()),
                if self.disabled {
                    theme.muted
                } else {
                    theme.text
                },
            );
            run.font_family = self.font_family.clone();
            run.font_size = layout.font_size;
            run.line_height = layout.line_height;
            run.weight = self.weight;
            scene.push_text(run);

            if let Some((cx0, cx1)) = prepaint.composition_x
                && cx1 > cx0
            {
                scene.push(SceneCommand::FillRect {
                    rect: Rect::new(
                        inner.x + cx0 - prepaint.scroll_x,
                        inner.bottom() - 2.0,
                        cx1 - cx0,
                        1.5,
                    ),
                    color: theme.accent,
                    radius: [0.0, 0.0],
                });
            }
        }

        if focused && !self.disabled {
            let caret_screen_x = (inner.x + prepaint.caret_x - prepaint.scroll_x)
                .clamp(inner.x, (inner.right() - 1.5).max(inner.x));
            scene.push(SceneCommand::FillRect {
                rect: Rect::new(
                    caret_screen_x,
                    inner.y + 1.0,
                    1.5,
                    (inner.height - 2.0).max(1.0),
                ),
                color: theme.accent,
                radius: [0.5, 0.5],
            });
        }

        scene.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View};
    use meneau_core::{A11yAction, A11yActionKind, AccessibilityRole};

    struct FieldTestView {
        model: Entity<TextFieldModel>,
        disabled: bool,
        read_only: bool,
        changes: Rc<RefCell<Vec<String>>>,
    }

    impl View for FieldTestView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let changes = Rc::clone(&self.changes);
            text_field(&self.model)
                .w(200.0)
                .disabled(self.disabled)
                .read_only(self.read_only)
                .on_change(move |val, _, _| {
                    changes.borrow_mut().push(val.as_str().to_owned());
                })
                .into_node()
        }
    }

    #[test]
    fn a11y_set_value_passes_normalized_committed_text_only_when_changed() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextFieldModel::new("init", ecx));
        let changes = Rc::new(RefCell::new(Vec::new()));
        let view = cx.new_entity(|_| FieldTestView {
            model: model.clone(),
            disabled: false,
            read_only: false,
            changes: Rc::clone(&changes),
        });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(300.0, 100.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let target = window
            .accessibility()
            .expect("a11y tree")
            .iter()
            .find(|n| n.role == AccessibilityRole::TextInput)
            .expect("text input node")
            .id;

        assert!(window.accessibility_action(
            A11yAction {
                target,
                kind: A11yActionKind::SetValue("a\r\nb".to_owned()),
            },
            &mut cx,
        ));
        assert_eq!(model.read(&cx).map(|m| m.text()), Some("a b"));
        assert_eq!(*changes.borrow(), vec!["a b".to_owned()]);

        // Repeating equivalent normalized text must be a no-op (returns false,
        // preserves undo history & caret, and does not re-fire on_change).
        assert!(!window.accessibility_action(
            A11yAction {
                target,
                kind: A11yActionKind::SetValue("a\r\nb".to_owned()),
            },
            &mut cx,
        ));
        assert_eq!(*changes.borrow(), vec!["a b".to_owned()]);
    }

    #[test]
    fn noop_equivalent_a11y_set_value_preserves_undo_caret_and_emits_no_change() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextFieldModel::new("a", ecx));
        let changes = Rc::new(RefCell::new(Vec::new()));
        let emitted = Rc::new(RefCell::new(Vec::new()));
        let emitted_sub = Rc::clone(&emitted);
        let _sub = cx.subscribe(&model, move |ev: &TextFieldEvent, _| {
            if let TextFieldEvent::Changed(v) = ev {
                emitted_sub.borrow_mut().push(v.as_str().to_owned());
            }
        });
        // Type " b" via editing so undo stack is non-empty, then place caret at byte 1.
        model.update(&mut cx, |m, ecx| {
            let _ = m.handle_text_input(" b", false, ecx);
            m.edit.set_selection(1, 1);
            assert!(m.edit.can_undo());
        });
        emitted.borrow_mut().clear();

        let view = cx.new_entity(|_| FieldTestView {
            model: model.clone(),
            disabled: false,
            read_only: false,
            changes: Rc::clone(&changes),
        });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(300.0, 100.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let target = window
            .accessibility()
            .expect("a11y tree")
            .iter()
            .find(|n| n.role == AccessibilityRole::TextInput)
            .expect("text input node")
            .id;

        assert!(!window.accessibility_action(
            A11yAction {
                target,
                kind: A11yActionKind::SetValue("a\r\nb".to_owned()),
            },
            &mut cx,
        ));
        assert!(changes.borrow().is_empty());
        assert!(emitted.borrow().is_empty());
        assert_eq!(model.read(&cx).map(|m| m.text()), Some("a b"));
        assert_eq!(
            model.read(&cx).map(|m| m.selection()),
            Some(TextSelection::caret(1))
        );
        model.update(&mut cx, |m, _| {
            assert!(m.edit.can_undo(), "undo history must remain intact");
            assert!(m.edit.undo());
            assert_eq!(m.text(), "a");
        });
    }

    #[test]
    fn ime_preedit_cancels_on_blur_disabled_or_read_only() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextFieldModel::new("hi", ecx));
        let focus_id = model.read(&cx).expect("model").focus_id();
        let changes = Rc::new(RefCell::new(Vec::new()));
        let view = cx.new_entity(|_| FieldTestView {
            model: model.clone(),
            disabled: false,
            read_only: false,
            changes: Rc::clone(&changes),
        });
        let root = AnyView::from_view(view.clone());
        let mut window = WindowContext::new(Size::new(300.0, 100.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.focus(focus_id);

        // 1. Focus leaves TextField -> preedit cancels cleanly without leaving stale on_change.
        window.dispatch_ime(
            ImeUpdate::Preedit {
                text: "nihao".to_owned(),
                cursor: Some((0, 5)),
            },
            &mut cx,
        );
        assert!(model.read(&cx).is_some_and(|m| m.is_composing()));
        assert!(changes.borrow().is_empty());
        window.blur();
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert!(model.read(&cx).is_some_and(|m| !m.is_composing()));
        assert_eq!(model.read(&cx).map(|m| m.text()), Some("hi"));
        assert!(changes.borrow().is_empty());

        // 2. TextField becomes read_only -> preedit cancels cleanly.
        window.focus(focus_id);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.dispatch_ime(
            ImeUpdate::Preedit {
                text: "ro".to_owned(),
                cursor: Some((0, 2)),
            },
            &mut cx,
        );
        assert!(model.read(&cx).is_some_and(|m| m.is_composing()));
        view.update(&mut cx, |v, ecx| {
            v.read_only = true;
            ecx.notify();
        });
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert!(model.read(&cx).is_some_and(|m| !m.is_composing()));
        assert_eq!(model.read(&cx).map(|m| m.text()), Some("hi"));
        assert!(changes.borrow().is_empty());

        // 3. TextField becomes disabled -> preedit cancels cleanly.
        view.update(&mut cx, |v, ecx| {
            v.read_only = false;
            ecx.notify();
        });
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.focus(focus_id);
        window.dispatch_ime(
            ImeUpdate::Preedit {
                text: "dis".to_owned(),
                cursor: Some((0, 3)),
            },
            &mut cx,
        );
        assert!(model.read(&cx).is_some_and(|m| m.is_composing()));
        view.update(&mut cx, |v, ecx| {
            v.disabled = true;
            ecx.notify();
        });
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        assert!(model.read(&cx).is_some_and(|m| !m.is_composing()));
        assert_eq!(model.read(&cx).map(|m| m.text()), Some("hi"));
        assert!(changes.borrow().is_empty());

        // 4. Subsequent committed IME input delivers the exact committed text to on_change.
        view.update(&mut cx, |v, ecx| {
            v.disabled = false;
            ecx.notify();
        });
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.focus(focus_id);
        window.dispatch_ime(
            ImeUpdate::Preedit {
                text: "ni".to_owned(),
                cursor: Some((0, 2)),
            },
            &mut cx,
        );
        window.dispatch_ime(ImeUpdate::Commit("你".to_owned()), &mut cx);
        assert_eq!(model.read(&cx).map(|m| m.text()), Some("hi你"));
        assert_eq!(*changes.borrow(), vec!["hi你".to_owned()]);
    }

    #[test]
    fn selected_preedit_navigation_restores_committed_value_without_events() {
        use meneau_core::{InputEvent, KeyState, PointerEvent};
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| TextFieldModel::new("ABC", cx));
        let changes = Rc::new(RefCell::new(Vec::new()));
        let log = changes.clone();
        let _sub = cx.subscribe(&model, move |ev: &TextFieldEvent, _| {
            if matches!(
                ev,
                TextFieldEvent::Changed(_) | TextFieldEvent::Submitted(_)
            ) {
                log.borrow_mut().push("event".to_owned());
            }
        });
        let view = cx.new_entity(|_| FieldTestView {
            model: model.clone(),
            disabled: false,
            read_only: false,
            changes: changes.clone(),
        });
        let root = AnyView::from_view(view);
        let mut events = Vec::new();
        for click_count in [ClickCount::SINGLE, ClickCount::DOUBLE, ClickCount::TRIPLE] {
            events.push(InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: Default::default(),
                position: Point::new(18., 14.),
                button: PointerButton::Left,
                click_count,
                contact: Default::default(),
            }));
        }
        for key in [
            InputKey::ArrowLeft,
            InputKey::ArrowRight,
            InputKey::Home,
            InputKey::End,
            InputKey::Enter,
            InputKey::Escape,
            InputKey::Character('a'),
        ] {
            let mut modifiers = Modifiers::NONE;
            modifiers.meta = matches!(key, InputKey::Character(_));
            events.push(InputEvent::Key {
                key,
                state: KeyState::Pressed,
                modifiers,
                repeat: false,
            });
        }
        for event in events {
            let mut win = WindowContext::new(Size::new(300., 100.), 1.);
            model.update(&mut cx, |m, _| m.edit.set_selection(1, 2));
            let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
            win.focus(model.read(&cx).unwrap().focus_id());
            win.dispatch_ime(
                ImeUpdate::Preedit {
                    text: "ni".into(),
                    cursor: Some((0, 2)),
                },
                &mut cx,
            );
            let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
            assert_eq!(model.read(&cx).unwrap().text(), "AniC");
            win.dispatch_input(event, &mut cx);
            cx.flush_effects();
            let m = model.read(&cx).unwrap();
            assert!(!m.is_composing());
            assert_eq!(m.text(), "ABC");
            assert_eq!(m.value_signal().get(&cx).as_deref(), Some("ABC"));
            assert!(changes.borrow().is_empty());
        }
    }

    #[test]
    fn selected_preedit_backspace_delete_and_copy_restore_original_without_changed() {
        use meneau_core::{InputEvent, KeyState};

        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextFieldModel::new("ABC", ecx));
        let changes = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&changes);
        let _sub = cx.subscribe(&model, move |ev: &TextFieldEvent, _| {
            if let TextFieldEvent::Changed(v) = ev {
                log.borrow_mut().push(v.as_str().to_owned());
            }
        });
        let view = cx.new_entity(|_| FieldTestView {
            model: model.clone(),
            disabled: false,
            read_only: false,
            changes: Rc::clone(&changes),
        });
        let root = AnyView::from_view(view);

        let keys = [
            (InputKey::Backspace, Modifiers::NONE),
            (InputKey::Delete, Modifiers::NONE),
            (InputKey::Character('c'), Modifiers::PRIMARY),
            (InputKey::Character('z'), Modifiers::PRIMARY),
            (InputKey::Character('y'), Modifiers::PRIMARY),
        ];
        for (key, modifiers) in keys {
            let mut win = WindowContext::new(Size::new(300.0, 100.0), 1.0);
            model.update(&mut cx, |m, _| m.edit.set_selection(1, 2));
            let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
            win.focus(model.read(&cx).expect("model").focus_id());
            win.dispatch_ime(
                ImeUpdate::Preedit {
                    text: "nihao".to_owned(),
                    cursor: Some((0, 2)),
                },
                &mut cx,
            );
            assert_eq!(model.read(&cx).expect("model").text(), "AnihaoC");
            win.dispatch_input(
                InputEvent::Key {
                    key,
                    state: KeyState::Pressed,
                    modifiers,
                    repeat: false,
                },
                &mut cx,
            );
            cx.flush_effects();
            let m = model.read(&cx).expect("model");
            assert!(!m.is_composing());
            assert_eq!(m.text(), "ABC");
            assert_eq!(m.value_signal().get(&cx).as_deref(), Some("ABC"));
            assert!(
                changes.borrow().is_empty(),
                "key {key:?} during preedit must emit 0 Changed events"
            );
            if matches!(key, InputKey::Character('c')) {
                assert_eq!(win.read_clipboard_text().as_deref(), Some("B"));
            }
        }
    }

    #[test]
    fn ime_caret_anchor_tracks_active_composition_cursor_byte() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|ecx| TextFieldModel::new("", ecx));
        let focus_id = model.read(&cx).expect("model").focus_id();
        let changes = Rc::new(RefCell::new(Vec::new()));
        let view = cx.new_entity(|_| FieldTestView {
            model: model.clone(),
            disabled: false,
            read_only: false,
            changes,
        });
        let root = AnyView::from_view(view);
        let mut win = WindowContext::new(Size::new(300.0, 100.0), 1.0);
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        win.focus(focus_id);

        // Preedit "abcdef" with cursor at byte 2 vs byte 6 must move IME caret anchor earlier.
        win.dispatch_ime(
            ImeUpdate::Preedit {
                text: "abcdef".to_owned(),
                cursor: Some((0, 6)),
            },
            &mut cx,
        );
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let end_rect = win.ime_cursor_rect().expect("ime cursor rect at end");

        win.dispatch_ime(
            ImeUpdate::Preedit {
                text: "abcdef".to_owned(),
                cursor: Some((0, 2)),
            },
            &mut cx,
        );
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let mid_rect = win.ime_cursor_rect().expect("ime cursor rect at cursor");

        assert!(
            mid_rect.x < end_rect.x - 10.0,
            "IME caret x ({}) should reflect composition cursor byte 2, well left of end ({})",
            mid_rect.x,
            end_rect.x
        );
    }
}
