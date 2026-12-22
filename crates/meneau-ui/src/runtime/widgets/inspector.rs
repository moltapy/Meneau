//! Theme-aware two-column key/value property [`Inspector`] built on [`UiElement`].
//!
//! Renders structured property rows and section headings using [`div`] and [`text`]
//! with semantic `Group`, `Heading`, and `ListItem` accessibility metadata.

use meneau_core::{
    Accessibility, AccessibilityRole, Edges, Element, LayoutNode, Pixels, Rect, Scene, px,
};

use crate::runtime::element::{
    AnyElement, InteractKey, IntoUiElement, UiElement, WindowContext, div, text,
};
use crate::runtime::store::{AppContext, SharedString};

const DEFAULT_LABEL_WIDTH: f32 = 120.0;

/// One property entry or section heading inside an [`Inspector`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct InspectorRow {
    label: SharedString,
    value: SharedString,
    section: bool,
}

impl InspectorRow {
    /// Creates a key/value property row with `label` and `value`.
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            section: false,
        }
    }

    /// Creates a section heading row with `title`.
    pub fn heading(title: impl Into<SharedString>) -> Self {
        Self {
            label: title.into(),
            value: SharedString::empty(),
            section: true,
        }
    }

    /// Marks whether this row renders as a section heading instead of a key/value pair.
    pub fn section(mut self, section: bool) -> Self {
        self.section = section;
        self
    }

    /// Returns the row label or section title.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// Returns the property value (empty for section headings).
    pub fn value(&self) -> &SharedString {
        &self.value
    }

    /// Returns whether this row is a section heading.
    pub const fn is_section(&self) -> bool {
        self.section
    }
}

/// Creates an empty two-column property [`Inspector`].
pub fn inspector() -> Inspector {
    Inspector::new()
}

/// Two-column key/value property inspector element (`UiElement`).
#[must_use]
pub struct Inspector {
    key: Option<InteractKey>,
    title: Option<SharedString>,
    rows: Vec<InspectorRow>,
    label_width: f32,
    width: Option<Pixels>,
    width_full: bool,
}

impl Default for Inspector {
    fn default() -> Self {
        Self::new()
    }
}

impl Inspector {
    /// Creates an empty inspector with the default label column width (`120.0` px).
    pub fn new() -> Self {
        Self {
            key: None,
            title: None,
            rows: Vec::new(),
            label_width: DEFAULT_LABEL_WIDTH,
            width: None,
            width_full: false,
        }
    }

    /// Sets a stable identity for input and semantic automation.
    pub fn key(mut self, key: impl Into<InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets an accessible name for the inspector group.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Appends a single key/value property row.
    pub fn row(mut self, label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        self.rows.push(InspectorRow::new(label, value));
        self
    }

    /// Appends a section heading row.
    pub fn section(mut self, title: impl Into<SharedString>) -> Self {
        self.rows.push(InspectorRow::heading(title));
        self
    }

    /// Appends multiple [`InspectorRow`] entries.
    pub fn rows(mut self, rows: impl IntoIterator<Item = InspectorRow>) -> Self {
        self.rows.extend(rows);
        self
    }

    /// Sets the logical width of the left label column in pixels (defaults to `120.0`).
    pub fn label_width(mut self, width: f32) -> Self {
        self.label_width = if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Sets a fixed logical width for the inspector container.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self.width_full = false;
        self
    }

    /// Stretches the inspector container width to 100% of parent.
    pub fn w_full(mut self) -> Self {
        self.width = None;
        self.width_full = true;
        self
    }

    fn build_inspector(&self, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let mut children: Vec<AnyElement> = Vec::with_capacity(self.rows.len());

        for (index, row) in self.rows.iter().enumerate() {
            if row.section {
                let top_pad = if index == 0 { 2.0 } else { 10.0 };
                let heading = div()
                    .accessibility(
                        Accessibility::new(AccessibilityRole::Heading).label(row.label.as_str()),
                    )
                    .w_full()
                    .padding(Edges::new(top_pad, 6.0, 4.0, 6.0))
                    .border_widths(Edges::new(0.0, 0.0, 1.0, 0.0), theme.border)
                    .child(
                        text(row.label.clone())
                            .size(11.5)
                            .semibold()
                            .truncate()
                            .color(theme.muted),
                    );
                children.push(heading.into_any_element());
            } else {
                let entry = div()
                    .accessibility(
                        Accessibility::new(AccessibilityRole::ListItem)
                            .label(row.label.as_str())
                            .value(row.value.as_str()),
                    )
                    .flex_row()
                    .items_center()
                    .gap(8.0)
                    .w_full()
                    .px(6.0)
                    .py(4.0)
                    .rounded(4.0)
                    .hover_bg(theme.hover)
                    .child(
                        div().w(px(self.label_width)).flex_shrink(0.0).clip().child(
                            text(row.label.clone())
                                .size(12.5)
                                .truncate()
                                .color(theme.muted),
                        ),
                    )
                    .child(
                        div().flex_1().clip().child(
                            text(row.value.clone())
                                .size(12.5)
                                .truncate()
                                .color(theme.text),
                        ),
                    );
                children.push(entry.into_any_element());
            }
        }

        let mut semantic = Accessibility::new(AccessibilityRole::Group);
        if let Some(ref title) = self.title {
            semantic = semantic.label(title.as_str());
        }

        let mut root = div()
            .flex_col()
            .gap(2.0)
            .p(8.0)
            .bg(theme.panel)
            .border(1.0, theme.border)
            .rounded(6.0)
            .accessibility(semantic)
            .children(children);

        if let Some(key) = self.key.clone() {
            root = root.key(key);
        }
        if let Some(w) = self.width {
            root = root.w(w);
        } else if self.width_full {
            root = root.w_full();
        }

        root.into_any_element()
    }
}

/// Layout state carried by [`Inspector`].
pub struct InspectorLayoutState {
    inner: AnyElement,
}

impl UiElement for Inspector {
    type RequestLayoutState = InspectorLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_inspector(cx);
        let el = inner.request_layout(window, cx);
        (el, InspectorLayoutState { inner })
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
    use meneau_core::Size;

    #[test]
    fn builds_sections_and_property_rows() {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(320.0, 240.0), 1.0);
        let mut panel = inspector()
            .key("props")
            .title("Properties")
            .label_width(110.0)
            .section("Layout")
            .row("Width", "320 px")
            .row("Height", "240 px")
            .rows([
                InspectorRow::new("Transform", "").section(true),
                InspectorRow::new("Scale", "1.0x"),
            ])
            .w(280.0);

        let (el, _state) = panel.request_layout(&mut window, &mut cx);
        assert_eq!(el.children.len(), 5);
    }

    #[test]
    fn inspector_row_accessors_reflect_builder_state() {
        let row = InspectorRow::new("Opacity", "100%");
        assert_eq!(row.label().as_str(), "Opacity");
        assert_eq!(row.value().as_str(), "100%");
        assert!(!row.is_section());

        let section = InspectorRow::new("Appearance", "").section(true);
        assert!(section.is_section());
    }
}
