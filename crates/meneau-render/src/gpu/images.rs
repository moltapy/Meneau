//! Resident GPU image texture cache and per-frame instance buffer uploads.

use std::collections::HashMap;
use std::mem::size_of;

use meneau_core::ImageData;

use super::instances::{
    GlyphInstance, GradientInstance, GradientStopRaw, ImageInstance, RectInstance, ShadowInstance,
};
use super::{GpuRenderer, create_instance_buffer, premultiply_image_rgba8, upload_instance_span};

/// Resident GPU image texture entry (does NOT retain a duplicate CPU pixel buffer).
pub(super) struct CachedImage {
    /// Fast identity key shared by clones of the same [`ImageData`].
    pub(super) cache_id: u64,
    pub(super) width: u32,
    pub(super) height: u32,
    /// Precomputed 64-bit content hash used to deduplicate independently
    /// constructed images with identical pixels without CPU `memcmp`.
    pub(super) fingerprint: u64,
    pub(super) _texture: wgpu::Texture,
    pub(super) bind_group: wgpu::BindGroup,
    pub(super) last_used: u64,
    pub(super) bytes: u64,
}

/// Resident image cache budget. The current frame may exceed it because live
/// textures cannot be evicted while draw data still references them.
pub(super) const IMAGE_CACHE_BYTES: u64 = 64 * 1024 * 1024;

/// The slots of the cached images, indexed by their pixel fingerprint.
///
/// A lookup treats two images as the same when they share a
/// [`ImageData::cache_id`] — clones of one value — or when their width,
/// height, and 64-bit fingerprint all match. The pixels themselves are not
/// compared again: keeping them would mean holding a second copy of every
/// resident texture in CPU memory, which the cache exists to avoid. The
/// fingerprint is a 64-bit hash over the pixel buffer, so two different images
/// of one size would have to collide in 64 bits before the cache reused a
/// texture for both, and this cache accepts that assumption instead of
/// retaining the bytes.
#[derive(Default)]
pub(crate) struct ImageIndex {
    buckets: HashMap<u64, Vec<u32>>,
}

impl ImageIndex {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Returns the slots whose image may carry the fingerprint.
    pub(crate) fn candidates(&self, fingerprint: u64) -> &[u32] {
        self.buckets.get(&fingerprint).map_or(&[], Vec::as_slice)
    }

    /// Records a slot for a fingerprint.
    pub(crate) fn insert(&mut self, fingerprint: u64, slot: u32) {
        self.buckets.entry(fingerprint).or_default().push(slot);
    }

    /// Removes a slot from the bucket of a fingerprint.
    pub(crate) fn remove(&mut self, fingerprint: u64, slot: u32) {
        let Some(slots) = self.buckets.get_mut(&fingerprint) else {
            return;
        };
        if let Some(position) = slots.iter().position(|entry| *entry == slot) {
            slots.swap_remove(position);
        }
        let empty = slots.is_empty();
        if empty {
            self.buckets.remove(&fingerprint);
        }
    }
}

/// Returns the O(1) precomputed 64-bit content fingerprint of an image.
pub(crate) fn image_fingerprint(data: &ImageData) -> u64 {
    data.content_hash()
}

impl GpuRenderer {
    /// Returns the texture format used for uploaded images.
    ///
    /// Uploaded textures store premultiplied alpha so hardware bilinear
    /// filtering never bleeds transparent neighbours into opaque edges.
    /// `Rgba8UnormSrgb` storage makes filtering operate on linear premultiplied
    /// values, matching the CPU renderer; non-sRGB targets receive
    /// encoded-space premultiplied filtering in `Rgba8Unorm`.
    pub(super) const fn image_format(&self) -> wgpu::TextureFormat {
        if self.linear_colors {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        }
    }

    /// Returns the cache slot for `data`, uploading it on first use.
    ///
    /// Returns `None` when the image exceeds the device's 2D texture limit;
    /// silently creating an invalid texture would panic inside wgpu.
    pub(super) fn image_slot(&mut self, data: &ImageData) -> Option<u32> {
        let sequence = self.image_frame_sequence;
        let cache_id = data.cache_id();
        let fingerprint = image_fingerprint(data);
        let width = data.width();
        let height = data.height();
        let cached = self
            .image_index
            .candidates(fingerprint)
            .iter()
            .copied()
            .find(|slot| {
                self.image_textures
                    .get(*slot as usize)
                    .is_some_and(|cached| {
                        cached.cache_id == cache_id
                            || (cached.width == width
                                && cached.height == height
                                && cached.fingerprint == fingerprint)
                    })
            });
        if let Some(slot) = cached {
            if let Some(image) = self.image_textures.get_mut(slot as usize) {
                image.last_used = sequence;
            }
            return Some(slot);
        }

        let limit = self.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            tracing::warn!(
                target: "meneau::render",
                width,
                height,
                limit,
                "image exceeds the device texture limit"
            );
            return None;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("meneau image texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.image_format(),
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let premultiplied = premultiply_image_rgba8(data.pixels(), self.linear_colors);
        let upload_pixels = premultiplied.as_deref().unwrap_or(data.pixels());
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            upload_pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meneau image bind group"),
            layout: &self.image_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.viewport_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.image_sampler),
                },
            ],
        });
        let bytes = data.pixels().len() as u64;
        self.evict_images(bytes);
        let slot = self.image_textures.len() as u32;
        self.image_textures.push(CachedImage {
            cache_id,
            width,
            height,
            fingerprint,
            _texture: texture,
            bind_group,
            last_used: sequence,
            bytes,
        });
        self.image_index.insert(fingerprint, slot);
        Some(slot)
    }

    /// Evicts textures unused by the current frame until `needed` more bytes
    /// fit in the budget.
    ///
    /// The current frame can still exceed the budget: every remaining texture
    /// is referenced by a draw submitted in this pass, so freeing one would
    /// invalidate its slot. The cache is allowed to shrink on a later frame.
    pub(super) fn evict_images(&mut self, needed: u64) {
        let sequence = self.image_frame_sequence;
        let mut total = self
            .image_textures
            .iter()
            .map(|image| image.bytes)
            .sum::<u64>();
        loop {
            if total.saturating_add(needed) <= IMAGE_CACHE_BYTES {
                return;
            }
            let Some(victim) = self
                .image_textures
                .iter()
                .enumerate()
                .filter(|(_, image)| image.last_used < sequence)
                .min_by_key(|(_, image)| image.last_used)
                .map(|(index, _)| index)
            else {
                return;
            };
            total = total.saturating_sub(self.image_textures[victim].bytes);
            self.remove_image_slot(victim);
        }
    }

    /// Removes the texture in `slot` and moves the last texture into its
    /// place.
    ///
    /// The draw instances follow the move, and so does the index, so a
    /// later lookup still finds the texture that stayed.
    pub(super) fn remove_image_slot(&mut self, slot: usize) {
        let last = self.image_textures.len() - 1;
        let victim_fingerprint = self.image_textures[slot].fingerprint;
        self.image_index.remove(victim_fingerprint, slot as u32);
        if slot != last {
            let moved_fingerprint = self.image_textures[last].fingerprint;
            self.image_index.remove(moved_fingerprint, last as u32);
            self.image_index.insert(moved_fingerprint, slot as u32);
            for entry in &mut self.image_slots {
                if *entry == super::TextureSlot::Image(last as u32) {
                    *entry = super::TextureSlot::Image(slot as u32);
                }
            }
        }
        self.image_textures.swap_remove(slot);
    }

    pub(super) fn upload_instances(&mut self) {
        if self.rect_instances.len() > self.rect_capacity {
            self.rect_capacity = self.rect_instances.len().next_power_of_two();
            self.rect_buffer = create_instance_buffer(
                &self.device,
                "meneau rect instances",
                self.rect_capacity,
                size_of::<RectInstance>(),
            );
            self.rect_cache.clear();
        }
        if self.gradient_instances.len() > self.gradient_capacity {
            self.gradient_capacity = self.gradient_instances.len().next_power_of_two();
            self.gradient_buffer = create_instance_buffer(
                &self.device,
                "meneau gradient instances",
                self.gradient_capacity,
                size_of::<GradientInstance>(),
            );
            self.gradient_cache.clear();
        }
        if self.gradient_stops.len() > self.gradient_stop_capacity {
            self.gradient_stop_capacity = self.gradient_stops.len().next_power_of_two();
            self.gradient_stop_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("meneau gradient stops"),
                size: (self.gradient_stop_capacity * size_of::<GradientStopRaw>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.gradient_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("meneau gradient bind group"),
                layout: &self.gradient_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.viewport_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.gradient_stop_buffer.as_entire_binding(),
                    },
                ],
            });
            self.gradient_stop_cache.clear();
        }
        if self.image_instances.len() > self.image_capacity {
            self.image_capacity = self.image_instances.len().next_power_of_two();
            self.image_buffer = create_instance_buffer(
                &self.device,
                "meneau image instances",
                self.image_capacity,
                size_of::<ImageInstance>(),
            );
            self.image_instance_cache.clear();
        }
        if self.shadow_instances.len() > self.shadow_capacity {
            self.shadow_capacity = self.shadow_instances.len().next_power_of_two();
            self.shadow_buffer = create_instance_buffer(
                &self.device,
                "meneau shadow instances",
                self.shadow_capacity,
                size_of::<ShadowInstance>(),
            );
            self.shadow_cache.clear();
        }
        if self.glyph_instances.len() > self.glyph_capacity {
            self.glyph_capacity = self.glyph_instances.len().next_power_of_two();
            self.glyph_buffer = create_instance_buffer(
                &self.device,
                "meneau glyph instances",
                self.glyph_capacity,
                size_of::<GlyphInstance>(),
            );
            self.glyph_cache.clear();
        }
        self.frame_instance_upload_bytes += upload_instance_span(
            &self.queue,
            &self.rect_buffer,
            &mut self.rect_cache,
            &self.rect_instances,
        );
        self.frame_instance_upload_bytes += upload_instance_span(
            &self.queue,
            &self.gradient_buffer,
            &mut self.gradient_cache,
            &self.gradient_instances,
        );
        self.frame_instance_upload_bytes += upload_instance_span(
            &self.queue,
            &self.gradient_stop_buffer,
            &mut self.gradient_stop_cache,
            &self.gradient_stops,
        );
        self.frame_instance_upload_bytes += upload_instance_span(
            &self.queue,
            &self.image_buffer,
            &mut self.image_instance_cache,
            &self.image_instances,
        );
        self.frame_instance_upload_bytes += upload_instance_span(
            &self.queue,
            &self.shadow_buffer,
            &mut self.shadow_cache,
            &self.shadow_instances,
        );
        self.frame_instance_upload_bytes += upload_instance_span(
            &self.queue,
            &self.glyph_buffer,
            &mut self.glyph_cache,
            &self.glyph_instances,
        );
    }
}
