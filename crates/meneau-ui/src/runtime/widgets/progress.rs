//! Read-only determinate and indeterminate [`Progress`] bar built on [`UiElement`],
//! [`Div`](crate::runtime::Div), and [`Theme`](meneau_theme::Theme).
//!
//! Features:
//! - Determinate mode (`0.0..=1.0`) with proportional fill, percentage readout,
//!   and [`A11yValueRange`] semantics
//! - Indeterminate busy mode reporting [`AccessibilityRole::ProgressIndicator`]
//!   without a misleading percentage value
//! - Optional visible label and customizable track/fill colors

use meneau_core::{
    A11yValueRange, Accessibility, AccessibilityRole, Color, Element, LayoutNode, Pixels, Rect,
    Scene, px,
};

use crate::runtime::element::{
    AnyElement, InteractKey, IntoUiElement, UiElement, WindowContext, div, text,
};
use crate::runtime::store::{AppContext, SharedString};

const DEFAULT_PROGRESS_WIDTH: f32 = 200.0;
const DEFAULT_PROGRESS_HEIGHT: f32 = 6.0;

/// Creates a determinate [`Progress`] bar for `value` in `0.0..=1.0`.
pub fn progress(value: f32) -> Progress {
    Progress::new(value)
}

/// Creates an indeterminate [`Progress`] bar for work with no known total.
pub fn progress_indeterminate() -> Progress {
    Progress::indeterminate()
}

/// Read-only progress indicator element (`UiElement`).
#[must_use]
pub struct Progress {
    key: Option<InteractKey>,
    value: Option<f32>,
    label: Option<SharedString>,
    description: Option<SharedString>,
    width: Option<Pixels>,
    width_full: bool,
    height: Pixels,
    track_color: Option<Color>,
    fill_color: Option<Color>,
}

impl Progress {
    /// Creates a determinate progress bar clamped to `0.0..=1.0` (`NaN` becomes `0.0`).
    pub fn new(value: f32) -> Self {
        Self {
            key: None,
            value: Some(normalize_fraction(value)),
            label: None,
            description: None,
            width: Some(px(DEFAULT_PROGRESS_WIDTH)),
            width_full: false,
            height: px(DEFAULT_PROGRESS_HEIGHT),
            track_color: None,
            fill_color: None,
        }
    }

    /// Creates an indeterminate progress bar with no numeric percentage value.
    pub fn indeterminate() -> Self {
        Self {
            key: None,
            value: None,
            label: None,
            description: None,
            width: Some(px(DEFAULT_PROGRESS_WIDTH)),
            width_full: false,
            height: px(DEFAULT_PROGRESS_HEIGHT),
            track_color: None,
            fill_color: None,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets an optional visible and accessible label rendered above the bar.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets an optional accessible description.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets the fixed logical width of the bar (defaults to `200.0` px).
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        let safe = sanitize_dimension(width.into().get(), DEFAULT_PROGRESS_WIDTH);
        self.width = Some(px(safe));
        self.width_full = false;
        self
    }

    /// Stretches the bar width to 100% of its parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_full = true;
        self
    }

    /// Sets the logical height of the bar track (defaults to `6.0` px).
    pub fn h(mut self, height: impl Into<Pixels>) -> Self {
        let safe = sanitize_dimension(height.into().get(), DEFAULT_PROGRESS_HEIGHT);
        self.height = px(safe);
        self
    }

    /// Overrides the track background color (defaults to `theme.border`).
    pub fn track_color(mut self, color: Color) -> Self {
        self.track_color = Some(color);
        self
    }

    /// Overrides the filled segment color (defaults to `theme.accent`).
    pub fn fill_color(mut self, color: Color) -> Self {
        self.fill_color = Some(color);
        self
    }

    fn build_element(&self, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let height = self.height.get().max(1.0);
        let radius = height * 0.5;
        let track_bg = self.track_color.unwrap_or(theme.border);
        let fill_bg = self.fill_color.unwrap_or(theme.accent);

        let mut semantic = Accessibility::new(AccessibilityRole::ProgressIndicator);
        if let Some(label) = self.label.as_ref() {
            semantic = semantic.label(label.as_str());
        }
        if let Some(desc) = self.description.as_ref() {
            semantic = semantic.description(desc.as_str());
        }

        let percentage_text = if let Some(fraction) = self.value {
            let pct = (fraction * 100.0).round() as i32;
            let text_val = format!("{pct}%");
            semantic = semantic
                .value(text_val.as_str())
                .numeric_value(f64::from(fraction))
                .value_range(A11yValueRange::new(0.0, 1.0));
            Some(text_val)
        } else {
            None
        };

        let mut track = div()
            .flex_row()
            .items_center()
            .h(px(height))
            .rounded(radius)
            .clip()
            .flex_shrink(0.0)
            .bg(track_bg)
            .accessibility(semantic);

        if let Some(w) = self.width {
            track = track.w(w);
        } else if self.width_full {
            track = track.w_full();
        }
        if let Some(key) = self.key.clone() {
            track = track.key(key);
        }

        if let Some(fraction) = self.value {
            track = track.child(
                div()
                    .w_fraction(fraction)
                    .h_full()
                    .rounded(radius)
                    .flex_shrink(0.0)
                    .bg(fill_bg),
            );
        } else {
            track = track.justify_center().child(
                div()
                    .w_fraction(0.35)
                    .h_full()
                    .rounded(radius)
                    .flex_shrink(0.0)
                    .bg(fill_bg),
            );
        }

        if let Some(label) = self.label.as_ref() {
            let mut header = div()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(text(label.clone()).size(12.5).color(theme.text));
            if let Some(pct) = percentage_text {
                header = header.child(text(pct).size(12.0).color(theme.muted));
            }
            let mut wrapper = div().flex_col().gap(4.0);
            if let Some(w) = self.width {
                wrapper = wrapper.w(w);
            } else if self.width_full {
                wrapper = wrapper.w_full();
            }
            wrapper.child(header).child(track).into_any_element()
        } else {
            track.into_any_element()
        }
    }
}

fn normalize_fraction(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn sanitize_dimension(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        fallback
    }
}

/// Layout state carried by [`Progress`].
pub struct ProgressLayoutState {
    inner: AnyElement,
}

impl UiElement for Progress {
    type RequestLayoutState = ProgressLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_element(cx);
        let el = inner.request_layout(window, cx);
        (el, ProgressLayoutState { inner })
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
    use meneau_core::Size;

    #[test]
    fn determinate_progress_exposes_percentage_and_range() {
        struct DeterminateHost;
        impl View for DeterminateHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                progress(0.42)
                    .key("build-progress")
                    .label("Building")
                    .w(240.0)
                    .h(8.0)
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let host = cx.new_entity(|_| DeterminateHost);
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(320.0, 120.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::ProgressIndicator)
            .expect("progress node");
        assert_eq!(node.label.as_deref(), Some("Building"));
        assert_eq!(node.value.as_deref(), Some("42%"));
        assert_eq!(node.value_range, Some(A11yValueRange::new(0.0, 1.0)));
    }

    #[test]
    fn indeterminate_progress_omits_percentage_and_range() {
        struct IndeterminateHost;
        impl View for IndeterminateHost {
            fn view(&self, _ui: &Ui<'_, Self>) -> Node {
                progress_indeterminate()
                    .key("indexing")
                    .label("Indexing")
                    .into_node()
            }
        }

        let mut cx = AppContext::new();
        let host = cx.new_entity(|_| IndeterminateHost);
        let root = AnyView::from_view(host);
        let mut window = WindowContext::new(Size::new(320.0, 120.0), 1.0);
        let _scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

        let a11y = window.accessibility().expect("a11y tree");
        let node = a11y
            .root
            .iter()
            .find(|n| n.role == AccessibilityRole::ProgressIndicator)
            .expect("progress node");
        assert_eq!(node.label.as_deref(), Some("Indexing"));
        assert_eq!(node.value, None);
        assert_eq!(node.value_range, None);
    }

    #[test]
    fn non_finite_and_out_of_range_values_are_clamped() {
        assert_eq!(normalize_fraction(f32::NAN), 0.0);
        assert_eq!(normalize_fraction(f32::INFINITY), 0.0);
        assert_eq!(normalize_fraction(-0.5), 0.0);
        assert_eq!(normalize_fraction(2.5), 1.0);
    }
}
