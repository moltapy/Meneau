//! First-class [`TextElement`] (`text()`) with Flexbox layout, clipping, opacity, and selection.

use std::sync::Arc;

#[cfg(doc)]
use meneau_core::SceneCommand;
use meneau_core::{
    Color, Element, FallbackReason, LayoutNode, Length, Pixels, Rect, Scene, SceneTextRun,
    TextStyleSpan,
};
#[cfg(doc)]
use meneau_theme::Theme;

use crate::runtime::store::{AppContext, Entity, Reactive, SharedString};

use super::WindowContext;
use super::any::UiElement;

/// Creates a first-class [`TextElement`] that measures itself and renders
/// directly into [`SceneCommand::Text`].
pub fn text(content: impl Into<Reactive<SharedString>>) -> TextElement {
    TextElement::new(content)
}

/// First-class text element that participates natively in Flexbox layout,
/// rounded-corner clipping, opacity groups, and Z-order.
#[must_use]
pub struct TextElement {
    content: Reactive<SharedString>,
    color: Option<Reactive<Color>>,
    font_family: Option<String>,
    font_size: f32,
    line_height: f32,
    weight: u16,
    italic: bool,
    decoration: meneau_core::TextDecoration,
    underline: bool,
    strikethrough: bool,
    wrap: bool,
    truncate: bool,
    spans: Vec<TextStyleSpan>,
    selectable: Option<Entity<crate::runtime::widgets::selection::TextSelectionModel>>,
}

impl TextElement {
    /// Creates a new text element from a static string or [`Signal`](crate::runtime::Signal).
    pub fn new(content: impl Into<Reactive<SharedString>>) -> Self {
        Self {
            content: content.into(),
            color: None,
            font_family: None,
            font_size: 14.0,
            line_height: 0.0,
            weight: 400,
            italic: false,
            decoration: Default::default(),
            underline: false,
            strikethrough: false,
            wrap: false,
            truncate: false,
            spans: Vec::new(),
            selectable: None,
        }
    }

    /// Sets a paint-only decoration without reflow.
    pub fn decoration(mut self, decoration: meneau_core::TextDecoration) -> Self {
        self.decoration = decoration;
        self
    }

    /// Sets static or signal-bound text color (defaults to global [`Theme::text`]).
    pub fn color(mut self, color: impl Into<Reactive<Color>>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Sets logical font size.
    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.font_size = size.into().get();
        self
    }

    /// Sets logical line height.
    pub fn line_height(mut self, height: impl Into<Pixels>) -> Self {
        self.line_height = height.into().get();
        self
    }

    /// Sets OpenType weight (`1..=1000`).
    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    /// Uses medium weight (`500`).
    pub fn medium(mut self) -> Self {
        self.weight = 500;
        self
    }

    /// Uses semibold weight (`600`).
    pub fn semibold(mut self) -> Self {
        self.weight = 600;
        self
    }

    /// Uses bold weight (`700`).
    pub fn bold(mut self) -> Self {
        self.weight = 700;
        self
    }

    /// Enables italic style.
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Uses monospace font family.
    pub fn monospace(mut self) -> Self {
        self.font_family = Some("monospace".to_owned());
        self
    }

    /// Sets an explicit font family name.
    pub fn family(mut self, family: impl Into<String>) -> Self {
        self.font_family = Some(family.into());
        self
    }

    /// Enables soft wrapping within the laid-out width.
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self.truncate = false;
        self
    }

    /// Enables single-line ellipsis truncation (`…`) within the laid-out width,
    /// preventing text from overflowing into adjacent flex siblings.
    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self.wrap = false;
        self
    }

    /// Adds a styled sub-range span.
    pub fn span(mut self, span: TextStyleSpan) -> Self {
        self.spans.push(span);
        self
    }

    /// Replaces the styled sub-range spans for this text run (e.g. syntax highlighting).
    pub fn spans(mut self, spans: Vec<TextStyleSpan>) -> Self {
        self.spans = spans;
        self
    }

    /// Enables pointer drag-selection within a shared [`TextSelectionModel`](crate::runtime::TextSelectionModel).
    pub fn selectable(
        mut self,
        model: &Entity<crate::runtime::widgets::selection::TextSelectionModel>,
    ) -> Self {
        self.selectable = Some(model.clone());
        self
    }
}

impl UiElement for TextElement {
    type RequestLayoutState = SharedString;
    type PrepaintState = Option<usize>;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        if let Some(id) = self.content.signal_id() {
            window.bind_layout(id, FallbackReason::TextChanged);
        }
        let resolved = self.content.resolve(cx, SharedString::empty());
        let scale = cx.text_scale();
        let font_size = self.font_size * scale;
        let line_height = if self.line_height > 0.0 {
            self.line_height * scale
        } else {
            0.0
        };
        let mut el = Element::text(resolved.as_str())
            .font_size(font_size)
            .font_weight(self.weight)
            .italic(self.italic)
            .wrap_text(self.wrap)
            .truncate_text(self.truncate);
        if line_height > 0.0 {
            el = el.line_height(line_height);
        }
        if let Some(ref fam) = self.font_family {
            el = el.font_family(fam.clone());
        }
        if self.wrap || self.truncate {
            el.style.min_width = Length::Px(0.0);
            el.style.max_width = Length::Percent(1.0);
            el.style.flex_shrink = 1.0;
        }
        if self.wrap && self.selectable.is_some() && !resolved.is_empty() {
            window.request_wrapped_geometry_for(resolved.as_str());
        }
        if self.truncate && !resolved.is_empty() {
            window.mark_has_truncated_text();
        }
        (el, resolved)
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        _node: &LayoutNode,
        resolved: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        if !resolved.is_empty() {
            window.semantic_label(bounds, resolved.as_str());
        }
        let model = self.selectable.as_ref()?;
        if resolved.is_empty() {
            return None;
        }
        let clip = window.current_clip();
        let scale = cx.text_scale();
        let font_size = self.font_size * scale;
        let line_height = if self.line_height > 0.0 {
            self.line_height * scale
        } else {
            font_size * 1.4
        };
        let shaped = if self.wrap && !bounds.intersect(clip).is_empty() {
            window.wrapped_shape(
                resolved.as_str(),
                font_size,
                self.weight,
                self.italic,
                self.font_family.as_deref(),
                bounds.width,
            )
        } else {
            None
        };
        let frame_id = window.frame_id();
        let mut block_id = 0usize;
        model.update(cx, |m, _mcx| {
            block_id = m.register_block(
                frame_id,
                bounds,
                clip,
                resolved.clone(),
                shaped,
                font_size,
                line_height,
                self.wrap,
            );
        });
        crate::runtime::widgets::selection::push_selectable_hit_node(model.clone(), bounds, window);
        Some(block_id)
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        resolved: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if bounds.is_empty() || resolved.is_empty() {
            return;
        }
        let active_clip = window.current_clip();
        let text_cull_margin = 16.0;
        if bounds.bottom() < active_clip.y - text_cull_margin
            || bounds.y > active_clip.bottom() + text_cull_margin
            || bounds.right() < active_clip.x - text_cull_margin
            || bounds.x > active_clip.right() + text_cull_margin
        {
            return;
        }
        if let (Some(model), Some(block_id)) = (self.selectable.as_ref(), *prepaint) {
            crate::runtime::widgets::selection::paint_selection_highlights(
                model, block_id, window, cx, scene,
            );
        }
        if let Some(id) = self.color.as_ref().and_then(Reactive::signal_id) {
            window.bind_layout(id, FallbackReason::UnsupportedBinding);
        }
        let default_color = cx.theme().text;
        let color = self
            .color
            .as_ref()
            .map(|c| c.resolve(cx, default_color))
            .unwrap_or(default_color);
        if color.a == 0 {
            return;
        }
        let scale = cx.text_scale();
        let font_size = self.font_size * scale;
        let line_height = if self.line_height > 0.0 {
            self.line_height * scale
        } else {
            font_size * 1.4
        };
        let run_bounds = if self.wrap
            && window.is_interactive_resizing()
            && let Some(hint_w) = window.wrapped_hint_width(
                resolved.as_str(),
                font_size,
                line_height,
                self.weight,
                self.italic,
                self.font_family.as_deref(),
            ) {
            Rect::new(bounds.x, bounds.y, hint_w, bounds.height)
        } else {
            bounds
        };
        let display_text: &str = if self.truncate {
            window
                .truncated_text(node.id)
                .map_or(resolved.as_str(), SharedString::as_str)
        } else {
            resolved.as_str()
        };
        if self.truncate {
            scene.push_clip(bounds);
        }
        let mut run = SceneTextRun::new(run_bounds, Arc::from(display_text), color);
        run.decoration = self.decoration;
        run.font_family = self.font_family.clone();
        run.font_size = font_size;
        run.line_height = line_height;
        run.weight = self.weight;
        run.italic = self.italic;
        run.underline = self.underline;
        run.strikethrough = self.strikethrough;
        run.wrap = self.wrap;
        run.spans = if self.truncate && display_text != resolved.as_str() {
            Vec::new()
        } else {
            self.spans.clone()
        };
        scene.push_text(run);
        if self.truncate {
            scene.pop_clip();
        }
    }
}
