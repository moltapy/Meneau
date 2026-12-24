//! Interactive numeric [`SpinBox`] built on [`UiElement`],
//! [`Entity<SpinBoxModel>`], and [`Theme`](meneau_theme::Theme).
//!
//! Features:
//! - Formatted numeric display flanked by decrement (`−`) and increment (`+`) buttons
//! - Single composite tab stop with full keyboard control (`ArrowUp`/`ArrowDown`,
//!   `PageUp`/`PageDown`, `Home`/`End`)
//! - [`AccessibilityRole::SpinButton`] with [`A11yValueRange`] and increment/decrement/set actions
//! - Typed [`SpinBoxEvent::Changed`] notifications and fine-grained
//!   [`SpinBoxModel::value_signal`] tracking

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    A11yActionKind, A11yValueRange, Accessibility, AccessibilityRole, CursorIcon, Edges, Element,
    InputKey, LayoutNode, Pixels, PointerButton, Rect, Scene, px,
};

use crate::runtime::element::{
    AnyElement, FocusId, InteractKey, IntoUiElement, KeyDownEvent, UiElement, WindowContext, div,
    text,
};
use crate::runtime::store::{
    AppContext, Entity, EntityContext, EventEmitter, ReadSignal, SharedString, Signal,
};
use crate::runtime::transaction::UiAction;

type SpinBoxChangeCallback = Rc<RefCell<dyn FnMut(f64, &mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum SpinBoxChangeHandler {
    Legacy(SpinBoxChangeCallback),
    Action(UiAction<f64>),
}

impl SpinBoxChangeHandler {
    fn invoke(
        &self,
        value: f64,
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

const DEFAULT_SPIN_WIDTH: f32 = 140.0;
const DEFAULT_SPIN_HEIGHT: f32 = 32.0;

/// Typed events emitted by [`SpinBoxModel`] via [`EventEmitter`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum SpinBoxEvent {
    /// Emitted when the spin box numeric value changes.
    Changed(f64),
}

/// Stateful numeric model for a [`SpinBox`], stored in an [`Entity<SpinBoxModel>`].
#[must_use]
pub struct SpinBoxModel {
    value: f64,
    value_signal: Signal<f64>,
    min: f64,
    max: f64,
    step: f64,
    precision: usize,
    focus: FocusId,
}

impl EventEmitter<SpinBoxEvent> for SpinBoxModel {}

impl SpinBoxModel {
    /// Creates a new spin box model clamped to `min..=max` with default step `1.0`
    /// and `0` decimal places.
    pub fn new(value: f64, min: f64, max: f64, cx: &mut EntityContext<'_, Self>) -> Self {
        let safe_min = if min.is_finite() { min } else { 0.0 };
        let safe_max = if max.is_finite() {
            max.max(safe_min)
        } else {
            safe_min
        };
        let initial = if value.is_finite() {
            clean_zero(value.clamp(safe_min, safe_max))
        } else {
            clean_zero(safe_min)
        };
        Self {
            value: initial,
            value_signal: cx.signal(initial),
            min: safe_min,
            max: safe_max,
            step: 1.0,
            precision: 0,
            focus: FocusId::new(),
        }
    }

    /// Configures the increment/decrement step size and immediately syncs the internal signal.
    ///
    /// Zero, negative, or non-finite values disable stepping.
    pub fn with_step(mut self, step: f64, cx: &mut EntityContext<'_, Self>) -> Self {
        self.step = if step.is_finite() && step > 0.0 {
            step
        } else {
            0.0
        };
        self.value = self.normalize(self.value);
        self.value_signal.set(self.value, cx.app());
        self
    }

    /// Configures the number of fractional decimal places formatted by [`Self::formatted`].
    pub fn with_precision(mut self, precision: usize) -> Self {
        self.precision = precision.min(12);
        self
    }

    /// Returns the spin box's stable [`FocusId`].
    pub const fn focus_id(&self) -> FocusId {
        self.focus
    }

    /// Returns the current numeric value.
    pub const fn value(&self) -> f64 {
        self.value
    }

    /// Returns a fine-grained reactive signal tracking the numeric value.
    pub fn value_signal(&self) -> ReadSignal<f64> {
        self.value_signal.read_only()
    }

    /// Returns the minimum allowed value.
    pub const fn min(&self) -> f64 {
        self.min
    }

    /// Returns the maximum allowed value.
    pub const fn max(&self) -> f64 {
        self.max
    }

    /// Returns the configured step size (`0.0` when stepping is disabled).
    pub const fn step(&self) -> f64 {
        self.step
    }

    /// Returns the decimal precision used for display formatting.
    pub const fn precision(&self) -> usize {
        self.precision
    }

    /// Clamps and snaps `value` to the configured range and step, emitting
    /// [`SpinBoxEvent::Changed`] if the value changed.
    pub fn set_value(&mut self, value: f64, cx: &mut EntityContext<'_, Self>) -> bool {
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
        let span = (self.max - self.min).abs();
        let eps = if !span.is_finite() {
            let max_mag = self.max.abs().max(self.min.abs());
            if self.step > 0.0 && self.step.is_finite() {
                self.step.min(max_mag) * 1e-6
            } else {
                max_mag * 1e-12
            }
        } else if span <= 0.0 {
            0.0
        } else if self.step > 0.0 && self.step.is_finite() {
            let effective_step = self.step.min(span);
            (effective_step * 1e-6).min(span * 1e-6)
        } else {
            span * 1e-12
        };
        let diff = (next - self.value).abs();
        if diff <= eps {
            return false;
        }
        self.value = next;
        self.value_signal.set(next, cx.app());
        cx.emit(SpinBoxEvent::Changed(next));
        cx.notify();
        true
    }

    /// Increments the value by one step.
    pub fn increment(&mut self, cx: &mut EntityContext<'_, Self>) -> bool {
        self.step_by(1.0, cx)
    }

    /// Decrements the value by one step.
    pub fn decrement(&mut self, cx: &mut EntityContext<'_, Self>) -> bool {
        self.step_by(-1.0, cx)
    }

    /// Advances the value by `steps` multiples of [`Self::step`].
    pub fn step_by(&mut self, steps: f64, cx: &mut EntityContext<'_, Self>) -> bool {
        if !steps.is_finite() || self.step <= 0.0 || self.max <= self.min {
            return false;
        }
        let target = self.value + steps * self.step;
        if !target.is_finite() {
            let bound = if steps > 0.0 { self.max } else { self.min };
            return self.set_value(bound, cx);
        }
        self.set_value(target, cx)
    }

    /// Formats the current value with the configured decimal precision.
    pub fn formatted(&self) -> String {
        let mut display = clean_zero(self.value);
        // Prevent formatting tiny negative residuals as "-0" or "-0.00".
        let threshold = 0.5 * 10f64.powi(-(self.precision as i32));
        if display.abs() < threshold {
            display = 0.0;
        }
        format!("{display:.prec$}", prec = self.precision)
    }

    fn normalize(&self, value: f64) -> f64 {
        if !value.is_finite() || self.max <= self.min {
            return clean_zero(self.min);
        }
        let clamped = value.clamp(self.min, self.max);
        if self.step <= 0.0 || !self.step.is_finite() {
            return clean_zero(clamped);
        }
        if clamped <= self.min {
            return clean_zero(self.min);
        }
        if clamped >= self.max {
            return clean_zero(self.max);
        }
        let delta = clamped - self.min;
        let steps = if delta.is_finite() {
            (delta / self.step).round()
        } else {
            (clamped / self.step - self.min / self.step).round()
        };
        if !steps.is_finite() {
            return clean_zero(clamped);
        }
        let snapped = self.min + steps * self.step;
        let out = if snapped.is_finite() {
            snapped.clamp(self.min, self.max)
        } else {
            clamped
        };
        clean_zero(out)
    }
}

fn clean_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

/// Creates a theme-aware numeric [`SpinBox`] bound to `model`.
pub fn spin_box(model: &Entity<SpinBoxModel>) -> SpinBox {
    SpinBox::new(model.clone())
}

/// Interactive numeric spin box element (`UiElement`).
#[must_use]
pub struct SpinBox {
    key: Option<InteractKey>,
    model: Entity<SpinBoxModel>,
    label: Option<SharedString>,
    description: Option<SharedString>,
    width: Option<Pixels>,
    width_full: bool,
    height: Pixels,
    disabled: bool,
    on_change: Option<SpinBoxChangeHandler>,
}

impl SpinBox {
    /// Creates a spin box bound to `model`.
    pub fn new(model: Entity<SpinBoxModel>) -> Self {
        Self {
            key: None,
            model,
            label: None,
            description: None,
            width: Some(px(DEFAULT_SPIN_WIDTH)),
            width_full: false,
            height: px(DEFAULT_SPIN_HEIGHT),
            disabled: false,
            on_change: None,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets an optional visible and accessible label rendered above the field.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets an optional accessible description.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets the fixed logical width of the control (defaults to `140.0` px).
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.width_full = false;
        self
    }

    /// Stretches the control width to 100% of its parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_full = true;
        self
    }

    /// Sets the logical height of the control (defaults to `32.0` px).
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        self.height = height.into();
        self
    }

    /// Disables user interaction and keyboard focus.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Registers an inline callback invoked whenever the numeric value changes.
    pub fn on_change(
        mut self,
        handler: impl FnMut(f64, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_change = Some(SpinBoxChangeHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked whenever the numeric value changes.
    pub fn on_change_action(mut self, action: UiAction<f64>) -> Self {
        self.on_change = Some(SpinBoxChangeHandler::Action(action));
        self
    }

    fn build_element(&self, window: &WindowContext, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let (value, min, max, step, formatted, focus_id) = match self.model.read(cx) {
            Some(m) => (m.value, m.min, m.max, m.step, m.formatted(), m.focus),
            None => return div().into_any_element(),
        };

        let focused = !self.disabled && window.is_focused(focus_id);
        let can_dec = !self.disabled && step > 0.0 && value > min;
        let can_inc = !self.disabled && step > 0.0 && value < max;

        let mut dec_btn = div()
            .w(28.0)
            .h_full()
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .bg(theme.header)
            .border_widths(Edges::new(0.0, 1.0, 0.0, 0.0), theme.border)
            .accessibility(
                Accessibility::new(AccessibilityRole::Button)
                    .label("Decrement")
                    .disabled(!can_dec),
            )
            .child(text("-").medium().size(14.0).color(if can_dec {
                theme.text
            } else {
                theme.muted
            }));

        if can_dec {
            let dec_model = self.model.clone();
            let dec_cb = self.on_change.clone();
            dec_btn = dec_btn
                .hover_bg(theme.hover)
                .cursor(CursorIcon::Pointer)
                .on_raw_click(move |ev, control, window, cx| {
                    if ev.button != PointerButton::Left {
                        return;
                    }
                    window.focus(focus_id);
                    let mut changed = false;
                    let mut next = 0.0;
                    dec_model.update(cx, |m, cx| {
                        changed = m.decrement(cx);
                        next = m.value;
                    });
                    if changed && let Some(cb) = dec_cb.as_ref() {
                        cb.invoke(next, Some(control), window, cx);
                    }
                    control.stop_propagation();
                });
        } else {
            dec_btn = dec_btn.cursor(CursorIcon::NotAllowed);
        }

        let mut inc_btn = div()
            .w(28.0)
            .h_full()
            .flex_shrink(0.0)
            .items_center()
            .justify_center()
            .bg(theme.header)
            .border_widths(Edges::new(0.0, 0.0, 0.0, 1.0), theme.border)
            .accessibility(
                Accessibility::new(AccessibilityRole::Button)
                    .label("Increment")
                    .disabled(!can_inc),
            )
            .child(text("+").medium().size(14.0).color(if can_inc {
                theme.text
            } else {
                theme.muted
            }));

        if can_inc {
            let inc_model = self.model.clone();
            let inc_cb = self.on_change.clone();
            inc_btn = inc_btn
                .hover_bg(theme.hover)
                .cursor(CursorIcon::Pointer)
                .on_raw_click(move |ev, control, window, cx| {
                    if ev.button != PointerButton::Left {
                        return;
                    }
                    window.focus(focus_id);
                    let mut changed = false;
                    let mut next = 0.0;
                    inc_model.update(cx, |m, cx| {
                        changed = m.increment(cx);
                        next = m.value;
                    });
                    if changed && let Some(cb) = inc_cb.as_ref() {
                        cb.invoke(next, Some(control), window, cx);
                    }
                    control.stop_propagation();
                });
        } else {
            inc_btn = inc_btn.cursor(CursorIcon::NotAllowed);
        }

        let mut readout = div()
            .flex_1()
            .min_w(Pixels::ZERO)
            .h_full()
            .items_center()
            .justify_center()
            .px(8.0)
            .child(
                text(formatted.clone())
                    .size(13.0)
                    .monospace()
                    .truncate()
                    .color(if self.disabled {
                        theme.muted
                    } else {
                        theme.text
                    }),
            );
        if !self.disabled {
            readout = readout.on_raw_click(move |ev, control, window, _cx| {
                if ev.button != PointerButton::Left {
                    return;
                }
                window.focus(focus_id);
                control.stop_propagation();
            });
        }

        let range_min = min.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;
        let range_max = max.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;
        let range = if step > 0.0 {
            let range_step = step.clamp(0.0, f64::from(f32::MAX)) as f32;
            A11yValueRange::stepped(range_min, range_max, range_step)
        } else {
            A11yValueRange::new(range_min, range_max)
        };
        let mut semantic = Accessibility::new(AccessibilityRole::SpinButton)
            .value(formatted)
            .numeric_value(value)
            .value_range(range)
            .disabled(self.disabled);
        if let Some(label) = self.label.as_ref() {
            semantic = semantic.label(label.as_str());
        }
        if let Some(desc) = self.description.as_ref() {
            semantic = semantic.description(desc.as_str());
        }

        let mut control_box = div()
            .flex_row()
            .items_center()
            .h(self.height)
            .rounded(6.0)
            .clip()
            .bg(if self.disabled {
                theme.panel
            } else {
                theme.background
            })
            .border(
                if focused { 1.5 } else { 1.0 },
                if focused { theme.focus } else { theme.border },
            )
            .accessibility(semantic)
            .key_context("SpinBox")
            .child(dec_btn)
            .child(readout)
            .child(inc_btn);

        if let Some(w) = self.width {
            control_box = control_box.w(w);
        } else if self.width_full {
            control_box = control_box.w_full();
        }
        if let Some(key) = self.key.clone() {
            control_box = control_box.key(key);
        }

        if self.disabled {
            control_box = control_box.cursor(CursorIcon::NotAllowed);
        } else {
            let a11y_model = self.model.clone();
            let a11y_cb = self.on_change.clone();
            let key_model = self.model.clone();
            let key_cb = self.on_change.clone();

            control_box = control_box
                .track_focus(focus_id)
                .on_raw_accessibility_action(false, move |action, window, cx| {
                    let mut changed = false;
                    let mut next = 0.0;
                    match action {
                        A11yActionKind::Increment => {
                            a11y_model.update(cx, |m, cx| {
                                changed = m.increment(cx);
                                next = m.value;
                            });
                        }
                        A11yActionKind::Decrement => {
                            a11y_model.update(cx, |m, cx| {
                                changed = m.decrement(cx);
                                next = m.value;
                            });
                        }
                        A11yActionKind::SetNumericValue { value } if value.is_finite() => {
                            a11y_model.update(cx, |m, cx| {
                                changed = m.set_value(*value, cx);
                                next = m.value;
                            });
                        }
                        A11yActionKind::SetValue(raw) => {
                            let Ok(parsed) = raw.trim().parse::<f64>() else {
                                return false;
                            };
                            if !parsed.is_finite() {
                                return false;
                            }
                            a11y_model.update(cx, |m, cx| {
                                changed = m.set_value(parsed, cx);
                                next = m.value;
                            });
                        }
                        _ => return false,
                    }
                    if changed && let Some(cb) = a11y_cb.as_ref() {
                        cb.invoke(next, None, window, cx);
                    }
                    true
                })
                .on_raw_key_down(move |ev: &KeyDownEvent, control, window, cx| {
                    if control.is_default_prevented() {
                        return;
                    }
                    let mut changed = false;
                    let mut next = 0.0;
                    match ev.key {
                        InputKey::ArrowUp => {
                            key_model.update(cx, |m, cx| {
                                changed = m.increment(cx);
                                next = m.value;
                            });
                        }
                        InputKey::ArrowDown => {
                            key_model.update(cx, |m, cx| {
                                changed = m.decrement(cx);
                                next = m.value;
                            });
                        }
                        InputKey::PageUp => {
                            key_model.update(cx, |m, cx| {
                                changed = m.step_by(10.0, cx);
                                next = m.value;
                            });
                        }
                        InputKey::PageDown => {
                            key_model.update(cx, |m, cx| {
                                changed = m.step_by(-10.0, cx);
                                next = m.value;
                            });
                        }
                        InputKey::Home => {
                            key_model.update(cx, |m, cx| {
                                changed = m.set_value(m.min, cx);
                                next = m.value;
                            });
                        }
                        InputKey::End => {
                            key_model.update(cx, |m, cx| {
                                changed = m.set_value(m.max, cx);
                                next = m.value;
                            });
                        }
                        _ => return,
                    }
                    if changed && let Some(cb) = key_cb.as_ref() {
                        cb.invoke(next, Some(control), window, cx);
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
                .child(text(label.clone()).size(12.5).color(if self.disabled {
                    theme.muted
                } else {
                    theme.text
                }))
                .child(control_box)
                .into_any_element()
        } else {
            control_box.into_any_element()
        }
    }
}

/// Layout state carried by [`SpinBox`].
pub struct SpinBoxLayoutState {
    inner: AnyElement,
}

impl UiElement for SpinBox {
    type RequestLayoutState = SpinBoxLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_element(window, cx);
        let el = inner.request_layout(window, cx);
        (el, SpinBoxLayoutState { inner })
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
    fn model_steps_clamps_and_formats_precision() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| {
            SpinBoxModel::new(1.5, 0.0, 5.0, cx)
                .with_step(0.5, cx)
                .with_precision(2)
        });

        assert_eq!(
            model.read(&cx).map(|m| m.formatted()),
            Some("1.50".to_owned())
        );

        model.update(&mut cx, |m, cx| {
            assert!(m.increment(cx));
            assert_eq!(m.value(), 2.0);
            assert_eq!(m.formatted(), "2.00");
            assert!(m.decrement(cx));
            assert_eq!(m.value(), 1.5);
            assert!(m.set_value(99.0, cx));
            assert_eq!(m.value(), 5.0);
            assert!(!m.increment(cx));
            assert!(!m.set_value(f64::NAN, cx));
        });
    }

    #[test]
    fn spin_box_renders_semantics_and_handles_keys() {
        struct SpinHost {
            model: Entity<SpinBoxModel>,
        }

        impl View for SpinHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                spin_box(&self.model)
                    .key("font-size")
                    .label("Font size")
                    .w(150.0)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| SpinBoxModel::new(14.0, 8.0, 72.0, cx).with_step(2.0, cx));
        let focus = model.read(&cx).expect("model").focus_id();
        let host = cx.new_entity(|_| SpinHost {
            model: model.clone(),
        });
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(240.0, 100.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::SpinButton)
            .expect("spin button node");
        assert_eq!(node.label.as_deref(), Some("Font size"));
        assert_eq!(node.value.as_deref(), Some("14"));
        assert_eq!(
            node.value_range,
            Some(A11yValueRange::stepped(8.0, 72.0, 2.0))
        );

        window.focus(focus);
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::ArrowUp,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).map(|m| m.value()), Some(16.0));

        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::PageUp,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).map(|m| m.value()), Some(36.0));

        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Home,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).map(|m| m.value()), Some(8.0));

        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::End,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        assert_eq!(model.read(&cx).map(|m| m.value()), Some(72.0));
    }

    #[test]
    fn with_step_syncs_signal_and_handles_extreme_and_tiny_ranges() {
        let mut cx = AppContext::new();
        let snapped = cx.new_entity(|cx| SpinBoxModel::new(3.0, 0.0, 10.0, cx).with_step(2.0, cx));
        assert_eq!(snapped.read(&cx).map(SpinBoxModel::value), Some(4.0));
        let sig = snapped.read(&cx).expect("model").value_signal();
        assert_eq!(sig.get(&cx), Some(4.0));

        // Extreme range [-f32::MAX, f32::MAX] stays finite.
        let extreme = cx.new_entity(|cx| {
            SpinBoxModel::new(0.0, -f64::from(f32::MAX), f64::from(f32::MAX), cx)
                .with_step(1e36, cx)
        });
        extreme.update(&mut cx, |m, cx| {
            assert!(m.increment(cx));
            assert!(m.value().is_finite());
            assert!(m.value() > 0.0);
        });

        // Tiny range [0.0, 1e-5] with step 1e-7 actually changes value.
        let tiny = cx.new_entity(|cx| SpinBoxModel::new(0.0, 0.0, 1e-5, cx).with_step(1e-7, cx));
        tiny.update(&mut cx, |m, cx| {
            assert!(m.increment(cx));
            assert!((m.value() - 1e-7).abs() < 1e-12);
            assert!(m.set_value(5e-7, cx));
            assert!((m.value() - 5e-7).abs() < 1e-12);
        });
    }

    #[test]
    fn large_step_exceeding_range_does_not_freeze_spin_box() {
        let mut cx = AppContext::new();
        let model = cx.new_entity(|cx| SpinBoxModel::new(0.0, 0.0, 1.0, cx).with_step(1e9, cx));

        model.update(&mut cx, |m, cx| {
            assert!(m.set_value(1.0, cx), "set_value(max) must not be swallowed");
            assert_eq!(m.value(), 1.0);
            assert!(m.set_value(0.0, cx), "set_value(min) must not be swallowed");
            assert_eq!(m.value(), 0.0);
            assert!(m.increment(cx), "increment must move to max");
            assert_eq!(m.value(), 1.0);
            assert!(m.decrement(cx), "decrement must move back to min");
            assert_eq!(m.value(), 0.0);
        });
    }
}
