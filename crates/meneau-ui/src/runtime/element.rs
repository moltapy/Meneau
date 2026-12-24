//! Extensible three-phase [`UiElement`] pipeline, [`WindowContext`],
//! interactive [`Div`] / [`TextElement`] builders, and capture/bubble event
//! and [`KeyAction`] dispatch.

mod any;
#[cfg(test)]
mod deferred;
mod dispatch;
mod div;
mod events;
mod extensions;
mod interaction;
mod invalidation;
mod keyboard;
mod retained;
mod semantics;
#[cfg(test)]
mod tests;
mod text_element;
mod text_measure;

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use meneau_core::{
    A11yAction, A11yActionKind, A11yNode, A11yTree, Accessibility, AccessibilityRole, ClickCount,
    Clipboard, Color, CursorIcon, ElementId, FallbackReason, FileDropEvent, FrameReport,
    InputBatchId, InputKey, LayoutEngine, Measure, MemoryClipboard, Modifiers, Point,
    PointerButton, PointerId, Rect, Scene, Size,
};
#[cfg(doc)]
use meneau_text::CosmicTextEngine;
use meneau_text::ShapedLine;
use meneau_text::WrappedLine;
use meneau_theme::Theme;

use crate::input::keymap::{KeyChord, KeyConditions, KeySequenceState, Keymap};
use crate::runtime::store::{AppContext, SharedString, SlotId};

pub use any::{AnyElement, AnyView, IntoUiElement, UiElement};
use div::ResolvedClip;
pub use div::{
    Div, DivLayoutState, DivPrepaintState, SizingPolicy, button, checkbox, div, list_row, tab,
};
pub use events::{
    ClickEvent, EventControl, EventPhase, FocusId, ImeUpdate, KeyAction, KeyDownEvent,
    LocalFileDropEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollEvent, TextInputEvent,
};
pub(crate) use extensions::ViewMountId;
pub use interaction::{CaptureEndReason, InteractKey, PointerCaptureLease};
use interaction::{CaptureSlot, PressTarget};
use invalidation::StagedReads;
pub use keyboard::{KeyUpEvent, TextInputClient};
#[doc(hidden)]
pub use retained::FrameOutput;
use retained::{PaintBinding, RetainedPaint};
use semantics::{FocusScopeStack, IdentityMap};
pub use text_element::{TextElement, text};
pub(crate) use text_measure::offset_layout_node;
pub use text_measure::{MonospaceEstimateMeasurer, TextMeasurer};
use text_measure::{
    attach_text_measurements, collect_truncated_texts, collect_wrapped_shapes, hash_str,
    remeasure_wrapped_text,
};

type MouseDownHandler =
    Box<dyn FnMut(&MouseDownEvent, &mut EventControl, &mut WindowContext, &mut AppContext)>;
type MouseMoveHandler =
    Box<dyn FnMut(&MouseMoveEvent, &mut EventControl, &mut WindowContext, &mut AppContext)>;
type MouseUpHandler =
    Box<dyn FnMut(&MouseUpEvent, &mut EventControl, &mut WindowContext, &mut AppContext)>;
type ClickHandler =
    Box<dyn FnMut(&ClickEvent, &mut EventControl, &mut WindowContext, &mut AppContext)>;
type ScrollHandler =
    Box<dyn FnMut(&ScrollEvent, &mut EventControl, &mut WindowContext, &mut AppContext)>;
type KeyDownHandler =
    Box<dyn FnMut(&KeyDownEvent, &mut EventControl, &mut WindowContext, &mut AppContext)>;
type TextInputHandler =
    Box<dyn FnMut(&TextInputEvent, &mut EventControl, &mut WindowContext, &mut AppContext)>;
type ImeHandler =
    Box<dyn FnMut(&ImeUpdate, &mut EventControl, &mut WindowContext, &mut AppContext)>;
type ActionHandler =
    Box<dyn FnMut(&dyn KeyAction, &mut EventControl, &mut WindowContext, &mut AppContext)>;

type CaptureMoveFn = Box<dyn FnMut(&MouseMoveEvent, &mut WindowContext, &mut AppContext)>;
type CaptureUpFn = Box<dyn FnMut(&MouseUpEvent, &mut WindowContext, &mut AppContext)>;
type DeferredPrepaintFn = Box<dyn FnOnce(&mut WindowContext, &mut AppContext)>;
type DeferredPaintFn = Box<dyn FnOnce(&mut WindowContext, &mut AppContext, &mut Scene)>;

/// Opaque ticket returned by [`WindowContext::request_shaped_line`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct LineShapeKey(usize);

struct LineShapeRequest {
    text: String,
    font_family: Option<String>,
    font_size: f32,
    line_height: f32,
    weight: u16,
    italic: bool,
}

/// One wrapped paragraph shaped for per-row hit geometry.
///
/// Keyed by content and resolved width because that is all the geometry depends
/// on: two paragraphs with the same text, style, and width have the same rows
/// and glyph positions, so they can share one shaped copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct WrappedShapeBucketKey {
    text_hash: u64,
    text_len: usize,
    width_bits: u32,
    font_size_bits: u32,
    weight: u16,
    italic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct WrappedHintKey {
    text_hash: u64,
    text_len: usize,
    font_size_bits: u32,
    line_height_bits: u32,
    weight: u16,
    italic: bool,
    family_hash: u64,
}

#[derive(Clone, Copy, Debug)]
struct WrappedHintEntry {
    width_bits: u32,
    single_width: f32,
    height: f32,
    last_frame: u64,
    ambiguous: bool,
}

struct WrappedShape {
    text: String,
    family: Option<String>,
    line: Arc<WrappedLine>,
}

type Listener<T> = Box<dyn FnMut(&T, &mut EventControl, &mut WindowContext, &mut AppContext)>;
type SemanticHandler = Box<dyn FnMut(&A11yActionKind, &mut WindowContext, &mut AppContext) -> bool>;
pub(super) type CaptureEndHandler =
    std::rc::Rc<dyn Fn(CaptureEndReason, &mut WindowContext, &mut AppContext)>;

#[derive(Default)]
pub(crate) struct NodeMeta {
    surface: Option<(InteractKey, TypeId)>,
    generation: u64,
    site: Option<&'static std::panic::Location<'static>>,
    key: Option<InteractKey>,
    model: Option<SlotId>,
    scope: Option<u64>,
    clips: Vec<ResolvedClip>,
    semantic: Accessibility,
    action: Option<SemanticHandler>,
    editable: bool,
    value_is_excerpt: bool,
    passive: bool,
    tab_stop: bool,
    stop_click: bool,
    click_barrier_only: bool,
    stop_mouse_down: bool,
    stop_scroll: bool,
    scroll_default: bool,
    declared_focus: Option<FocusId>,
    restore_focus: Option<FocusId>,
    up: Option<Listener<KeyUpEvent>>,
    drop_file: Option<Listener<FileDropEvent>>,
    pub(super) drop_file_local: Option<Listener<LocalFileDropEvent>>,
    pub(super) capture_end: Option<CaptureEndHandler>,
}
impl NodeMeta {
    pub(crate) fn key(mut self, key: Option<InteractKey>) -> Self {
        self.key = key;
        self
    }
    fn needed(&self) -> bool {
        self.key.is_some()
            || self.stop_click
            || self.stop_mouse_down
            || self.stop_scroll
            || self.semantic != Accessibility::default()
            || self.up.is_some()
            || self.drop_file.is_some()
            || self.drop_file_local.is_some()
            || self.capture_end.is_some()
            || self.action.is_some()
    }
    pub(crate) fn model(id: SlotId) -> Self {
        Self {
            model: Some(id),
            ..Self::default()
        }
    }
    pub(crate) fn scroll_default(mut self) -> Self {
        self.scroll_default = true;
        self
    }
    pub(crate) fn semantic(mut self, semantic: Accessibility) -> Self {
        self.semantic = semantic;
        self
    }
    // An excerpt cannot be replaced through SetValue, but normal IME
    // input at the caret remains available.
    #[cfg(feature = "editing")]
    pub(crate) fn value_is_excerpt(mut self, excerpt: bool) -> Self {
        self.value_is_excerpt = excerpt;
        self
    }

    pub(crate) fn action(
        mut self,
        editable: bool,
        handler: impl FnMut(&A11yActionKind, &mut WindowContext, &mut AppContext) -> bool + 'static,
    ) -> Self {
        self.action = Some(Box::new(handler));
        self.editable = editable;
        self
    }
}

#[derive(Default)]
pub(crate) struct HitNode {
    pub(crate) meta: NodeMeta,
    pub(crate) parent: Option<usize>,
    pub(crate) bounds: Rect,
    pub(crate) clip: Rect,
    pub(crate) cursor: Option<CursorIcon>,
    pub(crate) focus_id: Option<FocusId>,
    pub(crate) key_context: Option<String>,
    pub(crate) on_mouse_down_capture: Option<MouseDownHandler>,
    pub(crate) on_mouse_down: Option<MouseDownHandler>,
    pub(crate) on_mouse_move: Option<MouseMoveHandler>,
    pub(crate) on_mouse_up: Option<MouseUpHandler>,
    pub(crate) on_click: Option<ClickHandler>,
    pub(crate) on_scroll: Option<ScrollHandler>,
    pub(crate) on_key_down_capture: Option<KeyDownHandler>,
    pub(crate) on_key_down: Option<KeyDownHandler>,
    pub(crate) on_text_input: Option<TextInputHandler>,
    pub(crate) on_ime: Option<ImeHandler>,
    pub(crate) action_handlers: HashMap<TypeId, ActionHandler>,
}

/// Rounds the deferred overlay queues may take to settle before the frame is
/// treated as an unbounded-nesting bug.
const MAX_DEFERRED_ROUNDS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeferredPhase {
    Prepaint,
    Paint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("deferred {phase:?} exceeded {rounds} rounds with {pending} callbacks pending")]
struct DeferredOverflow {
    phase: DeferredPhase,
    rounds: usize,
    pending: usize,
}

// A replacement tree may already focus another editor when paint fails.
// Keep only the old composing client's bubble handlers until the frame commits.
struct CompositionRoute {
    surface_generation: Option<u64>,
    owner: FocusId,
    model: Option<SlotId>,
    handlers: Vec<ImeHandler>,
}

/// Per-window runtime state shared across frame rebuilds.
pub struct WindowContext {
    extensions: extensions::ExtensionFrameState,
    path_cache: crate::runtime::path::PathRasterCache,
    lease: Option<super::store::WindowLease>,
    pub(super) last_action_error: Option<(SlotId, super::ActionError)>,
    views_rebuilt: u64,
    last_report: Option<FrameReport>,
    staged: StagedReads,
    #[cfg(feature = "devtools")]
    pub(crate) history: super::devtools::InspectorHistory,
    paint_slots: Vec<(usize, Option<ViewMountId>, PaintBinding)>,
    layout_bindings: std::collections::HashSet<SlotId>,
    retained: Option<RetainedPaint>,
    layout_frames: u64,
    pub(crate) font_gen: u64,
    task_scope: Option<super::WindowScope>,
    layout_time: std::time::Duration,
    paint_time: std::time::Duration,
    viewport: Size,
    scale_factor: f32,
    layout_engine: LayoutEngine,
    hit_nodes: Vec<HitNode>,
    hit_tree_generation: u64,
    hit_parent_stack: Vec<usize>,
    clip_stack: Vec<Rect>,
    focus_order: Vec<FocusId>,
    dispatching: bool,
    pub(crate) palette_preedit: Option<(FocusId, String, usize)>,
    pending_focus: Option<(SlotId, FocusId)>,
    focused: Option<FocusId>,
    cursor_position: Option<Point>,
    modifiers: Modifiers,
    pressed_target: Option<PressTarget>,
    /// Overlay scrim presses keyed by the scrim's stable identity.
    ///
    /// A modal's backdrop must distinguish "pressed on the scrim" from "pressed
    /// on the card" at click time. Kept here, not in the per-frame element, so a
    /// redraw between press and release (the press itself may move focus and
    /// request one) cannot lose it. Cleared on every pointer press.
    overlay_presses: HashMap<u64, bool>,
    capture: CaptureSlot,
    hovered_chain: Vec<usize>,
    cursor_icon: CursorIcon,
    keybindings: Keymap<Box<dyn KeyAction>>,
    conditions: KeyConditions,
    sequence: KeySequenceState,
    sequence_focus: Option<FocusId>,
    suppressed: Option<InputBatchId>,
    clients: HashMap<FocusId, TextInputClient>,
    composition_owner: Option<u64>,
    cancelled_surface: Option<u64>,
    scopes: FocusScopeStack,
    identities: IdentityMap,
    tree: Option<A11yTree>,
    rounded: Vec<ResolvedClip>,
    clipboard: std::rc::Rc<std::cell::RefCell<Box<dyn Clipboard>>>,
    env: std::rc::Rc<super::desktop::WindowEnv>,
    line_shape_requests: Vec<LineShapeRequest>,
    shaped_lines: Vec<Option<Arc<ShapedLine>>>,
    wrapped_shapes: HashMap<WrappedShapeBucketKey, Vec<WrappedShape>>,
    wrapped_geometry_requests: std::collections::HashSet<(u64, usize)>,
    has_truncated_text: bool,
    truncated_texts: HashMap<meneau_core::ElementId, SharedString>,
    fixed_measure_cache: HashMap<(bool, u32, u32), Arc<dyn Measure>>,
    wrapped_measure_hints: HashMap<WrappedHintKey, WrappedHintEntry>,
    interactive_resizing: bool,
    resize_requested: bool,
    rendering: std::rc::Rc<std::cell::Cell<bool>>,
    deferred_prepaints: Vec<(i32, DeferredPrepaintFn)>,
    deferred_paints: Vec<(i32, DeferredPaintFn)>,
    last_deferred_overflow: Option<DeferredOverflow>,
    frame_observed: bool,
    frame_id: u64,
}

impl WindowContext {
    /// Frames which entered the layout phase, excluding paint-only updates.
    pub fn layout_frames(&self) -> u64 {
        self.layout_frames
    }
    /// Binds this context to a host-managed lifetime.
    pub fn bind_scope(&mut self, scope: super::WindowScope) {
        self.task_scope = Some(scope);
        self.extensions.set_window_scope(Some(scope));
    }
    /// Scope for window-bound local tasks and background results.
    pub fn task_scope(&self) -> Option<super::TaskScope> {
        self.task_scope.map(super::TaskScope::Window)
    }
    pub(crate) const fn window_scope(&self) -> Option<super::WindowScope> {
        self.task_scope
    }
    pub(crate) fn sync_window_env(&self, cx: &mut AppContext) {
        if let Some(scope) = self.task_scope {
            cx.set_window_env(scope, std::rc::Rc::clone(&self.env));
        }
    }
    pub(crate) fn active_window_key(&self) -> Option<super::dependency::WindowKey> {
        self.lease.as_ref().map(|l| l.key)
    }
    pub(crate) fn path_cache(&mut self) -> &mut crate::runtime::path::PathRasterCache {
        &mut self.path_cache
    }
    pub(crate) fn window_key(&mut self, cx: &mut AppContext) -> super::dependency::WindowKey {
        self.lease
            .get_or_insert_with(|| cx.window_lease(self.task_scope))
            .key
    }
    /// Number of declarative [`Div::transition`] evaluations skipped because `.key(...)` was omitted.
    pub fn unkeyed_transition_count(&self) -> u64 {
        self.extensions.transitions.unkeyed_count()
    }
    /// Layout and paint (including prepaint) measured during the last build.
    pub fn build_times(&self) -> (std::time::Duration, std::time::Duration) {
        (self.layout_time, self.paint_time)
    }

    /// Creates a new logical-pixel window context.
    pub fn new(viewport: Size, scale_factor: f32) -> Self {
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let clipboard: std::rc::Rc<std::cell::RefCell<Box<dyn Clipboard>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Box::new(MemoryClipboard::new())));
        let env = std::rc::Rc::new(super::desktop::WindowEnv::new(
            viewport,
            scale,
            std::rc::Rc::clone(&clipboard),
        ));
        Self {
            viewport,
            scale_factor: scale,
            task_scope: None,
            extensions: Default::default(),
            path_cache: Default::default(),
            layout_time: std::time::Duration::ZERO,
            paint_time: std::time::Duration::ZERO,
            layout_engine: LayoutEngine::new(),
            hit_nodes: Vec::new(),
            hit_tree_generation: 0,
            hit_parent_stack: Vec::new(),
            clip_stack: Vec::new(),
            focus_order: Vec::new(),
            dispatching: false,
            palette_preedit: None,
            pending_focus: None,
            focused: None,
            cursor_position: None,
            modifiers: Modifiers::NONE,
            pressed_target: None,
            overlay_presses: HashMap::new(),
            capture: Default::default(),
            hovered_chain: Vec::new(),
            cursor_icon: CursorIcon::Default,
            keybindings: Keymap::new(),
            conditions: Default::default(),
            sequence: KeySequenceState::new(),
            sequence_focus: None,
            suppressed: None,
            clients: Default::default(),
            composition_owner: None,
            cancelled_surface: None,
            scopes: Default::default(),
            identities: Default::default(),
            tree: None,
            rounded: Vec::new(),
            clipboard,
            env,
            line_shape_requests: Vec::new(),
            shaped_lines: Vec::new(),
            wrapped_shapes: HashMap::new(),
            wrapped_geometry_requests: std::collections::HashSet::new(),
            has_truncated_text: false,
            truncated_texts: HashMap::new(),
            fixed_measure_cache: HashMap::new(),
            wrapped_measure_hints: HashMap::new(),
            interactive_resizing: false,
            resize_requested: false,
            rendering: Default::default(),
            deferred_prepaints: Vec::new(),
            deferred_paints: Vec::new(),
            last_deferred_overflow: None,
            frame_id: 0,
            frame_observed: false,
            lease: None,
            last_action_error: None,
            views_rebuilt: 0,
            last_report: None,
            staged: Default::default(),
            #[cfg(feature = "devtools")]
            history: Default::default(),
            paint_slots: Vec::new(),
            layout_bindings: Default::default(),
            retained: None,
            layout_frames: 0,
            font_gen: 0,
        }
    }

    /// Updates logical viewport size and DPI scale factor.
    pub fn set_viewport(&mut self, viewport: Size, scale_factor: f32) {
        if viewport != self.viewport || scale_factor != self.scale_factor {
            self.invalidate_environment();
        }
        self.viewport = viewport;
        if scale_factor.is_finite() && scale_factor > 0.0 {
            self.scale_factor = scale_factor;
        }
        self.env.set_metrics(self.viewport, self.scale_factor);
    }

    /// Returns the logical viewport size.
    pub const fn viewport(&self) -> Size {
        self.viewport
    }

    /// Returns the window's DPI scale factor.
    pub const fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    /// Returns the resolved cursor icon for the current pointer position.
    pub const fn cursor_icon(&self) -> CursorIcon {
        self.cursor_icon
    }

    /// Returns the currently focused [`FocusId`], if any.
    pub const fn focused(&self) -> Option<FocusId> {
        self.focused
    }

    /// Moves keyboard focus to `id`.
    pub fn focus(&mut self, id: FocusId) {
        if self.scopes.top().is_none() || self.valid_focus(id) {
            self.change_focus(Some(id));
        }
    }

    fn change_focus(&mut self, target: Option<FocusId>) {
        self.pending_focus = None;
        if self.focused != target {
            self.palette_preedit = None;
            self.sequence.clear();
            self.sequence_focus = target;
            if self.composition_owner.is_some() {
                if let Some(client) = self.focused.and_then(|id| self.clients.get_mut(&id)) {
                    if client.composing && self.composition_owner != Some(0) {
                        self.cancelled_surface = self.composition_owner;
                    }
                    client.composing = false;
                }
                self.composition_owner = Some(0);
            }
        }
        self.focused = target;
    }

    pub(crate) fn is_focus_composing(&self, id: FocusId) -> bool {
        self.clients.get(&id).is_some_and(|client| client.composing)
    }

    pub(crate) fn cancel_active_composition(&mut self) {
        self.palette_preedit = None;
        if let Some(client) = self.focused.and_then(|id| self.clients.get_mut(&id)) {
            if client.composing && self.composition_owner != Some(0) {
                self.cancelled_surface = self.composition_owner;
            }
            client.composing = false;
        }
        if self.composition_owner.is_some() {
            self.composition_owner = Some(0);
        }
    }

    /// Clears keyboard focus.
    pub fn blur(&mut self) {
        self.change_focus(self.scopes.root());
    }

    /// Advances focus to the next focusable element in tree order (wrapping).
    pub fn focus_next(&mut self) -> Option<FocusId> {
        if self.focus_order.is_empty() {
            return None;
        }
        let next = match self
            .focused
            .and_then(|id| self.focus_order.iter().position(|f| *f == id))
        {
            Some(idx) => self.focus_order[(idx + 1) % self.focus_order.len()],
            None => self.focus_order[0],
        };
        self.change_focus(Some(next));
        Some(next)
    }

    /// Moves focus to the previous focusable element in tree order (wrapping).
    pub fn focus_previous(&mut self) -> Option<FocusId> {
        if self.focus_order.is_empty() {
            return None;
        }
        let prev = match self
            .focused
            .and_then(|id| self.focus_order.iter().position(|f| *f == id))
        {
            Some(0) => self.focus_order[self.focus_order.len() - 1],
            Some(idx) => self.focus_order[idx - 1],
            None => self.focus_order[self.focus_order.len() - 1],
        };
        self.change_focus(Some(prev));
        Some(prev)
    }

    /// Returns whether `id` currently holds keyboard focus.
    pub fn is_focused(&self, id: FocusId) -> bool {
        self.focused == Some(id)
    }

    /// Returns whether the pointer is currently inside `bounds` (in logical pixels).
    pub fn is_hovered(&self, bounds: Rect) -> bool {
        self.cursor_position
            .is_some_and(|p| bounds.contains(p.x, p.y))
    }

    /// Replaces the window's clipboard implementation (defaults to [`MemoryClipboard`]).
    pub fn set_clipboard(&mut self, clipboard: Box<dyn Clipboard>) {
        *self.clipboard.borrow_mut() = clipboard;
    }

    /// Reads text without discarding platform failures.
    pub fn read_clipboard_text_result(
        &mut self,
    ) -> Result<Option<String>, meneau_core::DesktopError> {
        self.clipboard.borrow_mut().read_text_result()
    }

    /// Reads UTF-8 text from the window clipboard, if available.
    pub fn read_clipboard_text(&mut self) -> Option<String> {
        self.clipboard.borrow_mut().read_text()
    }

    /// Publishes text and reports contention or backend failures.
    pub fn write_clipboard_text_result(
        &mut self,
        text: &str,
    ) -> Result<(), meneau_core::DesktopError> {
        self.clipboard.borrow_mut().write_text_result(text)
    }

    /// Writes UTF-8 text to the window clipboard.
    pub fn write_clipboard_text(&mut self, text: &str) {
        self.clipboard.borrow_mut().write_text(text);
    }

    /// Reads an RGBA image from the window clipboard without discarding platform errors.
    pub fn read_clipboard_image_result(
        &mut self,
    ) -> Result<Option<meneau_core::ImageData>, meneau_core::DesktopError> {
        self.clipboard.borrow_mut().read_image_result()
    }

    /// Publishes an RGBA image to the window clipboard and reports platform failures.
    pub fn write_clipboard_image_result(
        &mut self,
        image: &meneau_core::ImageData,
    ) -> Result<(), meneau_core::DesktopError> {
        self.clipboard.borrow_mut().write_image_result(image)
    }

    /// Reads copied file paths from the window clipboard without discarding platform errors.
    pub fn read_clipboard_files_result(
        &mut self,
    ) -> Result<Vec<std::path::PathBuf>, meneau_core::DesktopError> {
        self.clipboard.borrow_mut().read_files_result()
    }

    /// Publishes file paths to the window clipboard and reports platform failures.
    pub fn write_clipboard_files_result(
        &mut self,
        paths: &[std::path::PathBuf],
    ) -> Result<(), meneau_core::DesktopError> {
        self.clipboard.borrow_mut().write_files_result(paths)
    }

    /// Publishes a combined clipboard payload without silently discarding unsupported formats.
    pub fn write_clipboard_content_result(
        &mut self,
        content: &meneau_core::ClipboardContent,
    ) -> Result<(), meneau_core::DesktopError> {
        self.clipboard.borrow_mut().write_content_result(content)
    }

    /// Clears the window clipboard and reports platform failures.
    pub fn clear_clipboard_result(&mut self) -> Result<(), meneau_core::DesktopError> {
        self.clipboard.borrow_mut().clear_result()
    }

    /// Records that the press that started the current click landed on the
    /// overlay surface identified by `key`.
    ///
    /// Backdrop dismissal needs to know the press origin at click time, and the
    /// element that owns the scrim is rebuilt on every frame, so the flag lives
    /// here instead of in the element. Every pointer press clears the map, so a
    /// flag can never outlive the gesture that set it.
    pub(crate) fn set_overlay_press(&mut self, key: u64) {
        self.overlay_presses.insert(key, true);
    }

    /// Returns whether the current click's press landed on the overlay surface
    /// identified by `key`, consuming the flag.
    pub(crate) fn take_overlay_press(&mut self, key: u64) -> bool {
        self.overlay_presses.remove(&key).unwrap_or(false)
    }

    /// Schedules a line to be shaped by the frame's [`TextMeasurer`] between
    /// `request_layout` and `prepaint`.
    pub(crate) fn request_shaped_line(
        &mut self,
        text: String,
        font_family: Option<String>,
        font_size: f32,
        line_height: f32,
        weight: u16,
        italic: bool,
    ) -> LineShapeKey {
        let key = LineShapeKey(self.line_shape_requests.len());
        self.line_shape_requests.push(LineShapeRequest {
            text,
            font_family,
            font_size,
            line_height,
            weight,
            italic,
        });
        key
    }

    /// Retrieves a shaped line previously scheduled via [`Self::request_shaped_line`].
    pub(crate) fn shaped_line(&self, key: LineShapeKey) -> Option<Arc<ShapedLine>> {
        self.shaped_lines.get(key.0).and_then(|s| s.clone())
    }

    /// Marks the current frame as part of a live interactive pane resize
    /// (for example while dragging a [`Splitter`](crate::runtime::Splitter)).
    ///
    /// Widgets such as heavy wrapped-text panes and software-rasterized 3D
    /// viewports can consult [`Self::is_interactive_resizing`] to reuse cached
    /// wrapped layouts and framebuffers at 120+ FPS until the drag commits.
    pub fn mark_interactive_resizing(&mut self) {
        self.interactive_resizing = true;
        if !self.rendering.get() {
            self.resize_requested = true;
            self.retained = None;
        }
    }

    /// Returns whether a live interactive pane resize is in progress this frame.
    pub const fn is_interactive_resizing(&self) -> bool {
        self.interactive_resizing
    }

    /// Returns the cached wrap width recorded for `text` and its style on an
    /// earlier steady-state frame, if unambiguous.
    pub(crate) fn wrapped_hint_width(
        &self,
        text: &str,
        font_size: f32,
        line_height: f32,
        weight: u16,
        italic: bool,
        font_family: Option<&str>,
    ) -> Option<f32> {
        let key = WrappedHintKey {
            text_hash: hash_str(text),
            text_len: text.len(),
            font_size_bits: font_size.to_bits(),
            line_height_bits: line_height.to_bits(),
            weight,
            italic,
            family_hash: font_family.map_or(0, hash_str),
        };
        self.wrapped_measure_hints
            .get(&key)
            .filter(|entry| !entry.ambiguous)
            .map(|entry| f32::from_bits(entry.width_bits))
    }

    /// Declares that this frame needs wrapped paragraph geometry for hit
    /// testing or text selection on `text`.
    ///
    /// Only text leaves whose content was explicitly requested pay for
    /// post-layout wrapped shaping, keeping unrelated large views (such as
    /// multi-file diffs) out of the wrapped-geometry map.
    pub(crate) fn request_wrapped_geometry_for(&mut self, text: &str) {
        self.wrapped_geometry_requests
            .insert((hash_str(text), text.len()));
    }

    pub(crate) fn mark_has_truncated_text(&mut self) {
        self.has_truncated_text = true;
    }

    pub(crate) fn truncated_text(&self, node_id: meneau_core::ElementId) -> Option<&SharedString> {
        self.truncated_texts.get(&node_id)
    }

    /// Returns the wrapped shaping of `text` at `width`, if this frame produced it.
    ///
    /// The result carries one row per visual line, with glyph positions, which is
    /// what per-link hit regions and drag-selection geometry are computed from.
    pub(crate) fn wrapped_shape(
        &self,
        text: &str,
        font_size: f32,
        weight: u16,
        italic: bool,
        font_family: Option<&str>,
        width: f32,
    ) -> Option<Arc<WrappedLine>> {
        let bucket = WrappedShapeBucketKey {
            text_hash: hash_str(text),
            text_len: text.len(),
            width_bits: width.to_bits(),
            font_size_bits: font_size.to_bits(),
            weight,
            italic,
        };
        self.wrapped_shapes.get(&bucket).and_then(|entries| {
            entries
                .iter()
                .find(|shape| shape.text == text && shape.family.as_deref() == font_family)
                .map(|shape| Arc::clone(&shape.line))
        })
    }

    /// Schedules a prepaint callback to run at the end of the `prepaint` pass
    /// in `z_index` order, outside all ancestor clips and above normal panes.
    pub(crate) fn defer_prepaint(
        &mut self,
        z_index: i32,
        f: impl FnOnce(&mut WindowContext, &mut AppContext) + 'static,
    ) {
        let parent = self.hit_parent();
        let owner = self.extensions.owner;
        self.deferred_prepaints.push((
            z_index,
            Box::new(move |w, cx| {
                if let Some(idx) = parent {
                    w.hit_parent_stack.push(idx);
                }
                let prev = std::mem::replace(&mut w.extensions.owner, owner);
                f(w, cx);
                w.restore_view(prev);
                if parent.is_some() {
                    w.pop_hit_node();
                }
            }),
        ));
    }

    /// Schedules a paint callback to run at the end of the `paint` pass in
    /// `z_index` order, outside all ancestor clips so popovers/dropdowns/tooltips
    /// render cleanly above every pane.
    pub(crate) fn defer_paint(
        &mut self,
        z_index: i32,
        f: impl FnOnce(&mut WindowContext, &mut AppContext, &mut Scene) + 'static,
    ) {
        self.deferred_paints.push((z_index, Box::new(f)));
    }

    /// Registers a global or context-scoped keybinding to a typed [`KeyAction`].
    pub fn bind_key<A: KeyAction>(&mut self, context: Option<&str>, chord: KeyChord, action: A) {
        if let Some(context) = context {
            self.keybindings.bind_in(context, chord, Box::new(action));
        } else {
            self.keybindings.bind(chord, Box::new(action));
        }
    }

    /// Executes the full three-phase frame (`render` → `request_layout` →
    /// Taffy layout → `prepaint` → `paint`) and returns a logical-pixel [`Scene`].
    ///
    /// Pass a [`TextMeasurer`] (such as [`CosmicTextEngine`]) so `text()`
    /// elements automatically measure themselves before layout.
    pub fn render_root(
        &mut self,
        root: &AnyView,
        cx: &mut AppContext,
        measurer: &mut dyn TextMeasurer,
    ) -> Scene {
        let output = self.prepare_frame(root, cx, measurer, true);
        self.acknowledge_frame(cx, output.token);
        output.scene
    }

    fn rebuild(
        &mut self,
        root: &AnyView,
        cx: &mut AppContext,
        measurer: &mut dyn TextMeasurer,
    ) -> Option<(ViewMountId, Scene)> {
        self.sync_window_env(cx);
        self.begin_extension_frame();
        self.path_cache.begin_frame();
        self.staged = Default::default();
        self.layout_frames += 1;
        let composition = self.take_composition_route();
        self.clear_frame_data();
        self.identities.begin();

        // Pre-bind a pure-safe text measurement helper by rendering into a
        // fresh element tree, then resolving `TextElement` measurements and
        // any single-line shaping requests (e.g. `TextField`).
        let (mount, mut root_el) = root.render_element(self, cx);
        self.enter_view(mount);
        let layout_start = crate::runtime::metrics::PerformanceClock::now();
        let (mut layout_element, reads) =
            cx.track_reads_mut(|app| root_el.request_layout(self, app));
        self.register_pending_mounts(cx);
        self.staged.layout_reads = reads;
        if self.fixed_measure_cache.len() > 8192 {
            self.fixed_measure_cache.clear();
        }
        if self.wrapped_measure_hints.len() > 8192 {
            self.wrapped_measure_hints.clear();
        }
        let frame_id = self.frame_id;
        attach_text_measurements(
            &mut layout_element,
            measurer,
            &mut self.fixed_measure_cache,
            &self.wrapped_measure_hints,
        );

        {
            let requests = std::mem::take(&mut self.line_shape_requests);
            self.shaped_lines = requests
                .into_iter()
                .map(|req| {
                    measurer.shape_text_line(
                        &req.text,
                        req.font_family.as_deref(),
                        req.font_size,
                        req.line_height,
                        req.weight,
                        req.italic,
                    )
                })
                .collect();
        }

        // Move the retained engine aside so the layout tree is borrowed from a
        // local instead of from `self`. Prepaint and paint need `&mut self`
        // while they read the tree, and keeping the tree in the engine would
        // force a full deep clone of every node on every frame.
        let mut engine = std::mem::replace(&mut self.layout_engine, LayoutEngine::new());
        // A wrapped text leaf cannot report its height before layout resolves
        // its width. With interned measurement handles and previous-frame width
        // hints, steady-state scroll frames hit Taffy's retained tree with zero
        // dirty nodes and `remeasure_wrapped_text` verifies every width in O(1).
        let interactive_resizing = self.interactive_resizing;
        {
            let first = engine.layout(&layout_element, self.viewport);
            remeasure_wrapped_text(
                &mut layout_element,
                &first.root,
                measurer,
                &mut self.fixed_measure_cache,
                &mut self.wrapped_measure_hints,
                frame_id,
                interactive_resizing,
            );
        }
        let tree = engine.layout(&layout_element, self.viewport);
        // Per-row geometry for links and drag-selection is only shaped for text
        // leaves that explicitly asked for it, keeping large unrelated views
        // (such as multi-file diffs) completely out of this pass. Skip during
        // active splitter drags since the pointer is captured by the divider.
        if !self.interactive_resizing && !self.wrapped_geometry_requests.is_empty() {
            let mut seen = std::collections::HashSet::new();
            collect_wrapped_shapes(
                &layout_element,
                &tree.root,
                measurer,
                &self.wrapped_geometry_requests,
                &mut seen,
                &mut self.wrapped_shapes,
            );
        }
        if self.has_truncated_text {
            collect_truncated_texts(
                &layout_element,
                &tree.root,
                measurer,
                &mut self.truncated_texts,
            );
        }
        self.layout_time = crate::runtime::metrics::PerformanceClock::now()
            .saturating_duration_since(layout_start);
        let paint_start = crate::runtime::metrics::PerformanceClock::now();
        // Confine fallible work to the closure. The tree borrows the engine,
        // which must be restored before either committing or cancelling input.
        let result = (|| {
            self.enter_view(mount);
            let root_bounds = tree.root.rect;
            self.clip_stack.push(Rect::new(
                0.0,
                0.0,
                self.viewport.width,
                self.viewport.height,
            ));
            let (result, reads) = cx.track_reads_mut(|app| {
                root_el.prepaint(root_bounds, &tree.root, self, app);
                self.run_deferred_prepaints(app)
            });
            result?;
            self.staged.semantics = reads;
            self.resolve_scopes(cx);
            self.reconcile_gestures(cx);
            self.build_semantics();
            self.refresh_hover();

            let mut scene = Scene::new();
            let (result, reads) = cx.track_reads_mut(|app| {
                root_el.paint(root_bounds, &tree.root, self, app, &mut scene);
                self.run_deferred_paints(&mut scene, app)
            });
            result?;
            for read in reads {
                if let super::dependency::DependencySource::Signal(id) = read {
                    self.bind_layout(id, FallbackReason::UnsupportedBinding);
                } else {
                    self.staged.layout_reads.insert(read);
                }
            }
            scene.resolve_layouts(|run| measurer.scene_layout(run, self.scale_factor));
            Ok(scene)
        })();
        self.paint_time =
            crate::runtime::metrics::PerformanceClock::now().saturating_duration_since(paint_start);
        self.layout_engine = engine;
        let scene = match result {
            Ok(scene) => scene,
            Err(error) => {
                self.discard_frame(error, composition, cx);
                return None;
            }
        };
        self.last_deferred_overflow = None;
        if let Some(route) = composition
            && let Some(old) = route.surface_generation
            && (self.active_ime_generation() != Some(old) || !self.ime_allowed())
        {
            self.composition_owner = Some(0);
            if let Some(mut handler) = route.handlers.into_iter().next() {
                handler(&ImeUpdate::Disabled, &mut EventControl::default(), self, cx);
            }
        }
        Some((mount, scene))
    }

    fn clear_frame_data(&mut self) {
        self.retained = None;
        self.paint_slots.clear();
        self.layout_bindings.clear();
        self.hit_nodes.clear();
        self.hit_tree_generation = self.hit_tree_generation.wrapping_add(1);
        self.hit_parent_stack.clear();
        self.clip_stack.clear();
        self.focus_order.clear();
        self.clients.clear();
        self.rounded.clear();
        self.line_shape_requests.clear();
        self.shaped_lines.clear();
        self.wrapped_shapes.clear();
        self.wrapped_geometry_requests.clear();
        self.has_truncated_text = false;
        self.truncated_texts.clear();
        self.interactive_resizing = std::mem::take(&mut self.resize_requested);
        self.deferred_prepaints.clear();
        self.deferred_paints.clear();
    }

    fn take_composition_route(&mut self) -> Option<CompositionRoute> {
        if !self.ime_client()?.composing {
            return None;
        }
        let owner = self.focused?;
        // Unlike ordinary keyboard dispatch, never fall back to a root
        // listener when the original focus owner is missing.
        let leaf = self
            .hit_nodes
            .iter()
            .position(|node| node.focus_id == Some(owner) && self.in_scope(node))?;
        let (model, surface_generation) = {
            let meta = &self.hit_nodes.get(leaf)?.meta;
            (meta.model, meta.surface.as_ref().map(|_| meta.generation))
        };
        let handlers = self
            .ancestor_chain(leaf)
            .into_iter()
            .rev()
            .filter_map(|idx| self.hit_nodes.get_mut(idx).and_then(|n| n.on_ime.take()))
            .collect();
        Some(CompositionRoute {
            surface_generation,
            owner,
            model,
            handlers,
        })
    }

    fn discard_frame(
        &mut self,
        error: DeferredOverflow,
        composition: Option<CompositionRoute>,
        cx: &mut AppContext,
    ) {
        self.discard_extension_frame(cx);
        self.last_deferred_overflow = Some(error);
        self.tree = None;
        self.identities.clear();
        self.scopes = Default::default();
        self.hovered_chain.clear();
        self.cursor_icon = CursorIcon::Default;
        // A cancellation callback must not be able to dispatch to the failed tree.
        self.hit_nodes.clear();
        self.hit_tree_generation = self.hit_tree_generation.wrapping_add(1);
        self.focus_order.clear();
        self.clients.clear();
        if self.composition_owner.is_some() {
            self.composition_owner = Some(0);
        }
        if let Some(route) = composition
            && route.model.is_none_or(|id| cx.is_live(id))
        {
            self.focused = Some(route.owner);
            let mut control = EventControl::default();
            for mut handler in route.handlers {
                handler(&ImeUpdate::Disabled, &mut control, self, cx);
                if control.is_stopped() {
                    break;
                }
            }
        }
        self.focused = None;
        self.sequence_focus = None;
        self.capture.source = None;
        self.reset_input(CaptureEndReason::Cancelled, cx);
        // The root, subscriptions, task scope and any new dirty writes survive.
        self.clear_frame_data();
    }

    /// Runs the deferred prepaint queue until it settles.
    ///
    /// A deferred callback may register more deferred work: an overlay nested
    /// inside another overlay's surface (a tooltip or a `select` inside a
    /// popover's content, a popover inside a popover) prepaints from inside the
    /// outer overlay's callback. Draining once would clear that nested work at
    /// the start of the next frame, leaving it without hitboxes. Each round is
    /// re-sorted by `z_index` so a deeper layer still lands above a shallower
    /// one.
    fn run_deferred_prepaints(&mut self, cx: &mut AppContext) -> Result<(), DeferredOverflow> {
        self.drain_deferred(
            DeferredPhase::Prepaint,
            |w| &mut w.deferred_prepaints,
            |f, w| f(w, cx),
        )
    }

    /// Runs the deferred paint queue until it settles (see
    /// [`Self::run_deferred_prepaints`]).
    fn run_deferred_paints(
        &mut self,
        scene: &mut Scene,
        cx: &mut AppContext,
    ) -> Result<(), DeferredOverflow> {
        self.drain_deferred(
            DeferredPhase::Paint,
            |w| &mut w.deferred_paints,
            |f, w| f(w, cx, scene),
        )
    }

    fn drain_deferred<F>(
        &mut self,
        phase: DeferredPhase,
        queue: fn(&mut Self) -> &mut Vec<(i32, F)>,
        mut run: impl FnMut(F, &mut Self),
    ) -> Result<(), DeferredOverflow> {
        let mut rounds = 0;
        loop {
            let mut batch = std::mem::take(queue(self));
            if batch.is_empty() {
                return Ok(());
            }
            if rounds == MAX_DEFERRED_ROUNDS {
                return Err(DeferredOverflow {
                    phase,
                    rounds,
                    pending: batch.len(),
                });
            }
            batch.sort_by_key(|(z, _)| *z);
            for (_, callback) in batch {
                run(callback, self);
            }
            rounds += 1;
        }
    }
}
