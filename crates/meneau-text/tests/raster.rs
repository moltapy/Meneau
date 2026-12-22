use std::sync::LazyLock;

use meneau_config::MAX_TEXT_SIZE;
use meneau_text::{
    CosmicTextEngine, GlyphContent, GlyphImage, GlyphRasterizer, TextEngine, TextError, TextStyle,
};
use parking_lot::Mutex;

static ENGINE: LazyLock<Mutex<CosmicTextEngine>> =
    LazyLock::new(|| Mutex::new(CosmicTextEngine::new()));

#[test]
fn rasterizes_a_mask_glyph() {
    let mut engine = ENGINE.lock();
    let line = engine.shape_line("Meneau", &TextStyle::default()).unwrap();
    let glyph = line
        .glyphs
        .iter()
        .find(|glyph| glyph.glyph_id != 0)
        .expect("Meneau should contain a visible glyph");

    let image = engine.rasterize(glyph, line.style.weight).unwrap();

    assert_eq!(image.content(), GlyphContent::Mask);
    assert!(image.width() > 0);
    assert!(image.height() > 0);
    assert_eq!(
        image.data().len(),
        image.width() as usize * image.height() as usize
    );
    assert!(image.data().iter().any(|alpha| *alpha > 0));
}

#[test]
fn rasterizes_whitespace_as_an_empty_image() {
    let mut engine = ENGINE.lock();
    let line = engine.shape_line(" ", &TextStyle::default()).unwrap();
    let glyph = line.glyphs.first().expect("space should be shaped");

    let image = engine.rasterize(glyph, line.style.weight).unwrap();

    assert!(image.is_empty());
    assert!(image.data().is_empty());
}

#[test]
fn larger_font_size_produces_a_larger_bitmap() {
    let mut engine = ENGINE.lock();
    let small_style = TextStyle::default();
    let large_style = TextStyle {
        font_size: small_style.font_size * 2.0,
        line_height: small_style.line_height * 2.0,
        ..small_style.clone()
    };
    let small = engine.shape_line("M", &small_style).unwrap();
    let large = engine.shape_line("M", &large_style).unwrap();
    let small_glyph = small.glyphs.first().unwrap();
    let large_glyph = large.glyphs.first().unwrap();

    let small_image = engine.rasterize(small_glyph, small.style.weight).unwrap();
    let large_image = engine.rasterize(large_glyph, large.style.weight).unwrap();

    assert!(large_image.height() > small_image.height());
    assert!(large_image.width() >= small_image.width());
}

#[test]
fn subpixel_offsets_change_rasterized_coverage() {
    let mut engine = ENGINE.lock();
    let line = engine.shape_line("M", &TextStyle::default()).unwrap();
    let glyph = line
        .glyphs
        .iter()
        .find(|glyph| glyph.glyph_id != 0)
        .expect("M should contain a visible glyph");

    let aligned = engine
        .rasterize_subpixel(glyph, line.style.weight, 0.0)
        .unwrap();
    let shifted = engine
        .rasterize_subpixel(glyph, line.style.weight, 0.5)
        .unwrap();

    assert_eq!(aligned.content(), GlyphContent::Mask);
    assert_eq!(shifted.content(), GlyphContent::Mask);
    assert!(aligned.data().iter().any(|alpha| *alpha > 0));
    assert!(shifted.data().iter().any(|alpha| *alpha > 0));
    assert_ne!(
        aligned.data(),
        shifted.data(),
        "the subpixel offset must reach swash"
    );
}

#[test]
fn rejects_a_glyph_size_above_the_maximum() {
    let mut engine = ENGINE.lock();
    let line = engine.shape_line("M", &TextStyle::default()).unwrap();
    let mut glyph = *line.glyphs.first().expect("M should be shaped");
    glyph.font_size = MAX_TEXT_SIZE + 1.0;

    let error = engine
        .rasterize(&glyph, line.style.weight)
        .expect_err("oversized glyph");
    assert_eq!(
        error,
        TextError::InvalidStyle("glyph font_size is above the maximum")
    );
}

#[test]
fn rejects_invalid_glyph_data_length() {
    let error = GlyphImage::new(2, 2, 0, 0, GlyphContent::Mask, vec![0; 3]).unwrap_err();

    assert!(matches!(error, TextError::InvalidGlyphImage(_)));
}
