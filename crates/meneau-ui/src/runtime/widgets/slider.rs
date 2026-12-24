//! Interactive horizontal [`Slider`] built on [`UiElement`],
//! [`Entity<SliderModel>`], [`WindowContext::capture_drag`], and [`Theme`](meneau_theme::Theme).
//!
//! Features:
//! - Rounded track, proportional filled segment, and draggable circular thumb
//! - Pointer press-to-jump and continuous captured dragging across frame rebuilds
//! - Full keyboard control (`ArrowLeft`/`ArrowRight`/`ArrowUp`/`ArrowDown`,
//!   `PageUp`/`PageDown`, `Home`/`End`)
//! - [`AccessibilityRole::Slider`] with [`A11yValueRange`] and increment/decrement/set actions
//! - Typed [`SliderEvent::Changed`] notifications and fine-grained
//!   [`SliderModel::value_signal`] tracking

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    A11yActionKind, A11yValueRange, Accessibility, AccessibilityRole, CursorIcon, Element,
    InputKey, LayoutNode, Pixels, PointerButton, Rect, Scene, SceneCommand, px,
};

use crate::runtime::element::{
    AnyElement, FocusId, InteractKey, IntoUiElement, KeyDownEvent, MouseDownEvent, UiElement,
    WindowContext, div, text,
};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, ReadSignal, SharedString, Signal,
};
use crate::runtime::transaction::UiAction;

type SliderChangeCallback = Rc<RefCell<dyn FnMut(f32, &mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum SliderChangeHandler {
    Legacy(SliderChangeCallback),
    Action(UiAction<f32>),
}

impl SliderChangeHandler {
    fn invoke(
        &self,
        value: f32,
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
                action.dispatch_widget(&value, false, control, window, cx);
            }
        }
    }
}

const DEFAULT_SLIDER_WIDTH: f32 = 200.0;
const SLIDER_HEIGHT: f32 = 20.0;
const TRACK_HEIGHT: f32 = 4.0;
const THUMB_SIZE: f32 = 14.0;

/// Typed events emitted by [`SliderModel`] via [`EventEmitter`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum SliderEvent {
    /// Emitted when the slider's numeric value changes.
    Changed(f32),
}

/// Stateful value model for a [`Slider`], stored in an [`Entity<SliderModel>`].
#[must_use]
pub struct SliderModel {
    min: f32,
    max: f32,
    step: f32,
    value: f32,
    value_signal: Signal<f32>,
    focus: FocusId,
    dragging: bool,
    last_track_bounds: Rect,
}

impl EventEmitter<SliderEvent> for SliderModel {}

impl SliderModel {
    /// Creates a slider model clamped to `min..=max`.
    ///
    /// Non-finite bounds fall back safely to `0.0`, and inverted bounds collapse to `min`.
    pub fn new(value: f32, min: f32, max: f32, cx: &mut EntityContext<'_, Self>) -> Self {
        let safe_min = if min.is_finite() { min } else { 0.0 };
        let safe_max = if max.is_finite() {
            max.max(safe_min)
        } else {
            safe_min
        };
        let initial = if value.is_finite() {
            value.clamp(safe_min, safe_max)
        } else {
            safe_min
        };
        Self {
            min: safe_min,
            max: safe_max,
            step: 0.0,
            value: initial,
            value_signal: cx.signal(initial),
            focus: FocusId::new(),
            dragging: false,
            last_track_bounds: Rect::ZERO,
        }
    }

    /// Configures optional step snapping and immediately syncs the internal signal.
    ///
    /// Positive finite values snap updates to `min + n * step` while keeping
    /// exact `min` and `max` reachable. Zero, negative, or non-finite values
    /// disable snapping.
    pub fn with_step(mut self, step: f32, cx: &mut EntityContext<'_, Self>) -> Self {
        self.step = if step.is_finite() && step > 0.0 {
            step
        } else {
            0.0
        };
        self.value = self.normalize(self.value);
        self.value_signal.set(self.value, cx.app());
        self
    }

    /// Returns the slider's stable [`FocusId`].
    pub const fn focus_id(&self) -> FocusId {
        self.focus
    }

    /// Returns the current value.
    pub const fn value(&self) -> f32 {
        self.value
    }

    /// Returns a fine-grained reactive signal tracking the slider value.
    pub fn value_signal(&self) -> ReadSignal<f32> {
        self.value_signal.read_only()
    }

    /// Returns the minimum allowed value.
    pub const fn min(&self) -> f32 {
        self.min
    }

    /// Returns the maximum allowed value.
    pub const fn max(&self) -> f32 {
        self.max
    }

    /// Returns the configured step size (`0.0` when continuous).
    pub const fn step(&self) -> f32 {
        self.step
    }

    /// Returns whether the user is currently dragging the thumb.
    pub const fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Returns the normalized position of the current value in `0.0..=1.0`.
    pub fn fraction(&self) -> f32 {
        let min = f64::from(self.min);
        let max = f64::from(self.max);
        let val = f64::from(self.value);
        let span = max - min;
        if !val.is_finite() || !span.is_finite() || span <= 0.0 {
            return 0.0;
        }
        let frac = ((val - min) / span).clamp(0.0, 1.0);
        if frac.is_finite() { frac as f32 } else { 0.0 }
    }

    /// Sets the value (clamped and optionally snapped), emitting [`SliderEvent::Changed`].
    pub fn set_value(&mut self, value: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if !value.is_finite() {
            return false;
        }
        let next = self.normalize(value);
        if !next.is_finite() {
            return false;
        }
        if next == self.value {
            return false;
        }
        let span = (f64::from(self.max) - f64::from(self.min)).abs();
        let eps = if span <= 0.0 || !span.is_finite() {
            0.0
        } else if self.step > 0.0 && self.step.is_finite() {
            let effective_step = f64::from(self.step).min(span);
            (effective_step * 1e-6).min(span * 1e-6)
        } else {
            f64::from(self.value).abs().max(f64::from(next).abs()) * 1e-7
        };
        if (f64::from(next) - f64::from(self.value)).abs() <= eps {
            return false;
        }
        self.value = next;
        self.value_signal.set(next, cx.app());
        cx.emit(SliderEvent::Changed(next));
        cx.notify();
        true
    }

    /// Advances the value by `delta` steps.
    ///
    /// Uses the configured [`Self::step`] when positive, or `1%` of the range
    /// when continuous.
    pub fn step_by(&mut self, delta: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if !delta.is_finite() || self.max <= self.min {
            return false;
        }
        let min = f64::from(self.min);
        let max = f64::from(self.max);
        let unit = if self.step > 0.0 && self.step.is_finite() {
            f64::from(self.step)
        } else {
            (max - min) * 0.01
        };
        let target = (f64::from(self.value) + f64::from(delta) * unit).clamp(min, max);
        if !target.is_finite() {
            return false;
        }
        self.set_value(target as f32, cx)
    }

    /// Sets the value from a normalized `fraction` in `0.0..=1.0`.
    pub fn set_fraction(&mut self, fraction: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        if !fraction.is_finite() {
            return false;
        }
        let f = f64::from(fraction).clamp(0.0, 1.0);
        let min = f64::from(self.min);
        let max = f64::from(self.max);
        let raw = (min + f * (max - min)).clamp(min, max);
        if !raw.is_finite() {
            return false;
        }
        self.set_value(raw as f32, cx)
    }

    fn normalize(&self, value: f32) -> f32 {
        if !value.is_finite() || self.max <= self.min {
            return clean_zero(self.min);
        }
        let min = f64::from(self.min);
        let max = f64::from(self.max);
        let clamped = f64::from(value).clamp(min, max);
        if self.step <= 0.0 || !self.step.is_finite() {
            let out = clamped as f32;
            return if out.is_finite() {
                clean_zero(out.clamp(self.min, self.max))
            } else {
                clean_zero(self.min)
            };
        }
        if clamped <= min {
            return clean_zero(self.min);
        }
        if clamped >= max {
            return clean_zero(self.max);
        }
        let step = f64::from(self.step);
        let steps = ((clamped - min) / step).round();
        let snapped = if steps.is_finite() {
            (min + steps * step).clamp(min, max)
        } else {
            clamped
        };
        let out = snapped as f32;
        if out.is_finite() {
            clean_zero(out.clamp(self.min, self.max))
        } else {
            clean_zero(self.min)
        }
    }

    fn update_from_pointer(&mut self, pointer_x: f32, cx: &mut EntityContext<'_, Self>) -> bool {
        let bounds = self.last_track_bounds;
        if bounds.width <= 0.0 || !pointer_x.is_finite() {
            return false;
        }
        let effective_thumb = effective_thumb_size(bounds.width);
        let travel = (bounds.width - effective_thumb).max(0.0);
        let fraction = if travel > 0.0 {
            ((pointer_x - bounds.x - effective_thumb * 0.5) / travel).clamp(0.0, 1.0)
        } else {
            ((pointer_x - bounds.x) / bounds.width).clamp(0.0, 1.0)
        };
        self.set_fraction(fraction, cx)
    }
}

fn effective_thumb_size(track_width: f32) -> f32 {
    if track_width.is_finite() && track_width > 0.0 {
        THUMB_SIZE.min(track_width)
    } else {
        0.0
    }
}

fn clean_zero(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}

/// Creates a theme-aware horizontal [`Slider`] bound to `model`.
pub fn slider(model: &Entity<SliderModel>) -> Slider {
    Slider::new(model.clone())
}

/// Interactive horizontal slider element (`UiElement`).
#[must_use]
pub struct Slider {
    key: Option<InteractKey>,
    model: Entity<SliderModel>,
    label: Option<SharedString>,
    description: Option<SharedString>,
    width: Option<Pixels>,
    width_full: bool,
    disabled: bool,
    on_change: Option<SliderChangeHandler>,
}

impl Slider {
    /// Creates a slider bound to `model`.
    pub fn new(model: Entity<SliderModel>) -> Self {
        Self {
            key: None,
            model,
            label: None,
            description: None,
            width: Some(px(DEFAULT_SLIDER_WIDTH)),
            width_full: false,
            disabled: false,
            on_change: None,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets an optional visible and accessible label rendered above the track.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets an optional accessible description.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets the fixed logical width of the slider track (defaults to `200.0` px).
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.width_full = false;
        self
    }

    /// Stretches the slider track width to 100% of its parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_full = true;
        self
    }

    /// Disables pointer dragging, keyboard adjustments, and focus.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Registers an inline callback invoked whenever the value changes.
    pub fn on_change(
        mut self,
        handler: impl FnMut(f32, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_change = Some(SliderChangeHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked whenever the value changes.
    pub fn on_change_action(mut self, action: UiAction<f32>) -> Self {
        self.on_change = Some(SliderChangeHandler::Action(action));
        self
    }

    fn build_element(&self, _window: &WindowContext, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let (value, min, max, step, focus_id) = match self.model.read(cx) {
            Some(m) => (m.value, m.min, m.max, m.step, m.focus),
            None => return div().into_any_element(),
        };

        let range = if step > 0.0 {
            A11yValueRange::stepped(min, max, step)
        } else {
            A11yValueRange::new(min, max)
        };
        let mut semantic = Accessibility::new(AccessibilityRole::Slider)
            .value(format!("{value}"))
            .numeric_value(f64::from(value))
            .value_range(range)
            .disabled(self.disabled);
        if let Some(label) = self.label.as_ref() {
            semantic = semantic.label(label.as_str());
        }
        if let Some(desc) = self.description.as_ref() {
            semantic = semantic.description(desc.as_str());
        }

        let mut track = div()
            .h(SLIDER_HEIGHT)
            .flex_shrink(0.0)
            .accessibility(semantic)
            .key_context("Slider");

        if let Some(w) = self.width {
            track = track.w(w);
        } else if self.width_full {
            track = track.w_full();
        }
        if let Some(key) = self.key.clone() {
            track = track.key(key);
        }

        if self.disabled {
            track = track.cursor(CursorIcon::NotAllowed);
        } else {
            let a11y_model = self.model.clone();
            let a11y_cb = self.on_change.clone();
            let drag_model = self.model.clone();
            let drag_cb = self.on_change.clone();
            let key_model = self.model.clone();
            let key_cb = self.on_change.clone();

            track = track
                .cursor(CursorIcon::Pointer)
                .track_focus(focus_id)
                .on_raw_accessibility_action(false, move |action, window, cx| {
                    let mut changed = false;
                    let mut updated = 0.0;
                    match action {
                        A11yActionKind::Increment => {
                            a11y_model.update(cx, |m, cx| {
                                changed = m.step_by(1.0, cx);
                                updated = m.value;
                            });
                        }
                        A11yActionKind::Decrement => {
                            a11y_model.update(cx, |m, cx| {
                                changed = m.step_by(-1.0, cx);
                                updated = m.value;
                            });
                        }
                        A11yActionKind::SetNumericValue { value } if value.is_finite() => {
                            let clamped =
                                (*value).clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;
                            a11y_model.update(cx, |m, cx| {
                                changed = m.set_value(clamped, cx);
                                updated = m.value;
                            });
                        }
                        A11yActionKind::SetValue(raw) => {
                            let Ok(parsed) = raw.trim().parse::<f64>() else {
                                return false;
                            };
                            if !parsed.is_finite() {
                                return false;
                            }
                            let clamped =
                                parsed.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;
                            a11y_model.update(cx, |m, cx| {
                                changed = m.set_value(clamped, cx);
                                updated = m.value;
                            });
                        }
                        _ => return false,
                    }
                    if changed && let Some(cb) = a11y_cb.as_ref() {
                        cb.invoke(updated, None, window, cx);
                    }
                    true
                })
                .on_raw_mouse_down(move |ev: &MouseDownEvent, control, window, cx| {
                    if control.is_default_prevented() || ev.button != PointerButton::Left {
                        return;
                    }
                    window.focus(focus_id);
                    let mut changed = false;
                    let mut updated = 0.0;
                    drag_model.update(cx, |m, cx| {
                        m.dragging = true;
                        changed = m.update_from_pointer(ev.position.x, cx);
                        updated = m.value;
                        if !changed {
                            cx.notify();
                        }
                    });
                    if changed && let Some(cb) = drag_cb.as_ref() {
                        cb.invoke(updated, Some(control), window, cx);
                    }

                    let move_model = drag_model.clone();
                    let move_cb = drag_cb.clone();
                    let end_model = drag_model.clone();
                    window.capture_drag(
                        move |move_ev, window, cx| {
                            let mut moved = false;
                            let mut next_val = 0.0;
                            move_model.update(cx, |m, cx| {
                                moved = m.update_from_pointer(move_ev.position.x, cx);
                                next_val = m.value;
                            });
                            if moved && let Some(cb) = move_cb.as_ref() {
                                cb.invoke(next_val, None, window, cx);
                            }
                        },
                        move |_reason, cx| {
                            end_model.update(cx, |m, cx| {
                                m.dragging = false;
                                cx.notify();
                            });
                        },
                    );
                    control.stop_propagation();
                    control.prevent_default();
                })
                .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    let mut changed = false;
                    let mut updated = 0.0;
                    match ev.key {
                        InputKey::ArrowRight | InputKey::ArrowUp => {
                            key_model.update(cx, |m, cx| {
                                changed = m.step_by(1.0, cx);
                                updated = m.value;
                            });
                        }
                        InputKey::ArrowLeft | InputKey::ArrowDown => {
                            key_model.update(cx, |m, cx| {
                                changed = m.step_by(-1.0, cx);
                                updated = m.value;
                            });
                        }
                        InputKey::PageUp => {
                            key_model.update(cx, |m, cx| {
                                changed = m.step_by(10.0, cx);
                                updated = m.value;
                            });
                        }
                        InputKey::PageDown => {
                            key_model.update(cx, |m, cx| {
                                changed = m.step_by(-10.0, cx);
                                updated = m.value;
                            });
                        }
                        InputKey::Home => {
                            key_model.update(cx, |m, cx| {
                                changed = m.set_value(m.min, cx);
                                updated = m.value;
                            });
                        }
                        InputKey::End => {
                            key_model.update(cx, |m, cx| {
                                changed = m.set_value(m.max, cx);
                                updated = m.value;
                            });
                        }
                        _ => return,
                    }
                    if changed && let Some(cb) = key_cb.as_ref() {
                        cb.invoke(updated, Some(control), window, cx);
                    }
                    control.stop_propagation();
                    control.prevent_default();
                });
        }

        if let Some(label) = self.label.as_ref() {
            let mut wrapper = div().flex_col().gap(4.0);
            if let Some(w) = self.width {
                wrapper = wrapper.w(w);
            } else if self.width_full {
                wrapper = wrapper.w_full();
            }
            wrapper
                .child(
                    div()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(8.0)
                        .child(text(label.clone()).size(12.5).color(if self.disabled {
                            theme.muted
                        } else {
                            theme.text
                        }))
                        .child(text(format!("{value}")).size(12.0).color(theme.muted)),
                )
                .child(track)
                .into_any_element()
        } else {
            track.into_any_element()
        }
    }
}

/// Layout state carried by [`Slider`].
pub struct SliderLayoutState {
    has_label: bool,
    inner: AnyElement,
    track_bounds: Rect,
    fraction: f32,
    focused: bool,
}

impl UiElement for Slider {
    type RequestLayoutState = SliderLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let has_label = self.label.is_some();
        let mut inner = self.build_element(window, cx);
        let el = inner.request_layout(window, cx);
        (
            el,
            SliderLayoutState {
                has_label,
                inner,
                track_bounds: Rect::ZERO,
                fraction: 0.0,
                focused: false,
            },
        )
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        let track_bounds = if layout.has_label {
            node.children.get(1).map_or(bounds, |n| n.rect)
        } else {
            bounds
        };
        let mut fraction = 0.0;
        let mut focused = false;
        self.model.update(cx, |m, _cx| {
            m.last_track_bounds = track_bounds;
            fraction = m.fraction();
            focused = !self.disabled && (window.is_focused(m.focus) || m.dragging);
        });
        layout.track_bounds = track_bounds;
        layout.fraction = fraction;
        layout.focused = focused;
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

        let tb = layout.track_bounds;
        if tb.is_empty() {
            return;
        }
        let theme = cx.theme();
        let track_bg = if self.disabled {
            theme.border.with_alpha(120)
        } else {
            theme.border
        };
        let fill_bg = if self.disabled {
            theme.muted.with_alpha(140)
        } else {
            theme.accent
        };
        let thumb_bg = if self.disabled {
            theme.muted
        } else {
            theme.on_accent
        };
        let thumb_border = if self.disabled {
            theme.border
        } else if layout.focused {
            theme.focus
        } else {
            theme.accent
        };

        let effective_thumb = effective_thumb_size(tb.width);
        let effective_radius = effective_thumb * 0.5;
        let travel = (tb.width - effective_thumb).max(0.0);
        let thumb_left = tb.x + layout.fraction * travel;
        let fill_w = if travel > 0.0 {
            (effective_radius + layout.fraction * travel).min(tb.width)
        } else {
            (layout.fraction * tb.width).clamp(0.0, tb.width)
        };
        let track_y = tb.y + (tb.height - TRACK_HEIGHT) * 0.5;
        let thumb_y = tb.y + (tb.height - effective_thumb) * 0.5;

        scene.push(SceneCommand::FillRect {
            rect: Rect::new(tb.x, track_y, tb.width, TRACK_HEIGHT),
            color: track_bg,
            radius: [TRACK_HEIGHT * 0.5, TRACK_HEIGHT * 0.5],
        });
        if fill_w > 0.0 {
            scene.push(SceneCommand::FillRect {
                rect: Rect::new(tb.x, track_y, fill_w, TRACK_HEIGHT),
                color: fill_bg,
                radius: [TRACK_HEIGHT * 0.5, TRACK_HEIGHT * 0.5],
            });
        }

        let thumb_rect = Rect::new(thumb_left, thumb_y, effective_thumb, effective_thumb);
        let border_w = if layout.focused { 2.0 } else { 1.5 };
        scene.push(SceneCommand::FillRect {
            rect: thumb_rect,
            color: thumb_border,
            radius: [effective_radius, effective_radius],
        });
        let inner_size = (effective_thumb - border_w * 2.0).max(0.0);
        if inner_size > 0.0 {
            scene.push(SceneCommand::FillRect {
                rect: Rect::new(
                    thumb_rect.x + border_w,
                    thumb_rect.y + border_w,
                    inner_size,
                    inner_size,
                ),
                color: thumb_bg,
                radius: [inner_size * 0.5, inner_size * 0.5],
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::element::{AnyView, MonospaceEstimateMeasurer};
    use crate::runtime::view::{IntoNode, Node, Ui, View};
    use meneau_core::{ClickCount, InputEvent, KeyState, Modifiers, Point, PointerEvent, Size};

    #[test]
    fn model_clamps_snaps_and_steps() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| SliderModel::new(50.0, 0.0, 100.0, cx).with_step(5.0, cx));

        assert_eq!(model.read(&cx).map(|m| m.value()), Some(50.0));
        assert_eq!(model.read(&cx).map(|m| m.fraction()), Some(0.5));

        model.update(&mut cx, |m, cx| {
            assert!(m.step_by(1.0, cx));
            assert_eq!(m.value(), 55.0);
            assert!(m.step_by(-2.0, cx));
            assert_eq!(m.value(), 45.0);
            assert!(m.set_fraction(1.0, cx));
            assert_eq!(m.value(), 100.0);
            assert!(!m.set_value(f32::NAN, cx));
            assert_eq!(m.value(), 100.0);
        });
    }

    #[test]
    fn with_step_syncs_signal_and_handles_extreme_and_tiny_ranges() {
        let mut cx = AppContext::new();
        let snapped = cx.new_entity(|cx| SliderModel::new(3.0, 0.0, 10.0, cx).with_step(2.0, cx));
        assert_eq!(snapped.read(&cx).map(SliderModel::value), Some(4.0));
        let sig = snapped.read(&cx).expect("model").value_signal();
        assert_eq!(sig.get(&cx), Some(4.0));

        // Extreme range [-f32::MAX, f32::MAX] must not overflow to inf/NaN.
        let extreme = cx.new_entity(|cx| SliderModel::new(0.0, -f32::MAX, f32::MAX, cx));
        let frac = extreme.read(&cx).map(SliderModel::fraction).unwrap_or(-1.0);
        assert!((frac - 0.5).abs() < 1e-5, "expected ~0.5, got {frac}");
        extreme.update(&mut cx, |m, cx| {
            assert!(m.step_by(1.0, cx));
            assert!(m.value().is_finite());
            assert!(m.value() > 0.0);
            assert!(m.set_fraction(0.5, cx));
            assert!(m.value().is_finite());
            assert!(m.value().abs() < 1e30);
        });

        // Tiny range [0.0, 1e-5] with step 1e-7 must actually change value.
        let tiny = cx.new_entity(|cx| SliderModel::new(0.0, 0.0, 1e-5, cx).with_step(1e-7, cx));
        tiny.update(&mut cx, |m, cx| {
            assert!(m.step_by(1.0, cx));
            assert!((m.value() - 1e-7).abs() < 1e-9);
            assert!(m.set_value(5e-7, cx));
            assert!((m.value() - 5e-7).abs() < 1e-9);
        });
    }

    #[test]
    fn full_width_slider_places_thumb_accurately_on_first_frame() {
        struct FullWidthHost {
            model: Entity<SliderModel>,
        }
        impl View for FullWidthHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                div()
                    .w(400.0)
                    .h(40.0)
                    .child(slider(&self.model).w_full())
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| SliderModel::new(50.0, 0.0, 100.0, cx));
        let host = cx.new_entity(|_| FullWidthHost { model });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(400.0, 40.0), 1.0);
        let scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let thumb_rect = scene
            .commands()
            .iter()
            .find_map(|cmd| match cmd {
                SceneCommand::FillRect { rect, .. }
                    if (rect.width - THUMB_SIZE).abs() < 0.01
                        && (rect.height - THUMB_SIZE).abs() < 0.01 =>
                {
                    Some(*rect)
                }
                _ => None,
            })
            .expect("thumb FillRect on first frame");
        let thumb_center_x = thumb_rect.x + thumb_rect.width * 0.5;
        assert!(
            (thumb_center_x - 200.0).abs() < 1.0,
            "expected thumb center ~200px on frame 1, got {thumb_center_x}"
        );
    }

    #[test]
    fn slider_supports_keyboard_and_pointer_drag() {
        struct SliderHost {
            model: Entity<SliderModel>,
        }

        impl View for SliderHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                slider(&self.model)
                    .key("volume")
                    .label("Volume")
                    .w(200.0)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| SliderModel::new(20.0, 0.0, 100.0, cx).with_step(10.0, cx));
        let focus = model.read(&cx).expect("model").focus_id();
        let host = cx.new_entity(|_| SliderHost {
            model: model.clone(),
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(300.0, 120.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::Slider)
            .expect("slider node");
        assert_eq!(node.label.as_deref(), Some("Volume"));
        assert_eq!(
            node.value_range,
            Some(A11yValueRange::stepped(0.0, 100.0, 10.0))
        );
        let track_rect = node.rect;

        window.focus(focus);
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::ArrowRight,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).map(|m| m.value()), Some(30.0));

        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::End,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).map(|m| m.value()), Some(100.0));

        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Home,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).map(|m| m.value()), Some(0.0));

        let mid = Point::new(
            track_rect.x + track_rect.width * 0.5,
            track_rect.y + track_rect.height * 0.5,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: Default::default(),
                position: mid,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        assert_eq!(model.read(&cx).map(|m| m.value()), Some(50.0));
        assert!(model.read(&cx).expect("model").is_dragging());

        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: Default::default(),
                position: mid,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut cx,
        );
        assert!(!model.read(&cx).expect("model").is_dragging());
    }

    #[test]
    fn large_step_exceeding_range_does_not_freeze_slider() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| SliderModel::new(0.0, 0.0, 1.0, cx).with_step(1e9, cx));

        model.update(&mut cx, |m, cx| {
            assert!(m.set_value(1.0, cx), "set_value(max) must not be swallowed");
            assert_eq!(m.value(), 1.0);
            assert!(m.set_value(0.0, cx), "set_value(min) must not be swallowed");
            assert_eq!(m.value(), 0.0);
            assert!(m.step_by(1.0, cx), "step_by(+1) must move to max");
            assert_eq!(m.value(), 1.0);
            assert!(m.step_by(-1.0, cx), "step_by(-1) must move back to min");
            assert_eq!(m.value(), 0.0);
        });
    }

    #[test]
    fn continuous_slider_large_range_accepts_small_precise_values() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| SliderModel::new(0.0, 0.0, 1e9, cx));

        model.update(&mut cx, |m, cx| {
            assert!(
                m.set_value(1.0, cx),
                "continuous slider on [0, 1e9] must accept set_value(1.0) from 0.0"
            );
            assert_eq!(m.value(), 1.0);
            assert!(m.set_value(2.0, cx));
            assert_eq!(m.value(), 2.0);
            assert!(m.set_value(0.0, cx));
            assert_eq!(m.value(), 0.0);
        });
    }

    #[test]
    fn narrow_track_keeps_thumb_inside_bounds_and_maps_pointer_consistently() {
        struct NarrowHost {
            model: Entity<SliderModel>,
            width: f32,
        }
        impl View for NarrowHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                div()
                    .p(10.0)
                    .child(slider(&self.model).w(self.width))
                    .into_node()
            }
        }

        for track_w in [8.0_f32, 14.0_f32] {
            let mut cx = AppContext::new();
            let model = cx.new_entity(|cx| SliderModel::new(50.0, 0.0, 100.0, cx));
            let host = cx.new_entity(|_| NarrowHost {
                model: model.clone(),
                width: track_w,
            });
            let root = AnyView::from_view(host);
            let mut window = WindowContext::new(Size::new(100.0, 60.0), 1.0);
            let scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

            let a11y = window.accessibility().expect("a11y");
            let track_rect = a11y
                .root
                .iter()
                .find(|n| n.role == AccessibilityRole::Slider)
                .expect("slider node")
                .rect;
            assert!((track_rect.width - track_w).abs() < 0.01);

            let expected_thumb = THUMB_SIZE.min(track_w);
            let mut found_thumb = false;
            for cmd in scene.commands() {
                if let SceneCommand::FillRect { rect, .. } = cmd {
                    assert!(
                        rect.x >= track_rect.x - 0.01 && rect.right() <= track_rect.right() + 0.01,
                        "slider rect {rect:?} must stay inside narrow track {track_rect:?}"
                    );
                    if (rect.width - expected_thumb).abs() < 0.01
                        && (rect.height - expected_thumb).abs() < 0.01
                    {
                        found_thumb = true;
                    }
                }
            }
            assert!(
                found_thumb,
                "expected clamped thumb of size {expected_thumb} for track width {track_w}"
            );

            // Clicking inside left edge, center, and right edge maps cleanly across 0..=100,
            // and dragging past the right edge clamps to exact 100.
            let y = track_rect.y + track_rect.height * 0.5;
            for (dx, expected) in [
                (0.01_f32, 0.0_f32),
                (track_rect.width * 0.5, 50.0),
                (track_rect.width - 0.01, 100.0),
            ] {
                let pt = Point::new(track_rect.x + dx, y);
                window.dispatch_input(
                    InputEvent::Pointer(PointerEvent::Pressed {
                        pointer_id: Default::default(),
                        position: pt,
                        button: PointerButton::Left,
                        click_count: ClickCount::SINGLE,
                        contact: Default::default(),
                    }),
                    &mut cx,
                );
                window.dispatch_input(
                    InputEvent::Pointer(PointerEvent::Released {
                        pointer_id: Default::default(),
                        position: pt,
                        button: PointerButton::Left,
                        click_count: ClickCount::SINGLE,
                        contact: Default::default(),
                    }),
                    &mut cx,
                );
                let val = model.read(&cx).map(SliderModel::value).unwrap_or(-1.0);
                assert!(
                    (val - expected).abs() < 1.0,
                    "track_w={track_w} dx={dx}: expected ~{expected}, got {val}"
                );
            }
        }
    }
}
