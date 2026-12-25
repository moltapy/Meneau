//! GPU render-pass submission, opacity/blend group compositing, and target blitting.

use std::num::NonZeroU64;

use meneau_core::{BlendMode, Damage, Rect};

use crate::RenderError;
use crate::clip::{Scissor, scissor};

use super::{DrawOp, GpuRenderer, OpacityLayer};

impl GpuRenderer {
    /// Copies a retained target into `target`.
    ///
    /// `source` must have `TextureBinding` usage. The copy is a full-screen,
    /// unfiltered `textureLoad`, so a caller can keep an offscreen target whose
    /// contents survive partial repaints and present it to a swapchain that
    /// does not preserve previous frames.
    pub fn blit(
        &self,
        source: &wgpu::TextureView,
        target: &wgpu::TextureView,
    ) -> Result<(), RenderError> {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.encode_blit(&mut encoder, source, target)?;
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// Record a full retained-target copy into an existing frame encoder.
    /// The source must be sampleable and the target must match the renderer.
    pub fn encode_blit(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        target: &wgpu::TextureView,
    ) -> Result<(), RenderError> {
        self.blit_scissored(
            encoder,
            source,
            None,
            target,
            wgpu::Color::TRANSPARENT,
            None,
        )
    }

    /// Copies a `source_size` region of a retained target into `target`,
    /// filling the rest of `target` with `clear`.
    ///
    /// A window that gets resized ahead of its content presents a target
    /// smaller than the swapchain; this fill decides what the exposed strip
    /// looks like. Use the application background instead of the transparent
    /// default when the swapchain is opaque.
    ///
    /// `source_size` must not exceed the size of `target`.
    pub fn blit_with_clear(
        &self,
        source: &wgpu::TextureView,
        source_size: (u32, u32),
        target: &wgpu::TextureView,
        clear: wgpu::Color,
    ) -> Result<(), RenderError> {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.blit_scissored(&mut encoder, source, Some(source_size), target, clear, None)?;
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    fn blit_scissored(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        source_size: Option<(u32, u32)>,
        target: &wgpu::TextureView,
        clear: wgpu::Color,
        damage: Option<&Damage>,
    ) -> Result<(), RenderError> {
        let _span = tracing::trace_span!(target: "meneau::blit", "meneau.blit").entered();
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meneau blit bind group"),
            layout: &self.blit_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(source),
            }],
        });
        {
            let color_attachment = Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if damage.is_some_and(|d| !d.is_full()) {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(clear)
                    },
                    store: wgpu::StoreOp::Store,
                },
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("meneau blit pass"),
                color_attachments: &[color_attachment],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.blit_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            if let Some((width, height)) = source_size {
                // Without this, the full-screen triangle samples past the
                // retained target (textureLoad returns zero), overwriting the
                // background clear with opaque black.
                pass.set_scissor_rect(0, 0, width, height);
            }
            if let Some(d) = damage.filter(|d| !d.is_full()) {
                for r in d
                    .rectangles()
                    .iter()
                    .filter_map(|r| Scissor::new(*r, self.width, self.height))
                {
                    pass.set_scissor_rect(r.x, r.y, r.width, r.height);
                    pass.draw(0..3, 0..1);
                }
            } else {
                pass.draw(0..3, 0..1);
            }
        }
        Ok(())
    }

    pub(super) fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        damage: &Damage,
        opacity_depth: usize,
    ) -> Result<(), RenderError> {
        if opacity_depth > 0 {
            return self.draw_with_opacity(encoder, view, opacity_depth, damage);
        }

        let full = damage.is_full();
        let load = if full {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        let resolve_target = self.sample_view.is_some().then_some(view);
        {
            let color_attachment = Some(wgpu::RenderPassColorAttachment {
                view: self.attachment_view(view),
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("meneau frame pass"),
                color_attachments: &[color_attachment],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            if full {
                self.draw_primitive_ops(&mut pass);
            } else {
                for rect in damage.rectangles() {
                    let Some((x, y, width, height)) = scissor(*rect, self.width, self.height)
                    else {
                        continue;
                    };
                    pass.set_scissor_rect(x, y, width, height);
                    pass.set_pipeline(&self.clear_pipeline);
                    pass.draw(0..3, 0..1);
                    self.draw_primitive_ops(&mut pass);
                }
            }
        }
        self.last_render_passes = 1;
        Ok(())
    }

    fn draw_with_opacity(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        max_depth: usize,
        damage: &Damage,
    ) -> Result<(), RenderError> {
        let exact = self
            .draw_ops
            .iter()
            .any(|op| matches!(op,DrawOp::BeginOpacity{mode,..} if *mode!=BlendMode::Normal));
        if exact
            && !view
                .texture()
                .usage()
                .contains(wgpu::TextureUsages::COPY_SRC)
        {
            // Presentation-only views cannot be copied. Replay through a readable target.
            self.ensure_opacity_layers(max_depth + 1);
            let readable = self.opacity_layers[max_depth].composite_view.clone();
            self.draw_with_opacity(encoder, &readable, max_depth, damage)?;
            return self.blit_scissored(
                encoder,
                &readable,
                None,
                view,
                wgpu::Color::TRANSPARENT,
                Some(damage),
            );
        }
        if exact && self.backdrop.is_none() {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("blend backdrop"),
                size: wgpu::Extent3d {
                    width: self.width,
                    height: self.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blend backdrop"),
                layout: &self.blit_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                }],
            });
            self.backdrop = Some((texture, bind));
        }
        self.ensure_opacity_layers(max_depth);
        // Every group reads its opacity from its own slot of the shared
        // uniform buffer, so a frame allocates neither a uniform buffer nor a
        // bind group for the composite.
        let mut groups = 0u32;
        for op in &self.draw_ops {
            if let DrawOp::BeginOpacity { slot, .. } = op {
                groups = groups.max(slot + 1);
            }
        }
        self.ensure_composite_uniform(groups);
        self.ensure_composite_bind_groups();
        for op in &self.draw_ops {
            if let DrawOp::BeginOpacity {
                alpha, slot, mode, ..
            } = op
            {
                let offset = slot.saturating_mul(self.composite_slot_size);
                let values = [
                    *alpha,
                    match mode {
                        BlendMode::Multiply => 1.0,
                        BlendMode::Darken => 2.0,
                        BlendMode::Lighten => 3.0,
                        _ => 0.0,
                    },
                    0.0,
                    0.0,
                ];
                self.queue.write_buffer(
                    &self.composite_uniform,
                    u64::from(offset),
                    bytemuck::cast_slice(&values),
                );
            }
        }
        let mut render_passes = 0u32;
        let sample_resolve = self.sample_view.is_some().then_some(view);
        if damage.is_full() {
            let mut index = 0;
            self.draw_sequence(
                encoder,
                self.attachment_view(view),
                sample_resolve,
                false,
                true,
                &mut index,
                0,
                None,
                &mut render_passes,
            );
        } else {
            // A partial repaint replays the whole draw sequence once per
            // damaged region with every pass restricted to that region. The
            // offscreen group keeps its full-frame texture, but only the
            // damaged part of it is drawn and later composited, so the
            // retained contents outside the region survive untouched.
            let mut regions = damage
                .rectangles()
                .iter()
                .filter_map(|rect| Scissor::new(*rect, self.width, self.height))
                .peekable();
            let mut resolved = false;
            while let Some(region) = regions.next() {
                let is_last = regions.peek().is_none();
                let resolve = if is_last || exact {
                    resolved = true;
                    sample_resolve
                } else {
                    None
                };
                let mut index = 0;
                self.draw_sequence(
                    encoder,
                    self.attachment_view(view),
                    resolve,
                    false,
                    true,
                    &mut index,
                    0,
                    Some(region),
                    &mut render_passes,
                );
            }
            if !resolved && sample_resolve.is_some() {
                self.resolve_sample_target(encoder, view);
                render_passes += 1;
            }
        }
        self.last_render_passes = render_passes;
        Ok(())
    }

    /// Returns the view the scene is drawn into.
    ///
    /// A multisampled renderer draws into an attachment of its own and
    /// resolves it into the target of the caller.
    pub(super) fn attachment_view<'a>(
        &'a self,
        view: &'a wgpu::TextureView,
    ) -> &'a wgpu::TextureView {
        match self.sample_view.as_ref() {
            Some(sample) => sample,
            None => view,
        }
    }

    /// Resolves the multisampled attachment into the target of the caller.
    ///
    /// The resolve happens when the pass ends, so a pass that draws nothing
    /// still resolves the attachment it loaded.
    pub(super) fn resolve_sample_target(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        let Some(sample) = self.sample_view.as_ref() else {
            return;
        };
        let color_attachment = Some(wgpu::RenderPassColorAttachment {
            view: sample,
            depth_slice: None,
            resolve_target: Some(target),
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        });
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("meneau resolve pass"),
            color_attachments: &[color_attachment],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }

    /// Creates the opacity group layers this frame needs.
    ///
    /// The layers are retained between frames, so a frame only allocates a
    /// texture when the scene nests more groups than the renderer already
    /// holds. The contents of a retained layer are always cleared before it
    /// is drawn again.
    pub(super) fn ensure_opacity_layers(&mut self, depth: usize) {
        while self.opacity_layers.len() < depth {
            let layer = self.create_opacity_layer();
            self.opacity_layers.push(layer);
            self.opacity_layer_allocations += 1;
            // The composite bind groups reference the layers, so they are
            // rebuilt once the layers change.
            self.composite_bind_groups.clear();
        }
    }

    /// Grows the composite uniform buffer to hold `slots` groups.
    ///
    /// The bind groups reference the buffer, so they are dropped when the
    /// buffer is replaced.
    pub(super) fn ensure_composite_uniform(&mut self, slots: u32) {
        let slots = slots.max(1);
        if slots <= self.composite_uniform_slots {
            return;
        }
        self.composite_uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meneau opacity alpha"),
            size: u64::from(slots) * u64::from(self.composite_slot_size),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.composite_uniform_slots = slots;
        self.composite_uniform_allocations += 1;
        self.composite_bind_groups.clear();
    }

    /// Creates one composite bind group per layer.
    ///
    /// The groups bind the retained layer textures and the shared uniform
    /// buffer, so they live as long as the layers do.
    pub(super) fn ensure_composite_bind_groups(&mut self) {
        if self.composite_bind_groups.len() == self.opacity_layers.len() {
            return;
        }
        self.composite_bind_groups.clear();
        for layer in &self.opacity_layers {
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("meneau opacity composite bind group"),
                layout: &self.composite_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&layer.composite_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.composite_uniform,
                            offset: 0,
                            size: NonZeroU64::new(16),
                        }),
                    },
                ],
            });
            self.composite_bind_groups.push(bind_group);
            self.composite_bind_group_allocations += 1;
        }
    }

    pub(super) fn create_opacity_layer(&self) -> OpacityLayer {
        let size = wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("meneau opacity layer"),
            size,
            mip_level_count: 1,
            sample_count: self.sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        if self.sample_count <= 1 {
            return OpacityLayer {
                _texture: texture,
                composite_view: view.clone(),
                view,
                _resolve: None,
            };
        }
        // The composite pass samples a texture of its own, so a multisampled
        // layer is resolved into one before it is composited.
        let resolve = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("meneau opacity layer resolve"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let composite_view = resolve.create_view(&wgpu::TextureViewDescriptor::default());
        OpacityLayer {
            _texture: texture,
            view,
            _resolve: Some(resolve),
            composite_view,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_sequence(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        resolve_target: Option<&wgpu::TextureView>,
        discard_after_resolve: bool,
        clear_on_first_pass: bool,
        index: &mut usize,
        depth: usize,
        region: Option<Scissor>,
        render_passes: &mut u32,
    ) {
        let mut needs_clear = clear_on_first_pass;
        let mut pending_composite: Option<(usize, u32, Rect, bool)> = None;

        loop {
            let start = *index;
            while matches!(
                self.draw_ops.get(*index),
                Some(
                    DrawOp::Rects { .. }
                        | DrawOp::Gradients { .. }
                        | DrawOp::Images { .. }
                        | DrawOp::Shadows(_)
                        | DrawOp::Glyphs(_)
                )
            ) {
                *index += 1;
            }
            let end = *index;
            let is_final = matches!(self.draw_ops.get(*index), None | Some(DrawOp::EndOpacity));
            let has_primitives = start < end;
            let snapshot = matches!(self.draw_ops.get(*index),Some(DrawOp::BeginOpacity{mode,..}) if *mode!=BlendMode::Normal);
            let open_pass = (snapshot && needs_clear)
                || pending_composite.is_some()
                || has_primitives
                || (is_final && (needs_clear || resolve_target.is_some()));

            if open_pass {
                let load = if needs_clear && region.is_none() {
                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                } else {
                    wgpu::LoadOp::Load
                };
                let pass_resolve = if is_final || snapshot {
                    resolve_target
                } else {
                    None
                };
                let store = if is_final && pass_resolve.is_some() && discard_after_resolve {
                    wgpu::StoreOp::Discard
                } else {
                    wgpu::StoreOp::Store
                };
                let color_attachment = Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: pass_resolve,
                    ops: wgpu::Operations { load, store },
                });
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("meneau opacity merged pass"),
                    color_attachments: &[color_attachment],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                *render_passes += 1;

                let mut scissor_overridden = false;
                if needs_clear && let Some(clear_scissor) = region {
                    pass.set_scissor_rect(
                        clear_scissor.x,
                        clear_scissor.y,
                        clear_scissor.width,
                        clear_scissor.height,
                    );
                    pass.set_pipeline(&self.clear_pipeline);
                    pass.draw(0..3, 0..1);
                }

                if let Some((child_depth, slot, clip, isolated)) = pending_composite.take()
                    && let Some(group) = Scissor::new(clip, self.width, self.height)
                    && let Some(comp_region) =
                        region.map_or(Some(group), |clip_region| group.intersect(clip_region))
                    && let Some(bind_group) = self.composite_bind_groups.get(child_depth)
                {
                    let (x, y, width, height) = comp_region.rect();
                    let offset = slot.saturating_mul(self.composite_slot_size);
                    pass.set_scissor_rect(x, y, width, height);
                    if isolated && let Some((_, backdrop)) = &self.backdrop {
                        pass.set_pipeline(&self.blend_pipeline);
                        pass.set_bind_group(1, backdrop, &[]);
                    } else {
                        pass.set_pipeline(&self.composite_pipeline);
                    }
                    pass.set_bind_group(0, bind_group, &[offset]);
                    pass.draw(0..3, 0..1);
                    scissor_overridden = true;
                }

                if has_primitives {
                    if let Some(clip_region) = region {
                        pass.set_scissor_rect(
                            clip_region.x,
                            clip_region.y,
                            clip_region.width,
                            clip_region.height,
                        );
                    } else if scissor_overridden {
                        pass.set_scissor_rect(0, 0, self.width, self.height);
                    }
                    for op in &self.draw_ops[start..end] {
                        self.draw_primitive_op(&mut pass, op);
                    }
                }
                needs_clear = false;
            }

            match self.draw_ops.get(*index) {
                Some(DrawOp::BeginOpacity { clip, slot, .. }) => {
                    let clip = *clip;
                    let slot = *slot;
                    *index += 1;
                    if let Some(layer) = self.opacity_layers.get(depth) {
                        let layer_resolve =
                            (self.sample_count > 1).then_some(&layer.composite_view);
                        self.draw_sequence(
                            encoder,
                            &layer.view,
                            layer_resolve,
                            region.is_none(),
                            true,
                            index,
                            depth + 1,
                            region,
                            render_passes,
                        );
                        if snapshot
                            && let Some((backdrop, _)) = &self.backdrop
                            && let Some(group) = Scissor::new(clip, self.width, self.height)
                            && let Some(area) = region.map_or(Some(group), |r| group.intersect(r))
                        {
                            let (x, y, width, height) = area.rect();
                            let origin = wgpu::Origin3d { x, y, z: 0 };
                            let mut src =
                                resolve_target.unwrap_or(target).texture().as_image_copy();
                            let mut dst = backdrop.as_image_copy();
                            src.origin = origin;
                            dst.origin = origin;
                            encoder.copy_texture_to_texture(
                                src,
                                dst,
                                wgpu::Extent3d {
                                    width,
                                    height,
                                    depth_or_array_layers: 1,
                                },
                            );
                        }
                        pending_composite = Some((depth, slot, clip, snapshot));
                    }
                }
                Some(DrawOp::EndOpacity) => {
                    *index += 1;
                    return;
                }
                None => return,
                Some(
                    DrawOp::Rects { .. }
                    | DrawOp::Gradients { .. }
                    | DrawOp::Images { .. }
                    | DrawOp::Shadows(_)
                    | DrawOp::Glyphs(_),
                ) => {}
            }
        }
    }

    /// Flushes the pending instance ranges into draw operations.
    ///
    /// The ranges are flushed when the next command changes the kind of the
    /// instance or the blend mode, so every draw operation covers one kind
    /// of instance with one blend mode.
    pub(super) fn flush_ranges(
        &mut self,
        rect_start: &mut u32,
        gradient_start: &mut u32,
        shadow_start: &mut u32,
        blend: BlendMode,
    ) {
        let rects = self.rect_instances.len();
        push_rect_range(&mut self.draw_ops, *rect_start, rects, blend);
        *rect_start = rects as u32;
        let gradients = self.gradient_instances.len();
        push_gradient_range(&mut self.draw_ops, *gradient_start, gradients, blend);
        *gradient_start = gradients as u32;
        let shadows = self.shadow_instances.len();
        push_shadow_range(&mut self.draw_ops, *shadow_start, shadows);
        *shadow_start = shadows as u32;
    }

    pub(super) fn draw_primitive_ops(&self, pass: &mut wgpu::RenderPass<'_>) {
        for op in &self.draw_ops {
            self.draw_primitive_op(pass, op);
        }
    }

    pub(super) fn draw_primitive_op(&self, pass: &mut wgpu::RenderPass<'_>, op: &DrawOp) {
        pass.set_bind_group(1, &self.clip_bind_group, &[]);
        match op {
            DrawOp::Rects { range, blend } => {
                if !range.is_empty() {
                    pass.set_pipeline(self.rect_pipelines.get(*blend));
                    pass.set_bind_group(0, &self.rect_bind_group, &[]);
                    pass.set_vertex_buffer(0, self.rect_buffer.slice(..));
                    pass.draw(0..6, range.clone());
                }
            }
            DrawOp::Gradients { range, blend } => {
                if !range.is_empty() {
                    pass.set_pipeline(self.gradient_pipelines.get(*blend));
                    pass.set_bind_group(0, &self.gradient_bind_group, &[]);
                    pass.set_vertex_buffer(0, self.gradient_buffer.slice(..));
                    pass.draw(0..6, range.clone());
                }
            }
            DrawOp::Images { range, blend } => {
                if !range.is_empty()
                    && let Some(cached) =
                        self.image_slots
                            .get(range.start as usize)
                            .and_then(|slot| match *slot {
                                super::TextureSlot::Image(i) => {
                                    self.image_textures.get(i as usize).map(|v| &v.bind_group)
                                }
                                super::TextureSlot::Viewport(i) => {
                                    self.viewports.get(&i).map(|v| &v.binding)
                                }
                            })
                {
                    pass.set_pipeline(self.image_pipelines.get(*blend));
                    pass.set_bind_group(0, cached, &[]);
                    pass.set_vertex_buffer(0, self.image_buffer.slice(..));
                    pass.draw(0..6, range.clone());
                }
            }
            DrawOp::Shadows(range) => {
                if !range.is_empty() {
                    pass.set_pipeline(&self.shadow_pipeline);
                    pass.set_bind_group(0, &self.rect_bind_group, &[]);
                    pass.set_vertex_buffer(0, self.shadow_buffer.slice(..));
                    pass.draw(0..6, range.clone());
                }
            }
            DrawOp::Glyphs(range) => {
                if !range.is_empty() {
                    pass.set_pipeline(&self.glyph_pipeline);
                    pass.set_bind_group(0, &self.glyph_bind_group, &[]);
                    pass.set_vertex_buffer(0, self.glyph_buffer.slice(..));
                    pass.draw(0..6, range.clone());
                }
            }
            DrawOp::BeginOpacity { .. } | DrawOp::EndOpacity => {}
        }
    }
}

pub(super) fn push_rect_range(ops: &mut Vec<DrawOp>, start: u32, end: usize, blend: BlendMode) {
    let end = end as u32;
    if start != end {
        ops.push(DrawOp::Rects {
            range: start..end,
            blend,
        });
    }
}

pub(super) fn push_gradient_range(ops: &mut Vec<DrawOp>, start: u32, end: usize, blend: BlendMode) {
    let end = end as u32;
    if start != end {
        ops.push(DrawOp::Gradients {
            range: start..end,
            blend,
        });
    }
}

pub(super) fn push_shadow_range(ops: &mut Vec<DrawOp>, start: u32, end: usize) {
    let end = end as u32;
    if start != end {
        ops.push(DrawOp::Shadows(start..end));
    }
}
