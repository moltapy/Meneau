//! A bounded cache for shaped and wrapped visible lines.
//!
//! An editor usually has more logical lines than it can shape in a frame.
//! [`VisualLineCache::layout_window`] takes the lines the caller wants to show
//! (plus any overscan), shapes only those lines, and returns their absolute
//! vertical positions. Cached entries are reused by exact text, style, and
//! wrap-width equality; changing any of them reshapes that line even when the
//! caller keeps the same [`LineKey`].
//!
//! The cache is deliberately windowed. It does not know about the whole
//! document, folding, inlay hints, selection, or scroll anchoring; the caller
//! decides which projected logical lines are visible and supplies them in
//! order. This keeps scroll virtualization and folding policy in the editor
//! while moving the repeated "wrap this visible line and remember its rows"
//! work into the text layer.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::sync::Arc;

use crate::{ShapedLine, TextError, TextStyle, WrapEngine, WrappedLine};

/// Stable identity for one logical line in a layout window.
///
/// Keys come from the caller, usually the editor's line identity, and only
/// need to be unique among the lines in one window. A key can be reused for a
/// different string; the cache validates the text and reshapes instead of
/// returning stale geometry. Repeated collisions merely reduce the hit rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineKey(u64);

impl LineKey {
    /// Creates a line key from an application-defined value.
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the application-defined value.
    pub const fn value(self) -> u64 {
        self.0
    }
}

impl From<u64> for LineKey {
    fn from(value: u64) -> Self {
        Self::new(value)
    }
}

/// One logical line requested from [`VisualLineCache::layout_window`].
#[derive(Clone, Copy, Debug)]
pub struct VisualLineInput<'a> {
    /// Stable identity used for caching.
    pub key: LineKey,
    /// One logical line without `\n` or `\r`.
    pub text: &'a str,
    /// Style used to shape and wrap this line.
    pub style: &'a TextStyle,
}

impl<'a> VisualLineInput<'a> {
    /// Creates a line input.
    pub const fn new(key: LineKey, text: &'a str, style: &'a TextStyle) -> Self {
        Self { key, text, style }
    }
}

/// Cumulative counters for one [`VisualLineCache`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisualLineCacheStats {
    /// Requests served from the cache.
    pub hits: u64,
    /// Requests that had to shape a line.
    pub misses: u64,
    /// Entries removed to stay within capacity.
    pub evictions: u64,
    /// Lines successfully shaped by the backend.
    pub shaped_lines: u64,
}

/// Default estimated byte budget for [`VisualLineCache`] (16 MiB).
///
/// The budget belongs to one cache instance, not to the process: two caches
/// may each hold this much. Use [`VisualLineCache::set_byte_limit`] to lower
/// it, for example when an application runs several editors.
const DEFAULT_VISUAL_CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Fraction of the byte budget one entry may use.
///
/// An entry bigger than a quarter of the budget is not cached: caching it
/// would evict the entries that are about to be requested again, so the whole
/// window would be reshaped on every frame. This mirrors the shaped-line cache
/// in `CosmicTextEngine`.
const MAX_ENTRY_BUDGET_DIVISOR: usize = 4;

#[derive(Clone, Debug)]
struct CacheEntry {
    text: String,
    style: TextStyle,
    width: f32,
    wrapped: Arc<WrappedLine>,
    bytes: usize,
    last_used: u64,
}

fn cache_entry_bytes(text: &str, wrapped: &WrappedLine) -> usize {
    let rows_bytes: usize = wrapped
        .rows
        .iter()
        .map(|row| {
            size_of::<crate::WrappedRow>() + row.line.glyphs.len() * size_of::<crate::ShapedGlyph>()
        })
        .sum();
    size_of::<CacheEntry>() + text.len() + size_of::<WrappedLine>() + rows_bytes
}

/// One logical line inside a [`VisualWindow`].
#[derive(Clone, Debug)]
pub struct VisualLine {
    key: LineKey,
    top: f32,
    wrapped: Arc<WrappedLine>,
}

impl VisualLine {
    /// Returns the caller's line key.
    pub const fn key(&self) -> LineKey {
        self.key
    }

    /// Returns the line top relative to the window top.
    pub const fn top(&self) -> f32 {
        self.top
    }

    /// Returns the wrapped line shared with the cache.
    pub fn wrapped(&self) -> &WrappedLine {
        &self.wrapped
    }

    /// Returns the line height, including every visual row.
    pub fn height(&self) -> f32 {
        self.wrapped.height
    }
}

/// A contiguous group of logical lines laid out at the same wrap width.
///
/// The window owns an `Arc` reference to every shaped line, so it stays valid
/// if the cache later evicts an entry. Positions are relative to the first
/// line in the window.
#[derive(Clone, Debug)]
pub struct VisualWindow {
    wrap_width: f32,
    height: f32,
    lines: Vec<VisualLine>,
    /// Cumulative visual-row counts per logical line (`len == lines.len() + 1`).
    row_starts: Vec<usize>,
}

impl VisualWindow {
    /// Returns the width used for wrapping.
    pub const fn wrap_width(&self) -> f32 {
        self.wrap_width
    }

    /// Returns the total height of all visual rows in the window.
    pub const fn height(&self) -> f32 {
        self.height
    }

    /// Returns whether the window contains no logical lines.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Returns the number of logical lines in the window.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Returns the total number of visual rows in the window in `O(1)` time.
    pub fn row_count(&self) -> usize {
        self.row_starts.last().copied().unwrap_or(0)
    }

    /// Returns the lines in caller order.
    pub fn lines(&self) -> &[VisualLine] {
        &self.lines
    }

    /// Returns the visual row at flat visual-row `index` in `O(log L)` time.
    pub fn row(&self, index: usize) -> Option<VisualRowRef<'_>> {
        if index >= self.row_count() {
            return None;
        }
        let line_index = self.row_starts.partition_point(|&start| start <= index) - 1;
        let line = &self.lines[line_index];
        let row_index = index - self.row_starts[line_index];
        let row = line.wrapped.rows.get(row_index)?;
        Some(VisualRowRef {
            key: line.key,
            line_top: line.top,
            index: row_index,
            top: line.top + row.top,
            height: row.line.line_height,
            range: &row.range,
            line: &row.line,
        })
    }

    /// Returns the vertical top offset of flat visual row `index` in `O(log L)`
    /// time, or [`Self::height`] when `index >= row_count()`.
    pub fn row_offset(&self, index: usize) -> f32 {
        self.row(index).map_or(self.height, |row| row.top)
    }

    /// Returns the half-open visual-row range intersecting `[offset, offset + viewport)`
    /// plus `overscan` rows on either side, in `O(log L)` time with zero heap
    /// allocations.
    pub fn visible_row_range(&self, offset: f32, viewport: f32, overscan: usize) -> Range<usize> {
        let total_rows = self.row_count();
        if total_rows == 0 {
            return 0..0;
        }
        let total = self.height;
        let offset = if offset.is_nan() || offset == f32::NEG_INFINITY {
            0.0
        } else if offset == f32::INFINITY {
            total
        } else {
            offset.clamp(0.0, total)
        };
        let viewport = if viewport.is_finite() {
            viewport.max(0.0)
        } else if viewport == f32::INFINITY {
            total
        } else {
            0.0
        };
        let visible_end = (offset + viewport).min(total);

        let start_line = self
            .lines
            .partition_point(|line| line.top + line.wrapped.height <= offset);
        let start = if start_line >= self.lines.len() {
            total_rows
        } else {
            let line = &self.lines[start_line];
            let row_in_line = line
                .wrapped
                .rows
                .partition_point(|row| line.top + row.top + row.line.line_height <= offset);
            self.row_starts[start_line] + row_in_line
        };

        let mut end = if viewport > 0.0 {
            let end_line = self.lines.partition_point(|line| line.top < visible_end);
            if end_line == 0 {
                0
            } else {
                let line_index = end_line - 1;
                let line = &self.lines[line_index];
                let row_in_line = line
                    .wrapped
                    .rows
                    .partition_point(|row| line.top + row.top < visible_end);
                self.row_starts[line_index] + row_in_line
            }
        } else {
            start
        };
        end = end.max(start).min(total_rows);
        start.saturating_sub(overscan)..end.saturating_add(overscan).min(total_rows)
    }

    /// Iterates over visual rows in `range` without linearly skipping earlier
    /// lines.
    pub fn rows_in_range(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = VisualRowRef<'_>> + '_ {
        let total_rows = self.row_count();
        let start = range.start.min(total_rows);
        let end = range.end.min(total_rows).max(start);
        let count = end - start;
        let (first_line, skip_in_first) = if count == 0 {
            (self.lines.len(), 0)
        } else {
            let line_index = self.row_starts.partition_point(|&s| s <= start) - 1;
            (line_index, start - self.row_starts[line_index])
        };
        self.lines[first_line..]
            .iter()
            .flat_map(|line| {
                line.wrapped
                    .rows
                    .iter()
                    .enumerate()
                    .map(move |(index, row)| VisualRowRef {
                        key: line.key,
                        line_top: line.top,
                        index,
                        top: line.top + row.top,
                        height: row.line.line_height,
                        range: &row.range,
                        line: &row.line,
                    })
            })
            .skip(skip_in_first)
            .take(count)
    }

    /// Iterates over every visual row in top-to-bottom order.
    pub fn rows(&self) -> impl Iterator<Item = VisualRowRef<'_>> + '_ {
        self.lines.iter().flat_map(|line| {
            line.wrapped
                .rows
                .iter()
                .enumerate()
                .map(move |(index, row)| VisualRowRef {
                    key: line.key,
                    line_top: line.top,
                    index,
                    top: line.top + row.top,
                    height: row.line.line_height,
                    range: &row.range,
                    line: &row.line,
                })
        })
    }

    /// Returns the visual row containing `y`, measured from the window top.
    ///
    /// The vertical range is half-open; `y == height` is outside the window.
    /// Zero-height lines are skipped, so a position always resolves to a row
    /// that can contain it. Returns `None` for non-finite or out-of-window
    /// coordinates.
    pub fn row_at_y(&self, y: f32) -> Option<VisualRowRef<'_>> {
        if !y.is_finite() || y < 0.0 || y >= self.height {
            return None;
        }
        let end = self.lines.partition_point(|line| line.top <= y);
        for line in self.lines[..end].iter().rev() {
            if y >= line.top + line.wrapped.height {
                break;
            }
            if let Some(index) = line.wrapped.row_at_y(y - line.top) {
                let row = &line.wrapped.rows[index];
                return Some(VisualRowRef {
                    key: line.key,
                    line_top: line.top,
                    index,
                    top: line.top + row.top,
                    height: row.line.line_height,
                    range: &row.range,
                    line: &row.line,
                });
            }
        }
        None
    }
}

/// A borrowed visual row from a [`VisualWindow`].
#[derive(Clone, Copy, Debug)]
pub struct VisualRowRef<'a> {
    /// Caller's logical-line key.
    pub key: LineKey,
    /// Top of the logical line relative to the window.
    pub line_top: f32,
    /// Row index inside the wrapped logical line.
    pub index: usize,
    /// Top of the row relative to the window.
    pub top: f32,
    /// Row height.
    pub height: f32,
    /// Absolute byte range in the caller's logical line.
    pub range: &'a Range<usize>,
    /// The shaped row. Glyph byte ranges are rebased to [`Self::range`].
    pub line: &'a ShapedLine,
}

/// A bounded least-recently-used cache of wrapped visible logical lines.
///
/// The cache stores at most [`VisualLineCache::capacity`] logical lines.
/// [`VisualLineCache::layout_window`] can return more lines than the capacity
/// because the returned window keeps its own `Arc` references; those excess
/// lines simply will not be reused on the next frame. Size the capacity to the
/// window plus overscan.
///
/// Text, style, and wrap width are compared exactly. There is no content hash,
/// so a hash collision cannot return stale geometry. A failed shaping call is
/// never cached.
///
/// The cache is bounded twice: by a number of lines ([`VisualLineCache::new`],
/// [`VisualLineCache::set_capacity`]) and by an estimated byte budget
/// ([`VisualLineCache::byte_limit`], [`VisualLineCache::set_byte_limit`]). The
/// least recently used line is evicted until both bounds hold. A line whose
/// entry would use more than a quarter of the byte budget is returned but not
/// cached, so a window of very large lines never evicts the lines that are
/// about to be requested again. Consequently a budget smaller than four times
/// an entry disables caching, and no cached entry exceeds the budget.
#[derive(Debug)]
pub struct VisualLineCache {
    font_generation: u64,
    capacity: usize,
    max_bytes: usize,
    bytes: usize,
    entries: HashMap<LineKey, CacheEntry>,
    /// Every cached line ordered by last use, so eviction is a tree lookup
    /// instead of a scan over every entry.
    order: BTreeSet<(u64, LineKey)>,
    clock: u64,
    stats: VisualLineCacheStats,
}

impl VisualLineCache {
    /// Creates an empty cache holding at most `capacity` logical lines.
    ///
    /// A zero capacity is treated as one so the cache never panics.
    pub fn new(capacity: usize) -> Self {
        Self {
            font_generation: 0,
            capacity: capacity.max(1),
            max_bytes: DEFAULT_VISUAL_CACHE_MAX_BYTES,
            bytes: 0,
            entries: HashMap::new(),
            order: BTreeSet::new(),
            clock: 0,
            stats: VisualLineCacheStats::default(),
        }
    }

    /// Returns the maximum number of cached logical lines.
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Changes the capacity, evicting least-recently-used lines immediately.
    pub fn set_capacity(&mut self, capacity: usize) {
        self.capacity = capacity.max(1);
        self.evict();
    }

    /// Returns the estimated byte budget of this cache.
    pub const fn byte_limit(&self) -> usize {
        self.max_bytes
    }

    /// Returns the estimated heap bytes currently held by cached entries.
    pub const fn cached_bytes(&self) -> usize {
        self.bytes
    }

    /// Changes the estimated byte budget, evicting least-recently-used lines
    /// immediately.
    pub fn set_byte_limit(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes.max(1);
        self.evict();
    }

    /// Returns the number of cached logical lines.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the cache has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns cumulative cache counters.
    pub const fn stats(&self) -> VisualLineCacheStats {
        self.stats
    }

    /// Removes every cached line without resetting counters.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }

    /// Removes one line, returning whether it was cached.
    pub fn invalidate(&mut self, key: LineKey) -> bool {
        let Some(entry) = self.entries.remove(&key) else {
            return false;
        };
        self.order.remove(&(entry.last_used, key));
        self.bytes = self.bytes.saturating_sub(entry.bytes);
        true
    }

    /// Shapes and caches one line, returning its shared wrapped geometry.
    ///
    /// This is useful for callers that already know which line changed. Most
    /// callers should use [`VisualLineCache::layout_window`] instead.
    pub fn line(
        &mut self,
        engine: &mut impl WrapEngine,
        input: VisualLineInput<'_>,
        width: f32,
    ) -> Result<Arc<WrappedLine>, TextError> {
        self.validate_width(width)?;
        if self.font_generation != engine.font_generation() {
            self.clear();
            self.font_generation = engine.font_generation();
        }
        self.clock = self.clock.saturating_add(1);

        if let Some(entry) = self.entries.get_mut(&input.key)
            && entry.width == width
            && entry.style == *input.style
            && entry.text == input.text
        {
            self.order.remove(&(entry.last_used, input.key));
            entry.last_used = self.clock;
            self.order.insert((self.clock, input.key));
            self.stats.hits = self.stats.hits.saturating_add(1);
            tracing::trace!(
                target: "meneau::text",
                key = input.key.value(),
                result = "hit",
                width,
                "line cache"
            );
            return Ok(entry.wrapped.clone());
        }

        self.stats.misses = self.stats.misses.saturating_add(1);
        tracing::trace!(
            target: "meneau::text",
            key = input.key.value(),
            result = "miss",
            width,
            "line cache"
        );
        let wrapped = engine.shape_wrapped_line(input.text, input.style, width)?;
        validate_wrapped(input.text, &wrapped)?;
        let wrapped = Arc::new(wrapped);
        self.stats.shaped_lines = self.stats.shaped_lines.saturating_add(1);
        tracing::trace!(
            target: "meneau::text",
            key = input.key.value(),
            height = wrapped.height,
            "shaped line"
        );

        let entry_bytes = cache_entry_bytes(input.text, &wrapped);
        if self.is_oversized(entry_bytes) {
            // Return the geometry but keep it out of the cache: one line that
            // dwarfs the budget would evict every entry the next frame asks
            // for again. A stale entry under the same key is dropped so it
            // cannot keep the budget while never being reused.
            self.invalidate(input.key);
            tracing::trace!(
                target: "meneau::text",
                key = input.key.value(),
                bytes = entry_bytes,
                "line cache skip: entry exceeds a quarter of the byte budget"
            );
            return Ok(wrapped);
        }
        if let Some(previous) = self.entries.insert(
            input.key,
            CacheEntry {
                text: input.text.to_owned(),
                style: input.style.clone(),
                width,
                wrapped: wrapped.clone(),
                bytes: entry_bytes,
                last_used: self.clock,
            },
        ) {
            self.order.remove(&(previous.last_used, input.key));
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        self.bytes = self.bytes.saturating_add(entry_bytes);
        self.order.insert((self.clock, input.key));
        self.evict();
        Ok(wrapped)
    }

    /// Shapes the requested lines and returns their visual-row window.
    ///
    /// The lines are laid out in the supplied order. Only these lines are
    /// shaped; lines not present in the caller's window are never touched.
    /// `width` must be finite and positive. If any line fails to shape, the
    /// error is returned and successfully shaped earlier lines remain cached.
    pub fn layout_window(
        &mut self,
        engine: &mut impl WrapEngine,
        lines: &[VisualLineInput<'_>],
        width: f32,
    ) -> Result<VisualWindow, TextError> {
        self.validate_width(width)?;
        let _span = tracing::trace_span!(
            target: "meneau::text",
            "layout_window",
            lines = lines.len(),
            width
        )
        .entered();
        let mut output = Vec::with_capacity(lines.len());
        let mut top = 0.0_f32;

        for input in lines {
            let wrapped = self.line(engine, *input, width)?;
            if !top.is_finite() {
                return Err(TextError::InvalidGeometry(
                    "visual window height is not finite",
                ));
            }
            output.push(VisualLine {
                key: input.key,
                top,
                wrapped: wrapped.clone(),
            });
            top += wrapped.height;
        }

        if !top.is_finite() {
            return Err(TextError::InvalidGeometry(
                "visual window height is not finite",
            ));
        }

        let mut row_starts = Vec::with_capacity(output.len() + 1);
        let mut cumulative_rows = 0usize;
        row_starts.push(0);
        for line in &output {
            cumulative_rows = cumulative_rows.saturating_add(line.wrapped.rows.len());
            row_starts.push(cumulative_rows);
        }

        tracing::trace!(
            target: "meneau::text",
            lines = output.len(),
            height = top,
            "layout_window done"
        );
        Ok(VisualWindow {
            wrap_width: width,
            height: top,
            lines: output,
            row_starts,
        })
    }

    fn validate_width(&self, width: f32) -> Result<(), TextError> {
        if !width.is_finite() || width <= 0.0 {
            return Err(TextError::InvalidWrapWidth);
        }
        Ok(())
    }

    /// Returns whether one entry would use more than its share of the budget.
    ///
    /// Oversized entries are not cached, so no stored entry exceeds
    /// [`VisualLineCache::byte_limit`] and eviction can always reach the budget.
    fn is_oversized(&self, entry_bytes: usize) -> bool {
        self.max_bytes > 0 && entry_bytes > self.max_bytes / MAX_ENTRY_BUDGET_DIVISOR
    }

    fn evict(&mut self) {
        while self.entries.len() > self.capacity
            || (self.bytes > self.max_bytes && !self.entries.is_empty())
        {
            let Some(&oldest) = self.order.first() else {
                break;
            };
            self.order.remove(&oldest);
            if let Some(removed) = self.entries.remove(&oldest.1) {
                self.bytes = self.bytes.saturating_sub(removed.bytes);
                self.stats.evictions = self.stats.evictions.saturating_add(1);
            }
        }
    }
}

fn validate_wrapped(text: &str, wrapped: &WrappedLine) -> Result<(), TextError> {
    if !wrapped.width.is_finite() || wrapped.width < 0.0 {
        return Err(TextError::InvalidGeometry(
            "wrapped width must be finite and non-negative",
        ));
    }
    if !wrapped.height.is_finite() || wrapped.height < 0.0 {
        return Err(TextError::InvalidGeometry(
            "wrapped height must be finite and non-negative",
        ));
    }
    for row in &wrapped.rows {
        if row.range.start > row.range.end
            || row.range.end > text.len()
            || !text.is_char_boundary(row.range.start)
            || !text.is_char_boundary(row.range.end)
        {
            return Err(TextError::InvalidGeometry(
                "wrapped row range is not a valid slice of the line",
            ));
        }
        if !row.top.is_finite() || row.top < 0.0 {
            return Err(TextError::InvalidGeometry(
                "wrapped row top must be finite and non-negative",
            ));
        }
        if !row.line.line_height.is_finite() || row.line.line_height < 0.0 {
            return Err(TextError::InvalidGeometry(
                "wrapped row height must be finite and non-negative",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use meneau_config::TextConfig;

    use super::*;
    use crate::WrappedRow;

    #[derive(Default)]
    struct MockEngine {
        calls: usize,
        invalid_geometry: bool,
    }

    impl crate::TextEngine for MockEngine {
        fn shape_line(&mut self, text: &str, style: &TextStyle) -> Result<ShapedLine, TextError> {
            Ok(line_for(text, style))
        }
    }

    impl WrapEngine for MockEngine {
        fn shape_wrapped_line(
            &mut self,
            text: &str,
            style: &TextStyle,
            width: f32,
        ) -> Result<WrappedLine, TextError> {
            self.calls += 1;
            if text == "fail" {
                return Err(TextError::LayoutFailed);
            }
            let line = line_for(text, style);
            let height = if self.invalid_geometry {
                f32::NAN
            } else {
                line.line_height
            };
            Ok(WrappedLine {
                width: line.width.min(width),
                height,
                rows: vec![WrappedRow {
                    range: 0..text.len(),
                    top: 0.0,
                    line,
                }],
            })
        }
    }

    fn line_for(text: &str, style: &TextStyle) -> ShapedLine {
        let height = 10.0 + text.len() as f32;
        ShapedLine {
            style: style.clone(),
            width: text.len() as f32,
            ascent: 8.0,
            descent: 2.0,
            line_height: height,
            rtl: false,
            glyphs: Vec::new(),
        }
    }

    fn style() -> TextStyle {
        TextStyle::from_config(&TextConfig::default())
    }

    fn key(value: u64) -> LineKey {
        LineKey::new(value)
    }

    #[test]
    fn only_requested_lines_are_shaped_and_the_second_window_hits() {
        let style = style();
        let mut cache = VisualLineCache::new(8);
        let mut engine = MockEngine::default();
        let lines = [
            VisualLineInput::new(key(99_998), "alpha", &style),
            VisualLineInput::new(key(99_999), "beta", &style),
            VisualLineInput::new(key(100_000), "gamma", &style),
        ];

        let window = cache
            .layout_window(&mut engine, &lines, 80.0)
            .expect("window");
        assert_eq!(engine.calls, 3);
        assert_eq!(window.line_count(), 3);
        assert_eq!(window.row_count(), 3);
        assert_eq!(window.height(), 15.0 + 14.0 + 15.0);
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.stats().misses, 3);

        let window = cache
            .layout_window(&mut engine, &lines, 80.0)
            .expect("cached window");
        assert_eq!(engine.calls, 3);
        assert_eq!(cache.stats().hits, 3);
        assert_eq!(cache.stats().shaped_lines, 3);
        assert_eq!(window.lines()[1].top(), 15.0);
    }

    #[test]
    fn changed_text_style_or_width_reshapes_the_same_key() {
        let style = style();
        let mut cache = VisualLineCache::new(4);
        let mut engine = MockEngine::default();

        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(1), "one", &style),
                80.0,
            )
            .expect("first");
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(1), "two", &style),
                80.0,
            )
            .expect("changed text");
        assert_eq!(engine.calls, 2);

        let mut other_style = style.clone();
        other_style.font_size += 1.0;
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(1), "two", &other_style),
                80.0,
            )
            .expect("changed style");
        assert_eq!(engine.calls, 3);

        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(1), "two", &other_style),
                100.0,
            )
            .expect("changed width");
        assert_eq!(engine.calls, 4);
        assert_eq!(cache.stats().hits, 0);
        assert_eq!(cache.stats().misses, 4);
    }

    #[test]
    fn variable_heights_accumulate_and_row_at_y_is_half_open() {
        let style = style();
        let mut cache = VisualLineCache::new(4);
        let mut engine = MockEngine::default();
        let lines = [
            VisualLineInput::new(key(1), "a", &style),
            VisualLineInput::new(key(2), "bb", &style),
        ];
        let window = cache
            .layout_window(&mut engine, &lines, 80.0)
            .expect("window");

        assert_eq!(window.height(), 11.0 + 12.0);
        assert_eq!(window.lines()[1].top(), 11.0);
        assert_eq!(window.row_at_y(0.0).map(|row| row.key), Some(key(1)));
        assert_eq!(window.row_at_y(10.999).map(|row| row.key), Some(key(1)));
        assert_eq!(window.row_at_y(11.0).map(|row| row.key), Some(key(2)));
        assert!(window.row_at_y(23.0).is_none());
        assert!(window.row_at_y(-1.0).is_none());
        assert!(window.row_at_y(f32::NAN).is_none());
    }

    #[test]
    fn lru_evicts_the_least_recently_used_line() {
        let style = style();
        let mut cache = VisualLineCache::new(2);
        let mut engine = MockEngine::default();

        cache
            .line(&mut engine, VisualLineInput::new(key(1), "a", &style), 80.0)
            .expect("first line");
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(2), "bb", &style),
                80.0,
            )
            .expect("second line");
        cache
            .line(&mut engine, VisualLineInput::new(key(1), "a", &style), 80.0)
            .expect("first line again");
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(3), "ccc", &style),
                80.0,
            )
            .expect("third line");
        assert_eq!(engine.calls, 3);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.stats().evictions, 1);

        // Key 2 was least recently used, so asking for it again is a miss and
        // evicts the older key 1.
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(2), "bb", &style),
                80.0,
            )
            .expect("evicted line");
        assert_eq!(engine.calls, 4);
        assert_eq!(cache.stats().evictions, 2);
    }

    #[test]
    fn a_window_larger_than_capacity_keeps_returned_arcs_alive() {
        let style = style();
        let mut cache = VisualLineCache::new(1);
        let mut engine = MockEngine::default();
        let lines = [
            VisualLineInput::new(key(1), "a", &style),
            VisualLineInput::new(key(2), "bb", &style),
            VisualLineInput::new(key(3), "ccc", &style),
        ];
        let window = cache
            .layout_window(&mut engine, &lines, 80.0)
            .expect("window");

        assert_eq!(engine.calls, 3);
        assert_eq!(window.height(), 11.0 + 12.0 + 13.0);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.stats().evictions, 2);
    }

    #[test]
    fn byte_budget_is_per_instance_and_evicts_to_the_limit() {
        let style = style();
        let mut cache = VisualLineCache::new(8);
        let mut engine = MockEngine::default();
        assert_eq!(cache.byte_limit(), DEFAULT_VISUAL_CACHE_MAX_BYTES);
        assert_eq!(cache.cached_bytes(), 0);

        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(1), "aaaa", &style),
                80.0,
            )
            .expect("first line");
        let entry = cache.cached_bytes();
        assert!(entry > 0, "an entry weighs something");
        assert_eq!(cache.len(), 1);

        // A second cache has its own budget: the default is not a global cap.
        let other = VisualLineCache::new(8);
        assert_eq!(other.byte_limit(), DEFAULT_VISUAL_CACHE_MAX_BYTES);
        assert_eq!(other.cached_bytes(), 0);

        // A five-entry budget holds five lines and evicts the oldest sixth.
        cache.set_byte_limit(entry * 5);
        assert_eq!(cache.byte_limit(), entry * 5);
        for (value, text) in [
            (2, "bbbb"),
            (3, "cccc"),
            (4, "dddd"),
            (5, "eeee"),
            (6, "ffff"),
        ] {
            cache
                .line(
                    &mut engine,
                    VisualLineInput::new(key(value), text, &style),
                    80.0,
                )
                .expect("line");
        }
        assert_eq!(cache.len(), 5);
        assert_eq!(cache.cached_bytes(), entry * 5);
        assert!(cache.cached_bytes() <= cache.byte_limit());
        assert_eq!(cache.stats().evictions, 1);

        // The evicted line is the oldest one, so asking for it is a miss.
        let calls = engine.calls;
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(1), "aaaa", &style),
                80.0,
            )
            .expect("evicted line");
        assert_eq!(engine.calls, calls + 1);

        // Lowering the budget evicts immediately.
        cache.set_byte_limit(entry * 4);
        assert!(cache.len() <= 4);
        assert!(cache.cached_bytes() <= cache.byte_limit());
        cache.set_byte_limit(entry);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.cached_bytes(), entry);

        // A one-entry budget is below the quarter-of-an-entry share that
        // caching needs, so new lines are served but not stored.
        let calls = engine.calls;
        for value in 7..10 {
            cache
                .line(
                    &mut engine,
                    VisualLineInput::new(key(value), "gggg", &style),
                    80.0,
                )
                .expect("uncached line");
        }
        assert_eq!(engine.calls, calls + 3);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.cached_bytes(), entry);
    }

    #[test]
    fn an_entry_over_a_quarter_of_the_budget_is_not_cached() {
        let style = style();
        let mut cache = VisualLineCache::new(8);
        let mut engine = MockEngine::default();
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(1), "aaaa", &style),
                80.0,
            )
            .expect("first line");
        let entry = cache.cached_bytes();

        // Exactly a quarter of the budget is still cached.
        cache.set_byte_limit(entry * MAX_ENTRY_BUDGET_DIVISOR);
        cache.clear();
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(2), "bbbb", &style),
                80.0,
            )
            .expect("line at the boundary");
        assert_eq!(cache.len(), 1);

        // A budget below four entries cannot hold any of them: the line is
        // still returned, but it is not cached, so it cannot evict the entries
        // the next frame asks for again.
        cache.clear();
        cache.set_byte_limit(entry * 2);
        let calls = engine.calls;
        let first = cache
            .line(
                &mut engine,
                VisualLineInput::new(key(3), "cccc", &style),
                80.0,
            )
            .expect("oversized line");
        assert_eq!(first.rows.len(), 1);
        assert!(cache.is_empty());
        assert_eq!(cache.cached_bytes(), 0);
        assert_eq!(engine.calls, calls + 1);
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(3), "cccc", &style),
                80.0,
            )
            .expect("oversized line again");
        assert_eq!(engine.calls, calls + 2, "the line was shaped again");
        // The returned geometry is still usable through a window.
        let window = cache
            .layout_window(
                &mut engine,
                &[VisualLineInput::new(key(4), "dddd", &style)],
                80.0,
            )
            .expect("window");
        assert_eq!(window.line_count(), 1);
        assert!(cache.is_empty());
    }

    #[test]
    fn invalid_width_is_rejected_before_shaping() {
        let style = style();
        let mut cache = VisualLineCache::new(2);
        let mut engine = MockEngine::default();
        let lines = [VisualLineInput::new(key(1), "a", &style)];

        for width in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let error = cache
                .layout_window(&mut engine, &lines, width)
                .expect_err("invalid width");
            assert_eq!(error, TextError::InvalidWrapWidth);
        }
        assert_eq!(engine.calls, 0);
        assert_eq!(cache.stats().misses, 0);
    }

    #[test]
    fn failed_shaping_is_not_cached() {
        let style = style();
        let mut cache = VisualLineCache::new(2);
        let mut engine = MockEngine::default();
        let line = VisualLineInput::new(key(1), "fail", &style);

        for _ in 0..2 {
            let error = cache.line(&mut engine, line, 80.0).expect_err("failure");
            assert_eq!(error, TextError::LayoutFailed);
        }
        assert_eq!(engine.calls, 2);
        assert!(cache.is_empty());
        assert_eq!(cache.stats().misses, 2);
        assert_eq!(cache.stats().shaped_lines, 0);
    }

    #[test]
    fn invalid_geometry_is_not_cached() {
        let style = style();
        let mut cache = VisualLineCache::new(2);
        let mut engine = MockEngine {
            calls: 0,
            invalid_geometry: true,
        };

        let error = cache
            .line(&mut engine, VisualLineInput::new(key(1), "a", &style), 80.0)
            .expect_err("invalid geometry");
        assert_eq!(
            error,
            TextError::InvalidGeometry("wrapped height must be finite and non-negative")
        );
        assert!(cache.is_empty());
    }

    #[test]
    fn invalidate_clear_and_capacity_changes_are_observable() {
        let style = style();
        let mut cache = VisualLineCache::new(4);
        let mut engine = MockEngine::default();
        for index in 0..3 {
            cache
                .line(
                    &mut engine,
                    VisualLineInput::new(key(index), "a", &style),
                    80.0,
                )
                .expect("line");
        }
        assert_eq!(cache.len(), 3);
        assert!(cache.invalidate(key(1)));
        assert!(!cache.invalidate(key(1)));
        assert_eq!(cache.len(), 2);

        cache.set_capacity(1);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.stats().evictions, 1);

        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.stats().evictions, 1);
    }

    #[test]
    fn replacing_a_key_keeps_the_eviction_order_exact() {
        let style = style();
        let mut cache = VisualLineCache::new(2);
        let mut engine = MockEngine::default();

        cache
            .line(&mut engine, VisualLineInput::new(key(1), "a", &style), 80.0)
            .expect("first line");
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(2), "bb", &style),
                80.0,
            )
            .expect("second line");
        // Same key, different text: the entry is replaced, not added.
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(1), "aa", &style),
                80.0,
            )
            .expect("replaced line");
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.stats().evictions, 0);

        // Key 2 is the least recently used entry now.
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(3), "ccc", &style),
                80.0,
            )
            .expect("third line");
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.stats().evictions, 1);

        // Key 1 is still cached with its replaced text.
        let hits = cache.stats().hits;
        cache
            .line(
                &mut engine,
                VisualLineInput::new(key(1), "aa", &style),
                80.0,
            )
            .expect("replaced line again");
        assert_eq!(cache.stats().hits, hits + 1);
        assert_eq!(engine.calls, 4);
    }

    #[test]
    fn empty_window_needs_no_engine_calls() {
        let mut cache = VisualLineCache::new(2);
        let mut engine = MockEngine::default();
        let window = cache.layout_window(&mut engine, &[], 80.0).expect("window");
        assert!(window.is_empty());
        assert_eq!(window.height(), 0.0);
        assert_eq!(window.line_count(), 0);
        assert_eq!(window.row_count(), 0);
        assert_eq!(engine.calls, 0);
        assert_eq!(window.row_at_y(0.0).map(|row| row.key), None);
    }

    #[test]
    fn visual_rows_report_window_and_source_geometry() {
        let style = style();
        let mut cache = VisualLineCache::new(2);
        let mut engine = MockEngine::default();
        let lines = [
            VisualLineInput::new(key(1), "abc", &style),
            VisualLineInput::new(key(2), "de", &style),
        ];
        let window = cache
            .layout_window(&mut engine, &lines, 80.0)
            .expect("window");
        let rows: Vec<_> = window.rows().collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key, key(1));
        assert_eq!(rows[0].top, 0.0);
        assert_eq!(rows[0].range, &(0..3));
        assert_eq!(rows[1].key, key(2));
        assert_eq!(rows[1].top, 13.0);
        assert_eq!(rows[1].range, &(0..2));
        assert_eq!(rows[1].line.width, 2.0);
        let row = window.row_at_y(12.5).expect("row");
        assert_eq!(row.key, key(1));
        assert_eq!(row.top, 0.0);
    }
}
