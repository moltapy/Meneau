//! Display-list command primitives and scene-scoped resource identifiers.

use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(doc)]
use crate::ImageFit;
use crate::{BlendMode, Color, Corners, Edges, Point, Rect};

#[cfg(doc)]
use super::Scene;

/// Identifies a gradient stored in a [`Scene`].
///
/// Values are created by [`Scene::push_gradient`]; they are meaningful only
/// for the scene that created them, or a clone of that scene. A scene interns
/// equal gradients, so equal content receives the same id within one scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GradientId {
    pub(super) namespace: u32,
    pub(super) index: u32,
}

/// Identifies an image stored in a [`Scene`].
///
/// Values are created by [`Scene::push_image`]; they are meaningful only for
/// the scene that created them, or a clone of that scene. A scene interns
/// equal images, so equal content receives the same id within one scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageId {
    pub(super) namespace: u32,
    pub(super) index: u32,
}

/// Identifies a vector path in the owning scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PathId {
    pub(super) namespace: u32,
    pub(super) index: u32,
}

/// Identifies a text run stored in a [`Scene`].
///
/// Values are created by [`Scene::push_text`] and are meaningful only for the
/// scene that created them, or a clone of that scene. Text runs are not
/// interned: every call to [`Scene::push_text`] appends a new slot and returns
/// a new id, even for a run equal to one already stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextId {
    pub(super) namespace: u32,
    pub(super) index: u32,
}

/// Namespace for asset ids from independently created scenes.
///
/// Only identities live in these counters; layout, paint, and application
/// state remain owned by values. Zero is never handed out.
pub(super) static NEXT_GRADIENT_NAMESPACE: AtomicU32 = AtomicU32::new(1);
pub(super) static NEXT_IMAGE_NAMESPACE: AtomicU32 = AtomicU32::new(1);
pub(super) static NEXT_TEXT_NAMESPACE: AtomicU32 = AtomicU32::new(1);

pub(super) fn next_namespace(counter: &AtomicU32) -> u32 {
    loop {
        let namespace = counter.fetch_add(1, Ordering::Relaxed);
        if namespace != 0 {
            return namespace;
        }
    }
}

/// A backend-agnostic drawing command.
///
/// Equality compares gradient and image ids by their namespace and index, so
/// a command is equal only to the command that refers to the same asset.
/// Damage diffing compares a frame with the frame before it, and those two
/// frames are painted into different scenes whose asset ids carry different
/// namespaces; that comparison uses [`SceneCommand::same_slot`] instead.
/// [`Scene`] equality compares what the scenes draw, asset content included.
///
/// This enum is `#[non_exhaustive]` so future rendering primitives can be added
/// without breaking external `match` expressions in 1.x releases.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum SceneCommand {
    /// Paint a soft drop shadow behind a rounded rectangle.
    ///
    /// `rect` is the source border box. The renderer translates it by
    /// `offset`, inflates it by `spread`, and softens the outside by `blur`.
    /// The shadow's corner radii start from `radius` and follow the grown or
    /// shrunk rectangle. The painted quad includes the blur margin, so a
    /// shadow can extend outside `rect` and outside its element's own clip;
    /// ancestor clips still apply.
    ShadowRect {
        /// Source border box before the shadow offset and spread.
        rect: Rect,
        /// Shadow color, including alpha.
        color: Color,
        /// Source corner radii in logical pixels.
        ///
        /// Semantics match [`SceneCommand::FillRect::radius`]. The renderer
        /// adjusts each axis for `spread`.
        radius: [f32; 2],
        /// Translation in logical pixels.
        offset: Point,
        /// Soft-edge width in logical pixels. Zero is a hard edge.
        blur: f32,
        /// Expansion in logical pixels. Negative values shrink the shadow.
        spread: f32,
    },
    /// Fill a rectangle, optionally with rounded corners.
    FillRect {
        /// The rectangle to fill.
        rect: Rect,
        /// The fill color.
        color: Color,
        /// Horizontal and vertical corner radii in logical pixels.
        ///
        /// Equal components produce circular corners; unequal components
        /// produce elliptical corners, as with a non-uniformly scaled rounded
        /// rectangle. Negative or non-finite components are treated as zero,
        /// and each axis is clamped to half of the corresponding rectangle
        /// side by the renderer.
        radius: [f32; 2],
    },
    /// Fill a rectangle with a linear gradient.
    ///
    /// The gradient definition lives in the owning [`Scene`] and is resolved
    /// with [`Scene::gradient`]. Gradients are interned by
    /// [`Scene::push_gradient`]; an id from an independently created scene is
    /// invalid and renders nothing. The rectangle and radius use the same
    /// semantics as [`SceneCommand::FillRect`].
    GradientRect {
        /// The rectangle to fill.
        rect: Rect,
        /// Horizontal and vertical corner radii in logical pixels.
        ///
        /// Semantics match [`SceneCommand::FillRect::radius`].
        radius: [f32; 2],
        /// Gradient stored in the owning scene.
        gradient: GradientId,
    },
    /// Paint an image into a rounded rectangle.
    ///
    /// The image definition lives in the owning [`Scene`] and is resolved with
    /// [`Scene::image`]. Images are interned by [`Scene::push_image`]; an id
    /// from an independently created scene is invalid and renders nothing.
    /// The rectangle and radius use the same semantics as
    /// [`SceneCommand::FillRect`].
    ///
    /// Sampling coordinates are an affine function of the destination
    /// fraction: `uv_origin + u * uv_x + v * uv_y`, where `u` and `v` are in
    /// `0.0..=1.0` across `rect`. Samples outside `0.0..=1.0` on either axis
    /// are discarded, which is how [`ImageFit::Contain`] leaves transparent
    /// letterboxing. [`ImageFit::Cover`] uses a cropped UV rectangle instead.
    /// The matrix also encodes the element's mirroring and quarter-turn
    /// rotation.
    ImageRect {
        /// The destination rectangle in scene pixels.
        rect: Rect,
        /// Horizontal and vertical corner radii in logical pixels.
        ///
        /// Semantics match [`SceneCommand::FillRect::radius`].
        radius: [f32; 2],
        /// Image stored in the owning scene.
        image: ImageId,
        /// Source coordinate at the destination's top-left corner.
        uv_origin: [f32; 2],
        /// Source coordinate change across the destination's top edge.
        uv_x: [f32; 2],
        /// Source coordinate change down the destination's left edge.
        uv_y: [f32; 2],
    },
    /// Sample a generation-qualified offscreen GPU texture.
    ViewportTexture {
        /// Logical destination.
        rect: Rect,
        /// Horizontal and vertical corner radii.
        radius: [f32; 2],
        /// Window-local viewport identity.
        viewport: u64,
        /// Device lifetime.
        generation: u64,
    },
    /// Fill a non-zero winding path.
    FillPath {
        /// Scene-local geometry.
        path: PathId,
        /// Solid paint.
        color: Color,
    },
    /// Outline a vector path.
    StrokePath {
        /// Scene-local geometry.
        path: PathId,
        /// Solid paint.
        color: Color,
        /// Logical stroke width.
        width: f32,
    },
    /// Stroke a rectangle's inside edge, optionally with rounded corners.
    ///
    /// The ring is drawn inside `rect`: its outer edge is the rectangle
    /// boundary and its inner edge is inset by `width`. The stroke shares the
    /// corner radii with the corresponding fill, so a border stays inside a
    /// rounded background. Widths are clamped to half of the smaller side;
    /// zero, negative, or non-finite widths draw nothing.
    StrokeRect {
        /// The outer rectangle to stroke.
        rect: Rect,
        /// The stroke color.
        color: Color,
        /// Horizontal and vertical corner radii in logical pixels.
        ///
        /// Semantics match [`SceneCommand::FillRect::radius`].
        radius: [f32; 2],
        /// Inset stroke width in logical pixels.
        width: f32,
    },
    /// Restricts subsequent commands to `rect` until the matching
    /// [`SceneCommand::PopClip`].
    ///
    /// Clips nest; each command intersects with the current clip. A scene
    /// should balance every push with a pop.
    PushClip {
        /// The clip rectangle in logical pixels.
        rect: Rect,
    },
    /// Restores the clip that was active before the matching
    /// [`SceneCommand::PushClip`].
    PopClip,
    /// Starts an isolated opacity group.
    ///
    /// Everything emitted until the matching [`SceneCommand::PopOpacity`] is
    /// composited as one group, in-scene text included, so overlaps inside the
    /// group do not double-blend. Groups nest and compose multiplicatively.
    PushOpacity {
        /// Group opacity, clamped to `[0, 1]`.
        alpha: f32,
    },
    /// Ends the matching [`SceneCommand::PushOpacity`] group.
    PopOpacity,
    /// Starts a blend scope.
    ///
    /// Every fill, gradient, image, and in-scene text run painted until the
    /// matching [`SceneCommand::PopBlend`] combines with the content below it
    /// with `mode` instead of the default source-over. Each draw inside the
    /// scope blends on its own, so a background and a gradient of one element
    /// blend one after the other.
    ///
    /// Scopes nest. An inner scope replaces the mode of the outer scope until
    /// it ends.
    PushBlend {
        /// How the enclosed draws combine with the content below them.
        mode: BlendMode,
    },
    /// Ends the matching [`SceneCommand::PushBlend`] scope.
    PopBlend,
    /// Fill a rectangle with independent per-corner radii.
    FillCornersRect {
        /// The rectangle to fill.
        rect: Rect,
        /// The fill color.
        color: Color,
        /// Per-corner radii (`top_left`, `top_right`, `bottom_right`, `bottom_left`).
        radii: Corners,
    },
    /// Stroke a rectangle's inside edges with independent per-side widths and
    /// per-corner radii.
    StrokeEdgesRect {
        /// The outer rectangle to stroke.
        rect: Rect,
        /// The stroke color.
        color: Color,
        /// Per-side inset widths (`top`, `right`, `bottom`, `left`).
        widths: Edges,
        /// Per-corner radii (`top_left`, `top_right`, `bottom_right`, `bottom_left`).
        radii: Corners,
    },
    /// Restricts subsequent commands to a rounded rectangle until the matching
    /// [`SceneCommand::PopClip`].
    PushRoundedClip {
        /// The clip rectangle.
        rect: Rect,
        /// Per-corner clip radii.
        radii: Corners,
    },
    /// Draw a text run stored in the owning scene in painter's order.
    Text {
        /// Text run stored in the owning scene.
        text: TextId,
    },
}

impl SceneCommand {
    fn eq_with(&self, other: &Self, by_slot: bool) -> bool {
        match (self, other) {
            (
                Self::ViewportTexture {
                    rect: a,
                    radius: b,
                    viewport: c,
                    generation: d,
                },
                Self::ViewportTexture {
                    rect: e,
                    radius: f,
                    viewport: g,
                    generation: h,
                },
            ) => a == e && b == f && c == g && d == h,
            (Self::FillPath { path: a, color: x }, Self::FillPath { path: b, color: y }) => {
                x == y && (if by_slot { a.index == b.index } else { a == b })
            }
            (
                Self::StrokePath {
                    path: a,
                    color: x,
                    width: m,
                },
                Self::StrokePath {
                    path: b,
                    color: y,
                    width: n,
                },
            ) => m == n && x == y && (if by_slot { a.index == b.index } else { a == b }),
            (
                Self::ShadowRect {
                    rect: a_rect,
                    color: a_color,
                    radius: a_radius,
                    offset: a_offset,
                    blur: a_blur,
                    spread: a_spread,
                },
                Self::ShadowRect {
                    rect: b_rect,
                    color: b_color,
                    radius: b_radius,
                    offset: b_offset,
                    blur: b_blur,
                    spread: b_spread,
                },
            ) => {
                a_rect == b_rect
                    && a_color == b_color
                    && a_radius == b_radius
                    && a_offset == b_offset
                    && a_blur == b_blur
                    && a_spread == b_spread
            }
            (
                Self::FillRect {
                    rect: a_rect,
                    color: a_color,
                    radius: a_radius,
                },
                Self::FillRect {
                    rect: b_rect,
                    color: b_color,
                    radius: b_radius,
                },
            ) => a_rect == b_rect && a_color == b_color && a_radius == b_radius,
            (
                Self::GradientRect {
                    rect: a_rect,
                    radius: a_radius,
                    gradient: a_gradient,
                },
                Self::GradientRect {
                    rect: b_rect,
                    radius: b_radius,
                    gradient: b_gradient,
                },
            ) => {
                a_rect == b_rect
                    && a_radius == b_radius
                    && if by_slot {
                        a_gradient.same_slot(*b_gradient)
                    } else {
                        a_gradient == b_gradient
                    }
            }
            (
                Self::ImageRect {
                    rect: a_rect,
                    radius: a_radius,
                    image: a_image,
                    uv_origin: a_origin,
                    uv_x: a_x,
                    uv_y: a_y,
                },
                Self::ImageRect {
                    rect: b_rect,
                    radius: b_radius,
                    image: b_image,
                    uv_origin: b_origin,
                    uv_x: b_x,
                    uv_y: b_y,
                },
            ) => {
                a_rect == b_rect
                    && a_radius == b_radius
                    && if by_slot {
                        a_image.same_slot(*b_image)
                    } else {
                        a_image == b_image
                    }
                    && a_origin == b_origin
                    && a_x == b_x
                    && a_y == b_y
            }
            (
                Self::StrokeRect {
                    rect: a_rect,
                    color: a_color,
                    radius: a_radius,
                    width: a_width,
                },
                Self::StrokeRect {
                    rect: b_rect,
                    color: b_color,
                    radius: b_radius,
                    width: b_width,
                },
            ) => {
                a_rect == b_rect && a_color == b_color && a_radius == b_radius && a_width == b_width
            }
            (Self::PushClip { rect: a_rect }, Self::PushClip { rect: b_rect }) => a_rect == b_rect,
            (Self::PopClip, Self::PopClip) => true,
            (Self::PushOpacity { alpha: a_alpha }, Self::PushOpacity { alpha: b_alpha }) => {
                a_alpha == b_alpha
            }
            (Self::PopOpacity, Self::PopOpacity) => true,
            (Self::PushBlend { mode: a_mode }, Self::PushBlend { mode: b_mode }) => {
                a_mode == b_mode
            }
            (Self::PopBlend, Self::PopBlend) => true,
            (
                Self::FillCornersRect {
                    rect: a_rect,
                    color: a_color,
                    radii: a_radii,
                },
                Self::FillCornersRect {
                    rect: b_rect,
                    color: b_color,
                    radii: b_radii,
                },
            ) => a_rect == b_rect && a_color == b_color && a_radii == b_radii,
            (
                Self::StrokeEdgesRect {
                    rect: a_rect,
                    color: a_color,
                    widths: a_widths,
                    radii: a_radii,
                },
                Self::StrokeEdgesRect {
                    rect: b_rect,
                    color: b_color,
                    widths: b_widths,
                    radii: b_radii,
                },
            ) => {
                a_rect == b_rect && a_color == b_color && a_widths == b_widths && a_radii == b_radii
            }
            (
                Self::PushRoundedClip {
                    rect: a_rect,
                    radii: a_radii,
                },
                Self::PushRoundedClip {
                    rect: b_rect,
                    radii: b_radii,
                },
            ) => a_rect == b_rect && a_radii == b_radii,
            (Self::Text { text: a_text }, Self::Text { text: b_text }) => {
                if by_slot {
                    a_text.same_slot(*b_text)
                } else {
                    a_text == b_text
                }
            }
            _ => false,
        }
    }

    /// Compares two commands by their table slot, ignoring which scene owns
    /// the gradient, the image, or the text run.
    ///
    /// Damage diffing compares a frame with the frame before it. Those two
    /// frames are painted into different scenes, so their asset ids carry
    /// different namespaces even when both point at the same content. Slot
    /// comparison is what keeps that comparison stable across frames.
    ///
    /// Equal slots imply equal content for gradients and images, because a
    /// scene interns them. Text runs are stored in call order and are not
    /// interned, so two text commands at the same slot can resolve to different
    /// runs: damage diffing has to compare [`Scene::texts`] as well.
    pub fn same_slot(&self, other: &Self) -> bool {
        self.eq_with(other, true)
    }
}

impl PartialEq for SceneCommand {
    fn eq(&self, other: &Self) -> bool {
        self.eq_with(other, false)
    }
}

impl GradientId {
    /// Compares the table slot, ignoring which scene owns it.
    pub(super) const fn same_slot(self, other: Self) -> bool {
        self.index == other.index
    }
}

impl ImageId {
    /// Compares the table slot, ignoring which scene owns it.
    pub(super) const fn same_slot(self, other: Self) -> bool {
        self.index == other.index
    }
}

impl TextId {
    /// Compares the table slot, ignoring which scene owns it.
    pub(super) const fn same_slot(self, other: Self) -> bool {
        self.index == other.index
    }
}
