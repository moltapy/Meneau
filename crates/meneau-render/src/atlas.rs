//! Dynamic shelf + free-rect glyph texture atlas for the wgpu backend.

use std::collections::HashMap;

use meneau_text::{FontId, FontWeight, GlyphContent, GlyphImage, GlyphRasterizer, ShapedGlyph};

use crate::RenderError;
use crate::text_layout::SUBPIXEL_PHASES;

pub(crate) const ATLAS_SIZE: u32 = 2048;
/// Upper bound for dynamic glyph atlas growth, clamped to the device's
/// `max_texture_dimension_2d`.
pub(crate) const MAX_ATLAS_SIZE: u32 = 8192;
pub(crate) const ATLAS_PADDING: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct GlyphKey {
    pub(crate) font: FontId,
    pub(crate) glyph_id: u16,
    pub(crate) font_size_bits: u32,
    pub(crate) weight: FontWeight,
    pub(crate) subpixel_phase: u8,
    pub(crate) fake_italic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AtlasRect {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl AtlasRect {
    pub(crate) fn contains(self, other: Self) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x.saturating_add(other.width) <= self.x.saturating_add(self.width)
            && other.y.saturating_add(other.height) <= self.y.saturating_add(self.height)
    }

    pub(crate) fn intersects(self, other: Self) -> bool {
        self.x < other.x.saturating_add(other.width)
            && other.x < self.x.saturating_add(self.width)
            && self.y < other.y.saturating_add(other.height)
            && other.y < self.y.saturating_add(self.height)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct AtlasEntry {
    pub(crate) uv: [f32; 4],
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) is_color: bool,
    /// Padded atlas cell, or `None` for empty glyphs.
    pub(crate) allocation: Option<AtlasRect>,
    pub(crate) last_used_frame: u64,
}

pub(crate) struct Shelf {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AtlasBand {
    pub(crate) y: u32,
    pub(crate) height: u32,
}

/// Sorted, coalesced vertical bands freed by shelf eviction.
#[derive(Default)]
pub(crate) struct FreeBands {
    pub(crate) bands: Vec<AtlasBand>,
}

impl FreeBands {
    pub(crate) fn insert(&mut self, band: AtlasBand) {
        if band.height == 0 {
            return;
        }
        self.bands.push(band);
        self.bands.sort_by_key(|band| band.y);
        let mut merged: Vec<AtlasBand> = Vec::with_capacity(self.bands.len());
        for band in self.bands.drain(..) {
            if let Some(last) = merged.last_mut()
                && band.y <= last.y.saturating_add(last.height)
            {
                let end = last
                    .y
                    .saturating_add(last.height)
                    .max(band.y.saturating_add(band.height));
                last.height = end - last.y;
                continue;
            }
            merged.push(band);
        }
        self.bands = merged;
    }

    /// Takes the smallest free band that fits `height`, splitting it in place.
    pub(crate) fn take(&mut self, height: u32) -> Option<u32> {
        let mut best = None;
        for (index, band) in self.bands.iter().enumerate() {
            if band.height < height {
                continue;
            }
            let better = best.is_none_or(|best: usize| {
                band.height < self.bands[best].height
                    || (band.height == self.bands[best].height && band.y < self.bands[best].y)
            });
            if better {
                best = Some(index);
            }
        }
        let index = best?;
        let y = self.bands[index].y;
        if self.bands[index].height == height {
            self.bands.remove(index);
        } else {
            self.bands[index].y += height;
            self.bands[index].height -= height;
        }
        Some(y)
    }
}

/// Padded cells freed by per-glyph eviction.
///
/// Unlike `FreeBands`, these holes sit inside partially warm shelves and cannot
/// be represented as full-width vertical bands. Allocation takes the
/// smallest-area hole that fits and splits the unused remainder into right and
/// bottom rectangles. Adjacent holes with matching spans are coalesced after
/// every insertion, so repeated eviction/reuse does not strand usable space.
#[derive(Default)]
pub(crate) struct FreeRects {
    pub(crate) rects: Vec<AtlasRect>,
    /// Owning shelf `[y, y + height)` for each entry in `rects`. Two holes
    /// may only coalesce when they belong to the same shelf band, so a glyph
    /// placed into a hole can never straddle two shelves and survive eviction
    /// of one of them.
    pub(crate) bands: Vec<(u32, u32)>,
}

/// Smallest free-hole side that can hold a padded non-empty glyph.
///
/// A glyph image is at least 1×1 and padded on both sides, so narrower
/// remainders can never satisfy an allocation. Dropping them avoids
/// accumulating unusable slivers.
pub(crate) const MIN_FREE_HOLE_SIDE: u32 = ATLAS_PADDING * 2 + 1;

impl FreeRects {
    #[cfg(test)]
    pub(crate) fn insert(&mut self, rect: AtlasRect) {
        self.insert_in_band(rect, (0, u32::MAX));
    }

    pub(crate) fn insert_in_band(&mut self, mut rect: AtlasRect, band: (u32, u32)) {
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        if self.rects.iter().any(|old| old.contains(rect)) {
            return;
        }
        // Drop covered or partially intersecting holes. Overlap should not
        // occur for disjoint glyph cells, but dropping is safer than handing
        // the same region out twice.
        let mut idx = 0;
        while idx < self.rects.len() {
            let old = self.rects[idx];
            if rect.contains(old) || old.intersects(rect) {
                self.rects.swap_remove(idx);
                self.bands.swap_remove(idx);
            } else {
                idx += 1;
            }
        }
        // Existing holes are already maximally coalesced within each shelf
        // band, so only the newly inserted (or newly grown) hole can merge with
        // peers in the same band.
        loop {
            let mut merged_any = false;
            let mut index = 0;
            while index < self.rects.len() {
                if self.bands[index] == band
                    && let Some(merged) = merge_rects(rect, self.rects[index])
                {
                    rect = merged;
                    self.rects.swap_remove(index);
                    self.bands.swap_remove(index);
                    merged_any = true;
                } else {
                    index += 1;
                }
            }
            if !merged_any {
                break;
            }
        }
        self.rects.push(rect);
        self.bands.push(band);
    }

    pub(crate) fn take(&mut self, width: u32, height: u32) -> Option<AtlasRect> {
        let mut best = None;
        for (index, rect) in self.rects.iter().enumerate() {
            if rect.width < width || rect.height < height {
                continue;
            }
            let area = u64::from(rect.width) * u64::from(rect.height);
            let better = best.is_none_or(|best: usize| {
                let best_rect = self.rects[best];
                let best_area = u64::from(best_rect.width) * u64::from(best_rect.height);
                area < best_area
                    || (area == best_area && (rect.y, rect.x) < (best_rect.y, best_rect.x))
            });
            if better {
                best = Some(index);
            }
        }
        let index = best?;
        let hole = self.rects.remove(index);
        let band = self.bands.remove(index);
        let taken = AtlasRect {
            x: hole.x,
            y: hole.y,
            width,
            height,
        };
        // Guillotine split: the right remainder keeps the full hole height,
        // and the bottom remainder spans only the requested width. The two
        // rectangles overlap at no pixel and stay inside the same shelf band.
        self.insert_remainder(
            AtlasRect {
                x: hole.x + width,
                y: hole.y,
                width: hole.width - width,
                height: hole.height,
            },
            band,
        );
        self.insert_remainder(
            AtlasRect {
                x: hole.x,
                y: hole.y + height,
                width,
                height: hole.height - height,
            },
            band,
        );
        Some(taken)
    }

    fn insert_remainder(&mut self, rect: AtlasRect, band: (u32, u32)) {
        if rect.width >= MIN_FREE_HOLE_SIDE && rect.height >= MIN_FREE_HOLE_SIDE {
            self.insert_in_band(rect, band);
        }
    }

    /// Removes holes overlapping a freed shelf band so they cannot be reused
    /// after the band itself has been made available.
    pub(crate) fn remove_within_band(&mut self, y: u32, height: u32) {
        let band_end = y.saturating_add(height);
        let mut idx = 0;
        while idx < self.rects.len() {
            let rect = self.rects[idx];
            if y < rect.y.saturating_add(rect.height) && rect.y < band_end {
                self.rects.swap_remove(idx);
                self.bands.swap_remove(idx);
            } else {
                idx += 1;
            }
        }
    }
}

/// Merges two exactly adjacent, equally thick holes into their union.
pub(crate) fn merge_rects(a: AtlasRect, b: AtlasRect) -> Option<AtlasRect> {
    if a.y == b.y && a.height == b.height {
        if a.x.saturating_add(a.width) == b.x {
            return Some(AtlasRect {
                x: a.x,
                y: a.y,
                width: a.width + b.width,
                height: a.height,
            });
        }
        if b.x.saturating_add(b.width) == a.x {
            return Some(AtlasRect {
                x: b.x,
                y: a.y,
                width: a.width + b.width,
                height: a.height,
            });
        }
    }
    if a.x == b.x && a.width == b.width {
        if a.y.saturating_add(a.height) == b.y {
            return Some(AtlasRect {
                x: a.x,
                y: a.y,
                width: a.width,
                height: a.height + b.height,
            });
        }
        if b.y.saturating_add(b.height) == a.y {
            return Some(AtlasRect {
                x: a.x,
                y: b.y,
                width: a.width,
                height: a.height + b.height,
            });
        }
    }
    None
}

pub(crate) struct GlyphAtlas {
    pub(crate) _texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    pub(crate) size: u32,
    pub(crate) max_size: u32,
    pub(crate) entries: HashMap<GlyphKey, AtlasEntry>,
    pub(crate) shelves: Vec<Shelf>,
    pub(crate) free_bands: FreeBands,
    pub(crate) free_rects: FreeRects,
    pub(crate) next_y: u32,
    pub(crate) frame_sequence: u64,
    pub(crate) current_frame: u64,
    pub(crate) frame_uploads: u32,
    pub(crate) frame_upload_bytes: u64,
    pub(crate) frame_cache_hits: u32,
    /// Shelves and glyphs evicted to make room since the atlas was created.
    pub(crate) evictions: u32,
    /// Reused CPU scratch for padded glyph uploads.
    pub(crate) upload_scratch: Vec<u8>,
    /// Reused scratch for O(S log S + E log S) cold-shelf victim lookup.
    pub(crate) shelf_order: Vec<(u32, u32, usize)>,
    pub(crate) shelf_usage: Vec<(u64, bool)>,
}

impl GlyphAtlas {
    fn create_texture(device: &wgpu::Device, size: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("meneau glyph atlas"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        (texture, view)
    }

    /// Creates an empty atlas with the first `ATLAS_SIZE` texture.
    ///
    /// Returns [`RenderError::UnsupportedSize`] when the device cannot hold a
    /// texture of that size. Creating the texture anyway would hand wgpu an
    /// extent past the device limit, which fails as a validation error rather
    /// than as a render error.
    pub(crate) fn new(device: &wgpu::Device) -> Result<Self, RenderError> {
        let limit = device.limits().max_texture_dimension_2d;
        if limit < ATLAS_SIZE {
            return Err(RenderError::UnsupportedSize {
                requested: ATLAS_SIZE,
                limit,
            });
        }
        let max_size = limit.clamp(ATLAS_SIZE, MAX_ATLAS_SIZE);
        let (texture, view) = Self::create_texture(device, ATLAS_SIZE);
        Ok(Self {
            _texture: texture,
            view,
            size: ATLAS_SIZE,
            max_size,
            entries: HashMap::new(),
            shelves: Vec::new(),
            free_bands: FreeBands::default(),
            free_rects: FreeRects::default(),
            next_y: 0,
            frame_sequence: 0,
            current_frame: 0,
            frame_uploads: 0,
            frame_upload_bytes: 0,
            frame_cache_hits: 0,
            evictions: 0,
            upload_scratch: Vec::new(),
            shelf_order: Vec::new(),
            shelf_usage: Vec::new(),
        })
    }

    /// Doubles the atlas dimension up to `max_size` and resets its contents so
    /// the caller can rebuild the overflowing frame with 4× the pixel budget.
    pub(crate) fn grow(&mut self, device: &wgpu::Device) -> bool {
        let next_size = self.size.saturating_mul(2).min(self.max_size);
        if next_size <= self.size {
            return false;
        }
        let old_size = self.size;
        let (texture, view) = Self::create_texture(device, next_size);
        self._texture = texture;
        self.view = view;
        self.size = next_size;
        self.entries.clear();
        self.shelves.clear();
        self.free_bands = FreeBands::default();
        self.free_rects = FreeRects::default();
        self.next_y = 0;
        tracing::info!(
            name: "atlas_grow",
            target: "meneau::atlas",
            old_size,
            new_size = next_size,
            "grew glyph atlas"
        );
        true
    }

    pub(crate) fn begin_frame(&mut self) {
        self.frame_sequence = self.frame_sequence.wrapping_add(1);
        self.current_frame = self.frame_sequence;
        self.frame_uploads = 0;
        self.frame_upload_bytes = 0;
        self.frame_cache_hits = 0;
    }

    /// Discards every cached glyph and frees the whole atlas.
    ///
    /// Used when shelf eviction cannot make a frame fit. The frame is rebuilt
    /// from scratch so its entries are uploaded into a fresh atlas; no
    /// partially built draw data survives the reset.
    ///
    /// The frame counter is not advanced here. The caller rebuilds the frame
    /// right away, and that frame starts its own frame number, so the
    /// sequence does not skip a number.
    pub(crate) fn reset(&mut self) {
        tracing::warn!(
            name: "atlas_reset",
            target: "meneau::atlas",
            entries = self.entries.len(),
            shelves = self.shelves.len(),
            "resetting glyph atlas"
        );
        self.entries.clear();
        self.shelves.clear();
        self.free_bands = FreeBands::default();
        self.free_rects = FreeRects::default();
        self.next_y = 0;
    }

    pub(crate) fn entry(
        &mut self,
        queue: &wgpu::Queue,
        glyph: &ShapedGlyph,
        weight: FontWeight,
        subpixel_phase: u8,
        rasterizer: &mut dyn GlyphRasterizer,
    ) -> Result<AtlasEntry, RenderError> {
        debug_assert!(subpixel_phase < SUBPIXEL_PHASES);
        let key = GlyphKey {
            font: glyph.font,
            glyph_id: glyph.glyph_id,
            font_size_bits: glyph.font_size.to_bits(),
            weight,
            subpixel_phase,
            fake_italic: glyph.fake_italic,
        };
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used_frame = self.current_frame;
            self.frame_cache_hits += 1;
            return Ok(*entry);
        }
        // Color emoji bitmaps do not benefit from 4× horizontal subpixel
        // phases, so all phases share the canonical phase-0 entry.
        if subpixel_phase != 0 {
            let phase_zero_key = GlyphKey {
                subpixel_phase: 0,
                ..key
            };
            if let Some(entry) = self.entries.get_mut(&phase_zero_key)
                && entry.is_color
            {
                entry.last_used_frame = self.current_frame;
                self.frame_cache_hits += 1;
                return Ok(*entry);
            }
        }

        let subpixel_x = f32::from(subpixel_phase) / f32::from(SUBPIXEL_PHASES);
        let image = rasterizer.rasterize_subpixel(glyph, weight, subpixel_x)?;
        let is_color = match image.content() {
            GlyphContent::Mask => false,
            GlyphContent::Color => true,
            _ => return Err(RenderError::InvalidGlyphImage("unsupported glyph content")),
        };
        let entry = if image.is_empty() {
            AtlasEntry {
                uv: [0.0; 4],
                width: 0,
                height: 0,
                left: image.left(),
                top: image.top(),
                is_color,
                allocation: None,
                last_used_frame: self.current_frame,
            }
        } else {
            self.upload(queue, &image)?
        };
        let storage_key = if is_color {
            GlyphKey {
                subpixel_phase: 0,
                ..key
            }
        } else {
            key
        };
        self.entries.insert(storage_key, entry);
        Ok(entry)
    }

    /// Places one padded glyph into an existing shelf, a freed band, or a new
    /// vertical band. Returns the shelf origin and the glyph's unpadded offset.
    fn place(&mut self, padded_width: u32, padded_height: u32) -> Option<(u32, u32)> {
        let atlas_size = self.size;
        for shelf in &mut self.shelves {
            if shelf.x.saturating_add(padded_width) <= atlas_size && padded_height <= shelf.height {
                let x = shelf.x;
                shelf.x += padded_width;
                return Some((x, shelf.y));
            }
        }
        if let Some(rect) = self.free_rects.take(padded_width, padded_height) {
            return Some((rect.x, rect.y));
        }
        if let Some(y) = self.free_bands.take(padded_height) {
            self.shelves.push(Shelf {
                x: padded_width,
                y,
                height: padded_height,
            });
            return Some((0, y));
        }
        let next_y = self.next_y.checked_add(padded_height)?;
        if next_y > atlas_size {
            return None;
        }
        let y = self.next_y;
        self.shelves.push(Shelf {
            x: padded_width,
            y,
            height: padded_height,
        });
        self.next_y = next_y;
        Some((0, y))
    }

    /// Evicts the least-recently-used shelf that no current-frame glyph used.
    ///
    /// The whole shelf is removed and its vertical band is made available for
    /// future shelves. Current-frame entries stay resident so already-built
    /// instances keep valid UVs.
    fn evict_oldest_cold_shelf(&mut self) -> bool {
        if self.shelves.is_empty() {
            return false;
        }
        let current = self.current_frame;
        self.shelf_order.clear();
        self.shelf_order.extend(
            self.shelves
                .iter()
                .enumerate()
                .map(|(index, shelf)| (shelf.y, shelf.y.saturating_add(shelf.height), index)),
        );
        self.shelf_order.sort_unstable_by_key(|&(y, _, _)| y);
        self.shelf_usage.clear();
        self.shelf_usage.resize(self.shelves.len(), (0, false));

        for entry in self.entries.values() {
            let Some(allocation) = entry.allocation else {
                continue;
            };
            let alloc_end = allocation.y.saturating_add(allocation.height);
            // Walk every shelf intersecting `[allocation.y, alloc_end)` as
            // defense in depth so no live glyph can ever be missed by warmth
            // accounting.
            let mut idx = self
                .shelf_order
                .partition_point(|&(_, shelf_end, _)| shelf_end <= allocation.y);
            while idx < self.shelf_order.len() {
                let (shelf_y, _, shelf_index) = self.shelf_order[idx];
                if shelf_y >= alloc_end {
                    break;
                }
                let usage = &mut self.shelf_usage[shelf_index];
                if entry.last_used_frame == current {
                    usage.1 = true;
                } else {
                    usage.0 = usage.0.max(entry.last_used_frame);
                }
                idx += 1;
            }
        }

        let mut victim = None;
        for (index, &(newest, warm)) in self.shelf_usage.iter().enumerate() {
            if warm {
                continue;
            }
            if victim.is_none_or(|(_, rank)| newest < rank) {
                victim = Some((index, newest));
            }
        }
        let Some((index, _)) = victim else {
            return false;
        };
        let shelf = self.shelves.remove(index);
        self.evictions += 1;
        let band = AtlasRect {
            x: 0,
            y: shelf.y,
            width: self.size,
            height: shelf.height,
        };
        self.entries.retain(|_, entry| {
            !entry
                .allocation
                .is_some_and(|allocation| band.intersects(allocation))
        });
        self.free_rects.remove_within_band(shelf.y, shelf.height);
        self.free_bands.insert(AtlasBand {
            y: shelf.y,
            height: shelf.height,
        });
        tracing::debug!(
            name: "evicted_cold_shelf",
            target: "meneau::atlas",
            shelf_y = shelf.y,
            shelf_height = shelf.height,
            entries = self.entries.len(),
            free_bands = self.free_bands.bands.len(),
            free_rects = self.free_rects.rects.len(),
            "evicted cold shelf"
        );
        true
    }

    /// Evicts the oldest glyph that the current frame did not use.
    ///
    /// This can reclaim holes inside a shelf whose other glyphs are still
    /// live, where whole-shelf eviction is not safe. The freed padded cell is
    /// reused by exact or best-fit allocation.
    pub(crate) fn evict_oldest_cold_glyph(&mut self) -> bool {
        let current = self.current_frame;
        // The oldest frame goes first. A tie is broken by the glyph key, so
        // the victim does not depend on the iteration order of the map.
        let mut victim = None;
        for (key, entry) in &self.entries {
            if entry.last_used_frame == current {
                continue;
            }
            let Some(allocation) = entry.allocation else {
                continue;
            };
            let rank = (entry.last_used_frame, *key);
            if victim.is_none_or(|(victim_key, victim_frame, _)| rank < (victim_frame, victim_key))
            {
                victim = Some((*key, entry.last_used_frame, allocation));
            }
        }
        let Some((key, _, allocation)) = victim else {
            return false;
        };
        self.entries.remove(&key);
        let band = self
            .shelves
            .iter()
            .find(|shelf| {
                allocation.y >= shelf.y
                    && allocation.y.saturating_add(allocation.height)
                        <= shelf.y.saturating_add(shelf.height)
            })
            .map_or(
                (allocation.y, allocation.y.saturating_add(allocation.height)),
                |shelf| (shelf.y, shelf.y.saturating_add(shelf.height)),
            );
        self.free_rects.insert_in_band(allocation, band);
        self.evictions += 1;
        tracing::debug!(
            name: "evicted_cold_glyph",
            target: "meneau::atlas",
            glyph_id = key.glyph_id,
            atlas_x = allocation.x,
            atlas_y = allocation.y,
            width = allocation.width,
            height = allocation.height,
            entries = self.entries.len(),
            free_rects = self.free_rects.rects.len(),
            "evicted cold glyph"
        );
        true
    }

    pub(crate) fn upload(
        &mut self,
        queue: &wgpu::Queue,
        image: &GlyphImage,
    ) -> Result<AtlasEntry, RenderError> {
        let is_color = match image.content() {
            GlyphContent::Mask => false,
            GlyphContent::Color => true,
            _ => return Err(RenderError::InvalidGlyphImage("unsupported glyph content")),
        };
        let width = image.width();
        let height = image.height();
        let padded_width = width
            .checked_add(ATLAS_PADDING * 2)
            .ok_or(RenderError::AtlasFull)?;
        let padded_height = height
            .checked_add(ATLAS_PADDING * 2)
            .ok_or(RenderError::AtlasFull)?;
        if padded_width > self.size || padded_height > self.size {
            return Err(RenderError::AtlasFull);
        }

        // The bitmap is checked before a cell is reserved, so a rejected
        // image never advances the cursor of a shelf and never leaks the
        // space it would have taken.
        let source = image.data();
        if !is_color && source.len() != (width * height) as usize {
            return Err(RenderError::InvalidGlyphImage(
                "mask length does not match dimensions",
            ));
        }
        if is_color && source.len() != (width * height * 4) as usize {
            return Err(RenderError::InvalidGlyphImage(
                "color length does not match dimensions",
            ));
        }

        let (x, y) = loop {
            if let Some(position) = self.place(padded_width, padded_height) {
                break position;
            }
            if self.evict_oldest_cold_shelf() {
                continue;
            }
            if self.evict_oldest_cold_glyph() {
                continue;
            }
            tracing::error!(
                name: "atlas_full",
                target: "meneau::atlas",
                entries = self.entries.len(),
                shelves = self.shelves.len(),
                free_bands = self.free_bands.bands.len(),
                free_rects = self.free_rects.rects.len(),
                requested_width = padded_width,
                requested_height = padded_height,
                "glyph atlas full"
            );
            return Err(RenderError::AtlasFull);
        };

        let scratch = &mut self.upload_scratch;
        scratch.clear();
        scratch.resize((padded_width * padded_height * 4) as usize, 0);
        match image.content() {
            GlyphContent::Mask => {
                for row in 0..height as usize {
                    for column in 0..width as usize {
                        let alpha = source[row * width as usize + column];
                        let destination = ((row + ATLAS_PADDING as usize) * padded_width as usize
                            + column
                            + ATLAS_PADDING as usize)
                            * 4;
                        scratch[destination] = 255;
                        scratch[destination + 1] = 255;
                        scratch[destination + 2] = 255;
                        scratch[destination + 3] = alpha;
                    }
                }
            }
            GlyphContent::Color => {
                for row in 0..height as usize {
                    let source_start = row * width as usize * 4;
                    let destination_start = ((row + ATLAS_PADDING as usize)
                        * padded_width as usize
                        + ATLAS_PADDING as usize)
                        * 4;
                    scratch[destination_start..destination_start + width as usize * 4]
                        .copy_from_slice(&source[source_start..source_start + width as usize * 4]);
                }
            }
            _ => return Err(RenderError::InvalidGlyphImage("unsupported glyph content")),
        }

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self._texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            scratch.as_slice(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_width * 4),
                rows_per_image: Some(padded_height),
            },
            wgpu::Extent3d {
                width: padded_width,
                height: padded_height,
                depth_or_array_layers: 1,
            },
        );

        self.frame_uploads += 1;
        self.frame_upload_bytes += u64::from(padded_width * padded_height * 4);

        let glyph_x = x + ATLAS_PADDING;
        let glyph_y = y + ATLAS_PADDING;
        let atlas_size = self.size as f32;
        Ok(AtlasEntry {
            uv: [
                glyph_x as f32 / atlas_size,
                glyph_y as f32 / atlas_size,
                (glyph_x + width) as f32 / atlas_size,
                (glyph_y + height) as f32 / atlas_size,
            ],
            width,
            height,
            left: image.left(),
            top: image.top(),
            is_color: image.content() == GlyphContent::Color,
            allocation: Some(AtlasRect {
                x,
                y,
                width: padded_width,
                height: padded_height,
            }),
            last_used_frame: self.current_frame,
        })
    }
}
