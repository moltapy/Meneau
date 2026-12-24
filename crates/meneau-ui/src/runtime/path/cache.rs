//! Window-scoped weighted LRU cache for rasterized vector paths.
//!
//! Lookup keys carry the full normalized command sequence and raster parameters,
//! never relying solely on a 64-bit hash so hash collisions cannot alias distinct shapes.

use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};

use meneau_core::{Color, ImageData};
use zeno::Scratch;

use super::raster::{
    MAX_CACHE_BYTES, MAX_CACHE_ENTRIES, MAX_FRAME_UNCACHED_PIXELS, MAX_SINGLE_CACHE_ENTRY_BYTES,
    PreparedRaster, QuantVerb, RASTERIZER_VERSION, RasterOutput, RasterRequest, VectorOp,
    execute_raster, prepare_raster,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PathCacheKey {
    pub(crate) version: u8,
    pub(crate) commands: Box<[QuantVerb]>,
    pub(crate) op: VectorOp,
    pub(crate) color: Color,
    pub(crate) scale_bits: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) origin_x_q: i64,
    pub(crate) origin_y_q: i64,
}

type KeyHashFn = fn(&PathCacheKey) -> u64;

fn default_hash_key(key: &PathCacheKey) -> u64 {
    struct SplitMixHasher(u64);

    impl Hasher for SplitMixHasher {
        #[inline]
        fn finish(&self) -> u64 {
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        #[inline]
        fn write(&mut self, bytes: &[u8]) {
            let mut h = self.0;
            let (chunks, rem) = bytes.as_chunks::<8>();
            for chunk in chunks {
                let w = u64::from_le_bytes(*chunk);
                h = (h ^ w.wrapping_mul(0xbf58_476d_1ce4_e5b9))
                    .rotate_left(27)
                    .wrapping_mul(0x9e37_79b9_7f4a_7c15);
            }
            if !rem.is_empty() {
                let mut tail = 0u64;
                for (i, &b) in rem.iter().enumerate() {
                    tail |= u64::from(b) << (i * 8);
                }
                h = (h ^ tail.wrapping_mul(0x94d0_49bb_1331_11eb))
                    .rotate_left(31)
                    .wrapping_mul(0x9e37_79b9_7f4a_7c15);
            }
            self.0 = h;
        }
    }

    let mut hasher = SplitMixHasher(0x517c_c1b7_2722_0a95);
    key.hash(&mut hasher);
    hasher.finish()
}

struct CacheNode {
    hash: u64,
    key: PathCacheKey,
    image: Option<ImageData>,
    byte_weight: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

/// Window-owned weighted LRU cache and reusable `zeno` scratch buffers for vector paths.
pub(crate) struct PathRasterCache {
    buckets: HashMap<u64, Vec<usize>>,
    nodes: Vec<Option<CacheNode>>,
    free_slots: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    len: usize,
    byte_len: usize,
    max_bytes: usize,
    max_entries: usize,
    max_single_entry_bytes: usize,
    hash_fn: KeyHashFn,
    scratch: Scratch,
    tile_mask: Vec<u8>,
    hits: u64,
    misses: u64,
    evictions: u64,
    frame_uncached_pixels: u64,
}

impl Default for PathRasterCache {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for PathRasterCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PathRasterCache")
            .field("len", &self.len)
            .field("byte_len", &self.byte_len)
            .field("max_bytes", &self.max_bytes)
            .field("max_entries", &self.max_entries)
            .field("hits", &self.hits)
            .field("misses", &self.misses)
            .field("evictions", &self.evictions)
            .finish()
    }
}

impl PathRasterCache {
    /// Creates a cache configured with the default per-window budgets (16 MiB, 512 entries,
    /// 2 MiB single-entry admission limit).
    pub(crate) fn new() -> Self {
        Self::with_limits_and_hasher(
            MAX_CACHE_BYTES,
            MAX_CACHE_ENTRIES,
            MAX_SINGLE_CACHE_ENTRY_BYTES,
            default_hash_key,
        )
    }

    pub(crate) fn with_limits_and_hasher(
        max_bytes: usize,
        max_entries: usize,
        max_single_entry_bytes: usize,
        hash_fn: KeyHashFn,
    ) -> Self {
        Self {
            buckets: HashMap::new(),
            nodes: Vec::new(),
            free_slots: Vec::new(),
            head: None,
            tail: None,
            len: 0,
            byte_len: 0,
            max_bytes,
            max_entries,
            max_single_entry_bytes,
            hash_fn,
            scratch: Scratch::new(),
            tile_mask: Vec::new(),
            hits: 0,
            misses: 0,
            evictions: 0,
            frame_uncached_pixels: 0,
        }
    }

    /// Resets the per-frame uncached rasterization pixel counter.
    pub(crate) fn begin_frame(&mut self) {
        self.frame_uncached_pixels = 0;
    }

    /// Number of currently cached entries.
    #[allow(dead_code)]
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    /// Whether the cache currently holds zero entries.
    #[allow(dead_code)]
    pub(crate) const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Total retained bytes across all cached entries (normalized key commands,
    /// RGBA8 pixel buffers, and node metadata).
    #[allow(dead_code)]
    pub(crate) const fn byte_len(&self) -> usize {
        self.byte_len
    }

    /// Cumulative cache hit count.
    #[allow(dead_code)]
    pub(crate) const fn hits(&self) -> u64 {
        self.hits
    }

    /// Cumulative cache miss count.
    #[allow(dead_code)]
    pub(crate) const fn misses(&self) -> u64 {
        self.misses
    }

    /// Cumulative LRU eviction count.
    #[allow(dead_code)]
    pub(crate) const fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Drops all cached entries and resets byte accounting.
    #[allow(dead_code)]
    pub(crate) fn clear(&mut self) {
        self.buckets.clear();
        self.nodes.clear();
        self.free_slots.clear();
        self.head = None;
        self.tail = None;
        self.len = 0;
        self.byte_len = 0;
    }

    /// Resolves `req` from the LRU cache or rasterizes it via `zeno`.
    pub(crate) fn resolve_or_rasterize(&mut self, req: &RasterRequest<'_>) -> Option<RasterOutput> {
        let prep = prepare_raster(req)?;

        if let Some(key) = self.build_cache_key(req, &prep) {
            let hash = (self.hash_fn)(&key);
            if let Some(slot) = self.find_slot(hash, &key) {
                self.hits = self.hits.saturating_add(1);
                self.promote_slot(slot);
                let cached_img = self
                    .nodes
                    .get(slot)
                    .and_then(Option::as_ref)
                    .and_then(|node| node.image.clone());
                return cached_img.map(|image| RasterOutput {
                    dest_rect: prep.dest_rect,
                    image,
                });
            }

            self.misses = self.misses.saturating_add(1);
            let image = execute_raster(req, &prep, &mut self.scratch, &mut self.tile_mask);
            if let Some(weight) = Self::entry_byte_weight(&key, image.as_ref())
                && weight <= self.max_single_entry_bytes
                && weight <= self.max_bytes
                && self.max_entries > 0
            {
                self.insert_entry(hash, key, image.clone(), weight);
            }
            return image.map(|image| RasterOutput {
                dest_rect: prep.dest_rect,
                image,
            });
        }

        // Uncached oversize or astronomical-coordinate path: enforce per-frame pixel budget.
        let next_uncached = self.frame_uncached_pixels.checked_add(prep.total_pixels)?;
        if next_uncached > MAX_FRAME_UNCACHED_PIXELS {
            return None;
        }
        self.frame_uncached_pixels = next_uncached;
        self.misses = self.misses.saturating_add(1);
        let image = execute_raster(req, &prep, &mut self.scratch, &mut self.tile_mask)?;
        Some(RasterOutput {
            dest_rect: prep.dest_rect,
            image,
        })
    }

    fn entry_byte_weight(key: &PathCacheKey, image: Option<&ImageData>) -> Option<usize> {
        std::mem::size_of_val(key.commands.as_ref())
            .checked_add(image.map_or(0, ImageData::byte_len))?
            .checked_add(std::mem::size_of::<CacheNode>())
    }

    fn build_cache_key(
        &self,
        req: &RasterRequest<'_>,
        prep: &PreparedRaster,
    ) -> Option<PathCacheKey> {
        if prep.byte_len > self.max_single_entry_bytes {
            return None;
        }
        let quant_commands = prep.quant_commands.as_ref()?;
        let max_entry_bytes = std::mem::size_of_val(quant_commands.as_ref())
            .checked_add(prep.byte_len)?
            .checked_add(std::mem::size_of::<CacheNode>())?;
        if max_entry_bytes > self.max_single_entry_bytes {
            return None;
        }
        let commands = quant_commands.clone();
        Some(PathCacheKey {
            version: RASTERIZER_VERSION,
            commands,
            op: req.op,
            color: req.color,
            scale_bits: prep.scale.to_bits(),
            width: prep.phys_width,
            height: prep.phys_height,
            origin_x_q: prep.origin_in_buffer_x_q,
            origin_y_q: prep.origin_in_buffer_y_q,
        })
    }

    fn find_slot(&self, hash: u64, key: &PathCacheKey) -> Option<usize> {
        let bucket = self.buckets.get(&hash)?;
        for &slot in bucket {
            if let Some(Some(node)) = self.nodes.get(slot)
                && node.key == *key
            {
                return Some(slot);
            }
        }
        None
    }

    fn insert_entry(
        &mut self,
        hash: u64,
        key: PathCacheKey,
        image: Option<ImageData>,
        byte_weight: usize,
    ) {
        while self.len >= self.max_entries
            || self
                .byte_len
                .checked_add(byte_weight)
                .is_none_or(|next| next > self.max_bytes)
        {
            if !self.evict_tail() {
                return;
            }
        }

        let node = CacheNode {
            hash,
            key,
            image,
            byte_weight,
            prev: None,
            next: self.head,
        };

        let slot = if let Some(free) = self.free_slots.pop() {
            if let Some(cell) = self.nodes.get_mut(free) {
                *cell = Some(node);
            }
            free
        } else {
            let idx = self.nodes.len();
            self.nodes.push(Some(node));
            idx
        };

        if let Some(old_head) = self.head {
            if let Some(Some(head_node)) = self.nodes.get_mut(old_head) {
                head_node.prev = Some(slot);
            }
        } else {
            self.tail = Some(slot);
        }
        self.head = Some(slot);
        self.len = self.len.saturating_add(1);
        self.byte_len = self.byte_len.saturating_add(byte_weight);
        self.buckets.entry(hash).or_default().push(slot);
    }

    fn promote_slot(&mut self, slot: usize) {
        if self.head == Some(slot) {
            return;
        }
        let (prev, next) = match self.nodes.get(slot).and_then(Option::as_ref) {
            Some(node) => (node.prev, node.next),
            None => return,
        };

        if let Some(p) = prev
            && let Some(Some(prev_node)) = self.nodes.get_mut(p)
        {
            prev_node.next = next;
        }
        if let Some(n) = next
            && let Some(Some(next_node)) = self.nodes.get_mut(n)
        {
            next_node.prev = prev;
        }
        if self.tail == Some(slot) {
            self.tail = prev;
        }

        let old_head = self.head;
        if let Some(Some(node)) = self.nodes.get_mut(slot) {
            node.prev = None;
            node.next = old_head;
        }
        if let Some(h) = old_head
            && let Some(Some(head_node)) = self.nodes.get_mut(h)
        {
            head_node.prev = Some(slot);
        }
        self.head = Some(slot);
        if self.tail.is_none() {
            self.tail = Some(slot);
        }
    }

    fn evict_tail(&mut self) -> bool {
        let Some(tail_slot) = self.tail else {
            return false;
        };
        let Some(removed) = self.nodes.get_mut(tail_slot).and_then(Option::take) else {
            return false;
        };

        self.tail = removed.prev;
        if let Some(new_tail) = self.tail {
            if let Some(Some(tail_node)) = self.nodes.get_mut(new_tail) {
                tail_node.next = None;
            }
        } else {
            self.head = None;
        }

        let mut remove_bucket = false;
        if let Some(bucket) = self.buckets.get_mut(&removed.hash) {
            if let Some(pos) = bucket.iter().position(|&s| s == tail_slot) {
                bucket.swap_remove(pos);
            }
            remove_bucket = bucket.is_empty();
        }
        if remove_bucket {
            self.buckets.remove(&removed.hash);
        }

        self.free_slots.push(tail_slot);
        self.len = self.len.saturating_sub(1);
        self.byte_len = self.byte_len.saturating_sub(removed.byte_weight);
        self.evictions = self.evictions.saturating_add(1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::path::{FillRule, Path};
    use meneau_core::{Point, Rect};

    fn triangle_at(ox: f32, oy: f32, w: f32) -> Path {
        let mut b = Path::builder();
        b.move_to(Point::new(ox, oy))
            .line_to(Point::new(ox + w, oy))
            .line_to(Point::new(ox + w * 0.5, oy + 24.0))
            .close();
        b.build()
    }

    #[test]
    fn forced_hash_collision_never_aliases_distinct_paths() {
        fn constant_hash(_: &PathCacheKey) -> u64 {
            0xDEAD_BEEF_CAFE_BABE
        }

        let mut cache = PathRasterCache::with_limits_and_hasher(
            MAX_CACHE_BYTES,
            MAX_CACHE_ENTRIES,
            MAX_SINGLE_CACHE_ENTRY_BYTES,
            constant_hash,
        );
        let clip = Rect::new(0.0, 0.0, 200.0, 200.0);
        let narrow = triangle_at(10.0, 10.0, 16.0);
        let wide = triangle_at(10.0, 10.0, 48.0);

        let out_narrow = cache
            .resolve_or_rasterize(&RasterRequest {
                path: &narrow,
                op: VectorOp::Fill(FillRule::NonZero),
                color: Color::rgb(240, 60, 80),
                clip,
                scale_factor: 1.0,
            })
            .unwrap();
        let out_wide = cache
            .resolve_or_rasterize(&RasterRequest {
                path: &wide,
                op: VectorOp::Fill(FillRule::NonZero),
                color: Color::rgb(60, 180, 240),
                clip,
                scale_factor: 1.0,
            })
            .unwrap();

        assert_ne!(out_narrow.image, out_wide.image);
        assert_eq!(cache.len(), 2);

        // Re-query both under 100% hash collision and verify exact identity!
        let again_narrow = cache
            .resolve_or_rasterize(&RasterRequest {
                path: &narrow,
                op: VectorOp::Fill(FillRule::NonZero),
                color: Color::rgb(240, 60, 80),
                clip,
                scale_factor: 1.0,
            })
            .unwrap();
        let again_wide = cache
            .resolve_or_rasterize(&RasterRequest {
                path: &wide,
                op: VectorOp::Fill(FillRule::NonZero),
                color: Color::rgb(60, 180, 240),
                clip,
                scale_factor: 1.0,
            })
            .unwrap();

        assert_eq!(again_narrow.image.cache_id(), out_narrow.image.cache_id());
        assert_eq!(again_wide.image.cache_id(), out_wide.image.cache_id());
        assert_eq!(cache.hits(), 2);
    }

    #[test]
    fn integer_device_translation_reuses_cached_image_while_subpixel_differs() {
        let mut cache = PathRasterCache::new();
        let clip = Rect::new(0.0, 0.0, 300.0, 300.0);
        let p1 = triangle_at(12.25, 18.5, 24.0);
        // At 1.5x scale, +20.0 logical px = +30.0 exact integer device pixels!
        let p2 = triangle_at(32.25, 58.5, 24.0);
        // At 1.5x scale, +1.0 logical px = +1.5 device pixels (changes subpixel phase by +0.5)!
        let p3 = triangle_at(13.25, 18.5, 24.0);

        let r1 = cache
            .resolve_or_rasterize(&RasterRequest {
                path: &p1,
                op: VectorOp::Fill(FillRule::NonZero),
                color: Color::WHITE,
                clip,
                scale_factor: 1.5,
            })
            .unwrap();
        let r2 = cache
            .resolve_or_rasterize(&RasterRequest {
                path: &p2,
                op: VectorOp::Fill(FillRule::NonZero),
                color: Color::WHITE,
                clip,
                scale_factor: 1.5,
            })
            .unwrap();
        assert_eq!(r1.image.cache_id(), r2.image.cache_id());
        assert_eq!(cache.hits(), 1);

        let r3 = cache
            .resolve_or_rasterize(&RasterRequest {
                path: &p3,
                op: VectorOp::Fill(FillRule::NonZero),
                color: Color::WHITE,
                clip,
                scale_factor: 1.5,
            })
            .unwrap();
        assert_ne!(r1.image.cache_id(), r3.image.cache_id());
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn weighted_lru_enforces_byte_and_entry_budgets() {
        let mut cache = PathRasterCache::with_limits_and_hasher(12_000, 4, 8_000, default_hash_key);
        let clip = Rect::new(0.0, 0.0, 500.0, 500.0);

        for i in 0..16 {
            let p = triangle_at(10.0, 10.0, 12.0 + (i as f32) * 1.5);
            let _ = cache.resolve_or_rasterize(&RasterRequest {
                path: &p,
                op: VectorOp::Fill(FillRule::NonZero),
                color: Color::rgb(i as u8 * 10, 120, 200),
                clip,
                scale_factor: 1.0,
            });
            assert!(cache.len() <= 4);
            assert!(cache.byte_len() <= 12_000);
        }
        assert!(cache.evictions() > 0);
    }

    #[test]
    fn retained_byte_accounting_includes_command_keys_and_empty_rasters() {
        // Build a two-island path with many commands whose bounding box spans [4..90, 4..90+h],
        // then clip to the empty interior window [30..50, 30..50] so `prepare_raster` succeeds
        // and `execute_raster` deterministically produces `None` (0 pixel bytes) while the cache
        // entry still retains `Box<[QuantVerb]>` and `CacheNode`.
        fn empty_clipped_heavy_path(zigzags: usize, height: f32) -> Path {
            let mut b = Path::builder();
            b.move_to(Point::new(4.0, 4.0));
            for step in 0..(zigzags * 2) {
                let x = 5.0 + (step % 7) as f32;
                let y = 4.0 + ((step % 5) as f32) * 0.5;
                b.line_to(Point::new(x, y));
            }
            b.line_to(Point::new(12.0, 10.0)).close();
            b.rect(Rect::new(80.0, 80.0, 10.0, 6.0 + height));
            b.build()
        }

        let zigzags = if cfg!(miri) { 80 } else { 900 };
        let first = empty_clipped_heavy_path(zigzags, 2.0);
        let min_key_bytes = first.commands().len() * std::mem::size_of::<QuantVerb>()
            + std::mem::size_of::<CacheNode>();
        let max_single = min_key_bytes * 2;
        let max_total = min_key_bytes * 3 + min_key_bytes / 2;

        let mut cache =
            PathRasterCache::with_limits_and_hasher(max_total, 512, max_single, default_hash_key);
        let hollow_clip = Rect::new(30.0, 30.0, 20.0, 20.0);

        assert!(
            cache
                .resolve_or_rasterize(&RasterRequest {
                    path: &first,
                    op: VectorOp::Fill(FillRule::NonZero),
                    color: Color::WHITE,
                    clip: hollow_clip,
                    scale_factor: 1.0,
                })
                .is_none()
        );
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.byte_len(), min_key_bytes);

        // Re-querying the cached empty raster hits the cache without re-rasterizing.
        assert!(
            cache
                .resolve_or_rasterize(&RasterRequest {
                    path: &first,
                    op: VectorOp::Fill(FillRule::NonZero),
                    color: Color::WHITE,
                    clip: hollow_clip,
                    scale_factor: 1.0,
                })
                .is_none()
        );
        assert_eq!(cache.hits(), 1);

        // Inserting many distinct empty-output heavy paths strictly obeys `max_bytes` via eviction.
        for i in 1..12 {
            let p = empty_clipped_heavy_path(zigzags, 2.0 + (i as f32) * 0.25);
            let out = cache.resolve_or_rasterize(&RasterRequest {
                path: &p,
                op: VectorOp::Fill(FillRule::NonZero),
                color: Color::WHITE,
                clip: hollow_clip,
                scale_factor: 1.0,
            });
            assert!(out.is_none());
            assert!(cache.byte_len() <= max_total);
            assert!(cache.len() <= 3);
        }
        assert!(cache.evictions() >= 9);

        // A path whose pixel buffer fits `max_single_entry_bytes` alone, but whose combined
        // `commands + pixel_bytes + CacheNode` exceeds `max_single_entry_bytes`, falls back to
        // the uncached per-frame budget instead of admitting an oversize cache entry.
        cache.clear();
        cache.begin_frame();
        let mut big_box = Path::builder();
        big_box.move_to(Point::new(2.0, 2.0));
        for step in 0..(zigzags * 2) {
            let x = 3.0 + (step % 16) as f32;
            let y = 3.0 + ((step % 9) as f32) * 0.5;
            big_box.line_to(Point::new(x, y));
        }
        // Span a bounding box whose RGBA8 buffer alone is <= `max_single`, while
        // `commands + prep.byte_len + CacheNode > max_single`.
        let target_px = ((max_single - min_key_bytes / 2) / 4).max(64);
        let side = ((target_px as f64).sqrt().ceil() as f32).max(16.0);
        big_box
            .line_to(Point::new(2.0 + side, 2.0))
            .line_to(Point::new(2.0 + side, 2.0 + side))
            .line_to(Point::new(2.0, 2.0 + side))
            .close();
        let oversize_combined = big_box.build();
        let big_clip = Rect::new(0.0, 0.0, side + 32.0, side + 32.0);
        let rendered = cache.resolve_or_rasterize(&RasterRequest {
            path: &oversize_combined,
            op: VectorOp::Fill(FillRule::NonZero),
            color: Color::rgb(90, 180, 240),
            clip: big_clip,
            scale_factor: 1.0,
        });
        assert!(rendered.is_some());
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.byte_len(), 0);
    }
}
