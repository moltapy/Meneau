//! Frame layer container and conservative automatic damage diffing.

use std::time::Duration;

#[cfg(doc)]
use crate::FrameStats;
use meneau_core::{Damage, Point, QuarterTurn, Rect, Scene, SceneCommand, SceneTextRun};
use meneau_render::RenderLayer;
/// Ordered scene layers for one frame.
///
/// Layers paint in slice order, so later layers cover earlier ones. This is
/// how an application scrim can dim underlying shell content before drawing a
/// modal panel.
#[must_use]
pub struct Frame<'a> {
    /// Layers in painter's order.
    pub layers: Vec<RenderLayer<'a>>,
    /// Application-reported layout time within the frame build.
    ///
    /// This is optional because layout is view-owned. Set it with
    /// [`Frame::with_layout_time`] when the view measures its layout phase;
    /// [`FrameStats::layout`] then reports it. The value is a sub-span of
    /// [`FrameStats::build`], not an additional phase.
    pub layout: Option<Duration>,
    /// Application-reported paint time within the frame build.
    ///
    /// Set it with [`Frame::with_paint_time`]. Like [`Frame::layout`], this is
    /// a sub-span of the frame build and is reported through
    /// [`FrameStats::paint`].
    pub paint: Option<Duration>,
    /// Regions that changed since the previous frame.
    ///
    /// [`Damage::Full`] clears and repaints the whole target. Partial damage
    /// repaints only the listed regions from the retained frame. The window
    /// owns a retained offscreen target, so views can return incremental
    /// damage without presenting an unpreserved swapchain image.
    ///
    /// The first frame, every resize, and every target reconfiguration force a
    /// full repaint regardless of this value.
    pub damage: Damage,
    pub(crate) automatic_damage: bool,
}

impl<'a> Frame<'a> {
    pub(crate) fn target_damage(&self, ready: bool, tracker: &DamageTracker) -> Damage {
        if !ready {
            Damage::Full
        } else if self.automatic_damage {
            tracker.diff(self)
        } else {
            self.damage.clone()
        }
    }
    pub(crate) fn scene_text_runs(&self) -> usize {
        self.layers
            .iter()
            .map(|layer| layer.scene.texts().len())
            .sum()
    }

    /// Creates a one-layer frame from a scene.
    pub fn new(scene: &'a Scene) -> Self {
        Self::layered(vec![RenderLayer::new(scene)])
    }

    /// Creates a frame from ordered layers.
    ///
    /// The frame starts with [`Damage::Full`]; use [`Frame::with_damage`] to
    /// request a partial repaint.
    pub fn layered(layers: Vec<RenderLayer<'a>>) -> Self {
        Self {
            layers,
            layout: None,
            paint: None,
            damage: Damage::Full,
            automatic_damage: false,
        }
    }

    /// Reports the time spent laying out the frame.
    ///
    /// The window records the value in [`FrameStats::layout`]. It must be
    /// measured by the view around its own layout pass; the window cannot
    /// infer it. The value is a sub-span of [`FrameStats::build`].
    pub fn with_layout_time(mut self, time: Duration) -> Self {
        self.layout = Some(time);
        self
    }

    /// Reports the time spent building paint scenes for the frame.
    ///
    /// The value appears as [`FrameStats::paint`] and is a sub-span of
    /// [`FrameStats::build`].
    pub fn with_paint_time(mut self, time: Duration) -> Self {
        self.paint = Some(time);
        self
    }

    /// Sets the changed regions for this frame.
    ///
    /// [`Damage::None`] skips surface acquisition, blitting, and presentation;
    /// the view receives no [`FrameStats`] callback for that frame. The first
    /// frame and the first frame after a resize or target reconfiguration
    /// still repaint fully.
    pub fn with_damage(mut self, damage: Damage) -> Self {
        self.damage = damage;
        self
    }

    /// Derives damage by comparing this frame with the previous presented one.
    ///
    /// This is a conservative scene diff, not a replacement for view-owned
    /// invalidation. Aligned fill and clip changes contribute partial damage,
    /// and fill-only insertions, removals, moves, and reorderings damage the
    /// old and new fill bounds. A changed in-scene text run damages the padded,
    /// rotated bounds of its old and new content, because a text command
    /// carries no rectangle of its own.
    /// Layer-count changes, clip/opacity structural changes, and opacity-group
    /// changes force a full repaint. The automatic mode overrides
    /// [`Frame::with_damage`]. When the diff is [`Damage::None`], the window
    /// skips surface acquisition, blitting, and presentation instead of
    /// re-presenting an unchanged frame.
    ///
    /// The window retains a copy of each layer's scene for comparison. Use
    /// manual damage for large scenes where cloning every frame costs more
    /// than repainting.
    pub fn with_automatic_damage(mut self) -> Self {
        self.automatic_damage = true;
        self
    }
}

/// Retained fingerprint of the last automatically damaged frame.
#[derive(Default)]
pub(crate) struct DamageTracker {
    layers: Option<Vec<Scene>>,
}

impl DamageTracker {
    pub(crate) fn clear(&mut self) {
        self.layers = None;
    }

    /// Returns conservative damage between the retained frame and `frame`.
    ///
    /// Aligned scene fills and clip pushes contribute their old and new
    /// bounds. Fill-only structural changes damage the affected fill bounds;
    /// changed in-scene text runs damage their padded, rotated bounds; a
    /// changed opacity group damages the bounds of its contents, and a
    /// changed clip still forces a full repaint.
    pub(crate) fn diff(&self, frame: &Frame<'_>) -> Damage {
        let Some(previous) = &self.layers else {
            return Damage::Full;
        };
        if previous.len() != frame.layers.len() {
            return Damage::Full;
        }

        let mut damage = Damage::None;
        for (old, new) in previous.iter().zip(&frame.layers) {
            let scene_damage = diff_scene(old, new.scene);
            if scene_damage.is_full() {
                return Damage::Full;
            }
            damage = damage.union(scene_damage);
        }
        damage
    }

    pub(crate) fn update(&mut self, frame: &Frame<'_>) {
        self.layers = Some(
            frame
                .layers
                .iter()
                .map(|layer| layer.scene.clone())
                .collect(),
        );
    }
}

/// Returns whether two command lists describe the same draw calls.
///
/// A command that paints a gradient or an image stores the id of the asset
/// it uses, and that id carries the namespace of the scene that owns the
/// asset. Two frames are painted into two different scenes, so their
/// commands are never equal even when both point at the same content. The
/// comparison a frame-to-frame diff needs is the table slot, which is what
/// [`SceneCommand::same_slot`] compares.
#[cfg(test)]
pub(crate) fn commands_match_slots(old: &[SceneCommand], new: &[SceneCommand]) -> bool {
    old.len() == new.len() && old.iter().zip(new).all(|(old, new)| old.same_slot(new))
}

/// Diffs scene commands without tracking clip state across mismatched lists.
///
/// Exact common prefixes and suffixes are skipped. The remaining middle is
/// diffed structurally:
///
/// - a middle containing only [`SceneCommand::FillRect`],
///   [`SceneCommand::StrokeRect`], [`SceneCommand::GradientRect`],
///   [`SceneCommand::ImageRect`], or [`SceneCommand::ShadowRect`] commands
///   damages the old and new primitive bounds, so inserting, removing, moving,
///   recoloring, restroking, changing gradients or images, reshadowing, or
///   reordering boxes no longer forces a full repaint;
/// - if the scene-local gradient or image table differs, every rectangle using
///   that asset table in both scenes is damaged: command ids are indices, so
///   equal command lists can still resolve to different definitions;
/// - the text table is compared the same way, but run by run: every run whose
///   content differs damages its old and new padded, rotated bounds. Text runs
///   are not interned, so equal slots do not imply equal runs;
/// - a middle that is exactly one changed [`SceneCommand::PushClip`] pair
///   damages the union of the old and new clip rectangles, because every pixel
///   whose visibility changed lies in that union;
/// - every other structural mismatch forces a full repaint.
///
/// Pure-box structural damage is conservative: it may repaint pixels whose
/// paint order did not actually change, but it never skips a pixel covered by
/// an inserted, removed, or moved box. An opacity group is composited
/// offscreen, so the pixels it can affect are the bounds of its contents; a
/// changed group damages those bounds instead of forcing a full repaint.
///
/// Command lists are compared by asset table slot, not by equality. A
/// command that paints a gradient or an image stores the id of the asset it
/// uses, and that id carries the namespace of the scene that owns the asset,
/// so commands taken from two different scenes are never equal. The slot is
/// what stays the same across frames.
pub(crate) fn diff_scene(previous: &Scene, current: &Scene) -> Damage {
    if previous == current {
        return Damage::None;
    }
    let old = previous;
    let new = current;
    let gradients_changed = previous.gradients() != current.gradients();
    let images_changed = previous.images() != current.images();
    let texts_changed = previous.texts() != current.texts();
    let gradient_rects = |scene: &Scene| {
        scene
            .iter_commands()
            .filter_map(|command| match command {
                SceneCommand::GradientRect { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let image_rects = |scene: &Scene| {
        scene
            .iter_commands()
            .filter_map(|command| match command {
                SceneCommand::ImageRect { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    if old.len() == new.len()
        && old
            .iter_commands()
            .zip(new.iter_commands())
            .all(|(a, b)| a.same_slot(b))
    {
        let mut rects = Vec::new();
        if gradients_changed {
            rects.extend(gradient_rects(old));
            rects.extend(gradient_rects(new));
        }
        if images_changed {
            rects.extend(image_rects(old));
            rects.extend(image_rects(new));
        }
        if texts_changed {
            rects.extend(changed_text_rects(previous, current));
        }
        return if rects.is_empty() {
            Damage::None
        } else {
            Damage::rects(unique_rects(rects))
        };
    }

    let prefix = old
        .iter_commands()
        .zip(new.iter_commands())
        .take_while(|(a, b)| a.same_slot(b))
        .count();
    // Compare right-aligned commands in paint order, keeping only the
    // trailing match length. No contiguous snapshot is needed.
    let common = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter_commands()
        .skip(old.len() - common)
        .zip(new.iter_commands().skip(new.len() - common))
        .fold(0, |n, (a, b)| if a.same_slot(b) { n + 1 } else { 0 });
    let middle = |scene: &Scene| scene.len() - prefix - suffix;

    // An opacity group is composited offscreen, so a change to a group or
    // to its contents affects the pixels the group covers rather than the
    // bounds of the command that changed.
    let group_rects = group_damage_rects(previous, current);

    if middle(old) == 1
        && middle(new) == 1
        && let (
            Some(SceneCommand::PushClip { rect: old }),
            Some(SceneCommand::PushClip { rect: new }),
        ) = (
            old.iter_commands().nth(prefix),
            new.iter_commands().nth(prefix),
        )
    {
        let mut rects = vec![*old];
        if old != new {
            rects.push(*new);
        }
        if gradients_changed {
            rects.extend(gradient_rects(previous));
            rects.extend(gradient_rects(current));
        }
        if images_changed {
            rects.extend(image_rects(previous));
            rects.extend(image_rects(current));
        }
        if texts_changed {
            rects.extend(changed_text_rects(previous, current));
        }
        return Damage::rects(unique_rects(rects));
    }

    let mut rects = Vec::new();
    for scene in [previous, current] {
        for command in scene.iter_commands().skip(prefix).take(middle(scene)) {
            match command {
                SceneCommand::PushOpacity { .. } | SceneCommand::PopOpacity => {
                    // The command itself has no bounds. The pixels an opacity
                    // group can affect are the bounds of its contents.
                    rects.extend(group_rects.iter().copied());
                }
                SceneCommand::Text { text } => {
                    // A text command carries no rectangle: its run lives in
                    // the table of the scene that owns the command.
                    match scene.text(*text) {
                        Some(run) => rects.extend(scene_text_bounds(run)),
                        None => return Damage::Full,
                    }
                }
                _ => match primitive_bounds(command) {
                    Some(bounds) => rects.push(bounds),
                    None => return Damage::Full,
                },
            }
        }
    }
    if gradients_changed {
        rects.extend(gradient_rects(previous));
        rects.extend(gradient_rects(current));
    }
    if images_changed {
        rects.extend(image_rects(previous));
        rects.extend(image_rects(current));
    }
    if texts_changed {
        rects.extend(changed_text_rects(previous, current));
    }

    if rects.is_empty() {
        Damage::None
    } else {
        Damage::rects(unique_rects(rects))
    }
}

/// Returns the painted bounds of one primitive command.
///
/// Clip, opacity, blend, and text commands have no bounds of their own and
/// return `None`. A text command resolves through the text table of the scene
/// that owns it; see [`scene_text_bounds`].
pub(crate) fn primitive_bounds(command: &SceneCommand) -> Option<Rect> {
    match command {
        SceneCommand::FillRect { rect, .. }
        | SceneCommand::FillCornersRect { rect, .. }
        | SceneCommand::StrokeRect { rect, .. }
        | SceneCommand::StrokeEdgesRect { rect, .. }
        | SceneCommand::GradientRect { rect, .. }
        | SceneCommand::ImageRect { rect, .. } => Some(*rect),
        SceneCommand::ShadowRect {
            rect,
            offset,
            blur,
            spread,
            ..
        } => Some(shadow_bounds(*rect, *offset, *blur, *spread)),
        // Clip, opacity, blend, and in-scene text commands are either state
        // transitions or resolved via the scene text table (handled
        // conservatively by damage diffing).
        SceneCommand::PushClip { .. }
        | SceneCommand::PushRoundedClip { .. }
        | SceneCommand::PopClip
        | SceneCommand::PushOpacity { .. }
        | SceneCommand::PopOpacity
        | SceneCommand::PushBlend { .. }
        | SceneCommand::PopBlend
        | SceneCommand::Text { .. } => None,
        // Unknown future `#[non_exhaustive]` commands fall back to `Damage::Full`.
        _ => None,
    }
}

/// Returns the conservative painted bounds of one in-scene text run.
///
/// The renderer lays glyphs out in `run.bounds` and rotates them about
/// `run.pivot`, or about the origin of `bounds` when there is none. The box is
/// padded like a layer text item, with the larger of the font size and the line
/// height, so glyph overhang and italic bearings stay inside it. Font metrics
/// are sanitized the way the renderer sanitizes them. An empty run paints
/// nothing; a run with non-finite geometry returns a non-finite rectangle,
/// which [`Damage::rects`] turns into a full repaint.
pub(crate) fn scene_text_bounds(run: &SceneTextRun) -> Option<Rect> {
    if run.text.is_empty() {
        return None;
    }
    let bounds = run.bounds;
    if !is_finite_rect(bounds) {
        return Some(non_finite_rect());
    }
    if bounds.is_empty() {
        return None;
    }
    // Rotated runs without an explicit pivot rotate each line around its own
    // line origin (which depends on shaped metrics and vertical centering), so
    // escalate conservatively to a full repaint rather than under-estimating.
    if run.rotation != QuarterTurn::None && run.pivot.is_none() {
        return Some(non_finite_rect());
    }
    let font_size = if run.font_size.is_finite() && run.font_size > 0.0 {
        run.font_size
    } else {
        14.0
    };
    let line_height = if run.line_height.is_finite() && run.line_height > 0.0 {
        run.line_height
    } else {
        font_size * 1.4
    };
    let letter_spacing = if run.letter_spacing.is_finite() {
        run.letter_spacing.max(0.0)
    } else {
        0.0
    };
    // Because the renderer does not clip in-scene text to `run.bounds`, expand
    // the painted box conservatively whenever multiline, wrapped, or unwrapped
    // text can overflow `run.bounds`.
    let char_advance = font_size + letter_spacing;
    let mut max_line_chars = 0usize;
    let mut para_count = 0usize;
    let mut est_wrapped_lines = 0usize;
    for para in run.text.split('\n') {
        para_count += 1;
        let len = para.strip_suffix('\r').unwrap_or(para).chars().count();
        max_line_chars = max_line_chars.max(len);
        if run.wrap && bounds.width > 0.0 {
            let chars_per_row = (bounds.width / (font_size * 0.5).max(1.0)).floor().max(1.0);
            let rows = ((len as f32) / chars_per_row).ceil().max(1.0) as usize;
            est_wrapped_lines = est_wrapped_lines.saturating_add(rows);
        }
    }
    let mut effective_x = bounds.x;
    let mut effective_width = bounds.width;
    let mut effective_height = bounds.height;
    if !run.wrap {
        let est_width = max_line_chars as f32 * char_advance;
        if est_width > effective_width {
            if run.direction.is_rtl() {
                effective_x = bounds.right() - est_width;
            }
            effective_width = est_width;
        }
        let est_height = para_count as f32 * line_height;
        if est_height > effective_height {
            effective_height = est_height;
        }
    } else {
        let est_height = est_wrapped_lines.max(para_count) as f32 * line_height;
        if est_height > effective_height {
            effective_height = est_height;
        }
    }
    let padding = font_size.max(line_height).max(1.0);
    let padded = Rect::new(
        effective_x - padding,
        bounds.y - padding,
        effective_width + padding * 2.0,
        effective_height + padding * 2.0,
    );
    let pivot = run.pivot.unwrap_or(Point::new(bounds.x, bounds.y));
    if !(pivot.x.is_finite() && pivot.y.is_finite()) {
        return Some(non_finite_rect());
    }
    Some(rotate_rect_about(padded, run.rotation, pivot))
}

fn is_finite_rect(rect: Rect) -> bool {
    rect.x.is_finite() && rect.y.is_finite() && rect.width.is_finite() && rect.height.is_finite()
}

fn non_finite_rect() -> Rect {
    Rect::new(f32::NAN, f32::NAN, f32::NAN, f32::NAN)
}

/// Returns the exact axis-aligned bounds of a rectangle rotated about `pivot`.
fn rotate_rect_about(rect: Rect, rotation: QuarterTurn, pivot: Point) -> Rect {
    if rotation == QuarterTurn::None {
        return rect;
    }
    let corners = [
        Point::new(rect.x, rect.y),
        Point::new(rect.right(), rect.y),
        Point::new(rect.x, rect.bottom()),
        Point::new(rect.right(), rect.bottom()),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for corner in corners {
        let local = Point::new(corner.x - pivot.x, corner.y - pivot.y);
        let turned = rotation.apply(local);
        min_x = min_x.min(turned.x + pivot.x);
        min_y = min_y.min(turned.y + pivot.y);
        max_x = max_x.max(turned.x + pivot.x);
        max_y = max_y.max(turned.y + pivot.y);
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Returns the painted bounds of every in-scene text run that differs between
/// the two scenes.
///
/// Runs are compared by table slot, which is the order [`Scene::push_text`]
/// stored them in. A run without a counterpart, because one table is longer,
/// contributes its bounds on its own.
fn changed_text_rects(previous: &Scene, current: &Scene) -> Vec<Rect> {
    let old = previous.texts();
    let new = current.texts();
    let mut rects = Vec::new();
    for (old_run, new_run) in old.iter().zip(new) {
        if old_run == new_run {
            continue;
        }
        rects.extend(scene_text_bounds(old_run));
        rects.extend(scene_text_bounds(new_run));
    }
    for run in old.iter().skip(new.len()).chain(new.iter().skip(old.len())) {
        rects.extend(scene_text_bounds(run));
    }
    rects
}

/// Returns the alpha and painted bounds of every opacity group in a scene.
///
/// A group is reported with the union of the primitive and in-scene text
/// bounds inside it. The
/// bounds ignore the group's clip, so they cover every pixel the group can
/// affect. A nested group contributes to every group that encloses it.
pub(crate) fn opacity_groups(scene: &Scene) -> Vec<(f32, Rect)> {
    let mut groups: Vec<(f32, Rect)> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for command in scene.iter_commands() {
        match command {
            SceneCommand::PushOpacity { alpha } => {
                groups.push((*alpha, Rect::ZERO));
                open.push(groups.len() - 1);
            }
            SceneCommand::PopOpacity => {
                open.pop();
            }
            SceneCommand::Text { text } => {
                if let Some(bounds) = scene.text(*text).and_then(scene_text_bounds) {
                    for index in &open {
                        let entry = &mut groups[*index];
                        entry.1 = union_rect(entry.1, bounds);
                    }
                }
            }
            _ => {
                let Some(bounds) = primitive_bounds(command) else {
                    continue;
                };
                for index in &open {
                    let entry = &mut groups[*index];
                    entry.1 = union_rect(entry.1, bounds);
                }
            }
        }
    }
    groups
}

/// Returns the bounds damaged by a change to an opacity group.
///
/// The result is empty when both scenes describe the same groups. Otherwise it
/// covers the contents of every group in both scenes, which is conservative:
/// it may repaint pixels the group did not actually change.
pub(crate) fn group_damage_rects(previous: &Scene, current: &Scene) -> Vec<Rect> {
    let old = opacity_groups(previous);
    let new = opacity_groups(current);
    if old == new {
        return Vec::new();
    }
    old.iter()
        .chain(new.iter())
        .map(|(_, bounds)| *bounds)
        .filter(|bounds| !is_finite_rect(*bounds) || !bounds.is_empty())
        .collect()
}

/// Returns the union of two rectangles.
///
/// An empty finite rectangle contributes nothing; any non-finite rectangle
/// propagates so callers escalate to a full repaint.
pub(crate) fn union_rect(a: Rect, b: Rect) -> Rect {
    if !is_finite_rect(a) || !is_finite_rect(b) {
        return non_finite_rect();
    }
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    let right = a.right().max(b.right());
    let bottom = a.bottom().max(b.bottom());
    Rect::new(x, y, right - x, bottom - y)
}

/// Returns a conservative damage bound for a shadow command.
///
/// A negative spread shrinks the visible shadow, so it is treated as zero
/// here: repainting the unshrunk shape is safe. Non-finite values are
/// sanitized the same way the renderer sanitizes them.
pub(crate) fn shadow_bounds(rect: Rect, offset: Point, blur: f32, spread: f32) -> Rect {
    let blur = if blur.is_finite() { blur.max(0.0) } else { 0.0 };
    let spread = if spread.is_finite() {
        spread.max(0.0)
    } else {
        0.0
    };
    let offset_x = if offset.x.is_finite() { offset.x } else { 0.0 };
    let offset_y = if offset.y.is_finite() { offset.y } else { 0.0 };
    let margin = spread + blur;
    Rect::new(
        rect.x + offset_x - margin,
        rect.y + offset_y - margin,
        rect.width + margin * 2.0,
        rect.height + margin * 2.0,
    )
}

/// Removes duplicate damage rectangles while preserving first-seen order.
///
/// Fill-only structural diffs visit both the old and new middle, so an
/// unchanged fill that moved can appear twice. Deduplication keeps
/// [`Damage`] equality stable without changing its conservative bounds.
pub(crate) fn unique_rects(rects: Vec<Rect>) -> Vec<Rect> {
    let mut seen = std::collections::HashSet::new();
    rects
        .into_iter()
        .filter(|rect| {
            seen.insert((
                rect.x.to_bits(),
                rect.y.to_bits(),
                rect.width.to_bits(),
                rect.height.to_bits(),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use meneau_core::Color;

    use super::*;

    fn text_run(text: &str, bounds: Rect) -> SceneTextRun {
        let mut run = SceneTextRun::new(bounds, text, Color::WHITE);
        run.font_size = 14.0;
        run.line_height = 20.0;
        run
    }

    /// The bounds of a 100 x 20 run at (10, 20) padded by its line height.
    fn padded_bounds() -> Rect {
        Rect::new(-10.0, 0.0, 140.0, 60.0)
    }

    #[test]
    fn g19_automatic_damage_matches_full_gpu_replay() {
        let mut gpu = meneau_render::Renderer::new(220, 112).unwrap();
        let mut fonts = meneau_text::CosmicTextEngine::new();
        let mut tracker = DamageTracker::default();
        let mut partial = 0;
        for step in 0..7 {
            let mut scene = Scene::new();
            let fill = |rect, color| SceneCommand::FillRect {
                rect,
                color,
                radius: [4., 4.],
            };
            scene.push(fill(Rect::new(0., 0., 220., 112.), Color::rgb(42, 60, 90)));
            scene.push_clip(Rect::new(8., 6., 190., 92.));
            scene.push(SceneCommand::PushOpacity {
                alpha: if step >= 5 { 0.36 } else { 0.8 },
            });
            let y = if step >= 2 { 9. } else { 32. };
            let x = if step >= 4 { 64. } else { 22. };
            let text = if step >= 3 { "A" } else { "A longer text" };
            scene.push(fill(Rect::new(x, y, 104., 38.), Color::rgb(120, 72, 20)));
            scene.push_text(text_run(text, Rect::new(x, y + 6., 120., 20.)));
            scene.push(SceneCommand::PopOpacity);
            if step != 1 {
                scene.push(SceneCommand::PushBlend {
                    mode: meneau_core::BlendMode::Multiply,
                });
                scene.push(fill(
                    Rect::new(52., 24., 68., 60.),
                    Color::rgba(80, 240, 80, 180),
                ));
                scene.push(SceneCommand::PopBlend);
            }
            scene.pop_clip();
            let frame = Frame::new(&scene).with_automatic_damage();
            let damage = tracker.diff(&frame);
            partial += usize::from(matches!(damage, Damage::Partial(_)));
            if step == 6 {
                assert!(damage.is_none());
            }
            let (actual, _) = gpu
                .render_layers_damage(&frame.layers, &damage, &mut fonts)
                .unwrap();
            let full = gpu.render_layers(&frame.layers, &mut fonts).unwrap();
            assert!(actual.pixels() == full.pixels(), "step {step} {damage:?}");
            tracker.update(&frame);
        }
        assert!(partial >= 3);
    }

    #[test]
    fn a14_native_transfer_and_scene_only_text_counts() {
        let mut scene = Scene::new();
        scene.push_text(text_run("Save", padded_bounds()));
        let ptr = scene.texts().as_ptr();
        let scene = scene.into_scaled(1.0);
        assert_eq!(ptr, scene.texts().as_ptr());
        let frame = Frame::new(&scene);
        assert!(frame.scene_text_runs() > 0);
    }

    #[test]
    fn a_changed_text_run_damages_its_bounds() {
        let bounds = Rect::new(10.0, 20.0, 100.0, 20.0);
        let mut old = Scene::new();
        old.push_text(text_run("Save", bounds));
        let mut new = Scene::new();
        new.push_text(text_run("Saving", bounds));

        // The command lists match slot for slot: only the run differs.
        assert!(commands_match_slots(old.commands(), new.commands()));
        assert_eq!(diff_scene(&old, &new), Damage::rect(padded_bounds()));
    }

    #[test]
    fn a_moved_text_run_damages_both_positions() {
        let mut old = Scene::new();
        old.push_text(text_run("Save", Rect::new(10.0, 20.0, 100.0, 20.0)));
        let mut new = Scene::new();
        new.push_text(text_run("Save", Rect::new(10.0, 120.0, 100.0, 20.0)));

        assert_eq!(
            diff_scene(&old, &new),
            Damage::rects([padded_bounds(), Rect::new(-10.0, 100.0, 140.0, 60.0)])
        );
    }

    #[test]
    fn an_unchanged_text_run_keeps_the_frame_undamaged() {
        let mut scene = Scene::new();
        scene.push_text(text_run("Save", Rect::new(10.0, 20.0, 100.0, 20.0)));

        assert_eq!(diff_scene(&scene, &scene.clone()), Damage::None);
    }

    #[test]
    fn a_rotated_text_run_damages_its_rotated_bounds() {
        let mut old_run = text_run("Save", Rect::new(10.0, 20.0, 100.0, 20.0));
        old_run.rotation = QuarterTurn::Clockwise90;
        old_run.pivot = Some(Point::new(60.0, 30.0));
        let mut new_run = old_run.clone();
        new_run.text = Arc::from("Saved");
        let mut old = Scene::new();
        old.push_text(old_run);
        let mut new = Scene::new();
        new.push_text(new_run);

        // The padded box rotated a quarter turn clockwise about (60, 30).
        assert_eq!(
            diff_scene(&old, &new),
            Damage::rect(Rect::new(30.0, -40.0, 60.0, 140.0))
        );
    }

    #[test]
    fn an_inserted_text_run_damages_its_bounds() {
        let mut old = Scene::new();
        old.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            color: Color::BLACK,
            radius: [0.0, 0.0],
        });
        let mut new = old.clone();
        new.push_text(text_run("Save", Rect::new(10.0, 20.0, 100.0, 20.0)));

        assert_eq!(diff_scene(&old, &new), Damage::rect(padded_bounds()));
    }

    #[test]
    fn a_non_finite_text_run_forces_a_full_repaint() {
        let mut old = Scene::new();
        old.push_text(text_run("Save", Rect::new(10.0, 20.0, 100.0, 20.0)));
        let mut new = Scene::new();
        new.push_text(text_run("Save", Rect::new(f32::NAN, 20.0, 100.0, 20.0)));

        assert_eq!(diff_scene(&old, &new), Damage::Full);
    }

    #[test]
    fn an_opacity_change_on_a_text_only_group_damages_the_text() {
        let bounds = Rect::new(10.0, 20.0, 100.0, 20.0);
        let scene = |alpha: f32| {
            let mut scene = Scene::new();
            scene.push(SceneCommand::PushOpacity { alpha });
            scene.push_text(text_run("Save", bounds));
            scene.push(SceneCommand::PopOpacity);
            scene
        };

        assert_eq!(
            diff_scene(&scene(1.0), &scene(0.5)),
            Damage::rect(padded_bounds())
        );
    }

    #[test]
    fn the_tracker_does_not_skip_a_frame_whose_only_change_is_text() {
        let mut old = Scene::new();
        old.push_text(text_run("Save", Rect::new(10.0, 20.0, 100.0, 20.0)));
        let mut new = Scene::new();
        new.push_text(text_run("Saving", Rect::new(10.0, 20.0, 100.0, 20.0)));
        let old_frame = Frame::layered(vec![RenderLayer::new(&old)]);
        let new_frame = Frame::layered(vec![RenderLayer::new(&new)]);

        let mut tracker = DamageTracker::default();
        tracker.update(&old_frame);
        assert_eq!(tracker.diff(&new_frame), Damage::rect(padded_bounds()));
    }

    #[test]
    fn non_finite_opacity_group_escalates_to_full_damage() {
        let mut old = Scene::new();
        old.push(SceneCommand::PushOpacity { alpha: 0.5 });
        old.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            color: Color::WHITE,
            radius: [0.0; 2],
        });
        old.push(SceneCommand::PopOpacity);

        let mut new = Scene::new();
        new.push(SceneCommand::PushOpacity { alpha: 0.5 });
        new.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            color: Color::WHITE,
            radius: [0.0; 2],
        });
        new.push_text(text_run("NaN", Rect::new(f32::NAN, 0.0, 10.0, 10.0)));
        new.push(SceneCommand::PopOpacity);

        assert_eq!(diff_scene(&old, &new), Damage::Full);
    }

    #[test]
    fn unpivoted_rotated_scene_text_escalates_to_full_damage() {
        let mut old_run = text_run("Save", Rect::new(10.0, 20.0, 100.0, 20.0));
        old_run.rotation = QuarterTurn::Clockwise90;
        old_run.pivot = None;
        let mut new_run = old_run.clone();
        new_run.text = Arc::from("Saved");
        let mut old = Scene::new();
        old.push_text(old_run);
        let mut new = Scene::new();
        new.push_text(new_run);

        assert_eq!(diff_scene(&old, &new), Damage::Full);
    }

    #[test]
    fn overflowing_unwrapped_and_multiline_scene_text_expands_damage_bounds() {
        let bounds = Rect::new(10.0, 20.0, 40.0, 20.0);
        let long_run = text_run("This text overflows a 40px box horizontally", bounds);
        let expanded = scene_text_bounds(&long_run).expect("expanded bounds");
        assert!(expanded.right() > bounds.right() + 100.0);

        let multi_run = text_run("a\nb\nc\nd\ne", bounds);
        let tall = scene_text_bounds(&multi_run).expect("tall bounds");
        assert!(tall.bottom() >= bounds.y + 5.0 * 20.0);
    }
}
