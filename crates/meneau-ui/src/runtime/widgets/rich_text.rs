//! Multi-span styled [`RichText`] built natively on [`UiElement`] and
//! [`SceneTextRun`].
//!
//! Each [`RichSpan`] contributes text and optional style overrides (color,
//! weight, italic, underline, strikethrough, highlight background, and link
//! target). At paint time [`RichText`] emits a single [`SceneTextRun`] with
//! exact UTF-8 byte ranges in [`SceneTextRun::spans`], so rich text participates
//! natively in Flexbox layout, rounded-corner clipping, opacity groups, and
//! z-order without external text bookkeeping.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use meneau_core::{
    Color, CursorIcon, Element, LayoutNode, Pixels, PointerButton, Rect, Scene, SceneTextRun,
    TextStyleSpan,
};
use meneau_text::WrappedLine;

use super::selection::{TextSelectionModel, paint_selection_highlights, push_selectable_hit_node};
use crate::runtime::element::{ClickEvent, HitNode, UiElement, WindowContext};
use crate::runtime::store::{AppContext, Entity, SharedString};
use crate::runtime::transaction::UiAction;

type LinkHandler = Rc<RefCell<dyn FnMut(&str, &mut WindowContext, &mut AppContext)>>;

#[derive(Clone)]
enum RichLinkHandler {
    Legacy(LinkHandler),
    Action(UiAction<SharedString>),
}

impl RichLinkHandler {
    fn invoke(
        &self,
        url: &SharedString,
        control: Option<&mut crate::runtime::element::EventControl>,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        match self {
            Self::Legacy(cb) => {
                if let Ok(mut f) = cb.try_borrow_mut() {
                    f(url.as_str(), window, cx);
                }
            }
            Self::Action(action) => {
                action.dispatch_widget(url, false, control, window, cx);
            }
        }
    }
}

/// One styled inline text segment inside a [`RichText`] element.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct RichSpan {
    /// Text content of this segment.
    pub text: SharedString,
    /// Optional foreground color override.
    pub color: Option<Color>,
    /// Optional OpenType font weight override (`1..=1000`).
    pub weight: Option<u16>,
    /// Optional italic override.
    pub italic: Option<bool>,
    /// Optional underline override.
    pub underline: Option<bool>,
    /// Optional strikethrough override.
    pub strikethrough: Option<bool>,
    /// Optional inline highlight background color.
    pub background: Option<Color>,
    /// Optional link target (URL or application identifier).
    pub link: Option<SharedString>,
}

impl RichSpan {
    /// Creates a plain unstyled text span.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            color: None,
            weight: None,
            italic: None,
            underline: None,
            strikethrough: None,
            background: None,
            link: None,
        }
    }

    /// Sets the foreground color for this span.
    pub const fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Sets bold font weight (`700`) for this span.
    pub const fn bold(mut self) -> Self {
        self.weight = Some(700);
        self
    }

    /// Sets an explicit OpenType font weight (`1..=1000`).
    pub const fn weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight);
        self
    }

    /// Enables italic styling for this span.
    pub const fn italic(mut self) -> Self {
        self.italic = Some(true);
        self
    }

    /// Enables underline decoration for this span.
    pub const fn underline(mut self) -> Self {
        self.underline = Some(true);
        self
    }

    /// Enables strikethrough decoration for this span.
    pub const fn strikethrough(mut self) -> Self {
        self.strikethrough = Some(true);
        self
    }

    /// Sets an inline background highlight color behind this span.
    pub const fn bg(mut self, color: Color) -> Self {
        self.background = Some(color);
        self
    }

    /// Marks this span as a clickable link targeting `url`.
    pub fn link(mut self, url: impl Into<SharedString>) -> Self {
        self.link = Some(url.into());
        self.underline = Some(true);
        self
    }

    fn has_style_override(&self) -> bool {
        self.color.is_some()
            || self.weight.is_some()
            || self.italic.is_some()
            || self.underline.is_some()
            || self.strikethrough.is_some()
            || self.background.is_some()
    }
}

/// One link span of a [`RichText`] paragraph.
#[derive(Clone, Debug)]
struct LinkSpan {
    /// UTF-8 byte range of the link text inside the combined paragraph.
    range: std::ops::Range<usize>,
    /// Target the span reports when clicked.
    url: SharedString,
}

/// One rectangular clickable segment of a link.
///
/// A link that wraps across several visual rows produces one segment per row,
/// so a click in the middle of a paragraph only reaches a link when it lands on
/// the link's own text.
#[derive(Clone, Debug)]
struct LinkSegment {
    span_start: usize,
    label: SharedString,
    rect: Rect,
    url: SharedString,
}

/// Layout state computed for [`RichText`].
pub struct RichTextLayoutState {
    combined: String,
    style_spans: Vec<TextStyleSpan>,
    links: Vec<LinkSpan>,
}

/// Multi-span styled text element built directly on [`UiElement`] and [`SceneTextRun`].
#[must_use]
pub struct RichText {
    link_prefix: Option<crate::runtime::InteractKey>,
    key: Option<crate::runtime::InteractKey>,
    spans: Vec<RichSpan>,
    color: Option<Color>,
    font_family: Option<String>,
    font_size: f32,
    line_height: f32,
    weight: u16,
    italic: bool,
    wrap: bool,
    on_link: Option<RichLinkHandler>,
    selectable: Option<Entity<TextSelectionModel>>,
}

/// Creates a new empty [`RichText`] element.
pub fn rich_text() -> RichText {
    RichText::new()
}

impl Default for RichText {
    fn default() -> Self {
        Self::new()
    }
}

impl RichText {
    /// Stable identity within this window. Links use the key followed by /link/ and the target URL.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self.link_prefix = self.key.clone();
        self
    }

    pub(super) fn link_prefix(mut self, key: crate::runtime::InteractKey) -> Self {
        self.link_prefix = Some(key);
        self
    }

    /// Creates a new empty [`RichText`] element with wrapping enabled by default.
    pub fn new() -> Self {
        Self {
            key: None,
            link_prefix: None,
            spans: Vec::new(),
            color: None,
            font_family: None,
            font_size: 14.0,
            line_height: 0.0,
            weight: 400,
            italic: false,
            wrap: true,
            on_link: None,
            selectable: None,
        }
    }

    /// Appends one styled [`RichSpan`].
    pub fn span(mut self, span: RichSpan) -> Self {
        self.spans.push(span);
        self
    }

    /// Appends a plain text segment.
    pub fn push_str(mut self, text: impl Into<SharedString>) -> Self {
        self.spans.push(RichSpan::new(text));
        self
    }

    /// Appends multiple styled spans.
    pub fn spans(mut self, spans: impl IntoIterator<Item = RichSpan>) -> Self {
        self.spans.extend(spans);
        self
    }

    /// Sets the base foreground color (defaults to global [`Theme::text`](meneau_theme::Theme::text)).
    pub const fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Sets the base logical font size.
    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.font_size = size.into().get();
        self
    }

    /// Sets the logical line height (`0.0` computes `1.4 × font_size`).
    pub fn line_height(mut self, height: impl Into<Pixels>) -> Self {
        self.line_height = height.into().get();
        self
    }

    /// Sets the base OpenType font weight (`1..=1000`).
    pub const fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    /// Sets base medium weight (`500`).
    pub const fn medium(mut self) -> Self {
        self.weight = 500;
        self
    }

    /// Sets base semibold weight (`600`).
    pub const fn semibold(mut self) -> Self {
        self.weight = 600;
        self
    }

    /// Sets base bold weight (`700`).
    pub const fn bold(mut self) -> Self {
        self.weight = 700;
        self
    }

    /// Enables base italic style.
    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Sets the font family name.
    pub fn family(mut self, family: impl Into<String>) -> Self {
        self.font_family = Some(family.into());
        self
    }

    /// Uses a monospace font family.
    pub fn monospace(mut self) -> Self {
        self.font_family = Some("monospace".to_owned());
        self
    }

    /// Controls soft wrapping within the laid-out width (defaults to `true`).
    pub const fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    /// Registers a callback invoked when a link span inside this rich text is clicked.
    pub fn on_link(
        mut self,
        handler: impl FnMut(&str, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_link = Some(RichLinkHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked with the link target when a link span is clicked.
    pub fn on_link_action(mut self, action: UiAction<SharedString>) -> Self {
        self.on_link = Some(RichLinkHandler::Action(action));
        self
    }

    /// Enables pointer drag-selection within a shared [`TextSelectionModel`].
    pub fn selectable(mut self, model: &Entity<TextSelectionModel>) -> Self {
        self.selectable = Some(model.clone());
        self
    }

    /// Returns the combined plain text of all spans.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for span in &self.spans {
            out.push_str(span.text.as_str());
        }
        out
    }

    /// Returns a slice of the authored spans.
    pub fn span_list(&self) -> &[RichSpan] {
        &self.spans
    }
}

impl UiElement for RichText {
    type RequestLayoutState = RichTextLayoutState;
    type PrepaintState = Option<usize>;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let accent = cx.theme().accent;
        let mut combined = String::new();
        let mut style_spans = Vec::new();
        let mut links = Vec::new();
        for span in &self.spans {
            let start = combined.len();
            combined.push_str(span.text.as_str());
            let end = combined.len();
            if let Some(ref url) = span.link
                && end > start
            {
                links.push(LinkSpan {
                    range: start..end,
                    url: url.clone(),
                });
            }
            if end > start && (span.has_style_override() || span.link.is_some()) {
                style_spans.push(TextStyleSpan {
                    range: start..end,
                    color: span.color.or_else(|| span.link.as_ref().map(|_| accent)),
                    weight: span.weight,
                    italic: span.italic,
                    underline: span.underline,
                    strikethrough: span.strikethrough,
                    background: span.background,
                });
            }
        }
        let scale = cx.text_scale();
        let font_size = self.font_size * scale;
        let scaled_line_height = if self.line_height > 0.0 {
            self.line_height * scale
        } else {
            0.0
        };
        let mut el = Element::text(combined.as_str())
            .font_size(font_size)
            .font_weight(self.weight)
            .italic(self.italic)
            .wrap_text(self.wrap);
        if scaled_line_height > 0.0 {
            el = el.line_height(scaled_line_height);
        }
        if let Some(ref family) = self.font_family {
            el = el.font_family(family.clone());
        }
        if self.wrap {
            el.style.min_width = meneau_core::Length::Px(0.0);
            el.style.max_width = meneau_core::Length::Percent(1.0);
            el.style.flex_shrink = 1.0;
        }
        if self.wrap
            && ((self.on_link.is_some() && !links.is_empty())
                || (self.selectable.is_some() && !combined.is_empty()))
        {
            // Ask the frame to shape this paragraph once its width is known, so
            // prepaint can place link hitboxes and exact selection geometry.
            window.request_wrapped_geometry_for(&combined);
        }
        (
            el,
            RichTextLayoutState {
                combined,
                style_spans,
                links,
            },
        )
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        _node: &LayoutNode,
        layout_state: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        let clip = window.current_clip();
        let scale = cx.text_scale();
        let font_size = self.font_size * scale;
        let line_height = if self.line_height > 0.0 {
            self.line_height * scale
        } else {
            font_size * 1.4
        };

        if let Some(key) = self.key.clone() {
            window.keyed_label(bounds, &layout_state.combined, Some(key));
        }
        let mut block_id = None;
        if let Some(ref model) = self.selectable
            && !layout_state.combined.is_empty()
        {
            let shaped = if self.wrap && !bounds.intersect(clip).is_empty() {
                window.wrapped_shape(
                    &layout_state.combined,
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
            let mut registered = 0usize;
            model.update(cx, |m, _mcx| {
                registered = m.register_block(
                    frame_id,
                    bounds,
                    clip,
                    SharedString::from(layout_state.combined.as_str()),
                    shaped,
                    font_size,
                    line_height,
                    self.wrap,
                );
            });
            // Push paragraph selection hit node BEFORE link nodes so links
            // stay directly clickable on top of selectable text.
            push_selectable_hit_node(model.clone(), bounds, window);
            block_id = Some(registered);
        }

        let Some(handler) = self.on_link.clone() else {
            return block_id;
        };
        if bounds.is_empty() || layout_state.links.is_empty() {
            return block_id;
        }
        let segments = link_segments(
            &layout_state.combined,
            &layout_state.links,
            bounds,
            font_size,
            line_height,
            self.weight,
            self.italic,
            self.font_family.as_deref(),
            self.wrap,
            window,
        );
        // A paragraph can sit inside a clipped or scrolled ancestor, so the
        // clip is the window's current one rather than the paragraph's own box:
        // a link scrolled out of view must not stay clickable where it used to
        // be drawn.
        let parent = window.hit_parent();
        // A wrapped link has many pointer targets but a single authored locator.
        let mut visible_spans = std::collections::HashSet::new();
        for segment in segments {
            if segment.rect.intersect(clip).is_empty() {
                continue;
            }
            let url = segment.url;
            let handler = handler.clone();
            let hit = HitNode {
                meta: crate::runtime::element::NodeMeta::default()
                    .key(
                        self.link_prefix
                            .as_ref()
                            .filter(|_| visible_spans.insert(segment.span_start))
                            .map(|key| format!("{}/link/{}", key.as_str(), url.as_str()).into()),
                    )
                    .semantic(
                        meneau_core::Accessibility::new(meneau_core::AccessibilityRole::Link)
                            .label(segment.label.as_str()),
                    ),
                parent,
                bounds: segment.rect,
                clip,
                cursor: Some(CursorIcon::Pointer),
                focus_id: None,
                key_context: None,
                on_mouse_down_capture: None,
                on_mouse_down: None,
                on_mouse_move: None,
                on_mouse_up: None,
                on_click: Some(Box::new(move |ev: &ClickEvent, control, window, cx| {
                    if ev.button == PointerButton::Left {
                        handler.invoke(&url, Some(control), window, cx);
                        control.stop_propagation();
                    }
                })),
                on_scroll: None,
                on_key_down_capture: None,
                on_key_down: None,
                on_text_input: None,
                on_ime: None,
                action_handlers: HashMap::new(),
            };
            window.push_hit_node(hit);
            window.pop_hit_node();
        }
        block_id
    }

    fn paint(
        &mut self,
        bounds: Rect,
        _node: &LayoutNode,
        layout_state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        if bounds.is_empty() || layout_state.combined.is_empty() {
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
            paint_selection_highlights(model, block_id, window, cx, scene);
        }
        let color = self.color.unwrap_or_else(|| cx.theme().text);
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
                layout_state.combined.as_str(),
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
        let mut run =
            SceneTextRun::new(run_bounds, Arc::from(layout_state.combined.as_str()), color);
        run.font_family = self.font_family.clone();
        run.font_size = font_size;
        run.line_height = line_height;
        run.weight = self.weight;
        run.italic = self.italic;
        run.wrap = self.wrap;
        run.spans = layout_state.style_spans.clone();
        scene.push_text(run);
    }
}

/// Computes one clickable rectangle per link span and visual row.
///
/// Uses the shaped paragraph when the frame produced one, and otherwise
/// estimates the rows and advances from monospace metrics so the result is still
/// per link instead of one box for the whole paragraph.
#[allow(clippy::too_many_arguments)]
fn link_segments(
    combined: &str,
    links: &[LinkSpan],
    bounds: Rect,
    font_size: f32,
    line_height: f32,
    weight: u16,
    italic: bool,
    font_family: Option<&str>,
    wrap: bool,
    window: &WindowContext,
) -> Vec<LinkSegment> {
    let shaped = if wrap {
        window.wrapped_shape(
            combined,
            font_size,
            weight,
            italic,
            font_family,
            bounds.width,
        )
    } else {
        None
    };
    match shaped {
        Some(line) => link_segments_from_rows(combined, links, bounds, &line),
        None => link_segments_estimated(combined, links, bounds, font_size, line_height, wrap),
    }
}

/// Splits each link into per-row rectangles using shaped glyph positions.
fn link_segments_from_rows(
    combined: &str,
    links: &[LinkSpan],
    bounds: Rect,
    line: &WrappedLine,
) -> Vec<LinkSegment> {
    let mut segments = Vec::new();
    for link in links {
        for row in &line.rows {
            let start = link.range.start.max(row.range.start);
            let end = link.range.end.min(row.range.end);
            if start >= end {
                continue;
            }
            // Row glyph ranges are relative to the row's own text.
            let local_start = start - row.range.start;
            let local_end = end - row.range.start;
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            for glyph in &row.line.glyphs {
                if glyph.end <= local_start || glyph.start >= local_end {
                    continue;
                }
                min_x = min_x.min(glyph.x);
                max_x = max_x.max(glyph.x + glyph.width);
            }
            if !min_x.is_finite() || max_x <= min_x {
                // The segment has no glyphs (whitespace at a wrap boundary):
                // fall back to a proportional slice of the row.
                let row_len = (row.range.end - row.range.start).max(1) as f32;
                let row_width = row.line.width.max(1.0);
                min_x = row_width * (local_start as f32 / row_len);
                max_x = row_width * (local_end as f32 / row_len);
            }
            let rect = Rect::new(
                bounds.x + min_x,
                bounds.y + row.top,
                (max_x - min_x).max(1.0),
                row.line.line_height,
            )
            .intersect(bounds);
            if !rect.is_empty() {
                segments.push(LinkSegment {
                    span_start: link.range.start,
                    rect,
                    label: combined[link.range.clone()].into(),
                    url: link.url.clone(),
                });
            }
        }
    }
    segments
}

/// Estimates per-row rectangles from monospace metrics when the backend cannot
/// shape wrapped rows.
fn link_segments_estimated(
    combined: &str,
    links: &[LinkSpan],
    bounds: Rect,
    font_size: f32,
    line_height: f32,
    wrap: bool,
) -> Vec<LinkSegment> {
    let char_width = font_size.max(1.0) * 0.6;
    let width = bounds.width.max(char_width);
    let chars_per_row = if wrap {
        ((width / char_width).floor() as usize).max(1)
    } else {
        usize::MAX
    };
    let line_height = if line_height > 0.0 {
        line_height
    } else {
        font_size * 1.4
    };
    let mut segments = Vec::new();
    for link in links {
        let start_char = combined
            .get(..link.range.start)
            .map_or(0, |prefix| prefix.chars().count());
        let len_chars = combined
            .get(link.range.clone())
            .map_or(0, |text| text.chars().count());
        let end_char = start_char + len_chars;
        if end_char <= start_char {
            continue;
        }
        let first_row = start_char / chars_per_row;
        let last_row = (end_char - 1) / chars_per_row;
        for row in first_row..=last_row {
            let row_start_char = row.saturating_mul(chars_per_row);
            let segment_start = start_char.max(row_start_char);
            let segment_end = end_char.min(row_start_char.saturating_add(chars_per_row));
            if segment_end <= segment_start {
                continue;
            }
            let x = (segment_start - row_start_char) as f32 * char_width;
            let w = ((segment_end - segment_start) as f32 * char_width)
                .min(width - x)
                .max(1.0);
            let rect = Rect::new(
                bounds.x + x,
                bounds.y + row as f32 * line_height,
                w,
                line_height,
            )
            .intersect(bounds);
            if !rect.is_empty() {
                segments.push(LinkSegment {
                    span_start: link.range.start,
                    rect,
                    label: combined[link.range.clone()].into(),
                    url: link.url.clone(),
                });
            }
        }
    }
    segments
}
