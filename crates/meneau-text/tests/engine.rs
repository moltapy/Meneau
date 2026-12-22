//! The engine keeps its shaped lines and its scaling context.
//!
//! The shape cache hands out the line it already holds, and the rasterizer
//! reuses one scaling context, so a steady-state frame neither copies the
//! text of a line nor parses the fonts of a glyph again.

use std::sync::Arc;

use meneau_text::{CosmicTextEngine, GlyphImage, GlyphRasterizer, TextEngine, TextStyle};

/// The engine is shared between the threads of an application.
#[test]
fn the_engine_stays_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<CosmicTextEngine>();
}

/// The cache hands out the line it already holds.
#[test]
fn the_shape_cache_hands_out_the_line_it_holds() {
    let mut engine = CosmicTextEngine::new();
    let style = TextStyle::default();

    let first = engine.shape_line_shared("Meneau", &style).unwrap();
    let second = engine.shape_line_shared("Meneau", &style).unwrap();
    // The second lookup found the line of the first one instead of
    // shaping and copying it again.
    assert!(Arc::ptr_eq(&first, &second), "the cache copied the line");

    let other = engine.shape_line_shared("Meneauau", &style).unwrap();
    assert!(!Arc::ptr_eq(&first, &other), "two lines share one line");

    // The owned line of the trait holds the same content.
    let owned = engine.shape_line("Meneau", &style).unwrap();
    assert_eq!(*first, owned);
}

/// The cache counts a hit and a miss the same way as before.
#[test]
fn the_shape_cache_counts_hits_and_misses() {
    let mut engine = CosmicTextEngine::new();
    let style = TextStyle::default();

    engine.shape_line("Meneau", &style).unwrap();
    let after_miss = engine.shape_cache_stats();
    assert_eq!(after_miss.misses, 1);
    assert_eq!(after_miss.hits, 0);
    assert_eq!(after_miss.lines, 1);

    engine.shape_line("Meneau", &style).unwrap();
    let after_hit = engine.shape_cache_stats();
    assert_eq!(after_hit.misses, 1);
    assert_eq!(after_hit.hits, 1);
    assert_eq!(after_hit.lines, 1);
}

/// A reused scaling context rasterizes the same glyphs.
#[test]
fn a_reused_scaling_context_rasterizes_the_same_glyphs() {
    let mut engine = CosmicTextEngine::new();
    let style = TextStyle::default();
    let line = engine.shape_line("Meneau", &style).unwrap();
    let weight = line.style.weight;

    let rasterize = |engine: &mut CosmicTextEngine| -> Vec<GlyphImage> {
        line.glyphs
            .iter()
            .map(|glyph| engine.rasterize(glyph, weight).unwrap())
            .collect()
    };

    let first = rasterize(&mut engine);
    // The second pass runs through the context the first pass filled.
    let second = rasterize(&mut engine);
    assert_eq!(first, second, "the reused context changed the glyphs");

    // A fresh engine parses the fonts again and reaches the same result.
    let mut fresh = CosmicTextEngine::new();
    let other = fresh.shape_line("Meneau", &style).unwrap();
    let third: Vec<GlyphImage> = other
        .glyphs
        .iter()
        .map(|glyph| fresh.rasterize(glyph, other.style.weight).unwrap())
        .collect();
    assert_eq!(first, third, "the fresh engine rasterized other glyphs");
}
