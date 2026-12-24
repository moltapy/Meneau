//! Viewport-virtualized interactive multiline [`TextArea`] built on [`UiElement`],
//! [`Entity<TextAreaModel>`], [`Signal<T>`], and `SceneCommand::Text`.
//!
//! Solves audit `PERF-05` & `UI-07`:
//! - **O(visible lines) viewport virtualization**: maintains a cached line-start
//!   byte index table (`Vec<usize>`) and shapes, lays out, and emits
//!   `SceneCommand::Text` **only** for visible lines + overscan, allowing
//!   multi-thousand-line documents to scroll smoothly at 60–120+ FPS.
//! - **Sticky `goal_x` vertical navigation**: `ArrowUp`/`ArrowDown`/`PageUp`/`PageDown`
//!   preserve horizontal pixel column across short or empty lines.
//! - **Full desktop editing**: grapheme & word movement, `Shift` selection,
//!   `Home`/`End` (line) & `Ctrl+Home`/`End` (document), `Tab` indentation,
//!   `Ctrl+A`/`C`/`X`/`V` clipboard, `Ctrl+Z`/`Y`/`Shift+Z` undo/redo,
//!   single/double/triple-click + multi-line drag selection, IME preedit
//!   underline + candidate rect, line numbers, wheel scroll & draggable overlay
//!   scrollbar thumb.

mod controlled;
#[cfg(test)]
mod controlled_tests;
mod input;
mod model;
mod projection;
mod render;

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use meneau_core::{Color, Pixels, Rect, TextStyleSpan};
use meneau_text::{TextEdit, TextSelection};

use crate::runtime::element::{EventControl, FocusId, KeyDownEvent, WindowContext};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, SharedString, Signal,
};
use crate::runtime::transaction::UiAction;

pub use controlled::{
    BoundControlledTextArea, ControlledTextArea, DocumentKey, EditIntent, EditOutcome,
    EditRejection, EditRequest, EditTicket, PendingEdit, ViewKey,
};
pub use projection::{ProjectionError, ProjectionSpec, TextSnapshot};
pub use render::{TextAreaLayoutState, TextAreaPrepaintState};

const OVERSCAN_LINES: usize = 3;
const MAX_A11Y_VALUE_BYTES: usize = 64 * 1024;
pub(super) const MAX_TAB_SPACES: usize = 64;
const SCROLLBAR_VISUAL_WIDTH: f32 = 6.0;
const SCROLLBAR_ACTIVE_WIDTH: f32 = 8.0;
const SCROLLBAR_HIT_WIDTH: f32 = 16.0;
const SCROLLBAR_INSET: f32 = 3.0;
const MIN_THUMB_HEIGHT: f32 = 28.0;
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 8.0;
const SMOOTH_DECAY_RATE: f32 = 26.0;
const SMOOTH_SNAP_EPSILON: f32 = 0.5;

/// Visual IME state. Cursor offsets are UTF-8 bytes relative to the preedit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreeditState {
    /// Committed range that would be replaced.
    pub range: Range<usize>,
    /// Uncommitted text.
    pub text: SharedString,
    /// Optional IME selection.
    pub cursor: Option<Range<usize>>,
}

/// Typed events emitted by [`TextAreaModel`] via [`EventEmitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextAreaEvent {
    /// Transient composition, independent of the committed revision.
    PreeditChanged(Option<PreeditState>),
    /// Request sent to a controlled document owner.
    EditRequested(PendingEdit),
    /// User input rejected before dispatch. Inspect the original request and
    /// its revision before deciding whether to retry against a new snapshot.
    EditRejected {
        /// Input and offsets from the originating revision.
        request: EditRequest,
        /// Local rejection, for example an outstanding acknowledgement.
        reason: EditRejection,
    },
    /// Committed selection in absolute document bytes.
    SelectionChanged(TextSelection),
    /// The clipboard rejected a copy or cut. The selection is intact.
    ClipboardError(meneau_core::DesktopError),
    /// Emitted whenever the document text changes.
    Changed(SharedString),
}

/// One diagnostic marker (underline + gutter indicator) inside [`TextArea`].
#[derive(Clone, Debug, PartialEq)]
pub struct TextAreaDiagnostic {
    /// 0-based logical line index.
    pub line: usize,
    /// UTF-8 byte offset within the line where the diagnostic begins.
    pub byte_start: usize,
    /// UTF-8 byte offset within the line where the diagnostic ends (exclusive).
    pub byte_end: usize,
    /// Underline and gutter indicator color.
    pub color: Color,
}

/// 1-based logical line and column hit inside a [`TextArea`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextAreaHit {
    /// 1-based logical line index.
    pub line: usize,
    /// 1-based character column index.
    pub column: usize,
}

impl TextAreaHit {
    /// Creates a 1-based [`TextAreaHit`].
    #[must_use]
    pub const fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// Pointer hover state over a [`TextArea`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextAreaHover {
    /// 1-based logical line and column under the pointer, or `None` over gutter/empty space.
    pub hit: Option<TextAreaHit>,
    /// Whether the primary command modifier (`Ctrl` or `Cmd`) is held.
    pub primary_modifier: bool,
}

impl TextAreaHover {
    /// Creates a [`TextAreaHover`] payload.
    #[must_use]
    pub const fn new(hit: Option<TextAreaHit>, primary_modifier: bool) -> Self {
        Self {
            hit,
            primary_modifier,
        }
    }
}

type AreaChangeCallback =
    Rc<RefCell<dyn FnMut(&SharedString, &mut WindowContext, &mut AppContext)>>;
type AreaCtrlClickCallback =
    Rc<RefCell<dyn FnMut(usize, usize, &mut WindowContext, &mut AppContext)>>;
type AreaHoverCallback =
    Rc<RefCell<dyn FnMut(Option<(usize, usize)>, bool, &mut WindowContext, &mut AppContext)>>;
type AreaKeyInterceptCallback =
    Rc<RefCell<dyn FnMut(&KeyDownEvent, &mut WindowContext, &mut AppContext) -> bool>>;

#[derive(Clone)]
pub(super) enum AreaChangeHandler {
    Legacy(AreaChangeCallback),
    Action(UiAction<SharedString>),
}

impl AreaChangeHandler {
    pub(super) fn invoke(
        &self,
        value: &SharedString,
        control: Option<&mut EventControl>,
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

#[derive(Clone)]
pub(super) enum AreaCtrlClickHandler {
    Legacy(AreaCtrlClickCallback),
    Action(UiAction<TextAreaHit>),
}

impl AreaCtrlClickHandler {
    pub(super) fn invoke(
        &self,
        line: usize,
        column: usize,
        control: Option<&mut EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(line, column, window, cx);
                }
            }
            Self::Action(action) => {
                let hit = TextAreaHit::new(line, column);
                action.dispatch_widget(&hit, false, control, window, cx);
            }
        }
    }
}

#[derive(Clone)]
pub(super) enum AreaHoverHandler {
    Legacy(AreaHoverCallback),
    Action(UiAction<TextAreaHover>),
}

impl AreaHoverHandler {
    pub(super) fn invoke(
        &self,
        hover_pos: Option<(usize, usize)>,
        primary_modifier: bool,
        control: Option<&mut EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(hover_pos, primary_modifier, window, cx);
                }
            }
            Self::Action(action) => {
                let hover = TextAreaHover::new(
                    hover_pos.map(|(line, col)| TextAreaHit::new(line, col)),
                    primary_modifier,
                );
                action.dispatch_widget(&hover, false, control, window, cx);
            }
        }
    }
}

#[derive(Clone)]
pub(super) enum AreaKeyInterceptHandler {
    Legacy(AreaKeyInterceptCallback),
    Action(UiAction<KeyDownEvent>),
}

#[derive(Clone)]
struct CachedVisibleLine {
    line_index: usize,
    layout: Option<meneau_core::LayoutHandle>,
}

#[derive(Clone, Debug)]
struct SoftWrapRow {
    logical_line: usize,
    byte_start: usize,
    byte_end: usize,
    x_origin: f32,
    width: f32,
    glyph_spans: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SoftWrapCacheKey {
    edit_revision: u64,
    wrap_width_bits: u32,
    font_size_bits: u32,
    line_height_bits: u32,
    font_family: Option<String>,
    weight: u16,
}

/// A programmatic vertical scroll target that the next `prepaint` resolves.
///
/// `scroll_to`/`scroll_to_bottom` clamp against the metrics of the last frame,
/// which are zero before the first frame and stale after the document or the
/// viewport changed in the same update. The intent is recorded here and
/// resolved once `prepaint` has the current viewport rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PendingScrollY {
    /// Scroll to this offset, clamped against the current maximum.
    To(f32),
    /// Scroll to the current maximum.
    Bottom,
}

/// Stateful multiline editing model owned by an [`Entity<TextAreaModel>`].
pub struct TextAreaModel {
    edit: TextEdit,
    committed: SharedString,
    revision: u64,
    controlled: Option<controlled::Binding>,
    last_selection: TextSelection,
    preedit: Option<PreeditState>,
    line_starts: Vec<usize>,
    focus_id: FocusId,
    line_count_signal: Signal<usize>,
    cursor_pos_signal: Signal<(usize, usize)>,
    scroll_y_signal: Signal<Pixels>,
    scroll_x: f32,
    scroll_y: f32,
    target_scroll_y: f32,
    smooth_active: bool,
    last_tick_at: Option<Instant>,
    last_wheel_at: Option<Instant>,
    wheel_streak: f32,
    last_wheel_dir: f32,
    pending_scroll: Option<PendingScrollY>,
    goal_x: Option<f32>,
    last_viewport_rect: Rect,
    last_text_rect: Rect,
    last_line_height: f32,
    last_font_size: f32,
    last_font_family: Option<String>,
    last_weight: u16,
    text_mutation_rev: u64,
    visible_range: Range<usize>,
    visible_lines: Vec<CachedVisibleLine>,
    dragging_thumb: bool,
    ctrl_hover_link: Option<(usize, usize, usize)>,
    soft_wrap: bool,
    soft_wrap_rows: model::WrapIndex,
    soft_wrap_cache_key: Option<SoftWrapCacheKey>,
    soft_wrap_end_affinity: bool,
    soft_wrap_rebuilds: u64,
}

impl EventEmitter<TextAreaEvent> for TextAreaModel {}

#[derive(Clone, Copy)]
struct TextAreaEditOpts {
    read_only: bool,
    tab_spaces: usize,
    code_mode: bool,
    comment_prefix: Option<&'static str>,
}

/// Creates a viewport-virtualized interactive [`TextArea`] bound to `model`.
pub fn text_area(model: &Entity<TextAreaModel>) -> TextArea {
    TextArea::new(model.clone())
}

/// Interactive multiline text editor with viewport virtualization (`UiElement`).
#[must_use]
pub struct TextArea {
    model: Entity<TextAreaModel>,
    key: Option<crate::runtime::InteractKey>,
    placeholder: SharedString,
    font_size: f32,
    weight: u16,
    font_family: Option<String>,
    line_numbers: bool,
    highlight_active_line: bool,
    soft_wrap: bool,
    code_mode: bool,
    comment_prefix: Option<&'static str>,
    tab_spaces: usize,
    read_only: bool,
    disabled: bool,
    width: Option<Pixels>,
    height: Option<Pixels>,
    width_full: bool,
    height_full: bool,
    flex_grow: f32,
    radius: f32,
    bg: Option<Color>,
    gutter_bg: Option<Color>,
    border_color: Option<Color>,
    focus_ring_color: Option<Color>,
    syntax_lines: Option<Arc<Vec<Vec<TextStyleSpan>>>>,
    diagnostics: Option<Arc<Vec<TextAreaDiagnostic>>>,
    highlight_line: Option<usize>,
    ghost_text: Option<String>,
    on_change: Option<AreaChangeHandler>,
    on_ctrl_click: Option<AreaCtrlClickHandler>,
    on_hover: Option<AreaHoverHandler>,
    on_key_intercept: Option<AreaKeyInterceptHandler>,
    on_event: Option<UiAction<TextAreaEvent>>,
}

impl TextArea {
    /// Creates a new text area element bound to `model`.
    pub fn new(model: Entity<TextAreaModel>) -> Self {
        Self {
            model,
            placeholder: SharedString::empty(),
            key: None,
            font_size: 13.0,
            weight: 400,
            font_family: Some("monospace".to_owned()),
            line_numbers: false,
            highlight_active_line: true,
            soft_wrap: false,
            code_mode: false,
            comment_prefix: None,
            tab_spaces: 4,
            read_only: false,
            disabled: false,
            width: None,
            height: None,
            width_full: false,
            height_full: false,
            flex_grow: 0.0,
            radius: 6.0,
            bg: None,
            gutter_bg: None,
            border_color: None,
            focus_ring_color: None,
            syntax_lines: None,
            diagnostics: None,
            highlight_line: None,
            ghost_text: None,
            on_change: None,
            on_ctrl_click: None,
            on_hover: None,
            on_key_intercept: None,
            on_event: None,
        }
    }

    /// Provide a stable identity for hit testing and semantic automation.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }
    /// Sets placeholder text displayed when the document is empty.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Sets logical font size (defaults to `13.0` px).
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

    /// Sets explicit font family name (defaults to `"monospace"`).
    pub fn font_family(mut self, family: impl Into<String>) -> Self {
        self.font_family = Some(family.into());
        self
    }

    /// Uses proportional sans-serif UI font instead of monospace.
    pub fn sans_serif(mut self) -> Self {
        self.font_family = None;
        self
    }

    /// Enables or disables the left line-number gutter (defaults to `false`).
    pub fn line_numbers(mut self, show: bool) -> Self {
        self.line_numbers = show;
        self
    }

    /// Enables or disables the focused active-line highlight band (defaults to `true`).
    pub fn highlight_active_line(mut self, highlight: bool) -> Self {
        self.highlight_active_line = highlight;
        self
    }

    /// Enables or disables soft word/character wrapping within the text area width
    /// (ideal for chat composers; defaults to `false` for line-numbered code editors).
    pub fn soft_wrap(mut self, enabled: bool) -> Self {
        self.soft_wrap = enabled;
        self
    }

    /// Sets spaces inserted on `Tab` (`0` disables Tab insertion so Tab moves focus).
    ///
    /// Values above `64` are clamped to `64`.
    pub fn tab_spaces(mut self, spaces: usize) -> Self {
        self.tab_spaces = spaces.min(MAX_TAB_SPACES);
        self
    }

    /// Makes the editor read-only (scrollable/selectable/copyable, not editable).
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Disables focus and all editing interaction.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Sets fixed logical width.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.width_full = false;
        self
    }

    /// Sets fixed logical height.
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.height = Some(height.into());
        self.height_full = false;
        self
    }

    /// Stretches width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_full = true;
        self
    }

    /// Stretches height to 100% of parent.
    pub fn h_full(mut self) -> Self {
        self.height = None;
        self.height_full = true;
        self
    }

    /// Sets `flex_grow = 1.0`.
    pub fn flex_1(mut self) -> Self {
        self.flex_grow = 1.0;
        self
    }

    /// Sets corner radius in logical pixels (defaults to `6.0`).
    pub fn rounded(mut self, radius: impl Into<Pixels>) -> Self {
        self.radius = radius.into().get().max(0.0);
        self
    }

    /// Overrides the editor background color.
    pub fn bg(mut self, color: Color) -> Self {
        self.bg = Some(color);
        self
    }

    /// Overrides the line-number gutter background color.
    pub fn gutter_bg(mut self, color: Color) -> Self {
        self.gutter_bg = Some(color);
        self
    }

    /// Overrides the unfocused border color.
    pub fn border_color(mut self, color: Color) -> Self {
        self.border_color = Some(color);
        self
    }

    /// Overrides the focused border color.
    pub fn focus_ring_color(mut self, color: Color) -> Self {
        self.focus_ring_color = Some(color);
        self
    }

    /// Attaches per-line syntax highlight spans indexed by 0-based line index.
    pub fn syntax_lines(mut self, lines: Arc<Vec<Vec<TextStyleSpan>>>) -> Self {
        self.syntax_lines = Some(lines);
        self
    }

    /// Attaches diagnostic underline and gutter markers.
    pub fn diagnostics(mut self, diagnostics: Arc<Vec<TextAreaDiagnostic>>) -> Self {
        self.diagnostics = Some(diagnostics);
        self
    }

    /// Highlights a specific 0-based logical line (e.g. jump-to-definition target).
    pub fn highlight_line(mut self, line: Option<usize>) -> Self {
        self.highlight_line = line;
        self
    }

    /// Enables IDE code-editing ergonomics (auto-indent, auto-closing pairs, `Shift+Tab`
    /// outdent, `Alt+Up/Down` line move, and matching bracket highlight).
    pub fn code_mode(mut self, enabled: bool) -> Self {
        self.code_mode = enabled;
        self
    }

    /// Sets the line comment prefix (e.g. `"# "` or `"// "`) toggled via `Ctrl+/`.
    pub fn comment_prefix(mut self, prefix: Option<&'static str>) -> Self {
        self.comment_prefix = prefix;
        self
    }

    /// Sets translucent inline AI ghost-text completion painted directly after the caret.
    pub fn ghost_text(mut self, ghost: Option<String>) -> Self {
        self.ghost_text = ghost.filter(|s| !s.is_empty());
        self
    }

    /// Registers an inline callback invoked whenever the document changes.
    pub fn on_change(
        mut self,
        handler: impl FnMut(&SharedString, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_change = Some(AreaChangeHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Binds a mount-scoped view action invoked whenever committed document text changes.
    pub fn on_change_action(mut self, action: UiAction<SharedString>) -> Self {
        self.on_change = Some(AreaChangeHandler::Action(action));
        self
    }

    /// Registers a callback invoked on `Ctrl+Click` / `Cmd+Click` with 1-based `(line, col)`.
    pub fn on_ctrl_click(
        mut self,
        handler: impl FnMut(usize, usize, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_ctrl_click = Some(AreaCtrlClickHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Binds a mount-scoped view action invoked on `Ctrl+Click` / `Cmd+Click` with 1-based [`TextAreaHit`].
    pub fn on_ctrl_click_action(mut self, action: UiAction<TextAreaHit>) -> Self {
        self.on_ctrl_click = Some(AreaCtrlClickHandler::Action(action));
        self
    }

    /// Registers a callback invoked as the pointer moves over the text area, passing
    /// `Some((line_1based, col_1based))` when over text (or `None` over gutter/empty space)
    /// along with whether `Ctrl`/`Cmd` is held.
    pub fn on_hover(
        mut self,
        handler: impl FnMut(Option<(usize, usize)>, bool, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_hover = Some(AreaHoverHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Binds a mount-scoped view action invoked as the pointer moves over the text area.
    pub fn on_hover_action(mut self, action: UiAction<TextAreaHover>) -> Self {
        self.on_hover = Some(AreaHoverHandler::Action(action));
        self
    }

    /// Registers a key interceptor run before default editing keys (return `true` to consume,
    /// e.g. for floating completion popup navigation or accepting ghost text on `Tab`).
    pub fn on_key_intercept(
        mut self,
        handler: impl FnMut(&KeyDownEvent, &mut WindowContext, &mut AppContext) -> bool + 'static,
    ) -> Self {
        self.on_key_intercept = Some(AreaKeyInterceptHandler::Legacy(Rc::new(RefCell::new(
            handler,
        ))));
        self
    }

    /// Binds a mount-scoped view action run before default editing key handling.
    ///
    /// Calling [`crate::runtime::Transaction::prevent_default`] consumes the key and skips
    /// default editing (matching returning `true` from [`Self::on_key_intercept`]), while
    /// [`crate::runtime::Transaction::stop_propagation`] independently stops bubbling.
    pub fn on_key_intercept_action(mut self, action: UiAction<KeyDownEvent>) -> Self {
        self.on_key_intercept = Some(AreaKeyInterceptHandler::Action(action));
        self
    }

    /// Binds a mount-scoped view action observing typed [`TextAreaEvent`] emissions from the model.
    pub fn on_event(mut self, action: UiAction<TextAreaEvent>) -> Self {
        self.on_event = Some(action);
        self
    }
}
