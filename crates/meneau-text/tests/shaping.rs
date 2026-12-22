use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, MutexGuard};

use meneau_config::TextConfig;
use meneau_text::{Affinity, CosmicTextEngine, TextEngine, TextStyle, WrapEngine};
use unicode_segmentation::UnicodeSegmentation;

static ENGINE: LazyLock<Mutex<CosmicTextEngine>> =
    LazyLock::new(|| Mutex::new(CosmicTextEngine::new()));

fn engine() -> MutexGuard<'static, CosmicTextEngine> {
    ENGINE.lock().expect("text engine lock")
}

fn style() -> TextStyle {
    TextStyle::from_config(&TextConfig::default())
}

fn boundaries(text: &str) -> HashSet<usize> {
    let mut result = HashSet::new();
    for (start, grapheme) in text.grapheme_indices(true) {
        result.insert(start);
        result.insert(start + grapheme.len());
    }
    result
}

#[test]
fn paragraph_separators_never_panic_the_shaper() {
    // cosmic-text asserts that every bidi paragraph of one shaped line has
    // the same base level; a stray paragraph separator (NEL, PS, FS) next
    // to right-to-left text used to abort the process. The engine now
    // substitutes spaces for those separators before shaping.
    let mut engine = engine();
    let cases = [
        "abc\u{2029}\u{5D0}\u{5D1}\u{5D2}",
        "\u{5D0}\u{5D1}\u{5D2}\u{2029}abc",
        "abc\u{85}\u{5D0}\u{5D1}",
        "abc\u{1C}\u{5D0}\u{5D1}",
        "abc\u{1D}\u{5D0}\u{1E}",
    ];
    for text in cases {
        let line = engine.shape_line(text, &style()).expect("shaped line");
        assert!(line.width.is_finite() && line.width > 0.0, "{text:?}");
    }
    let wrapped = engine
        .shape_wrapped_line("abc\u{2029}\u{5D0}\u{5D1}", &style(), 200.0)
        .expect("wrapped line");
    assert!(wrapped.width > 0.0);

    // Padding keeps byte offsets one-to-one with the caller's text.
    let padded = "ab\u{2029}cd";
    let line = engine.shape_line(padded, &style()).expect("shaped line");
    assert_eq!(
        line.glyphs.last().map(|glyph| glyph.end),
        Some(padded.len()),
        "glyph offsets survive the substitution"
    );
}

#[test]
fn shapes_ascii_with_real_clusters() {
    let mut engine = engine();
    let line = engine.shape_line("Meneau", &style()).expect("shaped line");

    assert!(!line.is_empty());
    assert!(line.width.is_finite() && line.width > 0.0);
    assert!(line.line_height >= line.style.line_height);
    assert!(line.ascent > 0.0);
    assert!(line.descent > 0.0);
    assert_eq!(line.glyphs.first().map(|glyph| glyph.start), Some(0));
    assert_eq!(line.glyphs.last().map(|glyph| glyph.end), Some(6));
    assert!(
        line.glyphs
            .iter()
            .all(|glyph| glyph.start < glyph.end && glyph.end <= 6)
    );
    assert_eq!(line.hit_test("Meneau", 0.0).byte, 0);
    assert_eq!(line.hit_test("Meneau", line.width).byte, 6);
}

#[test]
fn empty_line_has_a_line_box_but_no_glyphs() {
    let mut engine = engine();
    let line = engine.shape_line("", &style()).expect("empty line");

    assert!(line.is_empty());
    assert_eq!(line.width, 0.0);
    assert!(line.line_height >= line.style.line_height);
    assert!(line.ascent > 0.0);
    assert!((line.ascent + line.descent - line.line_height).abs() < 0.01);
    assert_eq!(line.hit_test("", 12.0).byte, 0);
    assert!(line.cursor_rect("", 0, Affinity::Before, 2.0).is_some());
}

#[test]
fn line_endings_are_rejected() {
    let mut engine = engine();
    assert_eq!(
        engine.shape_line("a\nb", &style()),
        Err(meneau_text::TextError::MultilineInput)
    );
    assert_eq!(
        engine.shape_line("a\rb", &style()),
        Err(meneau_text::TextError::MultilineInput)
    );
}

#[test]
fn invalid_styles_are_rejected_before_shaping() {
    let mut engine = engine();
    let mut style = style();
    style.font_size = 0.0;
    assert_eq!(
        engine.shape_line("text", &style),
        Err(meneau_text::TextError::InvalidStyle(
            "font_size must be positive"
        ))
    );
}

#[test]
fn cjk_and_emoji_produce_layout_and_stable_hits() {
    let mut engine = engine();
    let text = "窗棂🙂";
    let line = engine
        .shape_line(text, &style())
        .expect("shaped CJK and emoji");
    let valid = boundaries(text);

    assert!(!line.is_empty());
    assert!(line.width > 0.0);
    let mut previous = 0;
    for step in 0..=200 {
        let hit = line.hit_test(text, step as f32 * line.width / 200.0);
        assert!(hit.byte >= previous, "{hit:?} went backwards");
        assert!(valid.contains(&hit.byte), "{hit:?} is not a boundary");
        previous = hit.byte;
    }
    assert_eq!(line.hit_test(text, line.width).byte, text.len());
}

#[test]
fn hit_testing_respects_combining_and_zwj_graphemes() {
    let mut engine = engine();
    let text = "a\u{0301}👩\u{200d}💻b";
    let line = engine.shape_line(text, &style()).expect("shaped graphemes");
    let valid = boundaries(text);

    for step in 0..=300 {
        let hit = line.hit_test(text, step as f32 * line.width / 300.0);
        assert!(
            valid.contains(&hit.byte),
            "hit {:?} is not a grapheme boundary in {valid:?}",
            hit
        );
    }
}

#[test]
fn cursor_positions_round_trip_for_ltr_text() {
    let mut engine = engine();
    let text = "Meneau";
    let line = engine.shape_line(text, &style()).expect("shaped line");

    for (offset, _) in text.grapheme_indices(true) {
        let x = line.x_at_byte(text, offset, Affinity::Before);
        let hit = line.hit_test(text, x);
        assert_eq!(
            hit.byte, offset,
            "offset {offset} produced {hit:?} at x {x}"
        );
    }
    let end = text.len();
    let x = line.x_at_byte(text, end, Affinity::After);
    assert_eq!(line.hit_test(text, x).byte, end);
}

#[test]
fn right_to_left_text_uses_visual_edges() {
    let mut engine = engine();
    let text = "\u{05d0}";
    let line = engine.shape_line(text, &style()).expect("shaped Hebrew");
    assert!(line.rtl);
    assert_eq!(line.x_at_byte(text, 0, Affinity::Before), line.width);
    assert_eq!(line.x_at_byte(text, text.len(), Affinity::After), 0.0);
    assert_eq!(line.hit_test(text, 0.0).byte, text.len());
    assert_eq!(line.hit_test(text, line.width).byte, 0);
}

#[test]
fn multi_character_right_to_left_lines_span_the_advance_width() {
    let mut engine = engine();
    let text = "مرحبا بالعالم";
    let line = engine
        .shape_line(text, &style())
        .expect("shaped multi-character Arabic");
    assert!(line.rtl);
    let advance: f32 = line.glyphs.iter().map(|glyph| glyph.width).sum();
    assert!(
        (line.width - advance).abs() < 0.001,
        "width {} is not the advance {}",
        line.width,
        advance
    );
    // The advance boxes of the row run from zero to the reported width. The
    // inked extent may exceed that by the backend's horizontal offsets, so it
    // is only bounded by one em here.
    let left = line
        .glyphs
        .iter()
        .map(|glyph| glyph.x)
        .fold(f32::INFINITY, f32::min);
    let right = line
        .glyphs
        .iter()
        .map(|glyph| glyph.x + glyph.width)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        left.abs() < line.style.font_size,
        "glyphs start at x={left}"
    );
    assert!(
        (line.width - right).abs() < line.style.font_size,
        "glyphs end at x={right}, width {}",
        line.width
    );
    assert_eq!(line.hit_test(text, line.width).byte, 0);
    assert_eq!(line.hit_test(text, 0.0).byte, text.len());
    assert!((line.x_at_byte(text, 0, Affinity::Before) - line.width).abs() < 0.001);
    assert!(line.x_at_byte(text, text.len(), Affinity::After).abs() < 0.001);
}

#[test]
fn right_to_left_marks_keep_the_advance_width() {
    // The harakat of an Arabic line carry a horizontal offset, so their ink
    // boxes hang outside the advance boxes. Deriving the line width from the
    // inked extent reported 0.5px too much (and, after the old rebase, painted
    // the row 1.3px to the right); the width must stay the advance width.
    let mut engine = engine();
    let text = "مَرْحَبًا بِالْعَالَمِ";
    let line = engine
        .shape_line(text, &style())
        .expect("shaped Arabic with marks");
    assert!(line.rtl);
    let advance: f32 = line.glyphs.iter().map(|glyph| glyph.width).sum();
    assert!(
        (line.width - advance).abs() < 0.001,
        "width {} is not the advance {}",
        line.width,
        advance
    );
    assert_eq!(line.hit_test(text, line.width).byte, 0);
    assert_eq!(line.hit_test(text, 0.0).byte, text.len());
    // The caret at the logical start sits at the right end of the row, within
    // the horizontal offset of the mark that carries it.
    let start = line.x_at_byte(text, 0, Affinity::Before);
    assert!(
        start <= line.width + 0.001 && start > line.width - line.style.font_size,
        "logical start at {start}, width {}",
        line.width
    );
}

#[test]
fn tabs_use_the_configured_tab_width() {
    let mut engine = engine();
    let text = "\tX";
    let mut narrow_style = style();
    narrow_style.tab_width = 2;
    let narrow = engine.shape_line(text, &narrow_style).expect("narrow tab");
    let mut wide_style = style();
    wide_style.tab_width = 8;
    let wide = engine.shape_line(text, &wide_style).expect("wide tab");
    assert!(wide.width > narrow.width);
    assert_eq!(narrow.hit_test(text, narrow.width).byte, text.len());
    assert!(narrow.glyphs.iter().all(|glyph| glyph.end <= text.len()));
}

#[test]
fn measure_uses_the_same_shaping_path() {
    let mut engine = engine();
    let text = "measure";
    let shaped = engine.shape_line(text, &style()).expect("shaped");
    let measured = engine.measure(text, &style()).expect("measured");
    assert_eq!(measured.width, shaped.width);
    assert_eq!(measured.height, shaped.line_height);
}

#[test]
fn ascii_cluster_snapshot_is_stable() {
    let text = "Meneau 123";
    let mut engine = engine();
    let line = engine.shape_line(text, &style()).expect("shaped line");

    let mut output = format!("rtl={}\n", line.rtl);
    let mut previous = None;
    for glyph in &line.glyphs {
        let range = (glyph.start, glyph.end);
        if previous == Some(range) {
            continue;
        }
        previous = Some(range);
        output.push_str(&format!(
            "{}..{} {:?} level={} rtl={}\n",
            glyph.start,
            glyph.end,
            &text[glyph.start..glyph.end],
            glyph.level,
            glyph.rtl,
        ));
    }
    insta::assert_snapshot!("ascii_clusters", output);
}

#[test]
fn repeated_shapes_are_served_from_the_cache() {
    let mut engine = engine();
    let style = style();
    let text = "cache probe 缓存探针";

    let before = engine.shape_cache_stats();
    let first = engine.shape_line(text, &style).expect("first shape");
    let after_first = engine.shape_cache_stats();
    assert_eq!(
        after_first.misses,
        before.misses + 1,
        "the first call has to run the shaper"
    );

    let second = engine.shape_line(text, &style).expect("second shape");
    let after_second = engine.shape_cache_stats();
    assert_eq!(after_second.hits, before.hits + 1);
    assert_eq!(after_second.misses, after_first.misses);
    assert_eq!(first, second, "a cached shape must equal a fresh one");

    let mut bold = style.clone();
    bold.weight = meneau_text::FontWeight::BOLD;
    let _ = engine.shape_line(text, &bold).expect("bold shape");
    let after_bold = engine.shape_cache_stats();
    assert_eq!(
        after_bold.misses,
        after_first.misses + 1,
        "a different style is a different shape"
    );

    let _ = engine
        .shape_wrapped_line(text, &style, 60.0)
        .expect("wrapped shape");
    let after_wrap = engine.shape_cache_stats();
    assert_eq!(after_wrap.misses, after_bold.misses + 1);
    let _ = engine
        .shape_wrapped_line(text, &style, 60.0)
        .expect("wrapped shape again");
    assert_eq!(engine.shape_cache_stats().hits, after_wrap.hits + 1);
}
