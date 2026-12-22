//! Backend-neutral [`TextMeasurer`], wrapped/truncated text measurement passes, and layout translation.

use std::collections::HashMap;
use std::sync::Arc;

use meneau_core::{Element, LayoutNode, Length, Measure, MeasureInput, Rect, SceneTextRun, Size};
use meneau_text::{
    CosmicTextEngine, FontFamily, FontWeight, ShapedLine, TextStyle, WrapEngine, WrappedLine,
};

use crate::runtime::store::SharedString;

use super::{WrappedHintEntry, WrappedHintKey, WrappedShape, WrappedShapeBucketKey};

/// Backend-neutral text measurement hook used during `request_layout`.
pub trait TextMeasurer {
    /// Current font database generation.
    fn font_gen(&self) -> u64 {
        0
    }
    /// Freezes the measured logical rows before device scaling.
    fn scene_layout(
        &mut self,
        _run: &SceneTextRun,
        _scale: f32,
    ) -> Option<meneau_core::LayoutHandle> {
        None
    }
    /// Measures a text string under the given logical-pixel style and optional
    /// wrap width constraint.
    #[allow(clippy::too_many_arguments)]
    fn measure_text(
        &mut self,
        text: &str,
        font_family: Option<&str>,
        font_size: f32,
        line_height: f32,
        weight: u16,
        italic: bool,
        max_width: Option<f32>,
    ) -> Size;

    /// Shapes a single line for exact caret positioning and hit testing.
    ///
    /// Backends without font shaping (such as [`MonospaceEstimateMeasurer`])
    /// return `None`, allowing widgets like `TextField` (with `editing`)
    /// to fall back to deterministic monospace metrics.
    fn shape_text_line(
        &mut self,
        _text: &str,
        _font_family: Option<&str>,
        _font_size: f32,
        _line_height: f32,
        _weight: u16,
        _italic: bool,
    ) -> Option<Arc<ShapedLine>> {
        None
    }

    /// Shapes `text` wrapped to `max_width` for per-row geometry such as link
    /// hit regions.
    ///
    /// Returns `None` when the backend cannot shape wrapped rows. Callers then
    /// estimate the geometry from monospace metrics, so the result is still
    /// per-row and per-span rather than one box for the whole paragraph.
    #[allow(clippy::too_many_arguments)]
    fn shape_wrapped_text(
        &mut self,
        _text: &str,
        _font_family: Option<&str>,
        _font_size: f32,
        _line_height: f32,
        _weight: u16,
        _italic: bool,
        _max_width: f32,
    ) -> Option<Arc<WrappedLine>> {
        None
    }
}

pub(super) fn build_text_style(
    font_family: Option<&str>,
    font_size: f32,
    line_height: f32,
    weight: u16,
    italic: bool,
) -> TextStyle {
    let font_size = if font_size.is_finite() && font_size > 0.0 {
        font_size
    } else {
        14.0
    };
    let line_height = if line_height.is_finite() && line_height > 0.0 {
        line_height
    } else {
        font_size * 1.4
    };
    TextStyle {
        family: match font_family {
            Some("monospace") => FontFamily::Monospace,
            Some("serif") => FontFamily::Serif,
            Some("sans-serif") | None => FontFamily::SansSerif,
            Some(name) => FontFamily::Named(name.to_owned()),
        },
        font_size,
        line_height,
        weight: FontWeight::new(weight),
        italic,
        ..TextStyle::default()
    }
}

impl TextMeasurer for CosmicTextEngine {
    fn font_gen(&self) -> u64 {
        CosmicTextEngine::font_gen(self)
    }
    fn scene_layout(
        &mut self,
        run: &SceneTextRun,
        scale: f32,
    ) -> Option<meneau_core::LayoutHandle> {
        if run.text.is_empty() || run.text.contains(['\r', '\n']) {
            return None;
        }
        let mut style = build_text_style(
            run.font_family.as_deref(),
            run.font_size,
            run.line_height,
            run.weight,
            run.italic,
        );
        style.letter_spacing = run.letter_spacing;
        let width = run.wrap.then_some(run.bounds.width);
        self.layout_handle(run.text.clone(), 0, &style, width, run.direction, scale)
            .ok()
    }
    fn measure_text(
        &mut self,
        text: &str,
        font_family: Option<&str>,
        font_size: f32,
        line_height: f32,
        weight: u16,
        italic: bool,
        max_width: Option<f32>,
    ) -> Size {
        let style = build_text_style(font_family, font_size, line_height, weight, italic);
        if text.is_empty() {
            return Size::new(0.0, style.line_height);
        }
        if let Some(width) = max_width
            && width.is_finite()
            && width > 0.0
            && let Ok(wrapped) = self.shape_wrapped_line_shared(text, &style, width)
        {
            return Size::new(wrapped.width.ceil(), wrapped.height.ceil());
        }
        match self.shape_line_shared(text, &style) {
            Ok(shaped) => Size::new(shaped.width.ceil(), shaped.line_height.ceil()),
            Err(_) => Size::new(
                text.chars().count() as f32 * style.font_size * 0.6,
                style.line_height,
            ),
        }
    }

    fn shape_text_line(
        &mut self,
        text: &str,
        font_family: Option<&str>,
        font_size: f32,
        line_height: f32,
        weight: u16,
        italic: bool,
    ) -> Option<Arc<ShapedLine>> {
        let style = build_text_style(font_family, font_size, line_height, weight, italic);
        self.shape_line_shared(text, &style).ok()
    }

    fn shape_wrapped_text(
        &mut self,
        text: &str,
        font_family: Option<&str>,
        font_size: f32,
        line_height: f32,
        weight: u16,
        italic: bool,
        max_width: f32,
    ) -> Option<Arc<WrappedLine>> {
        if text.is_empty() || !max_width.is_finite() || max_width <= 0.0 {
            return None;
        }
        let style = build_text_style(font_family, font_size, line_height, weight, italic);
        if !text.contains('\n') {
            return self.shape_wrapped_line_shared(text, &style, max_width).ok();
        }
        let mut rows = Vec::new();
        let mut cursor_y = 0.0f32;
        let mut max_w = 0.0f32;
        let mut para_offset = 0usize;
        for para in text.split('\n') {
            let clean = para.strip_suffix('\r').unwrap_or(para);
            if clean.is_empty() {
                rows.push(meneau_text::WrappedRow {
                    range: para_offset..para_offset,
                    top: cursor_y,
                    line: ShapedLine {
                        style: style.clone(),
                        width: 0.0,
                        ascent: style.font_size * 0.8,
                        descent: style.font_size * 0.2,
                        line_height: style.line_height,
                        rtl: false,
                        glyphs: Vec::new(),
                    },
                });
                cursor_y += style.line_height;
            } else if let Ok(wrapped) = self.shape_wrapped_line(clean, &style, max_width) {
                max_w = max_w.max(wrapped.width);
                for mut row in wrapped.rows {
                    row.range = (para_offset + row.range.start)..(para_offset + row.range.end);
                    row.top += cursor_y;
                    rows.push(row);
                }
                cursor_y += wrapped.height.max(style.line_height);
            } else {
                cursor_y += style.line_height;
            }
            para_offset += para.len() + 1;
        }
        Some(Arc::new(WrappedLine {
            width: max_w,
            height: cursor_y,
            rows,
        }))
    }
}

/// A simple deterministic fallback measurer for unit tests without system fonts.
#[derive(Clone, Copy, Debug, Default)]
pub struct MonospaceEstimateMeasurer;

impl TextMeasurer for MonospaceEstimateMeasurer {
    fn measure_text(
        &mut self,
        text: &str,
        _font_family: Option<&str>,
        font_size: f32,
        line_height: f32,
        _weight: u16,
        _italic: bool,
        max_width: Option<f32>,
    ) -> Size {
        let char_w = (font_size.max(1.0)) * 0.6;
        let raw_w = text.chars().count() as f32 * char_w;
        let lh = if line_height > 0.0 {
            line_height
        } else {
            font_size * 1.4
        };
        if let Some(limit) = max_width
            && limit > 0.0
            && raw_w > limit
        {
            let rows = (raw_w / limit).ceil().max(1.0);
            Size::new(limit, rows * lh)
        } else {
            Size::new(raw_w, lh)
        }
    }
}

/// Recursively translates a [`LayoutNode`] subtree by `(dx, dy)` logical pixels.
pub(crate) fn offset_layout_node(node: &LayoutNode, dx: f32, dy: f32) -> LayoutNode {
    LayoutNode {
        id: node.id,
        key: node.key,
        rect: Rect::new(
            node.rect.x + dx,
            node.rect.y + dy,
            node.rect.width,
            node.rect.height,
        ),
        scale: node.scale,
        rotation: node.rotation,
        children: node
            .children
            .iter()
            .map(|c| offset_layout_node(c, dx, dy))
            .collect(),
    }
}

/// A text leaf's measured size for one layout pass.
///
/// The size is fixed for the pass that created the handle, because
/// `Measure` values are immutable from the core's point of view: replacing
/// the handle is the only way to report a different size. Wrapped text gets a
/// fresh handle between the discovery pass and the corrective pass in
/// `WindowContext::render_root`.
#[derive(Debug)]
pub(super) struct FixedTextMeasure(Size);

impl Measure for FixedTextMeasure {
    fn measure(&self, _input: MeasureInput) -> Size {
        self.0
    }
}

/// Width-responsive measure handle for wrapped text leaves seeded from the
/// previous frame's height hint.
///
/// Using `single_width` clamped to `available_width` ensures shrink-to-fit
/// containers (such as right-aligned chat bubbles inside a flex row) expand
/// immediately on the first frame when their parent widens, while keeping an
/// identical interned `Arc` handle on steady-state scroll frames.
#[derive(Debug)]
pub(super) struct WrappedHintMeasure {
    single_width: f32,
    height: f32,
}

impl Measure for WrappedHintMeasure {
    fn measure(&self, input: MeasureInput) -> Size {
        let width = match input.known_width {
            Some(w) => w,
            None => match input.available_width {
                meneau_core::AvailableSpace::Definite(avail) => self.single_width.min(avail),
                meneau_core::AvailableSpace::MinContent => 0.0,
                meneau_core::AvailableSpace::MaxContent | _ => self.single_width,
            },
        };
        Size::new(width.max(0.0), self.height)
    }
}

/// Measures one text leaf at an optional wrap width.
///
/// A leaf whose text contains a newline is measured one paragraph at a time,
/// because both renderers lay such a run out paragraph by paragraph: the width
/// is the widest paragraph and the height is the sum of the paragraph heights,
/// so a multi-line leaf never reports the height of one joined line. Text
/// without a newline keeps the single measurement, so its size is unchanged.
pub(super) fn measure_text_leaf(
    element: &Element,
    measurer: &mut dyn TextMeasurer,
    max_width: Option<f32>,
) -> Size {
    let attrs = &element.text_attributes;
    let font_size = attrs.font_size.unwrap_or(14.0);
    let line_height = attrs.line_height.unwrap_or(font_size * 1.4);
    let family = attrs.font_family.as_deref();
    let weight = attrs.weight.unwrap_or(400);
    let italic = attrs.italic;
    let text = element.text.as_deref().unwrap_or("");
    if !text.contains('\n') {
        return measurer.measure_text(
            text,
            family,
            font_size,
            line_height,
            weight,
            italic,
            max_width,
        );
    }
    let mut width = 0.0f32;
    let mut height = 0.0f32;
    for para in text.split('\n') {
        let clean = para.strip_suffix('\r').unwrap_or(para);
        let size = measurer.measure_text(
            clean,
            family,
            font_size,
            line_height,
            weight,
            italic,
            max_width,
        );
        width = width.max(size.width);
        height += size.height.max(line_height);
    }
    Size::new(width, height)
}

/// Walks the requested layout tree and attaches measured sizes to every
/// `ElementKind::Text` leaf that has no explicit custom `Measure`.
///
/// Wrapping is only known after layout: a wrapped leaf's height depends on the
/// width its parent gives it, and `attach_text_measurements` runs before that
/// width exists. The initial measurement therefore uses the leaf's explicit
/// pixel width when it has one and its single-line (max-content) size
/// otherwise. [`remeasure_wrapped_text`] corrects the wrapped leaves once the
/// first layout has resolved their widths.
pub(super) fn hash_str(text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(text, &mut h);
    std::hash::Hasher::finish(&h)
}

pub(super) fn wrapped_hint_key(element: &Element, text: &str) -> WrappedHintKey {
    let attrs = &element.text_attributes;
    let font_size = attrs.font_size.unwrap_or(14.0);
    let line_height = attrs.line_height.unwrap_or(font_size * 1.4);
    let family_hash = attrs.font_family.as_deref().map_or(0, hash_str);
    WrappedHintKey {
        text_hash: hash_str(text),
        text_len: text.len(),
        font_size_bits: font_size.to_bits(),
        line_height_bits: line_height.to_bits(),
        weight: attrs.weight.unwrap_or(400),
        italic: attrs.italic,
        family_hash,
    }
}

pub(super) fn intern_fixed_measure(
    cache: &mut HashMap<(bool, u32, u32), Arc<dyn Measure>>,
    size: Size,
) -> Arc<dyn Measure> {
    let key = (false, size.width.to_bits(), size.height.to_bits());
    Arc::clone(
        cache
            .entry(key)
            .or_insert_with(|| Arc::new(FixedTextMeasure(size))),
    )
}

pub(super) fn intern_wrapped_hint_measure(
    cache: &mut HashMap<(bool, u32, u32), Arc<dyn Measure>>,
    single_width: f32,
    height: f32,
) -> Arc<dyn Measure> {
    let key = (true, single_width.to_bits(), height.to_bits());
    Arc::clone(cache.entry(key).or_insert_with(|| {
        Arc::new(WrappedHintMeasure {
            single_width,
            height,
        })
    }))
}

pub(super) fn attach_text_measurements(
    element: &mut Element,
    measurer: &mut dyn TextMeasurer,
    measure_cache: &mut HashMap<(bool, u32, u32), Arc<dyn Measure>>,
    wrapped_hints: &HashMap<WrappedHintKey, WrappedHintEntry>,
) {
    if element.kind == meneau_core::ElementKind::Text
        && element.measurement.is_none()
        && let Some(text) = element.text.as_deref()
    {
        let max_w = match element.style.width {
            Length::Px(w) if w > 0.0 => Some(w),
            _ => None,
        };
        if element.text_attributes.wrap
            && max_w.is_none()
            && let Some(hint) = wrapped_hints.get(&wrapped_hint_key(element, text))
            && !hint.ambiguous
        {
            element.measurement = Some(intern_wrapped_hint_measure(
                measure_cache,
                hint.single_width,
                hint.height,
            ));
        } else {
            let measured = measure_text_leaf(
                element,
                measurer,
                if element.text_attributes.wrap {
                    max_w
                } else {
                    None
                },
            );
            element.measurement = Some(if element.text_attributes.truncate && max_w.is_none() {
                intern_wrapped_hint_measure(measure_cache, measured.width, measured.height)
            } else {
                intern_fixed_measure(measure_cache, measured)
            });
        }
    }
    for child in &mut element.children {
        attach_text_measurements(child, measurer, measure_cache, wrapped_hints);
    }
}

/// Re-measures every wrapped text leaf whose laid-out width differs from its
/// cached width hint (or exceeds its single-line width).
///
/// Returns `true` when at least one leaf's measurement changed, signaling that
/// the second layout pass will move following siblings cleanly.
pub(super) fn remeasure_wrapped_text(
    element: &mut Element,
    node: &LayoutNode,
    measurer: &mut dyn TextMeasurer,
    measure_cache: &mut HashMap<(bool, u32, u32), Arc<dyn Measure>>,
    wrapped_hints: &mut HashMap<WrappedHintKey, WrappedHintEntry>,
    frame_id: u64,
    interactive_resizing: bool,
) -> bool {
    let mut changed = false;
    if element.kind == meneau_core::ElementKind::Text
        && element.measurement.is_some()
        && element.text_attributes.wrap
        && let Some(text) = element.text.as_deref()
    {
        let padding = element.style.padding;
        let width = node.rect.width - padding.left - padding.right;
        if width.is_finite() && width > 0.0 {
            let width_bits = width.to_bits();
            let hint_key = wrapped_hint_key(element, text);
            // Fast path: if we seeded this node with an unambiguous hint at this
            // exact laid-out width — or a splitter drag is actively in progress —
            // keep the cached wrapped measurement so dragging stays at 120+ FPS
            // and commits exact reflow on mouse release.
            let hint_hit = wrapped_hints.get_mut(&hint_key).is_some_and(|entry| {
                if !entry.ambiguous
                    && (interactive_resizing
                        || (width - f32::from_bits(entry.width_bits)).abs() <= 0.25)
                {
                    entry.last_frame = frame_id;
                    true
                } else {
                    false
                }
            });
            if !hint_hit {
                let single = measure_text_leaf(element, measurer, None);
                let target_height = if single.width > width {
                    let wrapped = measure_text_leaf(element, measurer, Some(width));
                    if wrapped.height > single.height + 0.01 {
                        wrapped.height
                    } else {
                        single.height
                    }
                } else {
                    single.height
                };
                let next_measure = if matches!(element.style.width, Length::Px(w) if w > 0.0) {
                    intern_fixed_measure(measure_cache, Size::new(width, target_height))
                } else {
                    intern_wrapped_hint_measure(measure_cache, single.width, target_height)
                };
                let same_handle = element
                    .measurement
                    .as_ref()
                    .is_some_and(|prev| Arc::ptr_eq(prev, &next_measure));
                if !same_handle {
                    element.measurement = Some(next_measure);
                    changed = true;
                }
                if !matches!(element.style.width, Length::Px(w) if w > 0.0) {
                    wrapped_hints
                        .entry(hint_key)
                        .and_modify(|entry| {
                            if entry.last_frame == frame_id && entry.width_bits != width_bits {
                                // Identical text laid out at two distinct widths in the same
                                // frame: disable pre-seeding so both widths stay exact.
                                entry.ambiguous = true;
                            } else {
                                entry.width_bits = width_bits;
                                entry.single_width = single.width;
                                entry.height = target_height;
                                entry.last_frame = frame_id;
                                entry.ambiguous = false;
                            }
                        })
                        .or_insert(WrappedHintEntry {
                            width_bits,
                            single_width: single.width,
                            height: target_height,
                            last_frame: frame_id,
                            ambiguous: false,
                        });
                }
            }
        }
    }
    for (child, child_node) in element.children.iter_mut().zip(&node.children) {
        changed |= remeasure_wrapped_text(
            child,
            child_node,
            measurer,
            measure_cache,
            wrapped_hints,
            frame_id,
            interactive_resizing,
        );
    }
    changed
}

/// Shapes every wrapped text leaf that explicitly requested per-row hit or
/// selection geometry.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct WrappedShapeKey {
    text_hash: u64,
    text_len: usize,
    width_bits: u32,
    font_size_bits: u32,
    weight: u16,
    italic: bool,
    family: Option<String>,
}

pub(super) fn collect_wrapped_shapes(
    element: &Element,
    node: &LayoutNode,
    measurer: &mut dyn TextMeasurer,
    requested: &std::collections::HashSet<(u64, usize)>,
    seen: &mut std::collections::HashSet<WrappedShapeKey>,
    out: &mut HashMap<WrappedShapeBucketKey, Vec<WrappedShape>>,
) {
    if element.kind == meneau_core::ElementKind::Text
        && element.text_attributes.wrap
        && let Some(text) = element.text.as_deref()
        && !text.is_empty()
    {
        let text_hash = hash_str(text);
        if requested.contains(&(text_hash, text.len())) {
            let padding = element.style.padding;
            let width = node.rect.width - padding.left - padding.right;
            let attrs = &element.text_attributes;
            let font_size = attrs.font_size.unwrap_or(14.0);
            let weight = attrs.weight.unwrap_or(400);
            if width.is_finite() && width > 0.0 {
                let width_bits = width.to_bits();
                let font_size_bits = font_size.to_bits();
                let key = WrappedShapeKey {
                    text_hash,
                    text_len: text.len(),
                    width_bits,
                    font_size_bits,
                    weight,
                    italic: attrs.italic,
                    family: attrs.font_family.clone(),
                };
                if seen.insert(key) {
                    let line_height = attrs.line_height.unwrap_or(font_size * 1.4);
                    if let Some(line) = measurer.shape_wrapped_text(
                        text,
                        attrs.font_family.as_deref(),
                        font_size,
                        line_height,
                        weight,
                        attrs.italic,
                        width,
                    ) {
                        let bucket = WrappedShapeBucketKey {
                            text_hash,
                            text_len: text.len(),
                            width_bits,
                            font_size_bits,
                            weight,
                            italic: attrs.italic,
                        };
                        out.entry(bucket).or_default().push(WrappedShape {
                            text: text.to_owned(),
                            family: attrs.font_family.clone(),
                            line,
                        });
                    }
                }
            }
        }
    }
    for (child, child_node) in element.children.iter().zip(&node.children) {
        collect_wrapped_shapes(child, child_node, measurer, requested, seen, out);
    }
}

pub(super) fn collect_truncated_texts(
    element: &Element,
    node: &LayoutNode,
    measurer: &mut dyn TextMeasurer,
    out: &mut HashMap<meneau_core::ElementId, SharedString>,
) {
    if element.kind == meneau_core::ElementKind::Text
        && element.text_attributes.truncate
        && let Some(raw) = element.text.as_deref()
        && !raw.is_empty()
    {
        let padding = element.style.padding;
        let avail = (node.rect.width - padding.left - padding.right).max(0.0);
        if avail.is_finite() && avail > 0.0 {
            let attrs = &element.text_attributes;
            let font_size = attrs.font_size.unwrap_or(14.0);
            let line_height = attrs.line_height.unwrap_or(font_size * 1.4);
            let family = attrs.font_family.as_deref();
            let weight = attrs.weight.unwrap_or(400);
            let italic = attrs.italic;
            let single =
                measurer.measure_text(raw, family, font_size, line_height, weight, italic, None);
            if single.width > avail + 0.5 {
                let first_line = raw.lines().next().unwrap_or(raw);
                let char_bounds: Vec<usize> = first_line
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain(std::iter::once(first_line.len()))
                    .collect();
                let mut lo = 0usize;
                let mut hi = char_bounds.len().saturating_sub(1);
                while lo < hi {
                    let mid = (lo + hi).div_ceil(2);
                    let candidate = format!("{}…", first_line[..char_bounds[mid]].trim_end());
                    let w = measurer
                        .measure_text(
                            &candidate,
                            family,
                            font_size,
                            line_height,
                            weight,
                            italic,
                            None,
                        )
                        .width;
                    if w <= avail + 0.25 {
                        lo = mid;
                    } else {
                        hi = mid - 1;
                    }
                }
                let ellipsized = if lo == 0 {
                    "…".to_owned()
                } else {
                    format!("{}…", first_line[..char_bounds[lo]].trim_end())
                };
                out.insert(node.id, SharedString::from(ellipsized));
            }
        }
    }
    for (child, child_node) in element.children.iter().zip(&node.children) {
        collect_truncated_texts(child, child_node, measurer, out);
    }
}
