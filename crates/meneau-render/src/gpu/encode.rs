//! Scene, layer, damage, and text command encoding into GPU instance buffers.

use meneau_core::{
    BlendMode, Color, Corners, Damage, Gradient, Point, QuarterTurn, Rect, Scene, SceneCommand,
    SceneTextRun,
};
use meneau_text::{GlyphRasterizer, ShapedLine};

use crate::clip::{ClipShape, clip_bounds, finite_radius, finite_rect};
use crate::text_layout::{
    scene_text_has_visible_color, scene_text_style, span_background_rects, subpixel_origin,
};
use crate::types::rotate_rect_about;
use crate::{RenderError, RenderLayer, RenderStats, RepaintReason};

use super::instances::{
    GlyphInstance, GradientInstance, GradientKind, GradientStopRaw, ImageInstance, RectInstance,
    ShadowInstance,
};
use super::pass::{push_gradient_range, push_rect_range, push_shadow_range};
use super::{DrawOp, GpuRenderer, to_rgba};

impl GpuRenderer {
    /// Renders a scene into `view`.
    ///
    /// The target is cleared to transparent. Paint an opaque background
    /// through the scene when the image should start opaque. The target format
    /// must match the format passed to [`GpuRenderer::new`] or
    /// [`GpuRenderer::new_with_device`].
    ///
    /// A malformed scene with unbalanced `PushOpacity`/`PopOpacity` returns
    /// [`RenderError::UnbalancedOpacity`] without changing the target: the
    /// frame is abandoned before any draw is submitted, like the CPU backend.
    ///
    /// Returns counts for work submitted this frame. GPU execution is
    /// asynchronous and is not included.
    pub fn render(
        &mut self,
        view: &wgpu::TextureView,
        scene: &Scene,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<RenderStats, RenderError> {
        self.render_layers_damage(view, &[RenderLayer::new(scene)], &Damage::Full, rasterizer)
    }

    /// Renders ordered layers into `view`.
    ///
    /// Layers paint in slice order, so later layers cover earlier ones.
    /// The target is cleared once before the first layer.
    ///
    /// A malformed scene with unbalanced `PushOpacity`/`PopOpacity` returns
    /// [`RenderError::UnbalancedOpacity`] without changing the target: the
    /// frame is abandoned before any draw is submitted, like the CPU backend.
    pub fn render_layers(
        &mut self,
        view: &wgpu::TextureView,
        layers: &[RenderLayer<'_>],
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<RenderStats, RenderError> {
        self.render_layers_damage(view, layers, &Damage::Full, rasterizer)
    }

    /// Renders ordered layers and repaints only `damage`.
    ///
    /// The target must retain its previous contents. `damage` is normalized
    /// against the target before use: fractional edges expand to whole pixels,
    /// touching regions merge, and excessive or large damage becomes a full
    /// repaint. Each partial region is cleared to transparent and then painted
    /// with all layers in order.
    ///
    /// The caller still owns presentation. For a surface that does not
    /// preserve contents, render into a retained texture and copy it to the
    /// surface with [`GpuRenderer::blit`].
    ///
    /// A malformed scene with unbalanced `PushOpacity`/`PopOpacity` returns
    /// [`RenderError::UnbalancedOpacity`] without changing the target: the
    /// frame is abandoned before any draw is submitted, like the CPU backend.
    pub fn render_layers_damage(
        &mut self,
        view: &wgpu::TextureView,
        layers: &[RenderLayer<'_>],
        damage: &Damage,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<RenderStats, RenderError> {
        if damage.is_none() {
            return Ok(RenderStats::default());
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("meneau frame encoder"),
            });
        let stats = self.encode_layers_damage(&mut encoder, view, layers, damage, rasterizer)?;
        self.queue.submit([encoder.finish()]);
        Ok(stats)
    }

    /// Record the same passes as [Self::render_layers_damage] without submitting.
    /// Submit on this renderer's queue before encoding another scene or resizing:
    /// uploads use shared instance buffers. A final [Self::encode_blit] may be
    /// appended to the same encoder. Discard the encoder on error.
    pub fn encode_layers_damage(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        layers: &[RenderLayer<'_>],
        damage: &Damage,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<RenderStats, RenderError> {
        let mut reset_tried = self.atlas.entries.is_empty();
        loop {
            match self.render_impl(
                encoder,
                view,
                layers.iter().map(|layer| layer.scene),
                damage,
                rasterizer,
            ) {
                Err(RenderError::AtlasFull) => {
                    if !reset_tried {
                        // Shelf eviction could not make room. The failed attempt
                        // allocated some entries but submitted no draw calls, so
                        // discarding the cache and rebuilding the frame is safe.
                        self.atlas.reset();
                        reset_tried = true;
                        continue;
                    }
                    if self.grow_atlas() {
                        continue;
                    }
                    return Err(RenderError::AtlasFull);
                }
                result => return result,
            }
        }
    }

    /// Drops the draw data of a frame.
    ///
    /// A frame that is abandoned before it reaches the GPU leaves the target
    /// with its previous contents. The partly built instance buffers are
    /// dropped with it, so the next frame starts from the same state as a
    /// frame that was never begun.
    pub(super) fn discard_frame_state(&mut self) {
        self.rect_instances.clear();
        self.gradient_instances.clear();
        self.gradient_stops.clear();
        self.image_instances.clear();
        self.image_slots.clear();
        self.shadow_instances.clear();
        self.glyph_instances.clear();
        self.draw_ops.clear();
    }

    fn render_impl<'scene, I>(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        layers: I,
        damage: &Damage,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<RenderStats, RenderError>
    where
        I: IntoIterator<Item = &'scene Scene>,
    {
        let _span = tracing::trace_span!(
            target: "meneau::render",
            "meneau.render",
            target_width = self.width,
            target_height = self.height,
        )
        .entered();
        self.atlas.begin_frame();
        self.frame_instance_upload_bytes = 0;
        self.discard_frame_state();
        let target = Rect::new(0.0, 0.0, self.width as f32, self.height as f32);
        let normalized = damage.clone().normalized(target);
        let mut repaint_reason = if normalized.is_full() && !damage.is_full() {
            Some(
                if damage.rectangles().iter().any(|r| {
                    ![r.x, r.y, r.right(), r.bottom()]
                        .into_iter()
                        .all(f32::is_finite)
                }) {
                    RepaintReason::ConservativeBounds
                } else {
                    RepaintReason::DamageThreshold
                },
            )
        } else {
            None
        };
        let mut damage = normalized;
        if self.sample_count > 1 && !damage.is_full() && !damage.is_none() {
            repaint_reason = Some(RepaintReason::Multisampling);
            // A multisampled frame resolves the whole attachment, so a
            // partial repaint would leave the rest of the target stale.
            damage = Damage::Full;
        }
        if damage.is_none() {
            tracing::trace!(
                name: "skipped_empty_damage",
                target: "meneau::render",
                "skipped empty damage"
            );
            return Ok(RenderStats::default());
        }
        self.image_frame_sequence = self.image_frame_sequence.wrapping_add(1);
        let damage_bounds = if damage.is_full() {
            target
        } else {
            damage.bounds().unwrap_or(Rect::ZERO)
        };

        // One record per rounded push. Shared prefixes are linked by a
        // one-based index (zero means no rounded ancestor).
        let mut arcs: Vec<[[f32; 4]; 3]> = Vec::new();
        let mut max_opacity_depth = 0usize;
        // Every opacity group owns one slot of the composite uniform buffer.
        let mut opacity_slot = 0u32;
        for scene in layers {
            let mut rect_start = self.rect_instances.len() as u32;
            let mut gradient_start = self.gradient_instances.len() as u32;
            let mut shadow_start = self.shadow_instances.len() as u32;
            let mut opacity_depth = 0usize;
            self.clip_stack.reset(target);
            let mut clip = target;
            let mut clip_head = [0.0; 4];
            let mut parents = Vec::new();
            // The blend scope applies to the primitives painted inside it.
            // Scopes nest, so the previous mode is kept on a stack.
            //
            // An opacity group is composited with `Normal` whichever mode the
            // enclosing scope selects: the composite pass has one pipeline with
            // premultiplied alpha blending, and the CPU backend's group
            // composite blends the same way. Only the primitives inside the
            // group see the scope's mode.
            let mut blend = BlendMode::Normal;
            let mut blends: Vec<(BlendMode, bool)> = Vec::new();
            for command in scene.iter_commands() {
                if matches!(
                    command,
                    SceneCommand::PushBlend { .. } | SceneCommand::PopBlend
                ) {
                    self.flush_ranges(
                        &mut rect_start,
                        &mut gradient_start,
                        &mut shadow_start,
                        blend,
                    );
                }
                let next = match crate::types::blend_scope(*command, &mut blends, &mut blend) {
                    Ok(next) => next,
                    Err(error) => {
                        self.discard_frame_state();
                        return Err(error);
                    }
                };
                let Some((command, composite)) = next else {
                    continue;
                };
                match command {
                    SceneCommand::ShadowRect {
                        rect,
                        color,
                        radius,
                        offset,
                        blur,
                        spread,
                    } => {
                        let blur = if blur.is_finite() { blur.max(0.0) } else { 0.0 };
                        let spread = if spread.is_finite() { spread } else { 0.0 };
                        let offset = Point::new(
                            if offset.x.is_finite() { offset.x } else { 0.0 },
                            if offset.y.is_finite() { offset.y } else { 0.0 },
                        );
                        if rect.is_empty() || color.a == 0 || !finite_rect(rect) {
                            continue;
                        }
                        let shape = Rect::new(
                            rect.x + offset.x - spread,
                            rect.y + offset.y - spread,
                            rect.width + spread * 2.0,
                            rect.height + spread * 2.0,
                        );
                        if shape.is_empty() || !finite_rect(shape) {
                            continue;
                        }
                        let quad = Rect::new(
                            shape.x - blur,
                            shape.y - blur,
                            shape.width + blur * 2.0,
                            shape.height + blur * 2.0,
                        );
                        if !finite_rect(quad)
                            || quad.intersect(clip).is_empty()
                            || quad.intersect(damage_bounds).is_empty()
                        {
                            continue;
                        }
                        push_rect_range(
                            &mut self.draw_ops,
                            rect_start,
                            self.rect_instances.len(),
                            blend,
                        );
                        rect_start = self.rect_instances.len() as u32;
                        push_gradient_range(
                            &mut self.draw_ops,
                            gradient_start,
                            self.gradient_instances.len(),
                            blend,
                        );
                        gradient_start = self.gradient_instances.len() as u32;
                        self.shadow_instances.push(ShadowInstance {
                            rect: [quad.x, quad.y, quad.width, quad.height],
                            shape: [shape.x, shape.y, shape.width, shape.height],
                            color: to_rgba(color, self.linear_colors),
                            clip: clip_bounds(clip),
                            clip_head,
                            radius: finite_radius([
                                if radius[0] > 0.0 {
                                    radius[0] + spread
                                } else {
                                    0.0
                                },
                                if radius[1] > 0.0 {
                                    radius[1] + spread
                                } else {
                                    0.0
                                },
                            ]),
                            blur,
                            _padding: 0.0,
                        });
                    }
                    SceneCommand::FillRect {
                        rect,
                        color,
                        radius,
                    } => {
                        let aa_rect = Rect::new(
                            rect.x - 1.0,
                            rect.y - 1.0,
                            rect.width + 2.0,
                            rect.height + 2.0,
                        );
                        if color.a == 0
                            || !finite_rect(rect)
                            || !finite_rect(clip)
                            || rect.is_empty()
                            || clip.is_empty()
                            || aa_rect.intersect(clip).is_empty()
                            || aa_rect.intersect(damage_bounds).is_empty()
                        {
                            continue;
                        }
                        push_gradient_range(
                            &mut self.draw_ops,
                            gradient_start,
                            self.gradient_instances.len(),
                            blend,
                        );
                        gradient_start = self.gradient_instances.len() as u32;
                        push_shadow_range(
                            &mut self.draw_ops,
                            shadow_start,
                            self.shadow_instances.len(),
                        );
                        shadow_start = self.shadow_instances.len() as u32;
                        let r = finite_radius(radius);
                        self.rect_instances.push(RectInstance {
                            rect: [rect.x, rect.y, rect.width, rect.height],
                            color: to_rgba(color, self.linear_colors),
                            clip: clip_bounds(clip),
                            clip_head,
                            radii: [r[0], r[1], 0.0, 0.0],
                            stroke: [0.0; 4],
                            flags: [1.0, 0.0, 0.0, 0.0],
                        });
                    }
                    SceneCommand::FillCornersRect { rect, color, radii } => {
                        let aa_rect = Rect::new(
                            rect.x - 1.0,
                            rect.y - 1.0,
                            rect.width + 2.0,
                            rect.height + 2.0,
                        );
                        if color.a == 0
                            || !finite_rect(rect)
                            || !finite_rect(clip)
                            || rect.is_empty()
                            || clip.is_empty()
                            || aa_rect.intersect(clip).is_empty()
                            || aa_rect.intersect(damage_bounds).is_empty()
                        {
                            continue;
                        }
                        push_gradient_range(
                            &mut self.draw_ops,
                            gradient_start,
                            self.gradient_instances.len(),
                            blend,
                        );
                        gradient_start = self.gradient_instances.len() as u32;
                        push_shadow_range(
                            &mut self.draw_ops,
                            shadow_start,
                            self.shadow_instances.len(),
                        );
                        shadow_start = self.shadow_instances.len() as u32;
                        self.rect_instances.push(RectInstance {
                            rect: [rect.x, rect.y, rect.width, rect.height],
                            color: to_rgba(color, self.linear_colors),
                            clip: clip_bounds(clip),
                            clip_head,
                            radii: radii.to_array(),
                            stroke: [0.0; 4],
                            flags: [0.0, 0.0, 0.0, 0.0],
                        });
                    }
                    SceneCommand::StrokeRect {
                        rect,
                        color,
                        radius,
                        width,
                    } => {
                        let width = if width.is_finite() {
                            width.max(0.0)
                        } else {
                            0.0
                        };
                        let aa_rect = Rect::new(
                            rect.x - 1.0,
                            rect.y - 1.0,
                            rect.width + 2.0,
                            rect.height + 2.0,
                        );
                        if color.a == 0
                            || width == 0.0
                            || !finite_rect(rect)
                            || !finite_rect(clip)
                            || rect.is_empty()
                            || clip.is_empty()
                            || aa_rect.intersect(clip).is_empty()
                            || aa_rect.intersect(damage_bounds).is_empty()
                        {
                            continue;
                        }
                        push_gradient_range(
                            &mut self.draw_ops,
                            gradient_start,
                            self.gradient_instances.len(),
                            blend,
                        );
                        gradient_start = self.gradient_instances.len() as u32;
                        push_shadow_range(
                            &mut self.draw_ops,
                            shadow_start,
                            self.shadow_instances.len(),
                        );
                        shadow_start = self.shadow_instances.len() as u32;
                        let r = finite_radius(radius);
                        self.rect_instances.push(RectInstance {
                            rect: [rect.x, rect.y, rect.width, rect.height],
                            color: to_rgba(color, self.linear_colors),
                            clip: clip_bounds(clip),
                            clip_head,
                            radii: [r[0], r[1], 0.0, 0.0],
                            stroke: [width; 4],
                            flags: [1.0, 0.0, 0.0, 0.0],
                        });
                    }
                    SceneCommand::StrokeEdgesRect {
                        rect,
                        color,
                        widths,
                        radii,
                    } => {
                        let stroke = widths.sanitized_array();
                        let aa_rect = Rect::new(
                            rect.x - 1.0,
                            rect.y - 1.0,
                            rect.width + 2.0,
                            rect.height + 2.0,
                        );
                        if color.a == 0
                            || (stroke[0] == 0.0
                                && stroke[1] == 0.0
                                && stroke[2] == 0.0
                                && stroke[3] == 0.0)
                            || !finite_rect(rect)
                            || !finite_rect(clip)
                            || rect.is_empty()
                            || clip.is_empty()
                            || aa_rect.intersect(clip).is_empty()
                            || aa_rect.intersect(damage_bounds).is_empty()
                        {
                            continue;
                        }
                        push_gradient_range(
                            &mut self.draw_ops,
                            gradient_start,
                            self.gradient_instances.len(),
                            blend,
                        );
                        gradient_start = self.gradient_instances.len() as u32;
                        push_shadow_range(
                            &mut self.draw_ops,
                            shadow_start,
                            self.shadow_instances.len(),
                        );
                        shadow_start = self.shadow_instances.len() as u32;
                        self.rect_instances.push(RectInstance {
                            rect: [rect.x, rect.y, rect.width, rect.height],
                            color: to_rgba(color, self.linear_colors),
                            clip: clip_bounds(clip),
                            clip_head,
                            radii: radii.to_array(),
                            stroke,
                            flags: [0.0, 0.0, 0.0, 0.0],
                        });
                    }
                    SceneCommand::GradientRect {
                        rect,
                        radius,
                        gradient,
                    } => {
                        let Some(definition) = scene.gradient(gradient) else {
                            tracing::warn!(
                                target: "meneau::render",
                                ?gradient,
                                "scene gradient id does not resolve"
                            );
                            continue;
                        };
                        let (start, end, angle, kind) = match definition {
                            Gradient::Linear(linear) => (
                                [linear.start().x, linear.start().y],
                                [linear.end().x, linear.end().y],
                                0.0,
                                GradientKind::Linear as u32,
                            ),
                            Gradient::Radial(radial) => (
                                [radial.center().x, radial.center().y],
                                [radial.radius().x, radial.radius().y],
                                0.0,
                                GradientKind::Radial as u32,
                            ),
                            Gradient::Conic(conic) => (
                                [conic.center().x, conic.center().y],
                                [0.0, 0.0],
                                conic.start_angle(),
                                GradientKind::Conic as u32,
                            ),
                            _ => {
                                self.discard_frame_state();
                                return Err(RenderError::Unsupported("gradient"));
                            }
                        };
                        let aa_rect = Rect::new(
                            rect.x - 1.0,
                            rect.y - 1.0,
                            rect.width + 2.0,
                            rect.height + 2.0,
                        );
                        if definition.stops().is_empty()
                            || !finite_rect(rect)
                            || !finite_rect(clip)
                            || rect.is_empty()
                            || clip.is_empty()
                            || aa_rect.intersect(clip).is_empty()
                            || aa_rect.intersect(damage_bounds).is_empty()
                        {
                            continue;
                        }
                        push_rect_range(
                            &mut self.draw_ops,
                            rect_start,
                            self.rect_instances.len(),
                            blend,
                        );
                        rect_start = self.rect_instances.len() as u32;
                        push_shadow_range(
                            &mut self.draw_ops,
                            shadow_start,
                            self.shadow_instances.len(),
                        );
                        shadow_start = self.shadow_instances.len() as u32;
                        let first_stop = self.gradient_stops.len() as u32;
                        self.gradient_stops
                            .extend(definition.stops().iter().map(|stop| GradientStopRaw {
                                color: to_rgba(stop.color, self.linear_colors),
                                offset: [stop.offset, 0.0, 0.0, 0.0],
                            }));
                        self.gradient_instances.push(GradientInstance {
                            rect: [rect.x, rect.y, rect.width, rect.height],
                            clip: clip_bounds(clip),
                            clip_head,
                            start,
                            end,
                            radius: finite_radius(radius),
                            angle,
                            kind,
                            first_stop,
                            stop_count: definition.stops().len() as u32,
                        });
                    }
                    SceneCommand::ImageRect { .. }
                    | SceneCommand::ViewportTexture { .. }
                    | SceneCommand::FillPath { .. }
                    | SceneCommand::StrokePath { .. } => {
                        use super::TextureSlot;
                        let raster;
                        let (rect, radius, image, uv_origin, uv_x, uv_y, viewport) = match command {
                            SceneCommand::ImageRect {
                                rect,
                                radius,
                                image,
                                uv_origin,
                                uv_x,
                                uv_y,
                            } => {
                                let Some(data) = scene.image(image) else {
                                    continue;
                                };
                                (rect, radius, Some(data), uv_origin, uv_x, uv_y, None)
                            }
                            SceneCommand::ViewportTexture {
                                rect,
                                radius,
                                viewport,
                                generation,
                            } => {
                                if self
                                    .viewports
                                    .get(&viewport)
                                    .is_none_or(|v| v.generation.0 != generation)
                                {
                                    continue;
                                }
                                (
                                    rect,
                                    radius,
                                    None,
                                    [0., 0.],
                                    [1., 0.],
                                    [0., 1.],
                                    Some(viewport),
                                )
                            }
                            _ => {
                                let Some((rect, pixels)) =
                                    crate::vector::rasterize(scene, command, clip)
                                else {
                                    continue;
                                };
                                raster = pixels;
                                (
                                    rect,
                                    [0.; 2],
                                    Some(&raster),
                                    [0., 0.],
                                    [1., 0.],
                                    [0., 1.],
                                    None,
                                )
                            }
                        };
                        let aa_rect = Rect::new(
                            rect.x - 1.0,
                            rect.y - 1.0,
                            rect.width + 2.0,
                            rect.height + 2.0,
                        );
                        if !finite_rect(rect)
                            || !finite_rect(clip)
                            || rect.is_empty()
                            || clip.is_empty()
                            || aa_rect.intersect(clip).is_empty()
                            || aa_rect.intersect(damage_bounds).is_empty()
                        {
                            continue;
                        }
                        if !uv_origin[0].is_finite()
                            || !uv_origin[1].is_finite()
                            || !uv_x[0].is_finite()
                            || !uv_x[1].is_finite()
                            || !uv_y[0].is_finite()
                            || !uv_y[1].is_finite()
                        {
                            continue;
                        }
                        push_rect_range(
                            &mut self.draw_ops,
                            rect_start,
                            self.rect_instances.len(),
                            blend,
                        );
                        rect_start = self.rect_instances.len() as u32;
                        push_gradient_range(
                            &mut self.draw_ops,
                            gradient_start,
                            self.gradient_instances.len(),
                            blend,
                        );
                        gradient_start = self.gradient_instances.len() as u32;
                        push_shadow_range(
                            &mut self.draw_ops,
                            shadow_start,
                            self.shadow_instances.len(),
                        );
                        shadow_start = self.shadow_instances.len() as u32;
                        let Some(slot) = viewport.map(TextureSlot::Viewport).or_else(|| {
                            image
                                .and_then(|data| self.image_slot(data))
                                .map(TextureSlot::Image)
                        }) else {
                            continue;
                        };
                        let index = self.image_instances.len() as u32;
                        self.image_instances.push(ImageInstance {
                            rect: [rect.x, rect.y, rect.width, rect.height],
                            clip: clip_bounds(clip),
                            clip_head,
                            radius: finite_radius(radius),
                            uv_origin,
                            uv_x,
                            uv_y,
                        });
                        self.image_slots.push(slot);
                        // Coalesce consecutive instances of the same texture slot and
                        // blend mode into a single instanced GPU draw call.
                        //
                        // Two image instances only count as consecutive when no other
                        // primitive was appended between them. A pending rect,
                        // gradient, or shadow range means a fill, stroke, rounded fill,
                        // gradient, or shadow sits between the two images in painter's
                        // order; appending the second image to the earlier operation
                        // would move it in front of that primitive. The ranges above
                        // are flushed by every arm that appends an instance of another
                        // kind, and the image operation itself is the last draw
                        // operation, so the two checks together mean "nothing was
                        // painted since the previous image instance".
                        let nothing_pending = rect_start == self.rect_instances.len() as u32
                            && gradient_start == self.gradient_instances.len() as u32
                            && shadow_start == self.shadow_instances.len() as u32;
                        let coalescable = matches!(
                            self.draw_ops.last(),
                            Some(DrawOp::Images {
                                range,
                                blend: prev_blend,
                            }) if *prev_blend == blend
                                && range.end == index
                                && self.image_slots.get(range.start as usize).copied() == Some(slot)
                        );
                        if nothing_pending && coalescable {
                            if let Some(DrawOp::Images { range, .. }) = self.draw_ops.last_mut() {
                                range.end = index + 1;
                            }
                        } else {
                            self.draw_ops.push(DrawOp::Images {
                                range: index..index + 1,
                                blend,
                            });
                        }
                    }
                    SceneCommand::PushBlend { .. } | SceneCommand::PopBlend => continue,
                    SceneCommand::PushClip { rect } => {
                        self.clip_stack.push(ClipShape {
                            rect,
                            radii: Corners::ZERO,
                        });
                        clip = self.clip_stack.bounds();
                        parents.push(clip_head);
                    }
                    SceneCommand::PushRoundedClip { rect, radii } => {
                        let pushed = self.clip_stack.push(ClipShape { rect, radii });
                        clip = self.clip_stack.bounds();
                        parents.push(clip_head);
                        if let Some(shape) = pushed {
                            arcs.push([clip_bounds(shape.rect), shape.radii.to_array(), clip_head]);
                            clip_head = [arcs.len() as f32, 0., 0., 0.];
                        }
                    }
                    SceneCommand::PopClip => {
                        self.clip_stack.pop();
                        clip = self.clip_stack.bounds();
                        clip_head = parents.pop().unwrap_or_default();
                    }
                    SceneCommand::Text { text: text_id } => {
                        let Some(run) = scene.text(text_id) else {
                            continue;
                        };
                        if run.text.is_empty()
                            || !scene_text_has_visible_color(run)
                            || !finite_rect(run.bounds)
                            || !finite_rect(clip)
                            || clip.is_empty()
                            || clip.intersect(damage_bounds).is_empty()
                        {
                            continue;
                        }
                        self.flush_ranges(
                            &mut rect_start,
                            &mut gradient_start,
                            &mut shadow_start,
                            blend,
                        );
                        self.emit_scene_text(
                            run,
                            clip,
                            clip_head,
                            damage_bounds,
                            blend,
                            rasterizer,
                        )?;
                        rect_start = self.rect_instances.len() as u32;
                    }
                    SceneCommand::PushOpacity { alpha } => {
                        push_rect_range(
                            &mut self.draw_ops,
                            rect_start,
                            self.rect_instances.len(),
                            blend,
                        );
                        push_gradient_range(
                            &mut self.draw_ops,
                            gradient_start,
                            self.gradient_instances.len(),
                            blend,
                        );
                        push_shadow_range(
                            &mut self.draw_ops,
                            shadow_start,
                            self.shadow_instances.len(),
                        );
                        rect_start = self.rect_instances.len() as u32;
                        gradient_start = self.gradient_instances.len() as u32;
                        shadow_start = self.shadow_instances.len() as u32;
                        self.draw_ops.push(DrawOp::BeginOpacity {
                            mode: composite,
                            alpha: if alpha.is_finite() {
                                alpha.clamp(0.0, 1.0)
                            } else {
                                1.0
                            },
                            clip,
                            slot: opacity_slot,
                        });
                        opacity_slot += 1;
                        opacity_depth += 1;
                        max_opacity_depth = max_opacity_depth.max(opacity_depth);
                    }
                    SceneCommand::PopOpacity => {
                        push_rect_range(
                            &mut self.draw_ops,
                            rect_start,
                            self.rect_instances.len(),
                            blend,
                        );
                        push_gradient_range(
                            &mut self.draw_ops,
                            gradient_start,
                            self.gradient_instances.len(),
                            blend,
                        );
                        push_shadow_range(
                            &mut self.draw_ops,
                            shadow_start,
                            self.shadow_instances.len(),
                        );
                        rect_start = self.rect_instances.len() as u32;
                        gradient_start = self.gradient_instances.len() as u32;
                        shadow_start = self.shadow_instances.len() as u32;
                        if opacity_depth == 0 {
                            // The frame never reaches the GPU, so the target
                            // keeps the image of the previous frame.
                            self.discard_frame_state();
                            return Err(RenderError::UnbalancedOpacity);
                        }
                        opacity_depth -= 1;
                        self.draw_ops.push(DrawOp::EndOpacity);
                    }
                    _ => {
                        self.discard_frame_state();
                        return Err(RenderError::Unsupported("scene command"));
                    }
                }
            }
            push_rect_range(
                &mut self.draw_ops,
                rect_start,
                self.rect_instances.len(),
                blend,
            );
            push_gradient_range(
                &mut self.draw_ops,
                gradient_start,
                self.gradient_instances.len(),
                blend,
            );
            push_shadow_range(
                &mut self.draw_ops,
                shadow_start,
                self.shadow_instances.len(),
            );
            if opacity_depth != 0 {
                // The frame never reaches the GPU, so the target keeps the
                // image of the previous frame.
                self.discard_frame_state();
                return Err(RenderError::UnbalancedOpacity);
            }
        }

        let (damage_rects, damage_pixels) = if damage.is_full() {
            (1, u64::from(self.width) * u64::from(self.height))
        } else {
            let rects = damage.rectangles();
            (
                rects.len() as u32,
                rects
                    .iter()
                    .map(|rect| u64::from(rect.width as u32) * u64::from(rect.height as u32))
                    .sum(),
            )
        };
        let mut primitive_calls = 0u32;
        let mut composite_calls = 0u32;
        for op in &self.draw_ops {
            match op {
                DrawOp::Rects { .. }
                | DrawOp::Gradients { .. }
                | DrawOp::Images { .. }
                | DrawOp::Shadows(_)
                | DrawOp::Glyphs(_) => {
                    primitive_calls += 1;
                }
                DrawOp::BeginOpacity { .. } => composite_calls += 1,
                DrawOp::EndOpacity => {}
            }
        }
        // A partial repaint replays the whole draw sequence once per
        // damaged region, so every region issues its own draw calls.
        let draw_calls = primitive_calls
            .saturating_add(composite_calls)
            .saturating_mul(damage_rects);
        if !arcs.is_empty() {
            let size = std::mem::size_of_val(arcs.as_slice()) as u64;
            let limit = self.device.limits().max_storage_buffer_binding_size;
            if size > limit || arcs.len() > 1 << 24 {
                self.discard_frame_state();
                return Err(RenderError::Unsupported("rounded clip storage limit"));
            }
            if size > self.clip_buffer.size() {
                self.clip_cache.clear();
                (self.clip_buffer, self.clip_bind_group) = super::pipelines::clip_storage(
                    &self.device,
                    &self.clip_layout,
                    size.next_power_of_two().min(limit),
                );
            }
            self.frame_instance_upload_bytes += super::upload_instance_span(
                &self.queue,
                &self.clip_buffer,
                &mut self.clip_cache,
                &arcs,
            );
        }
        self.upload_instances();
        let stats = RenderStats {
            repaint_reason,
            rects: (self.rect_instances.len()
                + self.gradient_instances.len()
                + self.image_instances.len()
                + self.shadow_instances.len()) as u32,
            glyphs: self.glyph_instances.len() as u32,
            draw_calls,
            damage_rects,
            damage_pixels,
            atlas_uploads: self.atlas.frame_uploads,
            atlas_upload_bytes: self.atlas.frame_upload_bytes,
            instance_upload_bytes: self.frame_instance_upload_bytes,
            glyph_cache_hits: self.atlas.frame_cache_hits,
            atlas_entries: self.atlas.entries.len() as u32,
            atlas_pixels: self
                .atlas
                .entries
                .values()
                .map(|entry| u64::from(entry.width) * u64::from(entry.height))
                .sum(),
            atlas_capacity_pixels: u64::from(self.atlas.size) * u64::from(self.atlas.size),
        };
        tracing::debug!(
            name: "prepared_frame",
            target: "meneau::render",
            rects = stats.rects,
            glyphs = stats.glyphs,
            draw_calls = stats.draw_calls,
            damage_rects = stats.damage_rects,
            damage_pixels = stats.damage_pixels,
            atlas_uploads = stats.atlas_uploads,
            instance_upload_bytes = stats.instance_upload_bytes,
            "prepared frame"
        );
        let _draw_span = tracing::trace_span!(
            target: "meneau::render",
            "meneau.render.draw",
            draw_calls = stats.draw_calls
        )
        .entered();
        self.draw(encoder, view, &damage, max_opacity_depth)?;
        Ok(stats)
    }

    /// Shapes and emits an in-scene [`SceneTextRun`] in exact painter's order,
    /// inheriting the active clip rectangle, rounded clip radii, and opacity
    /// group.
    pub(super) fn emit_scene_text(
        &mut self,
        run: &SceneTextRun,
        clip_rect: Rect,
        clip_head: [f32; 4],
        damage_bounds: Rect,
        blend: BlendMode,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<(), RenderError> {
        let style = scene_text_style(run);
        let line_height = style.line_height;

        let clip = clip_bounds(clip_rect);
        let rotation = run.rotation;
        let has_span_bg = crate::text_layout::has_decorations(run);
        let spans = crate::text_layout::RunSpans::new(run);
        let bg_rect_start = self.rect_instances.len() as u32;
        let glyph_start = self.glyph_instances.len() as u32;

        let mut emit_line = |line: &ShapedLine,
                             origin: Point,
                             row_byte_offset: usize,
                             rasterizer: &mut dyn GlyphRasterizer|
         -> Result<(), RenderError> {
            if has_span_bg {
                for (bg_rect, bg_color) in span_background_rects(
                    run,
                    line,
                    origin,
                    row_byte_offset,
                    line_height,
                    clip_rect,
                ) {
                    if bg_rect.intersect(clip_rect).is_empty()
                        || bg_rect.intersect(damage_bounds).is_empty()
                    {
                        continue;
                    }
                    self.rect_instances.push(RectInstance {
                        rect: [bg_rect.x, bg_rect.y, bg_rect.width, bg_rect.height],
                        color: to_rgba(bg_color, self.linear_colors),
                        clip,
                        clip_head,
                        radii: [3.0, 3.0, 0.0, 0.0],
                        stroke: [0.0; 4],
                        flags: [1.0, 0.0, 0.0, 0.0],
                    });
                }
            }
            let baseline = (origin.y + line.ascent).round();
            let pivot = run
                .pivot
                .filter(|p| p.x.is_finite() && p.y.is_finite())
                .unwrap_or(origin);
            for glyph in &line.glyphs {
                let abs_byte = row_byte_offset.saturating_add(glyph.start);
                let (span_color, weight) = spans.ink(abs_byte);
                if span_color.a == 0 {
                    continue;
                }
                let (base_x, subpixel_phase) = if rotation == QuarterTurn::None {
                    subpixel_origin(origin.x + glyph.x)
                } else {
                    ((origin.x + glyph.x).round(), 0)
                };
                let entry =
                    self.atlas
                        .entry(&self.queue, glyph, weight, subpixel_phase, rasterizer)?;
                if entry.width == 0 || entry.height == 0 {
                    continue;
                }
                let x = base_x + entry.left as f32;
                let y = (baseline + glyph.y - entry.top as f32).round();
                let glyph_rect = Rect::new(x, y, entry.width as f32, entry.height as f32);
                let hit_bounds = rotate_rect_about(glyph_rect, rotation, pivot);
                if hit_bounds.intersect(clip_rect).is_empty()
                    || hit_bounds.intersect(damage_bounds).is_empty()
                {
                    continue;
                }
                let color = if entry.is_color {
                    Color::WHITE.with_alpha(span_color.a)
                } else {
                    span_color
                };
                self.glyph_instances.push(GlyphInstance {
                    rect: [x, y, entry.width as f32, entry.height as f32],
                    uv: entry.uv,
                    color: to_rgba(color, self.linear_colors),
                    params: [
                        if entry.is_color { 1.0 } else { 0.0 },
                        f32::from(rotation.turns()),
                        pivot.x,
                        pivot.y,
                    ],
                    clip,
                    clip_head,
                });
            }
            Ok(())
        };

        let mut cursor_y = run.bounds.y;
        let mut para_offset = 0usize;
        let raw_text = run.text.as_ref();
        let has_newlines = raw_text.contains('\n');
        for para in raw_text.split('\n') {
            let para_clean = para.strip_suffix('\r').unwrap_or(para);
            if para_clean.is_empty() {
                cursor_y += line_height;
                para_offset += para.len() + 1;
                continue;
            }
            if run.wrap && run.bounds.width > 0.0 {
                if let Some(wrapped) = match meneau_text::LineLayout::scene_rows(run) {
                    Some(retained) => Some(retained),
                    None => rasterizer.shape_scene_styled_wrapped(
                        para_clean,
                        &style,
                        run.bounds.width,
                        &run.spans,
                        para_offset,
                    )?,
                } {
                    for row in &wrapped.rows {
                        let origin = Point::new(run.bounds.x, cursor_y + row.top);
                        emit_line(&row.line, origin, para_offset + row.range.start, rasterizer)?;
                    }
                    cursor_y += wrapped.height.max(line_height);
                } else {
                    cursor_y += line_height;
                }
            } else if let Some(shaped) = match meneau_text::LineLayout::scene_line(run) {
                Some(retained) => Some(retained),
                None => rasterizer.shape_scene_styled_line(
                    para_clean,
                    &style,
                    &run.spans,
                    para_offset,
                )?,
            } {
                let x = if run.direction.is_rtl() {
                    (run.bounds.right() - shaped.width).max(run.bounds.x)
                } else {
                    run.bounds.x
                };
                let y = if has_newlines {
                    cursor_y
                } else {
                    run.bounds.y + ((run.bounds.height - shaped.line_height) * 0.5).max(0.0)
                };
                emit_line(&shaped, Point::new(x, y), para_offset, rasterizer)?;
                cursor_y += shaped.line_height.max(line_height);
            } else {
                cursor_y += line_height;
            }
            para_offset += para.len() + 1;
        }

        push_rect_range(
            &mut self.draw_ops,
            bg_rect_start,
            self.rect_instances.len(),
            blend,
        );
        if glyph_start != self.glyph_instances.len() as u32 {
            self.draw_ops.push(DrawOp::Glyphs(
                glyph_start..self.glyph_instances.len() as u32,
            ));
        }
        Ok(())
    }
}
