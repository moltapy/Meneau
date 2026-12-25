//! Display list and painting.
//!
//! # Color and alpha contract
//!
//! The display list carries **authored content**, and authored content is
//! always **straight (non-premultiplied) alpha in the sRGB-encoded space**.
//!
//! - [`Color`] holds sRGB-encoded channels and a straight alpha channel.
//! - [`ImageData`](crate::ImageData) holds sRGB-encoded RGBA8 pixels with
//!   straight alpha.
//! - Every [`SceneCommand`] color is a straight-alpha sRGB value. A scene
//!   never contains a premultiplied color.
//!
//! Premultiplication happens only inside a renderer, because premultiplied
//! compositing is exact for overlapping and translucent content. A renderer
//! converts the straight values it receives, blends them, and reports its
//! result with straight alpha again.
//!
//! A [`Scene`] can therefore be compared or diffed without any knowledge of
//! the backend that will draw it, and two backends that follow this contract
//! draw the same scene to the same image.

mod command;
mod committed;
mod geometry;
mod patch;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

#[cfg(doc)]
use crate::Color;
use crate::frame_report::copies;
use crate::{Corners, Gradient, ImageData, ImageFit, Point, QuarterTurn, Rect, SceneTextRun, Size};

pub use command::{GradientId, ImageId, PathId, SceneCommand, TextId};
use command::{NEXT_GRADIENT_NAMESPACE, NEXT_IMAGE_NAMESPACE, NEXT_TEXT_NAMESPACE, next_namespace};
pub use committed::CommittedScene;
use committed::SceneStorage;
use geometry::{gradient_fraction_point, gradient_hash, image_uv_transform};
pub use patch::{PaintEdit, PaintSlotId, PaintValue, ScenePatch, ScenePatchError};

/// An ordered display list of drawing commands and interned resources.
///
/// Every color in the list is straight-alpha sRGB, as described in the
/// module documentation. The list never holds a premultiplied value.
///
/// Equality compares what the scene draws: the command list and the gradient,
/// image, and text content each command resolves to. Two independently built
/// scenes with identical content compare equal.
#[derive(Debug)]
#[must_use]
pub struct Scene {
    commands: SceneStorage,
    resources: Arc<SceneResources>,
    contiguous: OnceLock<Vec<SceneCommand>>,
}

#[derive(Clone, Debug)]
struct SceneResources {
    paths: Vec<kurbo::BezPath>,
    gradients: Vec<Gradient>,
    images: Vec<ImageData>,
    texts: Vec<SceneTextRun>,
    /// Hash-indexed gradient lookup for O(1) interning (`hash -> table indices`).
    gradient_index: HashMap<u64, Vec<u32>>,
    /// Hash-indexed image lookup for O(1) interning (`content_hash -> table indices`).
    image_index: HashMap<u64, Vec<u32>>,
    gradient_namespace: u32,
    image_namespace: u32,
    text_namespace: u32,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            commands: SceneStorage::Building(Vec::new()),
            contiguous: OnceLock::new(),
            resources: Arc::new(SceneResources {
                paths: vec![],
                gradients: Vec::new(),
                images: Vec::new(),
                texts: Vec::new(),
                gradient_index: HashMap::new(),
                image_index: HashMap::new(),
                gradient_namespace: next_namespace(&NEXT_GRADIENT_NAMESPACE),
                image_namespace: next_namespace(&NEXT_IMAGE_NAMESPACE),
                text_namespace: next_namespace(&NEXT_TEXT_NAMESPACE),
            }),
        }
    }
}

impl SceneResources {
    fn payload_bytes(&self) -> u64 {
        use std::mem::size_of_val;
        // Arc-backed pixels, text and layouts stay shared. Count owned spans,
        // font names, stop arrays, table entries and interned index lists.
        let mut bytes = size_of_val(self.gradients.as_slice())
            + size_of_val(self.images.as_slice())
            + size_of_val(self.texts.as_slice());
        for path in &self.paths {
            bytes += size_of_val(path.elements());
        }
        for g in &self.gradients {
            bytes += size_of_val(g.stops());
        }
        for t in &self.texts {
            bytes +=
                size_of_val(t.spans.as_slice()) + t.font_family.as_ref().map_or(0, String::len);
        }
        for slots in self
            .gradient_index
            .values()
            .chain(self.image_index.values())
        {
            bytes += size_of::<(u64, Vec<u32>)>() + size_of_val(slots.as_slice());
        }
        bytes as u64
    }
}

impl Scene {
    fn command_bytes(&self) -> u64 {
        (self.len() * size_of::<SceneCommand>()) as u64
    }

    fn resources_mut(&mut self) -> &mut SceneResources {
        if Arc::strong_count(&self.resources) > 1 {
            copies(|c| {
                c.resource_table_copies += 1;
                c.scene_bytes_copied += self.resources.payload_bytes();
            });
        }
        Arc::make_mut(&mut self.resources)
    }

    fn share_snapshot(&self) -> Self {
        Self {
            commands: self.commands.snapshot(),
            resources: self.resources.clone(),
            contiguous: OnceLock::new(),
        }
    }
}

impl Clone for Scene {
    fn clone(&self) -> Self {
        self.share_snapshot()
    }
}

impl PartialEq for Scene {
    fn eq(&self, other: &Self) -> bool {
        self.draws_same(other)
    }
}

impl Scene {
    /// Creates an empty scene.
    pub fn new() -> Self {
        Self::default()
    }

    /// Store logical vector geometry without choosing a raster backend.
    pub fn add_path(&mut self, path: kurbo::BezPath) -> PathId {
        let table = self.resources_mut();
        let id = PathId {
            namespace: table.text_namespace,
            index: table.paths.len() as u32,
        };
        table.paths.push(path);
        id
    }
    /// Resolve a path only within the scene that supplied it.
    pub fn path(&self, id: PathId) -> Option<&kurbo::BezPath> {
        if id.namespace != self.resources.text_namespace {
            return None;
        }
        self.resources.paths.get(id.index as usize)
    }
    /// Appends a command.
    pub fn push(&mut self, command: SceneCommand) {
        self.contiguous.take();
        self.commands.push(command);
    }

    /// Fills `rect` with a gradient and returns its scene-local id.
    ///
    /// `gradient` uses border-box fractions; this method maps them
    /// into `rect` before interning. Stops are sorted, clamped to
    /// `0.0..=1.0`, and extended to both ends. Equal resolved gradients are
    /// interned and reuse one id. The returned id is only valid for this scene.
    pub fn push_gradient(
        &mut self,
        rect: Rect,
        radius: [f32; 2],
        gradient: impl Into<Gradient>,
    ) -> GradientId {
        let gradient = match gradient.into() {
            Gradient::Linear(linear) => {
                let start = gradient_fraction_point(linear.start(), rect);
                let end = gradient_fraction_point(linear.end(), rect);
                Gradient::Linear(linear.with_endpoints(start, end))
            }
            Gradient::Radial(radial) => {
                let center = gradient_fraction_point(radial.center(), rect);
                let radius = Point::new(
                    radial.radius().x * rect.width,
                    radial.radius().y * rect.height,
                );
                Gradient::Radial(radial.with_center_and_radius(center, radius))
            }
            Gradient::Conic(conic) => {
                let center = gradient_fraction_point(conic.center(), rect);
                Gradient::Conic(conic.with_center_and_angle(center, conic.start_angle()))
            }
        };
        self.push_gradient_resolved(rect, radius, gradient)
    }

    /// Interns a gradient that is already in scene space.
    fn push_gradient_resolved(
        &mut self,
        rect: Rect,
        radius: [f32; 2],
        gradient: Gradient,
    ) -> GradientId {
        let gradient = gradient.normalized();
        let hash = gradient_hash(&gradient);
        let existing = self.resources.gradient_index.get(&hash).and_then(|slots| {
            slots
                .iter()
                .copied()
                .find(|&slot| self.resources.gradients.get(slot as usize) == Some(&gradient))
        });
        let index = match existing {
            Some(slot) => slot,
            None => {
                let slot = self.resources.gradients.len() as u32;
                self.resources_mut().gradients.push(gradient);
                self.resources_mut()
                    .gradient_index
                    .entry(hash)
                    .or_default()
                    .push(slot);
                slot
            }
        };
        let id = GradientId {
            namespace: self.resources.gradient_namespace,
            index,
        };
        self.push(SceneCommand::GradientRect {
            rect,
            radius,
            gradient: id,
        });
        id
    }

    /// Resolves a gradient id stored in this scene.
    ///
    /// The returned geometry is in scene pixels, not border-box fractions.
    /// Returns `None` for ids created by an independent scene.
    pub fn gradient(&self, id: GradientId) -> Option<&Gradient> {
        if id.namespace != self.resources.gradient_namespace {
            return None;
        }
        self.resources.gradients.get(id.index as usize)
    }

    /// Returns the scene-local interned gradient table.
    ///
    /// [`SceneCommand::GradientRect`] stores only an index into this table, so
    /// two scenes can have equal command lists while a table entry differs.
    /// Damage diffing must compare this table, not just the commands.
    pub fn gradients(&self) -> &[Gradient] {
        &self.resources.gradients
    }

    /// Paints `image` into `rect` and returns its scene-local id.
    ///
    /// `fit` controls stretching, letterboxing, or cropping. This convenience
    /// entry point is axis-aligned; callers that transform images compute an oriented UV matrix
    /// for elements that are mirrored or rotated. Equal images are interned
    /// and reuse one id. The returned id is only valid for this scene or a
    /// clone of it.
    pub fn push_image(
        &mut self,
        rect: Rect,
        radius: [f32; 2],
        image: ImageData,
        fit: ImageFit,
    ) -> ImageId {
        let (uv_origin, uv_x, uv_y) =
            image_uv_transform(rect, &image, fit, QuarterTurn::None, false, false);
        self.push_image_resolved(rect, radius, image, uv_origin, uv_x, uv_y)
    }

    /// Interns an image and appends an already-resolved image command.
    fn push_image_resolved(
        &mut self,
        rect: Rect,
        radius: [f32; 2],
        image: ImageData,
        uv_origin: [f32; 2],
        uv_x: [f32; 2],
        uv_y: [f32; 2],
    ) -> ImageId {
        let hash = image.content_hash();
        let existing = self.resources.image_index.get(&hash).and_then(|slots| {
            slots
                .iter()
                .copied()
                .find(|&slot| self.resources.images.get(slot as usize) == Some(&image))
        });
        let index = match existing {
            Some(slot) => slot,
            None => {
                let slot = self.resources.images.len() as u32;
                self.resources_mut().images.push(image);
                self.resources_mut()
                    .image_index
                    .entry(hash)
                    .or_default()
                    .push(slot);
                slot
            }
        };
        let id = ImageId {
            namespace: self.resources.image_namespace,
            index,
        };
        self.push(SceneCommand::ImageRect {
            rect,
            radius,
            image: id,
            uv_origin,
            uv_x,
            uv_y,
        });
        id
    }

    /// Resolves an image id stored in this scene.
    ///
    /// Returns `None` for ids created by an independent scene.
    pub fn image(&self, id: ImageId) -> Option<&ImageData> {
        if id.namespace != self.resources.image_namespace {
            return None;
        }
        self.resources.images.get(id.index as usize)
    }

    /// Returns the scene-local interned image table.
    ///
    /// [`SceneCommand::ImageRect`] stores only an index into this table, so
    /// two scenes can have equal command lists while image content differs.
    /// Damage diffing must compare this table, not just the commands.
    pub fn images(&self) -> &[ImageData] {
        &self.resources.images
    }

    /// Stores `run` in this scene and emits [`SceneCommand::Text`].
    ///
    /// Text runs are not interned: each call appends a new slot, so a slot
    /// index alone does not identify the content of a run across scenes.
    pub fn push_text(&mut self, run: SceneTextRun) -> TextId {
        let index = self.resources.texts.len() as u32;
        self.resources_mut().texts.push(run);
        let id = TextId {
            namespace: self.resources.text_namespace,
            index,
        };
        self.push(SceneCommand::Text { text: id });
        id
    }

    /// Resolves a text run stored in this scene.
    pub fn text(&self, id: TextId) -> Option<&SceneTextRun> {
        if id.namespace != self.resources.text_namespace {
            return None;
        }
        self.resources.texts.get(id.index as usize)
    }

    /// Returns all text runs stored in this scene, in the order
    /// [`Scene::push_text`] stored them.
    ///
    /// [`SceneCommand::Text`] stores only an index into this table, and the
    /// index is positional, so two scenes can have equal command lists while a
    /// table entry differs. Damage diffing must compare this table, not just
    /// the commands.
    pub fn texts(&self) -> &[SceneTextRun] {
        &self.resources.texts
    }

    /// Attaches missing logical geometry before the scene is scaled or submitted.
    pub fn resolve_layouts(
        &mut self,
        mut shape: impl FnMut(&SceneTextRun) -> Option<crate::LayoutHandle>,
    ) {
        if self.resources.texts.iter().all(|run| run.layout.is_some()) {
            return;
        }
        for run in &mut self.resources_mut().texts {
            if run.layout.is_none() {
                run.layout = shape(run);
            }
        }
    }

    /// Restricts subsequent commands to `rect`.
    ///
    /// Clips nest. Call [`Scene::pop_clip`] to restore the previous clip.
    pub fn push_clip(&mut self, rect: Rect) {
        self.push(SceneCommand::PushClip { rect });
    }

    /// Restricts subsequent commands to a rounded rectangle.
    ///
    /// Falls back to [`Scene::push_clip`] when all corner radii are zero.
    pub fn push_rounded_clip(&mut self, rect: Rect, radii: Corners) {
        let radii = radii.clamped(Size::new(rect.width, rect.height));
        if radii.is_zero() {
            self.push_clip(rect);
        } else {
            self.push(SceneCommand::PushRoundedClip { rect, radii });
        }
    }

    /// Restores the clip that was active before the last [`Scene::push_clip`].
    pub fn pop_clip(&mut self) {
        self.push(SceneCommand::PopClip);
    }

    /// Returns the commands in painter's order.
    pub fn commands(&self) -> &[SceneCommand] {
        match &self.commands {
            SceneStorage::Building(cmds) => cmds,
            SceneStorage::Committed { .. } => self.contiguous.get_or_init(|| {
                copies(|c| {
                    c.commands_materializations += 1;
                    c.scene_bytes_copied += self.command_bytes();
                });
                self.iter_commands().copied().collect()
            }),
        }
    }

    /// Interleave additional paint at command boundaries, preserving all original
    /// resource IDs. The callback runs once before each command and once at the end.
    /// It must leave the clip, opacity and blend stacks balanced.
    pub fn interleave(&self, mut paint: impl FnMut(usize, &mut Scene)) -> Self {
        let mut out = Self {
            commands: SceneStorage::Building(Vec::with_capacity(self.len())),
            resources: self.resources.clone(),
            contiguous: OnceLock::new(),
        };
        for (i, command) in self.iter_commands().enumerate() {
            paint(i, &mut out);
            out.push(*command);
        }
        paint(self.len(), &mut out);
        out
    }

    /// Traverses shared commands in paint order without populating the contiguous cache.
    pub fn iter_commands(&self) -> impl ExactSizeIterator<Item = &SceneCommand> + '_ {
        self.commands.iter()
    }

    /// Returns whether two scenes draw the same thing.
    ///
    /// The comparison resolves the gradient and the image behind every
    /// command, so two scenes that draw different assets are never equal even
    /// when their command lists match slot by slot. Two scenes painted
    /// independently from the same content compare equal.
    pub fn draws_same(&self, other: &Self) -> bool {
        self.commands.len() == other.commands.len()
            && self
                .iter_commands()
                .zip(other.iter_commands())
                .all(|(left, right)| self.command_eq(left, other, right))
    }

    /// Compares one command of this scene with one command of `other`.
    ///
    /// [`SceneCommand`]'s equality compares asset ids by namespace and
    /// index, so a command taken from another scene is never equal to it.
    /// This method compares what the two commands draw instead.
    pub fn command_eq(&self, left: &SceneCommand, other: &Self, right: &SceneCommand) -> bool {
        if !left.same_slot(right) {
            return false;
        }
        match (left, right) {
            (SceneCommand::FillPath { path: a, .. }, SceneCommand::FillPath { path: b, .. })
            | (
                SceneCommand::StrokePath { path: a, .. },
                SceneCommand::StrokePath { path: b, .. },
            ) => self.path(*a) == other.path(*b),
            (
                SceneCommand::GradientRect {
                    gradient: left_gradient,
                    ..
                },
                SceneCommand::GradientRect {
                    gradient: right_gradient,
                    ..
                },
            ) => self.gradient(*left_gradient) == other.gradient(*right_gradient),
            (
                SceneCommand::ImageRect {
                    image: left_image, ..
                },
                SceneCommand::ImageRect {
                    image: right_image, ..
                },
            ) => self.image(*left_image) == other.image(*right_image),
            (SceneCommand::Text { text: left_text }, SceneCommand::Text { text: right_text }) => {
                self.text(*left_text) == other.text(*right_text)
            }
            _ => true,
        }
    }

    /// Returns the number of commands.
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Returns `true` when the scene has no commands.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Removes all commands and interned assets.
    ///
    /// All three asset namespaces advance, so ids from before the clear do not
    /// resolve against gradients, images, or text runs added afterward.
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Transfers existing buffers at native scale, including text and images.
    pub fn into_scaled(self, factor: f32) -> Self {
        if factor == 1.0 || !factor.is_finite() || factor <= 0.0 {
            copies(|c| c.whole_scene_scale_calls += 1);
            self
        } else {
            self.scale(factor)
        }
    }

    /// Returns a copy of this scene scaled from logical to physical coordinates.
    pub fn scale(&self, factor: f32) -> Self {
        copies(|c| c.whole_scene_scale_calls += 1);
        let factor = if factor.is_finite() && factor > 0.0 {
            factor
        } else {
            1.0
        };
        if (factor - 1.0).abs() < 1e-6 {
            return self.clone();
        }
        copies(|c| {
            c.scene_bytes_copied += self.command_bytes() + self.resources.payload_bytes();
            c.full_scene_clones += 1;
            c.resource_table_copies += 1;
        });
        let mut out = Self::new();
        let table = out.resources_mut();
        table.paths = self
            .resources
            .paths
            .iter()
            .map(|p| kurbo::Affine::scale(factor as f64) * p)
            .collect();
        table.gradients = self
            .resources
            .gradients
            .iter()
            .map(|g| match g {
                Gradient::Linear(l) => Gradient::Linear(
                    l.clone()
                        .with_endpoints(l.start().scale(factor), l.end().scale(factor)),
                ),
                Gradient::Radial(r) => Gradient::Radial(
                    r.clone()
                        .with_center_and_radius(r.center().scale(factor), r.radius().scale(factor)),
                ),
                Gradient::Conic(c) => Gradient::Conic(
                    c.clone()
                        .with_center_and_angle(c.center().scale(factor), c.start_angle()),
                ),
            })
            .collect();
        table.images = self.resources.images.clone();
        table.image_index = self.resources.image_index.clone();
        for (slot, gradient) in table.gradients.iter().enumerate() {
            table
                .gradient_index
                .entry(gradient_hash(gradient))
                .or_default()
                .push(slot as u32);
        }
        table.texts = self
            .resources
            .texts
            .iter()
            .map(|t| t.scale(factor))
            .collect();
        out.commands = SceneStorage::Building(
            self.iter_commands()
                .map(|cmd| match cmd {
                    SceneCommand::ShadowRect {
                        rect,
                        color,
                        radius,
                        offset,
                        blur,
                        spread,
                    } => SceneCommand::ShadowRect {
                        rect: rect.scale(factor),
                        color: *color,
                        radius: [radius[0] * factor, radius[1] * factor],
                        offset: offset.scale(factor),
                        blur: *blur * factor,
                        spread: *spread * factor,
                    },
                    SceneCommand::FillRect {
                        rect,
                        color,
                        radius,
                    } => SceneCommand::FillRect {
                        rect: rect.scale(factor),
                        color: *color,
                        radius: [radius[0] * factor, radius[1] * factor],
                    },
                    SceneCommand::FillCornersRect { rect, color, radii } => {
                        SceneCommand::FillCornersRect {
                            rect: rect.scale(factor),
                            color: *color,
                            radii: radii.scale(factor),
                        }
                    }
                    SceneCommand::GradientRect {
                        rect,
                        radius,
                        gradient,
                    } => SceneCommand::GradientRect {
                        rect: rect.scale(factor),
                        radius: [radius[0] * factor, radius[1] * factor],
                        gradient: GradientId {
                            namespace: table.gradient_namespace,
                            index: gradient.index,
                        },
                    },
                    SceneCommand::FillPath { path, color } => SceneCommand::FillPath {
                        path: PathId {
                            namespace: table.text_namespace,
                            index: path.index,
                        },
                        color: *color,
                    },
                    SceneCommand::StrokePath { path, color, width } => SceneCommand::StrokePath {
                        path: PathId {
                            namespace: table.text_namespace,
                            index: path.index,
                        },
                        color: *color,
                        width: width * factor,
                    },
                    SceneCommand::ViewportTexture {
                        rect,
                        radius,
                        viewport,
                        generation,
                    } => SceneCommand::ViewportTexture {
                        rect: rect.scale(factor),
                        radius: [radius[0] * factor, radius[1] * factor],
                        viewport: *viewport,
                        generation: *generation,
                    },
                    SceneCommand::ImageRect {
                        rect,
                        radius,
                        image,
                        uv_origin,
                        uv_x,
                        uv_y,
                    } => SceneCommand::ImageRect {
                        rect: rect.scale(factor),
                        radius: [radius[0] * factor, radius[1] * factor],
                        image: ImageId {
                            namespace: table.image_namespace,
                            index: image.index,
                        },
                        uv_origin: *uv_origin,
                        uv_x: *uv_x,
                        uv_y: *uv_y,
                    },
                    SceneCommand::StrokeRect {
                        rect,
                        color,
                        radius,
                        width,
                    } => SceneCommand::StrokeRect {
                        rect: rect.scale(factor),
                        color: *color,
                        radius: [radius[0] * factor, radius[1] * factor],
                        width: *width * factor,
                    },
                    SceneCommand::StrokeEdgesRect {
                        rect,
                        color,
                        widths,
                        radii,
                    } => SceneCommand::StrokeEdgesRect {
                        rect: rect.scale(factor),
                        color: *color,
                        widths: widths.scale(factor),
                        radii: radii.scale(factor),
                    },
                    SceneCommand::PushClip { rect } => SceneCommand::PushClip {
                        rect: rect.scale(factor),
                    },
                    SceneCommand::PushRoundedClip { rect, radii } => {
                        SceneCommand::PushRoundedClip {
                            rect: rect.scale(factor),
                            radii: radii.scale(factor),
                        }
                    }
                    SceneCommand::PopClip => SceneCommand::PopClip,
                    SceneCommand::PushOpacity { alpha } => {
                        SceneCommand::PushOpacity { alpha: *alpha }
                    }
                    SceneCommand::PopOpacity => SceneCommand::PopOpacity,
                    SceneCommand::PushBlend { mode } => SceneCommand::PushBlend { mode: *mode },
                    SceneCommand::PopBlend => SceneCommand::PopBlend,
                    SceneCommand::Text { text } => SceneCommand::Text {
                        text: TextId {
                            namespace: table.text_namespace,
                            index: text.index,
                        },
                    },
                })
                .collect(),
        );
        out
    }
}
