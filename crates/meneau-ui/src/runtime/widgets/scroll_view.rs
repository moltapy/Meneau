//! Flexbox-native interactive two-axis [`ScrollView`] built on [`UiElement`],
//! [`Entity<ScrollViewModel>`], and [`Signal<Pixels>`].
//!
//! This component resolves its viewport and content
//! dimensions automatically during Taffy layout (`request_layout` → `prepaint`),
//! shifts descendant [`LayoutNode`] subtrees so hitboxes/hover/focus/IME inside
//! scrolled content remain exact, clips with rounded corners, and provides an
//! interactive overlay scrollbar with smooth thumb dragging and track-click
//! jumping via [`WindowContext::capture_pointer`].

use std::collections::HashMap;
use std::time::Instant;

use meneau_core::{
    BoxShadow, Color, Corners, CursorIcon, Edges, Element, Gradient, LayoutNode, Length, Pixels,
    Point, PointerButton, Rect, Scene, SceneCommand, ScrollDelta, Size, px,
};

use crate::MotionPreference;
use crate::runtime::element::{
    AnyElement, HitNode, IntoUiElement, MouseDownEvent, ScrollEvent, UiElement, WindowContext,
    offset_layout_node,
};
use crate::runtime::store::{AppContext, Entity, EntityContext, EventEmitter, ReadSignal, Signal};
use crate::runtime::transaction::UiAction;

/// Payload delivered to [`ScrollView::on_scroll_change`] when the clamped scroll offset changes.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScrollChange {
    /// New clamped scroll offset (`(offset_x, offset_y)` in logical pixels).
    pub offset: Point,
    /// Previous clamped scroll offset (`(offset_x, offset_y)` in logical pixels).
    pub previous: Point,
}

impl ScrollChange {
    /// Creates a [`ScrollChange`] from `offset` and `previous`.
    #[must_use]
    pub const fn new(offset: Point, previous: Point) -> Self {
        Self { offset, previous }
    }
}

/// One scroll axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScrollAxis {
    /// Vertical scrolling.
    Vertical,
    /// Horizontal scrolling.
    Horizontal,
}

/// Geometry for one visible scrollbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollBarMetrics {
    /// The axis this bar controls.
    pub axis: ScrollAxis,
    /// Track rectangle in viewport-local coordinates.
    pub track: Rect,
    /// Thumb rectangle in viewport-local coordinates.
    pub thumb: Rect,
    /// Largest valid offset on this axis.
    pub max_offset: f32,
}

// Scrollbar track and thumb geometry shared across reactive views.
pub(crate) fn bar_metrics(
    axis: ScrollAxis,
    track: Rect,
    content: f32,
    viewport: f32,
    max_offset: f32,
    offset: f32,
    min_thumb_length: f32,
) -> ScrollBarMetrics {
    let track_length = match axis {
        ScrollAxis::Vertical => track.height,
        ScrollAxis::Horizontal => track.width,
    };
    let thumb_length = if content > 0.0 {
        (track_length * (viewport / content).min(1.0))
            .max(min_thumb_length.max(0.0))
            .min(track_length)
    } else {
        track_length
    };
    let travel = (track_length - thumb_length).max(0.0);
    let ratio = if max_offset > 0.0 {
        (offset / max_offset).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let thumb = match axis {
        ScrollAxis::Vertical => {
            Rect::new(track.x, track.y + travel * ratio, track.width, thumb_length)
        }
        ScrollAxis::Horizontal => Rect::new(
            track.x + travel * ratio,
            track.y,
            thumb_length,
            track.height,
        ),
    };
    ScrollBarMetrics {
        axis,
        track,
        thumb,
        max_offset,
    }
}

const SCROLLBAR_VISUAL_WIDTH: f32 = 4.0;
const SCROLLBAR_ACTIVE_WIDTH: f32 = 6.5;
const SCROLLBAR_HIT_WIDTH: f32 = 14.0;
const SCROLLBAR_INSET: f32 = 4.0;
const MIN_THUMB_HEIGHT: f32 = 28.0;
const PAINT_CULL_OVERSCAN: f32 = 48.0;
const DEFAULT_LINE_STEP: f32 = 96.0;
const SMOOTH_DECAY_RATE: f32 = 26.0;
const SMOOTH_SNAP_EPSILON: f32 = 0.5;

/// A programmatic scroll target resolved by the next `prepaint`.
///
/// `scroll_to`/`scroll_to_bottom` can only clamp against the metrics of the
/// last layout pass: before the first frame `max_scroll_y` is `0.0`, and right
/// after the content grew it is the previous (smaller) maximum. Recording the
/// intent and resolving it in `prepaint` makes both cases land on the current
/// maximum instead of silently doing nothing or stopping short.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PendingScroll {
    /// Jump directly to this offset, clamped against the current maximum.
    To(f32),
    /// Smoothly glide to this offset, clamped against the current maximum.
    SmoothTo(f32),
    /// Scroll directly to the current maximum.
    Bottom,
}

/// Stateful scroll model owned by an [`Entity<ScrollViewModel>`].
///
/// Exposes a fine-grained [`ScrollViewModel::offset_y_signal`] leaf signal for
/// observers that want to react to scroll position without rebuilding parent views.
pub struct ScrollViewModel {
    offset_y: f32,
    target_offset_y: f32,
    smooth_active: bool,
    offset_x: f32,
    target_offset_x: f32,
    smooth_active_x: bool,
    last_tick_at_y: Option<Instant>,
    last_tick_at_x: Option<Instant>,
    last_wheel_at: Option<Instant>,
    wheel_streak: f32,
    last_wheel_dir: f32,
    offset_y_signal: Signal<Pixels>,
    offset_x_signal: Signal<Pixels>,
    viewport_rect: Rect,
    content_height: f32,
    max_scroll_y: f32,
    content_width: f32,
    max_scroll_x: f32,
    pending_scroll_x: Option<f32>,
    pending_scroll: Option<PendingScroll>,
    dragging_thumb: bool,
    dragging_h_thumb: bool,
    last_emitted_offset: Point,
}

impl EventEmitter<ScrollChange> for ScrollViewModel {}

pub(super) fn snapped_offset(offset: f32, scale: f32) -> f32 {
    let scale = scale.max(1.);
    let physical = offset * scale;
    if physical.is_finite() {
        physical.round() / scale
    } else {
        0.
    }
}

impl ScrollViewModel {
    // Pending jumps may have been issued with stale (or no) layout metrics.
    pub(super) fn virtual_offset_y(&self, max_y: f32) -> f32 {
        match self.pending_scroll {
            Some(PendingScroll::To(y)) => y.max(0.).min(max_y),
            Some(PendingScroll::Bottom) => max_y,
            _ => self.offset_y.min(max_y),
        }
    }

    /// Creates a new scroll model initialized at `offset_x = 0.0, offset_y = 0.0`.
    pub fn new(cx: &mut EntityContext<'_, Self>) -> Self {
        Self {
            offset_y: 0.0,
            target_offset_y: 0.0,
            smooth_active: false,
            offset_x: 0.0,
            target_offset_x: 0.0,
            smooth_active_x: false,
            last_tick_at_y: None,
            last_tick_at_x: None,
            last_wheel_at: None,
            wheel_streak: 0.0,
            last_wheel_dir: 0.0,
            offset_y_signal: cx.signal(Pixels::ZERO),
            offset_x_signal: cx.signal(Pixels::ZERO),
            viewport_rect: Rect::ZERO,
            content_height: 0.0,
            max_scroll_y: 0.0,
            content_width: 0.0,
            max_scroll_x: 0.0,
            pending_scroll_x: None,
            pending_scroll: None,
            dragging_thumb: false,
            dragging_h_thumb: false,
            last_emitted_offset: Point::ZERO,
        }
    }

    /// Returns a fine-grained reactive signal tracking vertical scroll offset.
    pub fn offset_y_signal(&self) -> ReadSignal<Pixels> {
        self.offset_y_signal.read_only()
    }

    /// Returns a fine-grained reactive signal tracking horizontal scroll offset.
    pub fn offset_x_signal(&self) -> ReadSignal<Pixels> {
        self.offset_x_signal.read_only()
    }

    /// Returns the current vertical scroll offset in logical pixels.
    pub const fn offset_y(&self) -> f32 {
        self.offset_y
    }

    /// Returns the current horizontal scroll offset in logical pixels.
    pub const fn offset_x(&self) -> f32 {
        self.offset_x
    }

    /// Returns the current smooth scroll destination offset in logical pixels.
    pub const fn target_offset_y(&self) -> f32 {
        self.target_offset_y
    }

    /// Returns whether a smooth scroll glide animation is currently active.
    pub const fn is_animating(&self) -> bool {
        self.smooth_active || self.smooth_active_x
    }

    /// Returns the maximum vertical scroll offset from the last layout pass.
    pub const fn max_scroll_y(&self) -> f32 {
        self.max_scroll_y
    }

    /// Returns the maximum horizontal scroll offset from the last layout pass.
    pub const fn max_scroll_x(&self) -> f32 {
        self.max_scroll_x
    }

    /// Returns the viewport height from the last layout pass.
    pub const fn viewport_height(&self) -> f32 {
        self.viewport_rect.height
    }

    /// Returns the total content height from the last layout pass.
    pub const fn content_height(&self) -> f32 {
        self.content_height
    }

    /// Returns the total content width from the last layout pass.
    pub const fn content_width(&self) -> f32 {
        self.content_width
    }

    /// Scrolls directly to `y` (clamped to `0.0..=max_scroll_y`), cancelling any smooth glide.
    ///
    /// The value is clamped against the metrics of the last layout pass and the
    /// request is recorded, so the next `prepaint` resolves it against the
    /// content height it has just measured. Calling this before the first frame
    /// is therefore not a no-op.
    pub fn scroll_to(&mut self, y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        let moved = self.scroll_to_quiet(y, cx);
        self.emit_scroll_change_if_needed(cx);
        moved
    }

    fn scroll_to_quiet(&mut self, y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        let target = if y.is_finite() { y } else { 0.0 };
        self.pending_scroll = Some(PendingScroll::To(target));
        let clamped = target.clamp(0.0, self.max_scroll_y);
        self.target_offset_y = clamped;
        self.smooth_active = false;
        self.last_tick_at_y = None;
        self.apply_offset_y(clamped, cx)
    }

    /// Scrolls directly to `y` inside a reactive [`Transaction`](crate::runtime::Transaction).
    pub fn scroll_to_in(&mut self, y: f32, tx: &mut crate::runtime::Transaction<'_, Self>) -> bool {
        let target = if y.is_finite() { y } else { 0.0 };
        self.pending_scroll = Some(PendingScroll::To(target));
        let clamped = target.clamp(0.0, self.max_scroll_y);
        self.target_offset_y = clamped;
        self.smooth_active = false;
        self.last_tick_at_y = None;
        if (f64::from(clamped) - f64::from(self.offset_y)).abs() < 0.01 {
            return false;
        }
        self.offset_y = clamped;
        let _ = tx.set(&self.offset_y_signal, px(clamped));
        let current = Point::new(self.offset_x, self.offset_y);
        let dx = (f64::from(current.x) - f64::from(self.last_emitted_offset.x)).abs();
        let dy = (f64::from(current.y) - f64::from(self.last_emitted_offset.y)).abs();
        if dx >= 0.01 || dy >= 0.01 {
            let previous = self.last_emitted_offset;
            self.last_emitted_offset = current;
            tx.emit(ScrollChange::new(current, previous));
        }
        tx.notify();
        true
    }

    /// Scrolls vertically by `delta_y` logical pixels immediately (1:1 for touchpads / direct drags).
    pub fn scroll_by(&mut self, delta_y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        self.scroll_to(self.offset_y + delta_y, cx)
    }

    /// Smoothly glides to `y` (clamped to `0.0..=max_scroll_y`) using exponential easing.
    ///
    /// Snaps immediately when [`AppContext::motion_preference`] is [`MotionPreference::Reduced`].
    pub fn smooth_scroll_to(&mut self, y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if cx.motion_preference() == MotionPreference::Reduced {
            return self.scroll_to(y, cx);
        }
        let raw = if y.is_finite() { y } else { 0.0 };
        self.pending_scroll = Some(PendingScroll::SmoothTo(raw));
        let clamped = raw.clamp(0.0, self.max_scroll_y);
        self.target_offset_y = clamped;
        let diff = f64::from(clamped) - f64::from(self.offset_y);
        if diff.abs() <= f64::from(SMOOTH_SNAP_EPSILON) {
            self.smooth_active = false;
            self.last_tick_at_y = None;
            let moved = self.apply_offset_y(clamped, cx);
            self.emit_scroll_change_if_needed(cx);
            return moved;
        }
        // Take an immediate responsive first step so the first frame moves with zero dead latency.
        let first_step = (f64::from(self.offset_y) + diff * 0.28)
            .clamp(0.0, f64::from(self.max_scroll_y)) as f32;
        if first_step == self.offset_y
            || (f64::from(clamped) - f64::from(first_step)).abs() <= f64::from(SMOOTH_SNAP_EPSILON)
        {
            self.smooth_active = false;
            self.last_tick_at_y = None;
            let moved = self.apply_offset_y(clamped, cx);
            self.emit_scroll_change_if_needed(cx);
            return moved;
        }
        self.smooth_active = true;
        self.last_tick_at_y = Some(cx.app().now());
        self.apply_offset_y(first_step, cx);
        self.emit_scroll_change_if_needed(cx);
        cx.app().request_redraw();
        true
    }

    /// Smoothly adds `delta_y` (discrete mouse wheel notch) to the scroll target with
    /// gentle rapid-flick velocity scaling and immediate first-frame response.
    ///
    /// Snaps immediately when [`AppContext::motion_preference`] is [`MotionPreference::Reduced`].
    pub fn smooth_scroll_by(&mut self, delta_y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        let moved = self.smooth_scroll_by_quiet(delta_y, cx);
        self.emit_scroll_change_if_needed(cx);
        moved
    }

    fn smooth_scroll_by_quiet(&mut self, delta_y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if !delta_y.is_finite() || delta_y.abs() < 0.001 {
            return false;
        }
        if cx.motion_preference() == MotionPreference::Reduced {
            self.wheel_streak = 0.0;
            return self.scroll_to_quiet(self.offset_y + delta_y, cx);
        }
        let now = cx.app().now();
        let dir = delta_y.signum();
        let rapid = self
            .last_wheel_at
            .is_some_and(|prev| now.duration_since(prev).as_millis() <= 160);
        if rapid && (self.last_wheel_dir - dir).abs() < 0.1 {
            self.wheel_streak = (self.wheel_streak + 0.22).min(0.85);
        } else {
            self.wheel_streak = 0.0;
        }
        self.last_wheel_at = Some(now);
        self.last_wheel_dir = dir;

        let base = if self.smooth_active {
            // Reversing wheel direction pivots immediately from the current visible position
            // so changing scroll direction feels instant and crisp.
            let remaining = f64::from(self.target_offset_y) - f64::from(self.offset_y);
            if remaining.signum() != f64::from(dir) && remaining.abs() > 1.0 {
                self.offset_y
            } else {
                self.target_offset_y
            }
        } else {
            self.offset_y
        };
        let boosted = f64::from(delta_y) * (1.0 + f64::from(self.wheel_streak));
        let next_target =
            (f64::from(base) + boosted).clamp(0.0, f64::from(self.max_scroll_y)) as f32;
        self.pending_scroll = None;
        self.target_offset_y = next_target;

        let diff = f64::from(next_target) - f64::from(self.offset_y);
        if diff.abs() <= f64::from(SMOOTH_SNAP_EPSILON) {
            self.smooth_active = false;
            self.last_tick_at_y = None;
            return self.apply_offset_y(next_target, cx);
        }
        let first_step = (f64::from(self.offset_y) + diff * 0.30)
            .clamp(0.0, f64::from(self.max_scroll_y)) as f32;
        if first_step == self.offset_y
            || (f64::from(next_target) - f64::from(first_step)).abs()
                <= f64::from(SMOOTH_SNAP_EPSILON)
        {
            self.smooth_active = false;
            self.last_tick_at_y = None;
            return self.apply_offset_y(next_target, cx);
        }
        self.smooth_active = true;
        self.last_tick_at_y = Some(now);
        self.apply_offset_y(first_step, cx);
        cx.app().request_redraw();
        true
    }

    /// Scrolls to the top (`0.0`).
    pub fn scroll_to_top(&mut self, cx: &mut EntityContext<'_, Self>) {
        self.scroll_to(0.0, cx);
    }

    /// Scrolls to the bottom (`max_scroll_y`).
    ///
    /// Resolved in the next `prepaint`: content appended in the same update is
    /// only measured during that frame, so clamping here would land on the
    /// previous maximum and never re-issue the request.
    pub fn scroll_to_bottom(&mut self, cx: &mut EntityContext<'_, Self>) {
        self.pending_scroll = Some(PendingScroll::Bottom);
        self.target_offset_y = self.max_scroll_y;
        self.smooth_active = false;
        self.last_tick_at_y = None;
        self.apply_offset_y(self.max_scroll_y, cx);
        self.emit_scroll_change_if_needed(cx);
    }

    /// Scrolls horizontally to `x` (clamped to `0.0..=max_scroll_x`), cancelling any horizontal glide.
    pub fn scroll_to_x(&mut self, x: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        let moved = self.scroll_to_x_quiet(x, cx);
        self.emit_scroll_change_if_needed(cx);
        moved
    }

    fn scroll_to_x_quiet(&mut self, x: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        let target = if x.is_finite() { x } else { 0.0 };
        self.pending_scroll_x = Some(target);
        let clamped = target.clamp(0.0, self.max_scroll_x);
        self.target_offset_x = clamped;
        self.smooth_active_x = false;
        self.last_tick_at_x = None;
        self.apply_offset_x(clamped, cx)
    }

    /// Scrolls horizontally to `x` inside a reactive [`Transaction`](crate::runtime::Transaction).
    pub fn scroll_to_x_in(
        &mut self,
        x: f32,
        tx: &mut crate::runtime::Transaction<'_, Self>,
    ) -> bool {
        self.scroll_to_x(x, &mut tx.entity_context())
    }

    /// Scrolls horizontally by `delta_x` logical pixels immediately.
    pub fn scroll_by_x(&mut self, delta_x: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        self.scroll_to_x(self.offset_x + delta_x, cx)
    }

    /// Smoothly adds `delta_x` logical pixels to the horizontal scroll target.
    ///
    /// Snaps immediately when [`AppContext::motion_preference`] is [`MotionPreference::Reduced`].
    pub fn smooth_scroll_by_x(&mut self, delta_x: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        let moved = self.smooth_scroll_by_x_quiet(delta_x, cx);
        self.emit_scroll_change_if_needed(cx);
        moved
    }

    fn smooth_scroll_by_x_quiet(&mut self, delta_x: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if !delta_x.is_finite() || delta_x.abs() < 0.001 || self.max_scroll_x <= 0.5 {
            return false;
        }
        if cx.motion_preference() == MotionPreference::Reduced {
            return self.scroll_to_x_quiet(self.offset_x + delta_x, cx);
        }
        let now = cx.app().now();
        let dir = delta_x.signum();
        let base = if self.smooth_active_x {
            let remaining = f64::from(self.target_offset_x) - f64::from(self.offset_x);
            if remaining.signum() != f64::from(dir) && remaining.abs() > 1.0 {
                self.offset_x
            } else {
                self.target_offset_x
            }
        } else {
            self.offset_x
        };
        let next_target =
            (f64::from(base) + f64::from(delta_x)).clamp(0.0, f64::from(self.max_scroll_x)) as f32;
        self.pending_scroll_x = None;
        self.target_offset_x = next_target;
        let diff = f64::from(next_target) - f64::from(self.offset_x);
        if diff.abs() <= f64::from(SMOOTH_SNAP_EPSILON) {
            self.smooth_active_x = false;
            self.last_tick_at_x = None;
            return self.apply_offset_x(next_target, cx);
        }
        let first_step = (f64::from(self.offset_x) + diff * 0.30)
            .clamp(0.0, f64::from(self.max_scroll_x)) as f32;
        if first_step == self.offset_x
            || (f64::from(next_target) - f64::from(first_step)).abs()
                <= f64::from(SMOOTH_SNAP_EPSILON)
        {
            self.smooth_active_x = false;
            self.last_tick_at_x = None;
            return self.apply_offset_x(next_target, cx);
        }
        self.smooth_active_x = true;
        self.last_tick_at_x = Some(now);
        self.apply_offset_x(first_step, cx);
        cx.app().request_redraw();
        true
    }

    fn emit_scroll_change_if_needed(&mut self, cx: &mut EntityContext<'_, Self>) {
        let current = Point::new(self.offset_x, self.offset_y);
        let dx = (f64::from(current.x) - f64::from(self.last_emitted_offset.x)).abs();
        let dy = (f64::from(current.y) - f64::from(self.last_emitted_offset.y)).abs();
        if dx >= 0.01 || dy >= 0.01 {
            let previous = self.last_emitted_offset;
            self.last_emitted_offset = current;
            cx.emit(ScrollChange::new(current, previous));
        }
    }

    /// Writes `y` through the scroll signal when it actually moves.
    fn apply_offset_y(&mut self, y: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if (f64::from(y) - f64::from(self.offset_y)).abs() < 0.01 {
            return false;
        }
        self.offset_y = y;
        self.offset_y_signal.set(px(y), cx.app());
        cx.notify();
        true
    }

    /// Writes `x` through the horizontal scroll signal when it actually moves.
    fn apply_offset_x(&mut self, x: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if (f64::from(x) - f64::from(self.offset_x)).abs() < 0.01 {
            return false;
        }
        self.offset_x = x;
        self.offset_x_signal.set(px(x), cx.app());
        cx.notify();
        true
    }

    pub(super) fn sync_layout(
        &mut self,
        node: &LayoutNode,
        padding: Edges,
        horizontal: bool,
        cx: &mut EntityContext<'_, Self>,
    ) {
        let bounds = node.rect;
        let (content_width, content_height) =
            node.children
                .first()
                .map_or((bounds.width, bounds.height), |inner| {
                    let mut max_w = inner.rect.width;
                    let mut max_h = inner.rect.height;
                    for child in &inner.children {
                        max_w = max_w.max(child.rect.right() - inner.rect.x + padding.right);
                        max_h = max_h.max(child.rect.bottom() - inner.rect.y + padding.bottom);
                    }
                    (max_w, max_h)
                });

        self.sync_metrics(
            bounds,
            if horizontal {
                content_width
            } else {
                bounds.width
            },
            content_height,
            cx,
        );
    }

    fn sync_metrics(
        &mut self,
        viewport: Rect,
        content_width: f32,
        content_height: f32,
        cx: &mut EntityContext<'_, Self>,
    ) {
        self.viewport_rect = viewport;
        self.content_width = content_width.max(0.0);
        self.max_scroll_x = (self.content_width - viewport.width).max(0.0);
        self.content_height = content_height.max(0.0);
        self.max_scroll_y = (self.content_height - viewport.height).max(0.0);

        self.target_offset_x = self.target_offset_x.clamp(0.0, self.max_scroll_x);
        let clamped_x = if let Some(x) = self.pending_scroll_x.take() {
            self.target_offset_x = x.clamp(0., self.max_scroll_x);
            self.target_offset_x
        } else {
            self.offset_x.clamp(0.0, self.max_scroll_x)
        };
        if (clamped_x - self.offset_x).abs() > 0.01 {
            self.offset_x = clamped_x;
            self.offset_x_signal.set(px(clamped_x), cx.app());
            cx.notify();
        }
        // Resolve any programmatic scroll against freshly measured content height.
        match self.pending_scroll.take() {
            Some(PendingScroll::To(y)) => {
                let clamped = y.clamp(0.0, self.max_scroll_y);
                self.target_offset_y = clamped;
                self.smooth_active = false;
                self.last_tick_at_y = None;
                if (f64::from(clamped) - f64::from(self.offset_y)).abs() > 0.01 {
                    self.offset_y = clamped;
                    self.offset_y_signal.set(px(clamped), cx.app());
                    cx.notify();
                }
            }
            Some(PendingScroll::SmoothTo(y)) => {
                let clamped = y.clamp(0.0, self.max_scroll_y);
                self.target_offset_y = clamped;
                if cx.motion_preference() != MotionPreference::Reduced
                    && (f64::from(clamped) - f64::from(self.offset_y)).abs()
                        > f64::from(SMOOTH_SNAP_EPSILON)
                {
                    self.smooth_active = true;
                    if self.last_tick_at_y.is_none() {
                        self.last_tick_at_y = Some(cx.app().now());
                    }
                } else {
                    self.smooth_active = false;
                    self.last_tick_at_y = None;
                    if (f64::from(clamped) - f64::from(self.offset_y)).abs() > 0.01 {
                        self.offset_y = clamped;
                        self.offset_y_signal.set(px(clamped), cx.app());
                        cx.notify();
                    }
                }
            }
            Some(PendingScroll::Bottom) => {
                let clamped = self.max_scroll_y;
                self.target_offset_y = clamped;
                self.smooth_active = false;
                self.last_tick_at_y = None;
                if (f64::from(clamped) - f64::from(self.offset_y)).abs() > 0.01 {
                    self.offset_y = clamped;
                    self.offset_y_signal.set(px(clamped), cx.app());
                    cx.notify();
                }
            }
            None => {
                self.target_offset_y = self.target_offset_y.clamp(0.0, self.max_scroll_y);
                let clamped = self.offset_y.clamp(0.0, self.max_scroll_y);
                if (f64::from(clamped) - f64::from(self.offset_y)).abs() > 0.01 {
                    self.offset_y = clamped;
                    self.offset_y_signal.set(px(clamped), cx.app());
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn advance_scroll(&mut self, cx: &mut EntityContext<'_, Self>) {
        // Advance active smooth wheel/track glide frame-rate-independently.
        if !self.smooth_active && !self.smooth_active_x {
            return;
        }
        if cx.motion_preference() == MotionPreference::Reduced {
            if self.smooth_active {
                self.smooth_active = false;
                self.last_tick_at_y = None;
                let target = self.target_offset_y;
                if (f64::from(target) - f64::from(self.offset_y)).abs() > 0.01 {
                    self.offset_y = target;
                    self.offset_y_signal.set(px(target), cx.app());
                }
            }
            if self.smooth_active_x {
                self.smooth_active_x = false;
                self.last_tick_at_x = None;
                let target = self.target_offset_x;
                if (f64::from(target) - f64::from(self.offset_x)).abs() > 0.01 {
                    self.offset_x = target;
                    self.offset_x_signal.set(px(target), cx.app());
                }
            }
            return;
        }
        let now = cx.app().now();
        let mut keep_animating = false;

        if self.smooth_active {
            let dt = self
                .last_tick_at_y
                .map(|prev| now.duration_since(prev).as_secs_f64())
                .unwrap_or(1.0 / 60.0)
                .min(0.05);
            self.last_tick_at_y = Some(now);
            let alpha = 1.0 - (-f64::from(SMOOTH_DECAY_RATE) * dt).exp();
            let current = self.offset_y;
            let target = self.target_offset_y;
            let diff = f64::from(target) - f64::from(current);
            if diff.abs() <= f64::from(SMOOTH_SNAP_EPSILON) {
                self.smooth_active = false;
                self.last_tick_at_y = None;
                if diff.abs() > 0.01 {
                    self.offset_y = target;
                    self.offset_y_signal.set(px(target), cx.app());
                }
            } else if dt <= 0.0 {
                keep_animating = true;
            } else {
                let next_y = (f64::from(current) + diff * alpha)
                    .clamp(0.0, f64::from(self.max_scroll_y)) as f32;
                if next_y == current
                    || (f64::from(target) - f64::from(next_y)).abs()
                        <= f64::from(SMOOTH_SNAP_EPSILON)
                {
                    self.smooth_active = false;
                    self.last_tick_at_y = None;
                    self.offset_y = target;
                    self.offset_y_signal.set(px(target), cx.app());
                } else {
                    self.offset_y = next_y;
                    self.offset_y_signal.set(px(next_y), cx.app());
                    keep_animating = true;
                }
            }
        }

        if self.smooth_active_x {
            let dt = self
                .last_tick_at_x
                .map(|prev| now.duration_since(prev).as_secs_f64())
                .unwrap_or(1.0 / 60.0)
                .min(0.05);
            self.last_tick_at_x = Some(now);
            let alpha = 1.0 - (-f64::from(SMOOTH_DECAY_RATE) * dt).exp();
            let current = self.offset_x;
            let target = self.target_offset_x;
            let diff = f64::from(target) - f64::from(current);
            if diff.abs() <= f64::from(SMOOTH_SNAP_EPSILON) {
                self.smooth_active_x = false;
                self.last_tick_at_x = None;
                if diff.abs() > 0.01 {
                    self.offset_x = target;
                    self.offset_x_signal.set(px(target), cx.app());
                }
            } else if dt <= 0.0 {
                keep_animating = true;
            } else {
                let next_x = (f64::from(current) + diff * alpha)
                    .clamp(0.0, f64::from(self.max_scroll_x)) as f32;
                if next_x == current
                    || (f64::from(target) - f64::from(next_x)).abs()
                        <= f64::from(SMOOTH_SNAP_EPSILON)
                {
                    self.smooth_active_x = false;
                    self.last_tick_at_x = None;
                    self.offset_x = target;
                    self.offset_x_signal.set(px(target), cx.app());
                } else {
                    self.offset_x = next_x;
                    self.offset_x_signal.set(px(next_x), cx.app());
                    keep_animating = true;
                }
            }
        }

        if keep_animating {
            cx.app().request_redraw();
        }
    }

    fn scrollbar_geometry(&self) -> Option<ScrollbarGeometry> {
        if self.max_scroll_y <= 0.5
            || self.viewport_rect.height <= 8.0
            || self.content_height <= 0.0
        {
            return None;
        }
        let vp = self.viewport_rect;
        let corner_pad = if self.max_scroll_x > 0.5 {
            SCROLLBAR_ACTIVE_WIDTH + SCROLLBAR_INSET
        } else {
            0.0
        };
        let track_h = (vp.height - SCROLLBAR_INSET * 2.0 - corner_pad).max(1.0);
        let track_visual = Rect::new(
            (vp.right() - SCROLLBAR_VISUAL_WIDTH - SCROLLBAR_INSET).max(vp.x),
            vp.y + SCROLLBAR_INSET,
            SCROLLBAR_VISUAL_WIDTH,
            track_h,
        );
        let track_hit = Rect::new(
            (vp.right() - SCROLLBAR_HIT_WIDTH).max(vp.x),
            vp.y,
            SCROLLBAR_HIT_WIDTH.min(vp.width),
            (vp.height - corner_pad).max(1.0),
        );
        let thumb_visual = bar_metrics(
            ScrollAxis::Vertical,
            track_visual,
            self.content_height,
            vp.height,
            self.max_scroll_y,
            self.offset_y,
            MIN_THUMB_HEIGHT,
        )
        .thumb;
        let travel = (track_h - thumb_visual.height).max(0.);
        Some(ScrollbarGeometry {
            track_visual,
            track_hit,
            thumb_visual,
            travel,
        })
    }

    fn h_scrollbar_geometry(&self) -> Option<ScrollbarGeometry> {
        if self.max_scroll_x <= 0.5 || self.viewport_rect.width <= 8.0 || self.content_width <= 0.0
        {
            return None;
        }
        let vp = self.viewport_rect;
        let corner_pad = if self.max_scroll_y > 0.5 {
            SCROLLBAR_ACTIVE_WIDTH + SCROLLBAR_INSET
        } else {
            0.0
        };
        let track_w = (vp.width - SCROLLBAR_INSET * 2.0 - corner_pad).max(1.0);
        let track_visual = Rect::new(
            vp.x + SCROLLBAR_INSET,
            (vp.bottom() - SCROLLBAR_VISUAL_WIDTH - SCROLLBAR_INSET).max(vp.y),
            track_w,
            SCROLLBAR_VISUAL_WIDTH,
        );
        let track_hit = Rect::new(
            vp.x,
            (vp.bottom() - SCROLLBAR_HIT_WIDTH).max(vp.y),
            (vp.width - corner_pad).max(1.0),
            SCROLLBAR_HIT_WIDTH.min(vp.height),
        );
        let thumb_visual = bar_metrics(
            ScrollAxis::Horizontal,
            track_visual,
            self.content_width,
            vp.width,
            self.max_scroll_x,
            self.offset_x,
            MIN_THUMB_HEIGHT,
        )
        .thumb;
        let travel = (track_w - thumb_visual.width).max(0.);
        Some(ScrollbarGeometry {
            track_visual,
            track_hit,
            thumb_visual,
            travel,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct ScrollbarGeometry {
    track_visual: Rect,
    track_hit: Rect,
    thumb_visual: Rect,
    travel: f32,
}

/// Creates a Flexbox-native interactive two-axis [`ScrollView`] bound to `model`.
pub fn scroll_view(model: &Entity<ScrollViewModel>) -> ScrollView {
    ScrollView::new(model.clone())
}

/// Interactive vertical scroll container element (`UiElement`).
#[must_use]
pub struct ScrollView {
    key: Option<crate::runtime::InteractKey>,
    model: Entity<ScrollViewModel>,
    width: Option<Pixels>,
    height: Option<Pixels>,
    width_length: Option<Length>,
    height_length: Option<Length>,
    min_width: Option<Pixels>,
    min_height: Option<Pixels>,
    max_height: Option<Pixels>,
    flex_grow: f32,
    flex_shrink: f32,
    gap: f32,
    padding: Edges,
    bg: Option<Color>,
    bg_gradient: Option<Gradient>,
    shadows: Vec<BoxShadow>,
    border_widths: Option<Edges>,
    border_color: Color,
    radii: Corners,
    line_step: f32,
    allow_horizontal: bool,
    parent_sync: bool,
    page_track: bool,
    on_scroll_change: Option<UiAction<ScrollChange>>,
    children: Vec<AnyElement>,
}

impl ScrollView {
    // A sticky sibling must see the same measured and advanced offsets as this view.
    pub(super) fn parent_synced(mut self) -> Self {
        self.parent_sync = true;
        self
    }

    /// Set a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates a new vertical scroll view bound to `model`.
    pub fn new(model: Entity<ScrollViewModel>) -> Self {
        Self {
            key: None,
            model,
            width: None,
            height: None,
            width_length: None,
            height_length: None,
            min_width: None,
            min_height: Some(Pixels::ZERO),
            max_height: None,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            gap: 0.0,
            padding: Edges::ZERO,
            bg: None,
            bg_gradient: None,
            shadows: Vec::new(),
            border_widths: None,
            border_color: Color::TRANSPARENT,
            radii: Corners::ZERO,
            line_step: DEFAULT_LINE_STEP,
            allow_horizontal: false,
            parent_sync: false,
            page_track: false,
            on_scroll_change: None,
            children: Vec::new(),
        }
    }

    /// Enables horizontal overflow, Shift+wheel scrolling, and interactive
    /// bottom horizontal scrollbar thumb dragging alongside vertical scrolling.
    pub fn allow_horizontal(mut self, allow: bool) -> Self {
        self.allow_horizontal = allow;
        self
    }

    /// Page toward a track click on either axis without capturing the pointer.
    /// Each page preserves 10% overlap, including accessibility page actions.
    /// By default the thumb jumps to the pointer and can immediately be dragged.
    pub fn page_track(mut self, enabled: bool) -> Self {
        self.page_track = enabled;
        self
    }

    /// Sets `flex_grow = 1.0`.
    pub fn flex_1(mut self) -> Self {
        self.flex_grow = 1.0;
        self
    }

    /// Sets fixed logical width.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.width_length = None;
        self
    }

    /// Sets fixed logical height.
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.height = Some(height.into());
        self.height_length = None;
        self
    }

    /// Sets width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_length = Some(Length::Percent(1.0));
        self
    }

    /// Sets height to 100% of parent.
    pub fn h_full(mut self) -> Self {
        self.height = None;
        self.height_length = Some(Length::Percent(1.0));
        self
    }

    /// Sets minimum logical width.
    pub fn min_w(mut self, width: impl Into<Pixels>) -> Self {
        self.min_width = Some(width.into());
        self
    }

    /// Sets minimum logical height.
    pub fn min_h(mut self, height: impl Into<Pixels>) -> Self {
        self.min_height = Some(height.into());
        self
    }

    /// Sets maximum logical height.
    pub fn max_h(mut self, height: impl Into<Pixels>) -> Self {
        self.max_height = Some(height.into());
        self
    }

    /// Sets spacing between inner children in logical pixels.
    pub fn gap(mut self, gap: impl Into<Pixels>) -> Self {
        self.gap = gap.into().get().max(0.0);
        self
    }

    /// Sets uniform inner content padding in logical pixels.
    pub fn p(mut self, padding: impl Into<Pixels>) -> Self {
        self.padding = Edges::all(padding.into().get().max(0.0));
        self
    }

    /// Sets horizontal inner content padding in logical pixels.
    pub fn px(mut self, padding: impl Into<Pixels>) -> Self {
        let v = padding.into().get().max(0.0);
        self.padding.left = v;
        self.padding.right = v;
        self
    }

    /// Sets vertical inner content padding in logical pixels.
    pub fn py(mut self, padding: impl Into<Pixels>) -> Self {
        let v = padding.into().get().max(0.0);
        self.padding.top = v;
        self.padding.bottom = v;
        self
    }

    /// Sets explicit per-side inner content padding.
    pub fn padding(mut self, edges: Edges) -> Self {
        self.padding = edges;
        self
    }

    /// Sets background color for the scroll viewport.
    pub fn bg(mut self, color: Color) -> Self {
        self.bg = Some(color);
        self.bg_gradient = None;
        self
    }

    /// Sets a background gradient for the scroll viewport.
    pub fn bg_gradient(mut self, gradient: impl Into<Gradient>) -> Self {
        self.bg_gradient = Some(gradient.into());
        self.bg = None;
        self
    }

    /// Sets a single drop shadow on the scroll viewport, replacing any existing shadows.
    pub fn shadow(mut self, shadow: BoxShadow) -> Self {
        self.shadows.clear();
        self.shadows.push(shadow);
        self
    }

    /// Sets a stack of drop shadows on the scroll viewport (first item painted topmost, matching CSS).
    pub fn shadows(mut self, shadows: impl IntoIterator<Item = BoxShadow>) -> Self {
        self.shadows = shadows.into_iter().collect();
        self
    }

    /// Sets uniform border width and color.
    pub fn border(mut self, width: impl Into<Pixels>, color: Color) -> Self {
        self.border_widths = Some(Edges::all(width.into().get().max(0.0)));
        self.border_color = color;
        self
    }

    /// Sets per-side border widths and color.
    pub fn border_widths(mut self, widths: Edges, color: Color) -> Self {
        self.border_widths = Some(widths);
        self.border_color = color;
        self
    }

    /// Sets uniform corner radius for background, border, and content clip.
    pub fn rounded(mut self, radius: impl Into<Pixels>) -> Self {
        self.radii = Corners::all(radius.into().get().max(0.0));
        self
    }

    /// Sets wheel scroll distance per `ScrollDelta::Lines` notch (defaults to `96.0` px).
    pub fn line_step(mut self, pixels: impl Into<Pixels>) -> Self {
        self.line_step = pixels.into().get().max(4.0);
        self
    }

    /// Binds a view-scoped [`UiAction`] invoked whenever the clamped scroll offset changes.
    pub fn on_scroll_change(mut self, action: UiAction<ScrollChange>) -> Self {
        self.on_scroll_change = Some(action);
        self
    }

    /// Appends one child element inside the scrollable content area.
    pub fn child(mut self, child: impl IntoUiElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    /// Appends an iterator of child elements inside the scrollable content area.
    pub fn children<I, E>(mut self, children: I) -> Self
    where
        I: IntoIterator<Item = E>,
        E: IntoUiElement,
    {
        self.children
            .extend(children.into_iter().map(IntoUiElement::into_any_element));
        self
    }
}

/// Layout state carried by [`ScrollView`].
pub struct ScrollViewLayoutState {
    child_order: Vec<usize>,
}

/// Prepaint state carried by [`ScrollView`].
pub struct ScrollViewPrepaintState {
    shifted_inner: Option<LayoutNode>,
    scrollbar: Option<ScrollbarGeometry>,
    scrollbar_hit_index: Option<usize>,
    dragging_thumb: bool,
    h_scrollbar: Option<ScrollbarGeometry>,
    h_scrollbar_hit_index: Option<usize>,
    dragging_h_thumb: bool,
}

impl UiElement for ScrollView {
    type RequestLayoutState = ScrollViewLayoutState;
    type PrepaintState = ScrollViewPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut outer = Element::column();
        if let Some(w) = self.width {
            outer = outer.width(w.get());
        } else if let Some(len) = self.width_length {
            outer.style.width = len;
        }
        if let Some(h) = self.height {
            outer = outer.height(h.get());
        } else if let Some(len) = self.height_length {
            outer.style.height = len;
        } else if self.flex_grow > 0.0 {
            // Match CSS `flex: 1 1 0%` so a growing ScrollView never exports its
            // unconstrained scrollable content height as a huge `flex-basis`
            // that crushes sibling headers, footers, or status bars.
            outer.style.height = Length::Px(0.0);
        }
        if let Some(min_w) = self.min_width {
            outer = outer.min_width(min_w.get());
        }
        if let Some(min_h) = self.min_height {
            outer = outer.min_height(min_h.get());
        }
        if let Some(max_h) = self.max_height {
            outer = outer.max_height(max_h.get());
        }
        outer.style.flex_grow = self.flex_grow;
        outer.style.flex_shrink = self.flex_shrink;

        // Inner content column has `flex_shrink = 0.0` and `height = Auto` so
        // Taffy computes its full unconstrained content height without squishing
        // children into the viewport.
        let mut inner = Element::column();
        if self.allow_horizontal {
            inner.style.width = Length::Auto;
            inner.style.min_width = Length::Percent(1.0);
        } else {
            inner.style.width = Length::Percent(1.0);
        }
        inner.style.flex_shrink = 0.0;
        inner.style.gap = self.gap;
        inner.style.padding = self.padding;

        let mut z_indices = Vec::with_capacity(self.children.len());
        for child in &mut self.children {
            let child_el = child.request_layout(window, cx);
            z_indices.push(child_el.style.z_index);
            inner.children.push(child_el);
        }
        let mut child_order: Vec<usize> = (0..self.children.len()).collect();
        child_order.sort_by_key(|&i| z_indices[i]);

        outer.children.push(inner);
        (outer, ScrollViewLayoutState { child_order })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        if let Some(ref action) = self.on_scroll_change {
            window.bind_model_event(&self.model, self.key.clone(), action.clone(), cx);
        }
        let mut offset_x = 0.0;
        let mut offset_y = 0.0;
        let mut scrollbar = None;
        let mut h_scrollbar = None;
        let mut dragging_thumb = false;
        let mut dragging_h_thumb = false;
        self.model.update(cx, |m, cx| {
            if !self.parent_sync {
                m.sync_layout(node, self.padding, self.allow_horizontal, cx);
                m.advance_scroll(cx);
            }
            m.emit_scroll_change_if_needed(cx);
            offset_x = m.offset_x;
            offset_y = m.offset_y;
            scrollbar = m.scrollbar_geometry();
            h_scrollbar = m.h_scrollbar_geometry();
            dragging_thumb = m.dragging_thumb;
            dragging_h_thumb = m.dragging_h_thumb;
        });

        let parent = window.hit_parent();
        let active_clip = window.current_clip();
        let scroll_model = self.model.clone();
        let line_step = self.line_step;
        let page_track = self.page_track;
        let page = if page_track { 0.9 } else { 1.0 };
        let page_x = bounds.width * page;
        let page_y = bounds.height * page;

        let outer_hit = HitNode {
            meta: {
                let model = self.model.clone();
                let scroll = model
                    .read(cx)
                    .map(|m| {
                        meneau_core::A11yScroll::new(
                            offset_x,
                            0.,
                            m.max_scroll_x(),
                            offset_y,
                            0.,
                            m.max_scroll_y(),
                        )
                    })
                    .unwrap_or_default();
                crate::runtime::element::NodeMeta::model(model.id())
                    .scroll_default()
                    .key(self.key.clone())
                    .semantic(
                        meneau_core::Accessibility::new(meneau_core::AccessibilityRole::ScrollView)
                            .scroll(scroll),
                    )
                    .action(false, move |action, _, cx| {
                        use meneau_core::{
                            A11yActionKind as Kind, ScrollDirection as Dir, ScrollUnit,
                        };
                        let mut handled = false;
                        model.update(cx, |m, cx| {
                            handled = match action {
                                Kind::SetScrollOffset { position }
                                    if position.x.is_finite() && position.y.is_finite() =>
                                {
                                    let x = m.scroll_to_x_quiet(position.x, cx);
                                    let y = m.scroll_to_quiet(position.y, cx);
                                    m.emit_scroll_change_if_needed(cx);
                                    y || x
                                }
                                Kind::Scroll { direction, unit } => {
                                    let page = *unit == ScrollUnit::Page;
                                    let x = if page { page_x } else { line_step };
                                    let y = if page { page_y } else { line_step };
                                    match direction {
                                        Dir::Up => m.scroll_by(-y, cx),
                                        Dir::Down => m.scroll_by(y, cx),
                                        Dir::Left => m.scroll_by_x(-x, cx),
                                        Dir::Right => m.scroll_by_x(x, cx),
                                        _ => false,
                                    }
                                }
                                _ => false,
                            }
                        });
                        handled
                    })
            },
            parent,
            bounds,
            clip: active_clip,
            cursor: None,
            focus_id: None,
            key_context: None,
            on_mouse_down_capture: None,
            on_mouse_down: None,
            on_mouse_move: None,
            on_mouse_up: None,
            on_click: None,
            on_scroll: Some(Box::new(move |ev: &ScrollEvent, control, _window, cx| {
                if control.is_default_prevented() {
                    return;
                }
                // Positive `ScrollDelta` y scrolls up on standard wheel conventions;
                // negate so scrolling down moves `offset_y` downward.
                // Holding Shift converts a vertical wheel turn into horizontal scrolling.
                let (mut dx, mut dy, smooth) = match ev.delta {
                    ScrollDelta::Lines { x, y } => (-x * line_step, -y * line_step, true),
                    ScrollDelta::Pixels { x, y } => (-x, -y, false),
                    _ => (0.0, 0.0, false),
                };
                if ev.modifiers.shift && dx.abs() <= 0.001 && dy.abs() > 0.001 {
                    dx = dy;
                    dy = 0.0;
                }
                let mut moved = false;
                if dx.abs() > 0.001 || dy.abs() > 0.001 {
                    scroll_model.update(cx, |m, cx| {
                        if dx.abs() > 0.001 {
                            let m_x = if smooth {
                                m.smooth_scroll_by_x_quiet(dx, cx)
                            } else {
                                m.scroll_to_x_quiet(m.offset_x + dx, cx)
                            };
                            moved |= m_x;
                        }
                        if dy.abs() > 0.001 {
                            let m_y = if smooth {
                                m.smooth_scroll_by_quiet(dy, cx)
                            } else {
                                m.scroll_to_quiet(m.offset_y + dy, cx)
                            };
                            moved |= m_y;
                        }
                        m.emit_scroll_change_if_needed(cx);
                    });
                }
                if moved {
                    control.stop_propagation();
                }
            })),
            on_key_down_capture: None,
            on_key_down: None,
            on_text_input: None,
            on_ime: None,
            action_handlers: HashMap::new(),
        };
        let outer_hit_idx = window.push_hit_node(outer_hit);
        window.push_clip(bounds);

        // Snap the visual scroll translation to exact physical pixels while keeping
        // the underlying physics accumulator continuous, preventing per-line
        // baseline rounding jitter during smooth scrolling.
        let scale = window.scale_factor().max(1.0);
        let render_offset_x = snapped_offset(offset_x, scale);
        let render_offset_y = snapped_offset(offset_y, scale);
        let shifted_inner = node
            .children
            .first()
            .map(|inner| offset_layout_node(inner, -render_offset_x, -render_offset_y));
        if let Some(ref shifted) = shifted_inner {
            for &i in &layout.child_order {
                if let (Some(child), Some(child_node)) =
                    (self.children.get_mut(i), shifted.children.get(i))
                {
                    child.prepaint(child_node.rect, child_node, window, cx);
                }
            }
        }

        window.pop_clip();

        // Register overlay scrollbar track hit node AFTER scrolled children so
        // it sits above them in hit-test order.
        let scrollbar_hit_index = if let Some(geom) = scrollbar {
            let drag_model = self.model.clone();
            let track_node = HitNode {
                meta: crate::runtime::element::NodeMeta::model(self.model.id()),
                parent: Some(outer_hit_idx),
                bounds: geom.track_hit,
                clip: active_clip.intersect(bounds),
                cursor: Some(CursorIcon::Pointer),
                focus_id: None,
                key_context: None,
                on_mouse_down_capture: None,
                on_mouse_down: Some(Box::new(move |ev: &MouseDownEvent, control, window, cx| {
                    if control.is_default_prevented() || ev.button != PointerButton::Left {
                        return;
                    }
                    let on_thumb = ev.position.y >= geom.thumb_visual.y
                        && ev.position.y <= geom.thumb_visual.bottom();
                    if page_track && !on_thumb {
                        let delta = if ev.position.y < geom.thumb_visual.y {
                            -page_y
                        } else {
                            page_y
                        };
                        drag_model.update(cx, |m, cx| m.scroll_by(delta, cx));
                        control.stop_propagation();
                        control.prevent_default();
                        return;
                    }
                    let grab_offset = if on_thumb {
                        ev.position.y - geom.thumb_visual.y
                    } else {
                        // Jump-scroll so thumb centers on click position.
                        let half = geom.thumb_visual.height * 0.5;
                        let target_top = ev.position.y - half;
                        if geom.travel > 0.0 {
                            let frac =
                                ((target_top - geom.track_visual.y) / geom.travel).clamp(0.0, 1.0);
                            drag_model.update(cx, |m, cx| {
                                let target = frac * m.max_scroll_y;
                                m.scroll_to(target, cx);
                            });
                        }
                        half
                    };

                    drag_model.update(cx, |m, cx| {
                        m.dragging_thumb = true;
                        cx.notify();
                    });

                    let move_model = drag_model.clone();
                    let up_model = drag_model.clone();
                    let track_top = geom.track_visual.y;
                    let travel = geom.travel;
                    window.capture_drag(
                        move |move_ev, _window, cx| {
                            if travel <= 0.0 {
                                return;
                            }
                            let frac = ((move_ev.position.y - grab_offset - track_top) / travel)
                                .clamp(0.0, 1.0);
                            move_model.update(cx, |m, cx| {
                                let target = frac * m.max_scroll_y;
                                m.scroll_to(target, cx);
                            });
                        },
                        move |_reason, cx| {
                            up_model.update(cx, |m, cx| {
                                m.dragging_thumb = false;
                                cx.notify();
                            });
                        },
                    );
                    control.stop_propagation();
                    control.prevent_default();
                })),
                on_mouse_move: None,
                on_mouse_up: None,
                on_click: None,
                on_scroll: None,
                on_key_down_capture: None,
                on_key_down: None,
                on_text_input: None,
                on_ime: None,
                action_handlers: HashMap::new(),
            };
            let idx = window.push_hit_node(track_node);
            window.pop_hit_node();
            Some(idx)
        } else {
            None
        };

        let h_scrollbar_hit_index = if let Some(geom) = h_scrollbar {
            let drag_model = self.model.clone();
            let track_node = HitNode {
                meta: crate::runtime::element::NodeMeta::model(self.model.id()),
                parent: Some(outer_hit_idx),
                bounds: geom.track_hit,
                clip: active_clip.intersect(bounds),
                cursor: Some(CursorIcon::Pointer),
                focus_id: None,
                key_context: None,
                on_mouse_down_capture: None,
                on_mouse_down: Some(Box::new(move |ev: &MouseDownEvent, control, window, cx| {
                    if control.is_default_prevented() || ev.button != PointerButton::Left {
                        return;
                    }
                    let on_thumb = ev.position.x >= geom.thumb_visual.x
                        && ev.position.x <= geom.thumb_visual.right();
                    if page_track && !on_thumb {
                        let delta = if ev.position.x < geom.thumb_visual.x {
                            -page_x
                        } else {
                            page_x
                        };
                        drag_model.update(cx, |m, cx| m.scroll_by_x(delta, cx));
                        control.stop_propagation();
                        control.prevent_default();
                        return;
                    }
                    let grab_offset = if on_thumb {
                        ev.position.x - geom.thumb_visual.x
                    } else {
                        let half = geom.thumb_visual.width * 0.5;
                        let target_left = ev.position.x - half;
                        if geom.travel > 0.0 {
                            let frac =
                                ((target_left - geom.track_visual.x) / geom.travel).clamp(0.0, 1.0);
                            drag_model.update(cx, |m, cx| {
                                let target = frac * m.max_scroll_x;
                                m.scroll_to_x(target, cx);
                            });
                        }
                        half
                    };

                    drag_model.update(cx, |m, cx| {
                        m.dragging_h_thumb = true;
                        cx.notify();
                    });

                    let move_model = drag_model.clone();
                    let up_model = drag_model.clone();
                    let track_left = geom.track_visual.x;
                    let travel = geom.travel;
                    window.capture_drag(
                        move |move_ev, _window, cx| {
                            if travel <= 0.0 {
                                return;
                            }
                            let frac = ((move_ev.position.x - grab_offset - track_left) / travel)
                                .clamp(0.0, 1.0);
                            move_model.update(cx, |m, cx| {
                                let target = frac * m.max_scroll_x;
                                m.scroll_to_x(target, cx);
                            });
                        },
                        move |_reason, cx| {
                            up_model.update(cx, |m, cx| {
                                m.dragging_h_thumb = false;
                                cx.notify();
                            });
                        },
                    );
                    control.stop_propagation();
                    control.prevent_default();
                })),
                on_mouse_move: None,
                on_mouse_up: None,
                on_click: None,
                on_scroll: None,
                on_key_down_capture: None,
                on_key_down: None,
                on_text_input: None,
                on_ime: None,
                action_handlers: HashMap::new(),
            };
            let idx = window.push_hit_node(track_node);
            window.pop_hit_node();
            Some(idx)
        } else {
            None
        };

        window.pop_hit_node();

        ScrollViewPrepaintState {
            shifted_inner,
            scrollbar,
            scrollbar_hit_index,
            dragging_thumb,
            h_scrollbar,
            h_scrollbar_hit_index,
            dragging_h_thumb,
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
        let radii = self.radii.clamped(Size::new(bounds.width, bounds.height));

        let shadow_r = radii.uniform_radius().unwrap_or(0.0);
        for shadow in self.shadows.iter().rev() {
            if shadow.is_visible() {
                scene.push(SceneCommand::ShadowRect {
                    rect: bounds,
                    color: shadow.color,
                    radius: [shadow_r, shadow_r],
                    offset: shadow.offset,
                    blur: shadow.effective_blur(),
                    spread: shadow.effective_spread(),
                });
            }
        }

        if let Some(ref gradient) = self.bg_gradient {
            if let Some(uniform) = radii.uniform_radius() {
                scene.push_gradient(bounds, [uniform, uniform], gradient.clone());
            } else {
                scene.push_rounded_clip(bounds, radii);
                scene.push_gradient(bounds, [0.0, 0.0], gradient.clone());
                scene.pop_clip();
            }
        } else if let Some(bg) = self.bg
            && bg.a > 0
        {
            if let Some(uniform) = radii.uniform_radius() {
                scene.push(SceneCommand::FillRect {
                    rect: bounds,
                    color: bg,
                    radius: [uniform, uniform],
                });
            } else {
                scene.push(SceneCommand::FillCornersRect {
                    rect: bounds,
                    color: bg,
                    radii,
                });
            }
        }

        if let Some(widths) = self.border_widths
            && !widths.is_zero()
            && self.border_color.a > 0
        {
            scene.push(SceneCommand::StrokeEdgesRect {
                rect: bounds,
                color: self.border_color,
                widths,
                radii,
            });
        }

        scene.push_rounded_clip(bounds, radii);
        window.push_clip(bounds);

        let cull_top = bounds.y - PAINT_CULL_OVERSCAN;
        let cull_bottom = bounds.bottom() + PAINT_CULL_OVERSCAN;
        if let Some(ref shifted) = prepaint.shifted_inner {
            for &i in &layout.child_order {
                if let (Some(child), Some(child_node)) =
                    (self.children.get_mut(i), shifted.children.get(i))
                {
                    if child_node.rect.bottom() < cull_top || child_node.rect.y > cull_bottom {
                        continue;
                    }
                    child.paint(child_node.rect, child_node, window, cx, scene);
                }
            }
        }

        window.pop_clip();

        if let Some(geom) = prepaint.scrollbar {
            let theme = cx.theme();
            let hovered = prepaint
                .scrollbar_hit_index
                .is_some_and(|idx| window.is_node_hovered(idx));
            let active = prepaint.dragging_thumb || hovered;

            let bar_w = if active {
                SCROLLBAR_ACTIVE_WIDTH
            } else {
                SCROLLBAR_VISUAL_WIDTH
            };
            let bar_x = (bounds.right() - bar_w - SCROLLBAR_INSET).max(bounds.x);
            let bar_r = bar_w * 0.5;

            let thumb = Rect::new(bar_x, geom.thumb_visual.y, bar_w, geom.thumb_visual.height);
            let thumb_color = if prepaint.dragging_thumb {
                theme.accent
            } else if hovered {
                theme.muted.with_alpha(165)
            } else {
                theme.muted.with_alpha(72)
            };
            scene.push(SceneCommand::FillRect {
                rect: thumb,
                color: thumb_color,
                radius: [bar_r, bar_r],
            });
        }

        if let Some(geom) = prepaint.h_scrollbar {
            let theme = cx.theme();
            let hovered = prepaint
                .h_scrollbar_hit_index
                .is_some_and(|idx| window.is_node_hovered(idx));
            let active = prepaint.dragging_h_thumb || hovered;

            let bar_h = if active {
                SCROLLBAR_ACTIVE_WIDTH
            } else {
                SCROLLBAR_VISUAL_WIDTH
            };
            let bar_y = (bounds.bottom() - bar_h - SCROLLBAR_INSET).max(bounds.y);
            let bar_r = bar_h * 0.5;

            let thumb = Rect::new(geom.thumb_visual.x, bar_y, geom.thumb_visual.width, bar_h);
            let thumb_color = if prepaint.dragging_h_thumb {
                theme.accent
            } else if hovered {
                theme.muted.with_alpha(165)
            } else {
                theme.muted.with_alpha(72)
            };
            scene.push(SceneCommand::FillRect {
                rect: thumb,
                color: thumb_color,
                radius: [bar_r, bar_r],
            });
        }

        scene.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{AnyView, IntoNode, Node, Ui, View, div};
    use meneau_core::{InputEvent, Modifiers, Point, PointerEvent, PointerId};
    use meneau_text::CosmicTextEngine;

    struct HorizontalTestView {
        scroll: Entity<ScrollViewModel>,
    }

    impl View for HorizontalTestView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            scroll_view(&self.scroll)
                .w(px(300.0))
                .h(px(200.0))
                .allow_horizontal(true)
                .child(div().w(px(1200.0)).h(px(120.0)))
                .into_node()
        }
    }

    #[test]
    fn page_track_preserves_overlap_without_starting_a_drag() {
        struct Pages(Entity<ScrollViewModel>);
        impl View for Pages {
            fn view(&self, _: &Ui<Self>) -> Node {
                scroll_view(&self.0)
                    .w(300.)
                    .h(200.)
                    .allow_horizontal(true)
                    .page_track(true)
                    .child(div().w(1200.).h(1000.))
                    .into_node()
            }
        }
        let mut app = AppContext::new();
        let scroll = app.new_entity(ScrollViewModel::new);
        let root = AnyView::from_view(app.new_entity(|_| Pages(scroll.clone())));
        let mut window = WindowContext::new(Size::new(300., 200.), 1.);
        let mut click = |app: &mut AppContext, position| {
            let _ = window.render_root(&root, app, &mut crate::runtime::MonospaceEstimateMeasurer);
            let pointer_id = PointerId::MOUSE;
            let button = PointerButton::Left;
            window.dispatch_input(
                InputEvent::Pointer(PointerEvent::Pressed {
                    pointer_id,
                    position,
                    button,
                    click_count: Default::default(),
                    contact: Default::default(),
                }),
                app,
            );
            assert!(!window.has_pointer_capture());
            window.dispatch_input(
                InputEvent::Pointer(PointerEvent::Released {
                    pointer_id,
                    position,
                    button,
                    click_count: Default::default(),
                    contact: Default::default(),
                }),
                app,
            );
        };
        click(&mut app, Point::new(294., 160.));
        click(&mut app, Point::new(240., 194.));
        let m = scroll.read(&app).unwrap();
        assert_eq!((m.offset_x(), m.offset_y()), (270., 180.));
        click(&mut app, Point::new(294., 10.));
        click(&mut app, Point::new(10., 194.));
        let m = scroll.read(&app).unwrap();
        assert_eq!((m.offset_x(), m.offset_y()), (0., 0.));
    }

    #[test]
    fn horizontal_scrollbar_drag_and_shift_wheel_scroll_x() {
        let mut cx = AppContext::new();
        let scroll = cx.new_entity(ScrollViewModel::new);
        let view = cx.new_entity(|_| HorizontalTestView {
            scroll: scroll.clone(),
        });
        let root = AnyView::from_view(view);
        let mut fonts = CosmicTextEngine::new_empty();
        let mut window = WindowContext::new(Size::new(300.0, 200.0), 1.0);

        let _ = window.render_root(&root, &mut cx, &mut fonts);
        let max_x = scroll.read(&cx).unwrap().max_scroll_x();
        assert!(
            max_x > 800.0,
            "expected wide horizontal overflow, got {max_x}"
        );

        // 1. Shift + vertical wheel scrolls horizontally
        window.dispatch_input(InputEvent::ModifiersChanged(Modifiers::SHIFT), &mut cx);
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Moved {
                pointer_id: PointerId::MOUSE,
                position: Point::new(100.0, 100.0),
                contact: Default::default(),
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Scroll(ScrollDelta::Pixels { x: 0.0, y: -120.0 }),
            &mut cx,
        );
        let after_wheel = scroll.read(&cx).unwrap().offset_x();
        assert!(
            after_wheel > 100.0,
            "Shift+wheel should scroll horizontally, got offset_x={after_wheel}"
        );

        // 2. Dragging the bottom horizontal scrollbar thumb moves offset_x cleanly
        let _ = window.render_root(&root, &mut cx, &mut fonts);
        let thumb_start = scroll
            .read(&cx)
            .unwrap()
            .h_scrollbar_geometry()
            .expect("horizontal scrollbar geometry")
            .thumb_visual;
        let press_pt = Point::new(thumb_start.x + 8.0, 195.0);
        window.dispatch_input(InputEvent::ModifiersChanged(Modifiers::NONE), &mut cx);
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: press_pt,
                button: PointerButton::Left,
                click_count: Default::default(),
                contact: Default::default(),
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Moved {
                pointer_id: PointerId::MOUSE,
                position: Point::new(press_pt.x + 120.0, 195.0),
                contact: Default::default(),
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: Point::new(press_pt.x + 120.0, 195.0),
                button: PointerButton::Left,
                click_count: Default::default(),
                contact: Default::default(),
            }),
            &mut cx,
        );
        let after_drag = scroll.read(&cx).unwrap().offset_x();
        assert!(
            after_drag > after_wheel + 200.0,
            "dragging horizontal scrollbar thumb should advance offset_x (before={after_wheel}, after={after_drag})"
        );
    }

    #[test]
    fn large_offset_smooth_scroll_converges_and_direct_y_preserves_x_clock() {
        let clock = crate::runtime::VirtualClock::new(Instant::now());
        let mut cx = AppContext::with_clock(clock.clone());
        let scroll = cx.new_entity(ScrollViewModel::new);

        // 1. Huge offset (2^24 = 16_777_216.0, where f32 ULP is 2.0 > SMOOTH_SNAP_EPSILON)
        // must converge cleanly within bounded frames without looping forever.
        let base = 16_777_216.0_f32;
        let target = base + 100.0;
        scroll.update(&mut cx, |m, cx| {
            m.sync_metrics(Rect::new(0.0, 0.0, 300.0, 200.0), 2000.0, base + 2000.0, cx);
            m.scroll_to(base, cx);
            assert!(m.smooth_scroll_to(target, cx));
        });

        let mut frames = 0;
        while scroll.read(&cx).is_some_and(|m| m.smooth_active) && frames < 64 {
            clock.advance(std::time::Duration::from_millis(16));
            scroll.update(&mut cx, |m, cx| m.advance_scroll(cx));
            frames += 1;
        }
        let m = scroll.read(&cx).expect("model");
        assert!(
            !m.smooth_active,
            "smooth scroll at 16_777_216.0 must terminate, still active after {frames} frames"
        );
        assert_eq!(m.offset_y(), target);
        assert!(frames < 64);

        // 2. Direct vertical scroll must NOT clobber an active horizontal smooth-scroll clock.
        scroll.update(&mut cx, |m, cx| {
            m.scroll_to_x(0.0, cx);
            assert!(m.smooth_scroll_by_x(200.0, cx));
        });
        let x_clock_before = scroll.read(&cx).expect("model").last_tick_at_x;
        assert!(x_clock_before.is_some());

        clock.advance(std::time::Duration::from_millis(2));
        scroll.update(&mut cx, |m, cx| {
            assert!(m.scroll_by(40.0, cx));
        });
        let m_after_y = scroll.read(&cx).expect("model");
        assert_eq!(m_after_y.last_tick_at_x, x_clock_before);
        assert!(m_after_y.smooth_active_x);
        assert_eq!(m_after_y.last_tick_at_y, None);

        // Next tick after 2ms total uses dt=2ms (small step), not a reset 16.67ms fallback jump.
        let x_before_tick = m_after_y.offset_x();
        scroll.update(&mut cx, |m, cx| m.advance_scroll(cx));
        let x_after_tick = scroll.read(&cx).expect("model").offset_x();
        let step_2ms = x_after_tick - x_before_tick;
        assert!(
            step_2ms > 0.0 && step_2ms < 15.0,
            "expected small 2ms horizontal step, got {step_2ms}"
        );
    }
}
