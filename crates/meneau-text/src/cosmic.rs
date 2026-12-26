use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cosmic_text::{
    Attrs, AttrsList, CacheKeyFlags, Fallback, Family, FontSystem, Hinting, LayoutLine, Metrics,
    PlatformFallback, ShapeLine, Shaping, Style as CosmicStyle, Weight, Wrap,
};
use meneau_config::{FontFamily, MAX_TEXT_SIZE};
use meneau_core::TextStyleSpan;
use swash::scale::{Render, ScaleContext, Source, StrikeWith, image::Content};
use swash::zeno::Format;
use unicode_script::Script;
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    FontId, FontWeight, GlyphContent, GlyphImage, GlyphRasterizer, ShapedGlyph, ShapedLine,
    TextEngine, TextError, TextStyle, WrapEngine, WrappedLine, WrappedRow,
};

/// Paragraph separators cosmic-text cannot shape inside one line.
///
/// `ShapeLine` asserts that every bidi paragraph of its input shares the
/// base direction of the first one. A single line that still contains a
/// separator — NEL, PS, or FS/GS/RS, none of which are line breaks for the
/// callers' rope — plus any right-to-left text in a later paragraph trips
/// that assertion and aborts the process. Substituting a space keeps the
/// width honest and the geometry stable; producers that own a line model
/// split these characters before shaping, so only stray text (a paste, an
/// odd file) reaches this path.
/// Replaces paragraph separators with a single ASCII space each and returns a
/// byte-offset table mapping every byte index in the sanitized string back to
/// its exact UTF-8 char-boundary offset in `text`.
fn sanitize_line(text: &str) -> (Cow<'_, str>, Option<Vec<usize>>) {
    let separator = |c: char| matches!(c, '\u{1C}' | '\u{1D}' | '\u{1E}' | '\u{85}' | '\u{2029}');
    if !text.chars().any(separator) {
        return (Cow::Borrowed(text), None);
    }
    // Each separator becomes a single space so cosmic-text can never emit
    // multiple glyphs or insert a wrap break in the middle of a multi-byte
    // separator. The map translates every sanitized byte offset back to a valid
    // UTF-8 char boundary in `text`.
    let mut sanitized = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len() + 1);
    for (orig_idx, character) in text.char_indices() {
        if separator(character) {
            map.push(orig_idx);
            sanitized.push(' ');
        } else {
            let len = character.len_utf8();
            for offset in 0..len {
                map.push(orig_idx + offset);
            }
            sanitized.push(character);
        }
    }
    map.push(text.len());
    (Cow::Owned(sanitized), Some(map))
}

/// Number of shaped lines each shape cache holds before it evicts.
///
/// A window repaints from its whole element tree, so every label, row, and
/// transcript line is shaped again on each frame. The caches make a repeated
/// shape call a hash lookup instead. Both bounds below apply together: when
/// the cache is full, the least recently used entry is evicted (not the whole
/// cache), and an entry is also evicted when the cache would go over its byte
/// budget.
const SHAPE_CACHE_CAPACITY: usize = 16384;
const WRAP_CACHE_CAPACITY: usize = 8192;
/// Estimated heap-byte bound of each shape cache.
///
/// The bound is per engine and per cache, not global. It keeps a pathological
/// megabyte line from exhausting memory: an entry larger than a quarter of the
/// bound is not cached at all, so it cannot evict every useful entry and cost
/// a full re-shape of the window on the next frame.
const SHAPE_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
const WRAP_CACHE_MAX_BYTES: usize = 48 * 1024 * 1024;

/// A [`TextStyle`] as hashable, exactly comparable bits (owned storage key).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StyleKey {
    family: (u8, String),
    font_size: u32,
    line_height: u32,
    tab_width: u16,
    letter_spacing: u32,
    weight: u16,
    italic: bool,
}

/// Borrowed counterpart of [`StyleKey`] for allocation-free cache lookups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct StyleKeyRef<'a> {
    family: (u8, &'a str),
    font_size: u32,
    line_height: u32,
    tab_width: u16,
    letter_spacing: u32,
    weight: u16,
    italic: bool,
}

impl<'a> StyleKeyRef<'a> {
    fn new(style: &'a TextStyle) -> Self {
        let family = match &style.family {
            FontFamily::Serif => (0, ""),
            FontFamily::SansSerif => (1, ""),
            FontFamily::Cursive => (2, ""),
            FontFamily::Fantasy => (3, ""),
            FontFamily::Monospace => (4, ""),
            FontFamily::Named(name) => (5, name.as_str()),
            // A family this crate does not know about falls back to serif,
            // which is what the index and the shaping below both use.
            _ => (0, ""),
        };
        Self {
            family,
            font_size: style.font_size.to_bits(),
            line_height: style.line_height.to_bits(),
            tab_width: style.tab_width,
            letter_spacing: style.letter_spacing.to_bits(),
            weight: style.weight.value(),
            italic: style.italic,
        }
    }

    fn to_owned(self) -> StyleKey {
        StyleKey {
            family: (self.family.0, self.family.1.to_owned()),
            font_size: self.font_size,
            line_height: self.line_height,
            tab_width: self.tab_width,
            letter_spacing: self.letter_spacing,
            weight: self.weight,
            italic: self.italic,
        }
    }
}

impl StyleKey {
    fn matches(&self, other: StyleKeyRef<'_>) -> bool {
        self.family.0 == other.family.0
            && self.family.1.as_str() == other.family.1
            && self.font_size == other.font_size
            && self.line_height == other.line_height
            && self.tab_width == other.tab_width
            && self.letter_spacing == other.letter_spacing
            && self.weight == other.weight
            && self.italic == other.italic
    }
}

/// Statistics for the shape caches, for tests and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeCacheStats {
    /// Shape calls served from the cache.
    pub hits: u64,
    /// Shape calls that ran the shaper.
    pub misses: u64,
    /// Entries stored in the line cache.
    pub lines: usize,
    /// Entries stored in the wrap cache.
    pub wrapped: usize,
}

/// A [`TextEngine`] backed by `cosmic-text`.
///
/// The engine owns one [`FontSystem`]. Creating it scans installed fonts, so
/// create it once per application or test process and share it. Shaping is
/// deliberately line-at-a-time: [`TextEngine::shape_line`] does not build a
/// whole-buffer layout or wrap, while [`WrapEngine::shape_wrapped_line`] wraps
/// one explicitly supplied logical line to a width.
///
/// Repeated calls with the same text and style are served from a bounded
/// cache: an application that repaints its whole tree per frame pays for
/// shaping each distinct line once, not once per frame. Callers that need the
/// cost predictable can inspect [`CosmicTextEngine::shape_cache_stats`].
pub struct CosmicTextEngine {
    font_gen: u64,
    font_system: FontSystem,
    /// The context that scales the glyphs.
    ///
    /// A context carries the parsed font outlines, so a fresh one per glyph
    /// parses every font it touches again.
    scale_context: ScaleContext,
    lines: LruCache<LineKey, Arc<ShapedLine>>,
    wrapped: LruCache<WrappedKey, Arc<WrappedLine>>,
    strict_line_height: bool,
    has_preferred_fallback: bool,
    monospace_family: Option<String>,
    hits: u64,
    misses: u64,
}

/// Custom fallback list that prepends caller-specified preferred families
/// ahead of `cosmic-text`'s platform fallback chain.
struct PreferredFallback {
    preferred: Vec<&'static str>,
    common: Vec<&'static str>,
    script_overrides: HashMap<Script, Vec<&'static str>>,
}

impl PreferredFallback {
    fn new(preferred: Vec<&'static str>, locale: &str) -> Self {
        let mut common = preferred.clone();
        for &family in PlatformFallback.common_fallback() {
            if !common.contains(&family) {
                common.push(family);
            }
        }

        const OVERRIDE_SCRIPTS: &[Script] = &[
            Script::Han,
            Script::Hiragana,
            Script::Katakana,
            Script::Bopomofo,
            Script::Hangul,
            Script::Common,
            Script::Inherited,
            Script::Latin,
            Script::Cyrillic,
            Script::Greek,
            Script::Arabic,
            Script::Hebrew,
            Script::Devanagari,
            Script::Thai,
        ];
        let mut script_overrides = HashMap::with_capacity(OVERRIDE_SCRIPTS.len());
        for &script in OVERRIDE_SCRIPTS {
            let mut families = preferred.clone();
            for &family in PlatformFallback.script_fallback(script, locale) {
                if !families.contains(&family) {
                    families.push(family);
                }
            }
            script_overrides.insert(script, families);
        }

        Self {
            preferred,
            common,
            script_overrides,
        }
    }
}

impl Fallback for PreferredFallback {
    fn common_fallback(&self) -> &[&'static str] {
        &self.common
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        PlatformFallback.forbidden_fallback()
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        if let Some(list) = self.script_overrides.get(&script) {
            return list;
        }
        let platform = PlatformFallback.script_fallback(script, locale);
        if platform.is_empty() {
            &self.preferred
        } else {
            platform
        }
    }
}

/// A bounded map that drops its least recently used entry when it is full.
///
/// The shape caches used to drop every entry once they were full, so one
/// new line cost a full re-shape of the window. Only the entry that was
/// used longest ago is dropped now.
///
/// A lookup names the content by its hash, and every entry keeps the text
/// it was stored for, so the lookup compares the exact content and a hash
/// collision keeps the entries apart.
struct LruCache<K, V> {
    entries: HashMap<u64, Vec<LruEntry<K, V>>>,
    /// Every stored stamp ordered by age, so eviction is a tree lookup
    /// instead of a scan over every entry.
    order: BTreeMap<u64, u64>,
    /// The number of stored entries, so `len` never walks the buckets.
    count: usize,
    /// Estimated heap bytes held by stored entries.
    bytes: usize,
    clock: u64,
    capacity: usize,
    max_bytes: usize,
}

/// One entry of the cache.
struct LruEntry<K, V> {
    /// The content the entry was stored for.
    key: K,
    /// The usage stamp of the entry.
    stamp: u64,
    /// Estimated heap byte footprint of this entry.
    bytes: usize,
    /// The cached value.
    value: V,
}

impl<K, V> LruCache<K, V> {
    fn new(capacity: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: BTreeMap::new(),
            count: 0,
            bytes: 0,
            clock: 0,
            capacity,
            max_bytes,
        }
    }

    /// Returns the value stored under `hash` whose key `matches`, and
    /// marks it as the most recently used.
    fn get(&mut self, hash: u64, matches: impl Fn(&K) -> bool) -> Option<&V> {
        let stamp = self.next_stamp();
        let entries = self.entries.get_mut(&hash)?;
        let entry = entries.iter_mut().find(|entry| matches(&entry.key))?;
        let previous = entry.stamp;
        self.order.remove(&previous);
        self.order.insert(stamp, hash);
        entry.stamp = stamp;
        Some(&entry.value)
    }

    /// Stores `value` for `key`, evicting the oldest entries when full or over
    /// the byte budget.
    fn insert(
        &mut self,
        hash: u64,
        key: K,
        value: V,
        entry_bytes: usize,
        matches: impl Fn(&K) -> bool,
    ) {
        // Never let a single giant minified line thrash or OOM the cache.
        if self.max_bytes > 0 && entry_bytes > self.max_bytes / 4 {
            return;
        }
        let stamp = self.next_stamp();
        if let Some(entries) = self.entries.get_mut(&hash)
            && let Some(entry) = entries.iter_mut().find(|entry| matches(&entry.key))
        {
            let previous = entry.stamp;
            self.order.remove(&previous);
            self.order.insert(stamp, hash);
            self.bytes = self
                .bytes
                .saturating_sub(entry.bytes)
                .saturating_add(entry_bytes);
            entry.stamp = stamp;
            entry.bytes = entry_bytes;
            entry.value = value;
            while self.max_bytes > 0 && self.bytes > self.max_bytes && self.count > 1 {
                self.evict();
            }
            return;
        }
        while self.count >= self.capacity
            || (self.max_bytes > 0
                && self.bytes.saturating_add(entry_bytes) > self.max_bytes
                && self.count > 0)
        {
            self.evict();
        }
        self.entries.entry(hash).or_default().push(LruEntry {
            key,
            stamp,
            bytes: entry_bytes,
            value,
        });
        self.order.insert(stamp, hash);
        self.count = self.count.saturating_add(1);
        self.bytes = self.bytes.saturating_add(entry_bytes);
    }

    /// Removes the entry that was used longest ago.
    fn evict(&mut self) {
        let Some((stamp, hash)) = self
            .order
            .first_key_value()
            .map(|(stamp, hash)| (*stamp, *hash))
        else {
            return;
        };
        let Some(entries) = self.entries.get_mut(&hash) else {
            return;
        };
        let Some(position) = entries.iter().position(|entry| entry.stamp == stamp) else {
            return;
        };
        let removed = entries.swap_remove(position);
        self.order.remove(&stamp);
        self.count = self.count.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(removed.bytes);
        let empty = entries.is_empty();
        if empty {
            self.entries.remove(&hash);
        }
    }

    /// Returns the next usage stamp.
    fn next_stamp(&mut self) -> u64 {
        let stamp = self.clock;
        self.clock = self.clock.wrapping_add(1);
        stamp
    }

    /// Returns the number of stored entries.
    fn len(&self) -> usize {
        self.count
    }

    /// Removes every entry.
    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.count = 0;
        self.bytes = 0;
    }
}

// Only font changes participate in the shaping key. Keep colors and other paint
// overrides out of it so a theme change can reuse paragraph geometry.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct FontSpan {
    range: std::ops::Range<usize>,
    weight: Option<u16>,
    italic: Option<bool>,
}

fn font_spans(text: &str, spans: &[TextStyleSpan], offset: usize) -> Vec<FontSpan> {
    let mut result = Vec::new();
    for span in spans {
        if span.weight.is_none() && span.italic.is_none() {
            continue;
        }
        let start = span.range.start.saturating_sub(offset);
        let end = span.range.end.saturating_sub(offset).min(text.len());
        if start < end && text.is_char_boundary(start) && text.is_char_boundary(end) {
            result.push(FontSpan {
                range: start..end,
                weight: span.weight,
                italic: span.italic,
            });
        }
    }
    result
}

fn styled_attrs(attrs: &Attrs<'_>, spans: &[FontSpan], offsets: Option<&[usize]>) -> AttrsList {
    let mut list = AttrsList::new(attrs);
    let pos = |byte| offsets.map_or(byte, |map| map.partition_point(|&b| b < byte));
    for span in spans {
        let mut local = attrs.clone();
        if let Some(weight) = span.weight {
            local = local.weight(Weight(FontWeight::new(weight).value()));
        }
        if let Some(italic) = span.italic {
            local = local.style(if italic {
                CosmicStyle::Italic
            } else {
                CosmicStyle::Normal
            });
        }
        list.add_span(pos(span.range.start)..pos(span.range.end), &local);
    }
    list
}

/// The key of a cached shaped line.
///
/// The text is kept so that a lookup can confirm the exact content; the
/// hash of the key only selects the candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LineKey {
    fonts: Vec<FontSpan>,
    text: String,
    style: StyleKey,
}

/// The key of a cached wrapped line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WrappedKey {
    fonts: Vec<FontSpan>,
    text: String,
    style: StyleKey,
    width: u32,
}

/// Returns the hash of a shaped line.
///
/// The hash is computed from the borrowed text and style, so a lookup allocates
/// nothing before confirming the cache hit.
fn line_hash(fonts: &[FontSpan], text: &str, style: StyleKeyRef<'_>) -> u64 {
    let mut hasher = DefaultHasher::new();
    if !fonts.is_empty() {
        fonts.hash(&mut hasher);
    }
    text.hash(&mut hasher);
    style.hash(&mut hasher);
    hasher.finish()
}

/// Returns the hash of a wrapped line.
fn wrapped_hash(fonts: &[FontSpan], text: &str, style: StyleKeyRef<'_>, width: f32) -> u64 {
    let mut hasher = DefaultHasher::new();
    if !fonts.is_empty() {
        fonts.hash(&mut hasher);
    }
    text.hash(&mut hasher);
    style.hash(&mut hasher);
    width.to_bits().hash(&mut hasher);
    hasher.finish()
}

fn shaped_line_bytes(text: &str, style: StyleKeyRef<'_>, line: &ShapedLine) -> usize {
    size_of::<LineKey>()
        + text.len()
        + style.family.1.len()
        + size_of::<ShapedLine>()
        + line.glyphs.len() * size_of::<ShapedGlyph>()
}

fn wrapped_line_bytes(text: &str, style: StyleKeyRef<'_>, wrapped: &WrappedLine) -> usize {
    let rows_bytes: usize = wrapped
        .rows
        .iter()
        .map(|row| size_of::<WrappedRow>() + row.line.glyphs.len() * size_of::<ShapedGlyph>())
        .sum();
    size_of::<WrappedKey>()
        + text.len()
        + style.family.1.len()
        + size_of::<WrappedLine>()
        + rows_bytes
}

impl CosmicTextEngine {
    /// Creates an engine and discovers the system fonts.
    ///
    /// Font discovery is comparatively expensive; avoiding one engine per
    /// line is a performance requirement, not a preference.
    pub fn new() -> Self {
        Self {
            font_gen: 0,
            font_system: FontSystem::new(),
            scale_context: ScaleContext::new(),
            lines: LruCache::new(SHAPE_CACHE_CAPACITY, SHAPE_CACHE_MAX_BYTES),
            wrapped: LruCache::new(WRAP_CACHE_CAPACITY, WRAP_CACHE_MAX_BYTES),
            strict_line_height: false,
            has_preferred_fallback: false,
            monospace_family: None,
            hits: 0,
            misses: 0,
        }
    }

    /// Creates an engine without scanning installed system fonts.
    ///
    /// Pair this with [`CosmicTextEngine::load_font_data`] or
    /// [`CosmicTextEngine::load_font_file`] when an application bundles its
    /// own UI or icon fonts and wants deterministic startup without system
    /// font discovery overhead.
    pub fn new_empty() -> Self {
        let db = fontdb::Database::new();
        Self {
            font_gen: 0,
            font_system: FontSystem::new_with_locale_and_db("en-US".to_owned(), db),
            scale_context: ScaleContext::new(),
            lines: LruCache::new(SHAPE_CACHE_CAPACITY, SHAPE_CACHE_MAX_BYTES),
            wrapped: LruCache::new(WRAP_CACHE_CAPACITY, WRAP_CACHE_MAX_BYTES),
            strict_line_height: false,
            has_preferred_fallback: false,
            monospace_family: None,
            hits: 0,
            misses: 0,
        }
    }

    /// Whether at least one usable face is registered in this database.
    pub fn has_fonts(&self) -> bool {
        self.font_system.db().faces().next().is_some()
    }

    /// Loads an in-memory font file (TTF/OTF/TTC) into the font database and
    /// clears shape caches so subsequent shaping picks up the new face.
    pub fn load_font_data(&mut self, data: Vec<u8>) {
        self.font_system.db_mut().load_font_data(data);
        self.clear_shape_cache();
    }

    /// Register embedded font bytes without copying the file into each engine.
    pub fn load_static_font(&mut self, data: &'static [u8]) {
        self.font_system
            .db_mut()
            .load_font_source(fontdb::Source::Binary(Arc::new(data)));
        self.clear_shape_cache();
    }

    /// Loads a font file from `path` into the font database and clears shape
    /// caches.
    pub fn load_font_file(&mut self, path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        self.font_system.db_mut().load_font_file(path)?;
        self.clear_shape_cache();
        Ok(())
    }

    /// Configures the default family name used for [`FontFamily::SansSerif`].
    pub fn set_sans_serif_family(&mut self, family: impl Into<String>) {
        self.font_system.db_mut().set_sans_serif_family(family);
        self.clear_shape_cache();
    }

    /// Configures the default family name used for [`FontFamily::Serif`].
    pub fn set_serif_family(&mut self, family: impl Into<String>) {
        self.font_system.db_mut().set_serif_family(family);
        self.clear_shape_cache();
    }

    /// Configures the default family name used for [`FontFamily::Monospace`].
    pub fn set_monospace_family(&mut self, family: impl Into<String>) {
        let family = family.into();
        self.font_system
            .db_mut()
            .set_monospace_family(family.clone());
        self.monospace_family = Some(family);
        self.clear_shape_cache();
    }

    /// Configures preferred fallback font families checked ahead of the
    /// platform fallback list (for example, a bundled CJK variable font).
    ///
    /// Passing an empty list restores the default platform fallback chain.
    /// Call this after loading bundled font faces so internal monospace and
    /// fallback caches are rebuilt against the complete database.
    pub fn set_preferred_fallback_families(&mut self, families: Vec<&'static str>) {
        let placeholder =
            FontSystem::new_with_locale_and_db(String::new(), fontdb::Database::new());
        let (locale, db) =
            std::mem::replace(&mut self.font_system, placeholder).into_locale_and_db();
        if families.is_empty() {
            self.has_preferred_fallback = false;
            self.font_system = FontSystem::new_with_locale_and_db(locale, db);
        } else {
            self.has_preferred_fallback = true;
            let fallback = PreferredFallback::new(families, &locale);
            self.font_system =
                FontSystem::new_with_locale_and_db_and_fallback(locale, db, fallback);
        }
        self.clear_shape_cache();
    }

    /// Returns the primary family name of the font face identified by `font`,
    /// if present in the database.
    pub fn font_family_name(&self, font: FontId) -> Option<&str> {
        let face = self.font_system.db().face(font.0)?;
        face.families
            .first()
            .map(|(name, _)| name.as_str())
            .or(Some(face.post_script_name.as_str()))
    }

    /// Borrow the actual face selected by shaping, including the collection index.
    /// The backing font is shared with the engine for the lifetime of the returned data.
    pub fn font_data(
        &mut self,
        id: FontId,
        weight: FontWeight,
    ) -> Option<meneau_core::peniko::FontData> {
        use meneau_core::peniko::{Blob, FontData};
        struct SharedFont(Arc<cosmic_text::Font>);
        impl AsRef<[u8]> for SharedFont {
            fn as_ref(&self) -> &[u8] {
                self.0.data()
            }
        }
        let index = self.font_system.db().face(id.0)?.index;
        let font = self
            .font_system
            .get_font(id.0, fontdb::Weight(weight.value()))?;
        Some(FontData::new(Blob::new(Arc::new(SharedFont(font))), index))
    }

    /// Controls whether shaped lines strictly honor [`TextStyle::line_height`]
    /// instead of expanding when a fallback font (such as CJK or Emoji) has
    /// taller vertical metrics.
    pub fn set_strict_line_height(&mut self, strict: bool) {
        if self.strict_line_height != strict {
            self.strict_line_height = strict;
            self.clear_shape_cache();
        }
    }

    /// Returns whether strict line-height locking is enabled.
    pub const fn strict_line_height(&self) -> bool {
        self.strict_line_height
    }

    /// Returns how the shape caches have behaved so far.
    pub fn shape_cache_stats(&self) -> ShapeCacheStats {
        ShapeCacheStats {
            hits: self.hits,
            misses: self.misses,
            lines: self.lines.len(),
            wrapped: self.wrapped.len(),
        }
    }

    /// Generation of font data and shaping configuration.
    pub fn font_gen(&self) -> u64 {
        self.font_gen
    }

    /// Drops every cached shape, for example after the font system changes.
    pub fn clear_shape_cache(&mut self) {
        self.font_gen += 1;
        self.lines.clear();
        self.wrapped.clear();
    }

    /// Returns the cached line for `text` and `style`.
    ///
    /// The lookup names the content by its hash and borrowed style, so it
    /// allocates nothing on a cache hit.
    fn cached_line(
        &mut self,
        fonts: &[FontSpan],
        text: &str,
        style: &TextStyle,
    ) -> Option<Arc<ShapedLine>> {
        let style_ref = StyleKeyRef::new(style);
        let hash = line_hash(fonts, text, style_ref);
        let line = self.lines.get(hash, |key| {
            key.fonts == fonts && key.text == text && key.style.matches(style_ref)
        })?;
        Some(Arc::clone(line))
    }

    /// Stores the line for `text` and `style`.
    fn store_line(
        &mut self,
        fonts: &[FontSpan],
        text: &str,
        style: &TextStyle,
        line: Arc<ShapedLine>,
    ) {
        let style_ref = StyleKeyRef::new(style);
        let hash = line_hash(fonts, text, style_ref);
        let entry_bytes = shaped_line_bytes(text, style_ref, &line) + std::mem::size_of_val(fonts);
        let key = LineKey {
            fonts: fonts.to_vec(),
            text: text.to_owned(),
            style: style_ref.to_owned(),
        };
        self.lines.insert(hash, key, line, entry_bytes, |stored| {
            stored.fonts == fonts && stored.text == text && stored.style.matches(style_ref)
        });
    }

    /// Returns the cached wrapped line for `text`, `style`, and `width`.
    fn cached_wrapped(
        &mut self,
        fonts: &[FontSpan],
        text: &str,
        style: &TextStyle,
        width: f32,
    ) -> Option<Arc<WrappedLine>> {
        let style_ref = StyleKeyRef::new(style);
        let hash = wrapped_hash(fonts, text, style_ref, width);
        let line = self.wrapped.get(hash, |key| {
            key.fonts == fonts
                && key.text == text
                && key.style.matches(style_ref)
                && key.width == width.to_bits()
        })?;
        Some(Arc::clone(line))
    }

    /// Stores the wrapped line for `text`, `style`, and `width`.
    fn store_wrapped(
        &mut self,
        fonts: &[FontSpan],
        text: &str,
        style: &TextStyle,
        width: f32,
        line: Arc<WrappedLine>,
    ) {
        let style_ref = StyleKeyRef::new(style);
        let hash = wrapped_hash(fonts, text, style_ref, width);
        let entry_bytes = wrapped_line_bytes(text, style_ref, &line) + std::mem::size_of_val(fonts);
        let key = WrappedKey {
            fonts: fonts.to_vec(),
            text: text.to_owned(),
            style: style_ref.to_owned(),
            width: width.to_bits(),
        };
        self.wrapped.insert(hash, key, line, entry_bytes, |stored| {
            stored.fonts == fonts
                && stored.text == text
                && stored.style.matches(style_ref)
                && stored.width == width.to_bits()
        });
    }

    /// Shapes a single line and shares the result.
    ///
    /// The cache keeps the line, so a caller that holds the returned line
    /// pays no copy for it, and two callers that ask for the same line
    /// share one shaped line.
    pub fn shape_line_shared(
        &mut self,
        text: &str,
        style: &TextStyle,
    ) -> Result<Arc<ShapedLine>, TextError> {
        self.shape_styled_line_shared(text, style, &[], 0)
    }

    /// Shape a paragraph with font overrides in document byte coordinates.
    pub fn shape_styled_line_shared(
        &mut self,
        text: &str,
        style: &TextStyle,
        spans: &[TextStyleSpan],
        offset: usize,
    ) -> Result<Arc<ShapedLine>, TextError> {
        let fonts = font_spans(text, spans, offset);
        style.validate()?;
        if text.contains('\n') || text.contains('\r') {
            return Err(TextError::MultilineInput);
        }
        if let Some(line) = self.cached_line(&fonts, text, style) {
            self.hits += 1;
            return Ok(line);
        }
        self.misses += 1;

        if !self.has_fonts() {
            return Err(TextError::FontNotFound);
        }
        let (sanitized, offset_map) = sanitize_line(text);
        let shaped_text = sanitized.as_ref();

        let attrs = text_attrs(
            style,
            self.has_preferred_fallback,
            self.monospace_family.as_deref(),
        );
        let attrs_list = styled_attrs(&attrs, &fonts, offset_map.as_deref());
        meneau_core::FrameWorkScope::record_shaped_line();
        let shape = ShapeLine::new(
            &mut self.font_system,
            shaped_text,
            &attrs_list,
            Shaping::Advanced,
            style.tab_width,
        );
        let layouts = shape.layout(
            style.font_size,
            None,
            Wrap::None,
            None,
            None,
            Hinting::Disabled,
        );
        let layout = layouts.into_iter().next().ok_or(TextError::LayoutFailed)?;
        let line = Arc::new(convert_layout(
            shape.rtl,
            layout,
            style,
            text.len(),
            0,
            offset_map.as_deref(),
            self.strict_line_height,
        ));
        self.store_line(&fonts, text, style, Arc::clone(&line));
        Ok(line)
    }

    /// Wraps a line and shares the result.
    ///
    /// The cache keeps the line, so a caller that holds the returned line
    /// pays no copy for it, and two callers that ask for the same line
    /// share one wrapped line.
    pub fn shape_wrapped_line_shared(
        &mut self,
        text: &str,
        style: &TextStyle,
        width: f32,
    ) -> Result<Arc<WrappedLine>, TextError> {
        self.shape_styled_wrapped_line_shared(text, style, width, &[], 0)
    }

    /// Shape a paragraph with font overrides in document byte coordinates.
    pub fn shape_styled_wrapped_line_shared(
        &mut self,
        text: &str,
        style: &TextStyle,
        width: f32,
        spans: &[TextStyleSpan],
        offset: usize,
    ) -> Result<Arc<WrappedLine>, TextError> {
        let fonts = font_spans(text, spans, offset);
        style.validate()?;
        if text.contains('\n') || text.contains('\r') {
            return Err(TextError::MultilineInput);
        }
        if !width.is_finite() || width <= 0.0 {
            return Err(TextError::InvalidWrapWidth);
        }

        if let Some(line) = self.cached_wrapped(&fonts, text, style, width) {
            self.hits += 1;
            return Ok(line);
        }
        self.misses += 1;

        if !self.has_fonts() {
            return Err(TextError::FontNotFound);
        }
        let (sanitized, offset_map) = sanitize_line(text);
        let shaped_text = sanitized.as_ref();

        let attrs = text_attrs(
            style,
            self.has_preferred_fallback,
            self.monospace_family.as_deref(),
        );
        let attrs_list = styled_attrs(&attrs, &fonts, offset_map.as_deref());
        meneau_core::FrameWorkScope::record_shaped_line();
        let shape = ShapeLine::new(
            &mut self.font_system,
            shaped_text,
            &attrs_list,
            Shaping::Advanced,
            style.tab_width,
        );
        let layouts = shape.layout(
            style.font_size,
            Some(width),
            Wrap::WordOrGlyph,
            None,
            None,
            Hinting::Disabled,
        );
        if layouts.is_empty() {
            return Err(TextError::LayoutFailed);
        }
        let (repaired_layouts, explicit_ranges) = if needs_grapheme_repair(shaped_text, &layouts) {
            let repaired = repair_wrapped_graphemes(
                &mut self.font_system,
                shaped_text,
                &attrs_list,
                style,
                width,
                &shape,
            );
            let mut out_layouts = Vec::with_capacity(repaired.len());
            let mut out_ranges = Vec::with_capacity(repaired.len());
            for (range, layout) in repaired {
                out_ranges.push(range);
                out_layouts.push(layout);
            }
            (out_layouts, Some(out_ranges))
        } else {
            (layouts, None)
        };
        let layouts = repaired_layouts;

        let mut ranges = Vec::with_capacity(layouts.len());
        if let Some(raw_ranges) = explicit_ranges {
            for raw in raw_ranges {
                let mapped_start = offset_map.as_ref().map_or(raw.start, |map| map[raw.start]);
                let mapped_end = offset_map.as_ref().map_or(raw.end, |map| map[raw.end]);
                ranges.push(mapped_start..mapped_end);
            }
        } else {
            let mut start = 0;
            for (index, layout) in layouts.iter().enumerate() {
                let end = if let Some(next) = layouts.get(index + 1) {
                    let next_start = next.glyphs.iter().map(|glyph| glyph.start).min();
                    let row_end = layout
                        .glyphs
                        .iter()
                        .map(|glyph| glyph.end)
                        .max()
                        .unwrap_or(start);
                    next_start
                        .filter(|next_start| *next_start > start)
                        .unwrap_or(row_end.max(start))
                } else {
                    shaped_text.len()
                };
                let end = end.clamp(start, shaped_text.len());
                let mapped_start = offset_map.as_ref().map_or(start, |map| map[start]);
                let mapped_end = offset_map.as_ref().map_or(end, |map| map[end]);
                ranges.push(mapped_start..mapped_end);
                start = end;
            }
        }

        let mut rows = Vec::with_capacity(layouts.len());
        let mut top = 0.0;
        let mut block_width: f32 = 0.0;
        for (layout, range) in layouts.into_iter().zip(ranges) {
            let line = convert_layout(
                shape.rtl,
                layout,
                style,
                range.end,
                range.start,
                offset_map.as_deref(),
                self.strict_line_height,
            );
            block_width = block_width.max(line.width);
            top += line.line_height;
            rows.push(WrappedRow {
                range,
                top: top - line.line_height,
                line,
            });
        }

        let line = Arc::new(WrappedLine {
            width: block_width,
            height: top,
            rows,
        });
        self.store_wrapped(&fonts, text, style, width, Arc::clone(&line));
        Ok(line)
    }
}

impl Default for CosmicTextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for CosmicTextEngine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CosmicTextEngine")
            .finish_non_exhaustive()
    }
}

impl TextEngine for CosmicTextEngine {
    fn font_generation(&self) -> u64 {
        self.font_gen()
    }
    fn shape_line(&mut self, text: &str, style: &TextStyle) -> Result<ShapedLine, TextError> {
        // The trait hands out an owned line, so the shared line of the
        // cache is copied into it.
        let line = self.shape_line_shared(text, style)?;
        Ok((*line).clone())
    }
}

impl WrapEngine for CosmicTextEngine {
    fn shape_wrapped_line(
        &mut self,
        text: &str,
        style: &TextStyle,
        width: f32,
    ) -> Result<WrappedLine, TextError> {
        // The trait hands out an owned line, so the shared line of the
        // cache is copied into it.
        let line = self.shape_wrapped_line_shared(text, style, width)?;
        Ok((*line).clone())
    }
}

fn effective_shape_weight(style: &TextStyle, has_preferred_fallback: bool) -> u16 {
    let raw = style.weight.value();
    // On Windows, standard UI CJK families (Microsoft YaHei UI) ship faces at
    // 290/400/700 without 500 or 600, whereas Japanese Yu Gothic ships 500 and
    // Yu Gothic UI ships 600. Asking cosmic-text for generic SansSerif/Serif/
    // Monospace at 500 or 600 causes Japanese Yu Gothic to win for JIS kanji
    // while Simplified-only Chinese glyphs fall back to a different heavier
    // font (Source Han Sans CN or Microsoft YaHei Bold), producing uneven
    // thin/bold characters inside the same Chinese sentence. When no preferred
    // bundled fallback is configured, snapping generic intermediate weights to
    // the nearest universally matched static weight keeps every character on
    // one uniform face while optical stem darkening preserves medium density.
    #[cfg(target_os = "windows")]
    if !has_preferred_fallback && !matches!(style.family, FontFamily::Named(_)) {
        return match raw {
            401..=575 => 400,
            576..=699 => 700,
            _ => raw,
        };
    }
    let _ = has_preferred_fallback;
    raw
}

fn medium_stem_darken_lut() -> &'static [u8; 256] {
    static LUT: std::sync::OnceLock<[u8; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0u8; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let a = (i as f32) / 255.0;
            // Subtle FreeType/DirectWrite-style optical stem darkening (~18%
            // fuller anti-aliased edge coverage) applied uniformly to static
            // 400 faces rendered at medium (450..=575) weight.
            *slot = (a.powf(0.76) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        table
    })
}

fn text_attrs<'a>(
    style: &'a TextStyle,
    has_preferred_fallback: bool,
    monospace_family: Option<&'a str>,
) -> Attrs<'a> {
    // When preferred fallback families are configured alongside an explicit
    // monospace family, shape Monospace through `Family::Name` instead of
    // `Family::Monospace`. Otherwise cosmic-text scans every system monospaced
    // face (e.g. Windows MS Gothic / NSimSun) for missing CJK codepoints before
    // consulting our preferred fallback chain.
    let resolved_family = if has_preferred_fallback
        && matches!(style.family, FontFamily::Monospace)
        && let Some(name) = monospace_family
    {
        Family::Name(name)
    } else {
        family(&style.family)
    };
    Attrs::new()
        .family(resolved_family)
        .weight(Weight(effective_shape_weight(
            style,
            has_preferred_fallback,
        )))
        .style(if style.italic {
            CosmicStyle::Italic
        } else {
            CosmicStyle::Normal
        })
        .metrics(Metrics::new(style.font_size, style.line_height))
        .letter_spacing(style.letter_spacing / style.font_size)
}

/// Checks in `O(N)` whether `cosmic-text`'s wrapped rows split any Unicode
/// extended grapheme cluster (including space + combining mark, ZWJ emoji,
/// Hebrew/Latin combining marks, and Indic ZWJ clusters) or produced an empty
/// multi-row entry.
///
/// Untouched lines return `false` so `cosmic-text`'s exact word wrapping,
/// RTL advance widths, and hanging diacritic offsets remain verbatim.
fn needs_grapheme_repair(shaped_text: &str, layouts: &[LayoutLine]) -> bool {
    if layouts.len() <= 1 || shaped_text.is_empty() {
        return false;
    }
    let len = shaped_text.len();
    let mut is_boundary = vec![false; len + 1];
    is_boundary[0] = true;
    is_boundary[len] = true;
    for (g_start, _) in shaped_text.grapheme_indices(true) {
        is_boundary[g_start] = true;
    }
    let mut prev_max_end = 0usize;
    for layout in layouts {
        if layout.glyphs.is_empty() {
            return true;
        }
        let mut row_min_start = usize::MAX;
        let mut row_max_end = 0usize;
        for glyph in &layout.glyphs {
            if glyph.start >= glyph.end || glyph.end > len {
                return true;
            }
            if !is_boundary[glyph.start] || !is_boundary[glyph.end] {
                return true;
            }
            row_min_start = row_min_start.min(glyph.start);
            row_max_end = row_max_end.max(glyph.end);
        }
        if row_min_start < prev_max_end {
            return true;
        }
        prev_max_end = prev_max_end.max(row_max_end);
    }
    false
}

/// Re-wraps `shaped_text` on atomic Unicode extended grapheme cluster
/// boundaries in `O(N)` time, shaping each repaired row intact with HarfBuzz
/// (`Wrap::None`) so combining marks, bidi ordering, `max_ascent`/`max_descent`,
/// and advance widths remain exact.
fn repair_wrapped_graphemes(
    font_system: &mut FontSystem,
    shaped_text: &str,
    attrs_list: &AttrsList,
    style: &TextStyle,
    max_width: f32,
    full_shape: &ShapeLine,
) -> Vec<(std::ops::Range<usize>, LayoutLine)> {
    let len = shaped_text.len();
    let mut clusters: Vec<std::ops::Range<usize>> = Vec::new();
    let mut byte_to_cluster = vec![0usize; len];
    for (idx, (g_start, g)) in shaped_text.grapheme_indices(true).enumerate() {
        let g_end = g_start + g.len();
        clusters.push(g_start..g_end);
        for slot in &mut byte_to_cluster[g_start..g_end] {
            *slot = idx;
        }
    }
    if clusters.is_empty() {
        return Vec::new();
    }

    // Measure each atomic grapheme cluster's advance width once in O(N) from
    // the already-shaped un-wrapped paragraph.
    let mut cluster_widths = vec![0.0f32; clusters.len()];
    let full_layouts = full_shape.layout(
        style.font_size,
        None,
        Wrap::None,
        None,
        None,
        Hinting::Disabled,
    );
    if let Some(full_line) = full_layouts.first() {
        for glyph in &full_line.glyphs {
            if glyph.start < len && glyph.w.is_finite() {
                let cid = byte_to_cluster[glyph.start];
                cluster_widths[cid] += glyph.w.max(0.0);
            }
        }
    }

    // Greedily pack atomic grapheme clusters into rows and shape each repaired
    // row intact with `Wrap::None`. If contextual shaping (e.g. Arabic final
    // forms at a newly introduced break) widens a multi-grapheme row past
    // `max_width`, trim trailing clusters onto the next row so no
    // multi-grapheme row exceeds `max_width`.
    let spans = attrs_list.spans();
    let shape_slice = |font_system: &mut FontSystem, range: std::ops::Range<usize>| -> LayoutLine {
        let slice = &shaped_text[range.clone()];
        // The repair pass shapes a substring. Cosmic expects offsets local to that slice.
        let local;
        let attrs = if spans.is_empty() || range.start == 0 {
            attrs_list
        } else {
            let mut row = AttrsList::new(&attrs_list.defaults());
            let first = spans.partition_point(|(r, _)| r.end <= range.start);
            for &(r, attrs) in &spans[first..] {
                if r.start >= range.end {
                    break;
                }
                let start = r.start.saturating_sub(range.start);
                let end = r.end.min(range.end) - range.start;
                row.add_span(start..end, &attrs.as_attrs());
            }
            local = row;
            &local
        };
        let row_shape = ShapeLine::new(
            font_system,
            slice,
            attrs,
            Shaping::Advanced,
            style.tab_width,
        );
        let row_layouts = row_shape.layout(
            style.font_size,
            None,
            Wrap::None,
            None,
            None,
            Hinting::Disabled,
        );
        let mut layout = row_layouts.into_iter().next().unwrap_or(LayoutLine {
            w: 0.0,
            max_ascent: style.font_size * 0.8,
            max_descent: style.font_size * 0.2,
            line_height_opt: Some(style.line_height),
            glyphs: Vec::new(),
            decorations: Vec::new(),
        });
        for glyph in &mut layout.glyphs {
            glyph.start += range.start;
            glyph.end += range.start;
        }
        layout
    };

    let mut result = Vec::new();
    let mut row_start_idx = 0usize;
    while row_start_idx < clusters.len() {
        let mut row_end_idx = row_start_idx + 1;
        let mut row_width = cluster_widths[row_start_idx];
        while row_end_idx < clusters.len()
            && row_width + cluster_widths[row_end_idx] <= max_width + 1e-3
        {
            row_width += cluster_widths[row_end_idx];
            row_end_idx += 1;
        }

        let mut range = clusters[row_start_idx].start..clusters[row_end_idx - 1].end;
        let mut layout = shape_slice(font_system, range.clone());
        while row_end_idx - row_start_idx > 1 && layout.w > max_width + 1e-3 {
            row_end_idx -= 1;
            range = clusters[row_start_idx].start..clusters[row_end_idx - 1].end;
            layout = shape_slice(font_system, range.clone());
        }

        result.push((range, layout));
        row_start_idx = row_end_idx;
    }
    result
}

fn convert_layout(
    shape_rtl: bool,
    layout: LayoutLine,
    style: &TextStyle,
    text_len: usize,
    offset: usize,
    offset_map: Option<&[usize]>,
    strict_line_height: bool,
) -> ShapedLine {
    let local_len = text_len.saturating_sub(offset);
    let max_ascent = layout.max_ascent;
    let max_descent = layout.max_descent;
    let base_height = layout.line_height_opt.unwrap_or(style.line_height);
    let line_height = if strict_line_height {
        style.line_height
    } else {
        base_height.max(max_ascent + max_descent)
    };
    let (relative_ascent, relative_descent) = if layout.glyphs.is_empty() {
        let ascent = (style.font_size * 0.8).min(line_height);
        (ascent, line_height - ascent)
    } else {
        (max_ascent, max_descent)
    };
    let leading = line_height - (relative_ascent + relative_descent);
    let ascent = relative_ascent + leading * 0.5;
    let descent = line_height - ascent;

    // The advance width is the backend's own line width, not the extent of
    // the glyphs: an ink box can hang outside its advance (an Arabic mark with
    // an `x_offset`, or a negative overhang), and a soft-wrapped row leaves
    // trailing whitespace out of the glyph list. Reporting the ink extent made
    // `width` disagree with the advance, which desynchronised hit testing, the
    // visual-row cache, and the renderer.
    let width = if layout.w.is_finite() {
        layout.w.max(0.0)
    } else {
        0.0
    };

    // cosmic-text lays a right-to-left row out from its right edge, so glyph x
    // is measured against the wrap width and a partially filled row starts at a
    // positive x. Rebase the row so its origin is x = 0: the pen position of
    // the row's rightmost glyph minus the advance width is the left edge of the
    // row. Pen positions, not inked extents, keep the glyphs consistent with
    // `width`; `x_offset` is applied afterwards as a paint-only shift.
    let origin = if shape_rtl {
        layout
            .glyphs
            .iter()
            .map(|glyph| glyph.x + glyph.w)
            .filter(|edge| edge.is_finite())
            .reduce(f32::max)
            .map_or(0.0, |right| right - width)
    } else {
        0.0
    };

    let map_offset = |raw: usize| {
        offset_map.map_or(raw, |map| {
            let clamped = raw.min(map.len().saturating_sub(1));
            map[clamped]
        })
    };
    let glyphs: Vec<ShapedGlyph> = layout
        .glyphs
        .into_iter()
        .map(|glyph| ShapedGlyph {
            font: FontId(glyph.font_id),
            glyph_id: glyph.glyph_id,
            font_size: glyph.font_size,
            start: map_offset(glyph.start)
                .saturating_sub(offset)
                .min(local_len),
            end: map_offset(glyph.end).saturating_sub(offset).min(local_len),
            x: glyph.x - origin + glyph.x_offset * glyph.font_size,
            y: glyph.y - glyph.y_offset * glyph.font_size,
            width: glyph.w,
            rtl: glyph.level.is_rtl(),
            level: glyph.level.number(),
            fake_italic: glyph.cache_key_flags.contains(CacheKeyFlags::FAKE_ITALIC),
        })
        .collect();

    ShapedLine {
        style: style.clone(),
        width,
        ascent,
        descent,
        line_height,
        rtl: shape_rtl,
        glyphs,
    }
}

impl GlyphRasterizer for CosmicTextEngine {
    fn rasterize(
        &mut self,
        glyph: &ShapedGlyph,
        weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        self.rasterize_subpixel(glyph, weight, 0.0)
    }

    fn rasterize_subpixel(
        &mut self,
        glyph: &ShapedGlyph,
        weight: FontWeight,
        subpixel_x: f32,
    ) -> Result<GlyphImage, TextError> {
        if !glyph.font_size.is_finite() {
            return Err(TextError::InvalidStyle("glyph font_size is not finite"));
        }
        if glyph.font_size <= 0.0 {
            return Err(TextError::InvalidStyle("glyph font_size must be positive"));
        }
        // The bitmap allocation of swash happens before it can notice an
        // overflow, so a glyph that did not come through style validation is
        // rejected here as well.
        if glyph.font_size > MAX_TEXT_SIZE {
            return Err(TextError::InvalidStyle(
                "glyph font_size is above the maximum",
            ));
        }
        if !subpixel_x.is_finite() || !(0.0..1.0).contains(&subpixel_x) {
            return Err(TextError::InvalidStyle("subpixel offset must be in [0, 1)"));
        }

        let font = self
            .font_system
            .get_font(glyph.font.0, fontdb::Weight(weight.value()))
            .ok_or(TextError::FontNotFound)?;
        let swash_font = font.as_swash();
        let variation_settings = [
            ("wght", f32::from(weight.value())),
            ("opsz", glyph.font_size),
        ];
        let normalized_coords: Vec<swash::NormalizedCoord> = swash_font
            .variations()
            .normalized_coords(variation_settings.iter().copied())
            .collect();
        let mut scaler = self
            .scale_context
            .builder(swash_font)
            .size(glyph.font_size)
            .hint(false)
            .normalized_coords(&normalized_coords)
            .build();
        let mut render = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ]);
        if weight.value() >= 600
            && normalized_coords.is_empty()
            && self
                .font_system
                .db()
                .face(glyph.font.0)
                .is_some_and(|f| f.weight.0 < 600)
        {
            render.embolden(glyph.font_size * 0.035);
        }
        render.format(Format::Alpha);
        render.offset(swash::zeno::Vector::new(subpixel_x, 0.0));
        if glyph.fake_italic {
            render.transform(Some(swash::zeno::Transform::skew(
                swash::zeno::Angle::from_degrees(14.0),
                swash::zeno::Angle::ZERO,
            )));
        }

        let Some(image) = render.render(&mut scaler, glyph.glyph_id) else {
            return GlyphImage::new(0, 0, 0, 0, GlyphContent::Mask, Vec::new());
        };
        let width = image.placement.width;
        let height = image.placement.height;
        let left = image.placement.left;
        let top = image.placement.top;
        let content = match image.content {
            Content::Mask => GlyphContent::Mask,
            Content::Color => GlyphContent::Color,
            Content::SubpixelMask => {
                return Err(TextError::InvalidGlyphImage(
                    "subpixel masks are not supported",
                ));
            }
        };
        let mut data = image.data;
        if content == GlyphContent::Mask
            && normalized_coords.is_empty()
            && (450..=575).contains(&weight.value())
        {
            let lut = medium_stem_darken_lut();
            for px in &mut data {
                *px = lut[*px as usize];
            }
        }
        GlyphImage::new(width, height, left, top, content, data)
    }

    /// Shape a paragraph using byte ranges relative to the entire scene run.
    /// Custom engines can override this to select per-span font faces.
    fn shape_scene_styled_line(
        &mut self,
        text: &str,
        style: &TextStyle,
        spans: &[meneau_core::TextStyleSpan],
        offset: usize,
    ) -> Result<Option<Arc<ShapedLine>>, TextError> {
        self.shape_styled_line_shared(text, style, spans, offset)
            .map(Some)
    }

    /// Shape a paragraph using byte ranges relative to the entire scene run.
    /// Custom engines can override this to select per-span font faces.
    fn shape_scene_styled_wrapped(
        &mut self,
        text: &str,
        style: &TextStyle,
        width: f32,
        spans: &[meneau_core::TextStyleSpan],
        offset: usize,
    ) -> Result<Option<Arc<WrappedLine>>, TextError> {
        self.shape_styled_wrapped_line_shared(text, style, width, spans, offset)
            .map(Some)
    }

    fn shape_scene_line(
        &mut self,
        text: &str,
        style: &TextStyle,
    ) -> Result<Option<Arc<ShapedLine>>, TextError> {
        self.shape_line_shared(text, style).map(Some)
    }

    fn shape_scene_wrapped(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: f32,
    ) -> Result<Option<Arc<WrappedLine>>, TextError> {
        self.shape_wrapped_line_shared(text, style, max_width)
            .map(Some)
    }
}

fn family(family: &FontFamily) -> Family<'_> {
    match family {
        FontFamily::Serif => Family::Serif,
        FontFamily::SansSerif => Family::SansSerif,
        FontFamily::Cursive => Family::Cursive,
        FontFamily::Fantasy => Family::Fantasy,
        FontFamily::Monospace => Family::Monospace,
        FontFamily::Named(name) => Family::Name(name.as_str()),
        // A family this crate does not know about falls back to serif, the
        // same fallback the cache key uses.
        _ => Family::Serif,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stores `value` under `key` in a cache that keeps `capacity`
    /// entries.
    fn insert_entry(cache: &mut LruCache<String, i32>, key: &str, value: i32) {
        cache.insert(
            key.len() as u64,
            key.to_owned(),
            value,
            key.len().max(1),
            |stored: &String| stored == key,
        );
    }

    /// Returns the value stored under `key`.
    fn get_entry(cache: &mut LruCache<String, i32>, key: &str) -> Option<i32> {
        cache
            .get(key.len() as u64, |stored: &String| stored == key)
            .copied()
    }

    #[test]
    fn the_cache_drops_one_entry_instead_of_every_entry() {
        let mut cache = LruCache::new(3, 1024);
        insert_entry(&mut cache, "a", 1);
        insert_entry(&mut cache, "b", 2);
        insert_entry(&mut cache, "c", 3);
        // Using an entry makes it the most recently used one.
        assert_eq!(get_entry(&mut cache, "a"), Some(1));
        insert_entry(&mut cache, "d", 4);

        assert_eq!(cache.len(), 3);
        assert_eq!(get_entry(&mut cache, "b"), None);
        assert_eq!(get_entry(&mut cache, "a"), Some(1));
        assert_eq!(get_entry(&mut cache, "c"), Some(3));
        assert_eq!(get_entry(&mut cache, "d"), Some(4));
    }

    #[test]
    fn replacing_a_stored_key_does_not_evict() {
        let mut cache = LruCache::new(2, 1024);
        insert_entry(&mut cache, "a", 1);
        insert_entry(&mut cache, "b", 2);
        insert_entry(&mut cache, "a", 3);

        assert_eq!(cache.len(), 2);
        assert_eq!(get_entry(&mut cache, "a"), Some(3));
        assert_eq!(get_entry(&mut cache, "b"), Some(2));
    }

    #[test]
    fn the_cache_keeps_a_hash_collision_apart() {
        // Two different keys share a hash, so the lookup has to compare the
        // exact content.
        let mut cache = LruCache::new(4, 1024);
        cache.insert(7, "a".to_owned(), 1, 1, |stored: &String| stored == "a");
        cache.insert(7, "b".to_owned(), 2, 1, |stored: &String| stored == "b");

        assert_eq!(cache.len(), 2);
        assert_eq!(
            cache.get(7, |stored: &String| stored == "b").copied(),
            Some(2)
        );
        assert_eq!(
            cache.get(7, |stored: &String| stored == "a").copied(),
            Some(1)
        );
        assert_eq!(cache.get(7, |stored: &String| stored == "c"), None);
    }

    #[test]
    fn styled_cache_keys_use_local_utf8_offsets_and_only_font_overrides() {
        let mut engine = CosmicTextEngine::new();
        let style = TextStyle::default();
        let line = "a🙂b cd";
        let offset = "前段\n".len();
        let mut span = TextStyleSpan {
            range: offset + 1..offset + 5,
            weight: None,
            italic: None,
            color: Some(meneau_core::Color::WHITE),
            underline: Some(true),
            strikethrough: None,
            background: None,
        };
        let base = engine.shape_line_shared(line, &style).unwrap();
        let paint = engine
            .shape_styled_line_shared(line, &style, &[span.clone()], offset)
            .unwrap();
        assert!(Arc::ptr_eq(&base, &paint));
        span.weight = Some(700);
        let bold = engine
            .shape_styled_line_shared(line, &style, &[span.clone()], offset)
            .unwrap();
        assert!(!Arc::ptr_eq(&base, &bold));
        span.color = None;
        span.range = 1..5;
        let local = engine
            .shape_styled_line_shared(line, &style, &[span.clone()], 0)
            .unwrap();
        assert!(Arc::ptr_eq(&bold, &local));
        let row = engine
            .shape_styled_wrapped_line_shared(line, &style, 42., &[span.clone()], 0)
            .unwrap();
        span.italic = Some(true);
        let italic = engine
            .shape_styled_wrapped_line_shared(line, &style, 42., &[span], 0)
            .unwrap();
        assert!(!Arc::ptr_eq(&row, &italic));
    }

    #[test]
    fn the_shape_cache_keeps_its_entries_when_it_is_full() {
        let mut engine = CosmicTextEngine::new();
        let style = TextStyle::default();
        for index in 0..SHAPE_CACHE_CAPACITY {
            let text = format!("line-{index}");
            engine.shape_line(&text, &style).expect("shape the line");
        }
        assert_eq!(engine.shape_cache_stats().lines, SHAPE_CACHE_CAPACITY);

        // One more line evicts a single entry instead of the whole cache.
        engine
            .shape_line("one-more", &style)
            .expect("shape the line");
        assert_eq!(engine.shape_cache_stats().lines, SHAPE_CACHE_CAPACITY);
    }

    #[test]
    fn replacement_and_clearing_keep_the_eviction_order_exact() {
        let mut cache = LruCache::new(3, 1024);
        insert_entry(&mut cache, "a", 1);
        insert_entry(&mut cache, "b", 2);
        insert_entry(&mut cache, "c", 3);
        // Replacing a stored key refreshes it and must not evict anything.
        insert_entry(&mut cache, "a", 10);
        assert_eq!(cache.len(), 3);

        // "b" is the least recently used entry now.
        insert_entry(&mut cache, "d", 4);
        assert_eq!(cache.len(), 3);
        assert_eq!(get_entry(&mut cache, "b"), None);
        assert_eq!(get_entry(&mut cache, "a"), Some(10));

        // Clearing drops the entries and the order index together.
        cache.clear();
        assert_eq!(cache.len(), 0);
        insert_entry(&mut cache, "e", 5);
        assert_eq!(cache.len(), 1);
        assert_eq!(get_entry(&mut cache, "e"), Some(5));
    }

    #[test]
    fn byte_budget_evicts_lru_and_skips_oversized_entries() {
        let mut cache = LruCache::new(100, 100);
        cache.insert(1, "a".to_owned(), 1, 20, |s: &String| s == "a");
        cache.insert(2, "b".to_owned(), 2, 20, |s: &String| s == "b");
        cache.insert(3, "c".to_owned(), 3, 20, |s: &String| s == "c");
        cache.insert(4, "d".to_owned(), 4, 20, |s: &String| s == "d");
        cache.insert(5, "e".to_owned(), 5, 20, |s: &String| s == "e");
        assert_eq!(cache.len(), 5);
        // Touch "a" so "b" becomes LRU, then insert 25-byte entry -> evicts "b" and "c".
        assert_eq!(cache.get(1, |s: &String| s == "a").copied(), Some(1));
        cache.insert(6, "f".to_owned(), 6, 25, |s: &String| s == "f");
        assert!(cache.bytes <= 100);
        assert_eq!(cache.get(2, |s: &String| s == "b"), None);
        assert_eq!(cache.get(1, |s: &String| s == "a").copied(), Some(1));

        // Oversized single entry (> max_bytes / 4) is skipped rather than wiping the cache.
        cache.insert(7, "huge".to_owned(), 7, 50, |s: &String| s == "huge");
        assert_eq!(cache.get(7, |s: &String| s == "huge"), None);
        assert_eq!(cache.get(1, |s: &String| s == "a").copied(), Some(1));
    }

    #[test]
    fn empty_engine_and_strict_line_height_configuration() {
        let mut engine = CosmicTextEngine::new_empty();
        let style = TextStyle::default();
        assert!(matches!(
            engine.shape_line_shared("sample", &style),
            Err(TextError::FontNotFound)
        ));
        assert!(matches!(
            engine.shape_wrapped_line_shared("sample", &style, 42.),
            Err(TextError::FontNotFound)
        ));
        assert!(!engine.strict_line_height());
        engine.set_strict_line_height(true);
        assert!(engine.strict_line_height());
        engine.set_sans_serif_family("CustomSans");
        engine.set_serif_family("CustomSerif");
        engine.set_monospace_family("CustomMono");
        engine.set_preferred_fallback_families(vec!["CustomFallback"]);
        assert!(engine.has_preferred_fallback);
        engine.set_preferred_fallback_families(Vec::new());
        assert!(!engine.has_preferred_fallback);
    }

    #[test]
    fn medium_stem_darkening_lut_preserves_endpoints_and_boosts_edges() {
        let lut = medium_stem_darken_lut();
        assert_eq!(lut[0], 0);
        assert_eq!(lut[255], 255);
        assert!(lut[128] > 128);
        for pair in lut.windows(2) {
            assert!(pair[0] <= pair[1]);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn cjk_shaping_uses_consistent_font_and_weight_across_sentence() {
        let mut engine = CosmicTextEngine::new();
        let sample = "歌词已经先检索并通读完成转译机场桥梁计费";
        for w in [400u16, 500, 600, 700] {
            let style = TextStyle {
                family: FontFamily::SansSerif,
                font_size: 15.0,
                line_height: 22.0,
                weight: FontWeight::new(w),
                ..Default::default()
            };
            let line = engine.shape_line(sample, &style).expect("shape cjk");
            let mut faces: Vec<(String, u16)> = Vec::new();
            for g in &line.glyphs {
                if let Some(face) = engine.font_system.db().face(g.font.0) {
                    let name = face
                        .families
                        .first()
                        .map(|(n, _)| n.clone())
                        .unwrap_or_default();
                    let pair = (name, face.weight.0);
                    if !faces.contains(&pair) {
                        faces.push(pair);
                    }
                }
            }
            assert_eq!(
                faces.len(),
                1,
                "CJK sentence must resolve to one uniform font face at weight {w}, got {faces:?}"
            );
        }
    }
}
