use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, MutexGuard};

use meneau_config::TextConfig;
use meneau_text::{Affinity, CosmicTextEngine, TextError, TextStyle, WrapEngine, WrappedLine};
use unicode_segmentation::UnicodeSegmentation;

static ENGINE: LazyLock<Mutex<CosmicTextEngine>> =
    LazyLock::new(|| Mutex::new(CosmicTextEngine::new()));

fn engine() -> MutexGuard<'static, CosmicTextEngine> {
    ENGINE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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

fn assert_contiguous(text: &str, wrapped: &WrappedLine) {
    let valid = boundaries(text);
    assert!(!wrapped.rows.is_empty());
    assert_eq!(wrapped.rows.first().map(|row| row.range.start), Some(0));
    assert_eq!(
        wrapped.rows.last().map(|row| row.range.end),
        Some(text.len())
    );
    for (index, row) in wrapped.rows.iter().enumerate() {
        assert!(row.range.start < row.range.end, "row {index} is empty");
        assert!(row.range.end <= text.len());
        assert!(valid.contains(&row.range.start), "row {index} start");
        assert!(valid.contains(&row.range.end), "row {index} end");
        if let Some(next) = wrapped.rows.get(index + 1) {
            assert_eq!(row.range.end, next.range.start, "row {index} gap");
        }
        let local = wrapped.row_text(text, index).expect("row text");
        for glyph in &row.line.glyphs {
            assert!(glyph.start < glyph.end);
            assert!(glyph.end <= local.len());
            assert!(local.is_char_boundary(glyph.start));
            assert!(local.is_char_boundary(glyph.end));
        }
    }
}

#[test]
fn ascii_words_wrap_to_width_and_cover_the_line_once() {
    let text = "the quick brown fox jumps over the lazy dog";
    let wrapped = engine()
        .shape_wrapped_line(text, &style(), 80.0)
        .expect("wrapped line");

    assert!(wrapped.rows.len() > 1);
    assert_contiguous(text, &wrapped);
    assert_eq!(wrapped.rows[0].top, 0.0);
    assert!(wrapped.width <= 80.0 + 0.01);
    assert!(wrapped.rows.iter().all(|row| row.line.width <= 80.0 + 0.01));
    let mut height = 0.0;
    for pair in wrapped.rows.windows(2) {
        assert!((pair[0].bottom() - pair[1].top).abs() < 0.001);
    }
    for row in &wrapped.rows {
        height += row.line.line_height;
        assert!((row.bottom() - (row.top + row.line.line_height)).abs() < 0.001);
    }
    assert!((wrapped.height - height).abs() < 0.001);
    assert_eq!(wrapped.rows[0].line.style, style());
}

#[test]
fn narrow_width_falls_back_to_glyphs_without_splitting_graphemes() {
    let text = "extraordinarily long words and punctuation!";
    let wrapped = engine()
        .shape_wrapped_line(text, &style(), 30.0)
        .expect("narrow wrapped line");

    assert!(wrapped.rows.len() > 2);
    assert_contiguous(text, &wrapped);
    for (index, row) in wrapped.rows.iter().enumerate() {
        let local = wrapped.row_text(text, index).expect("row text");
        let visible_right = row
            .line
            .glyphs
            .iter()
            .filter(|glyph| {
                !local[glyph.start..glyph.end]
                    .chars()
                    .all(char::is_whitespace)
            })
            .map(|glyph| glyph.x + glyph.width)
            .fold(0.0, f32::max);
        assert!(
            visible_right <= 30.0 + 0.01,
            "row {index} visible width {visible_right}"
        );
    }
}

#[test]
fn cjk_emoji_and_combining_sequences_stay_on_grapheme_boundaries() {
    let text = "e\u{301}窗棂🙂👩‍👩‍👧‍👦fin";
    let wrapped = engine()
        .shape_wrapped_line(text, &style(), 30.0)
        .expect("wrapped graphemes");

    assert!(wrapped.rows.len() > 1);
    assert_contiguous(text, &wrapped);
    let valid = boundaries(text);
    for row in &wrapped.rows {
        assert!(valid.contains(&row.range.start));
        assert!(valid.contains(&row.range.end));
        assert!(row.line.width.is_finite());
    }
}

#[test]
fn hit_test_and_cursor_rect_use_absolute_bytes_and_block_coordinates() {
    let text = "alpha beta gamma delta";
    let wrapped = engine()
        .shape_wrapped_line(text, &style(), 70.0)
        .expect("wrapped line");
    assert!(wrapped.rows.len() > 1);

    for (index, row) in wrapped.rows.iter().enumerate() {
        let hit = wrapped.hit_test(text, 0.0, row.top + 1.0).expect("row hit");
        assert_eq!(hit.row, index);
        assert_eq!(hit.hit.byte, row.range.start);
        let caret = wrapped
            .cursor_rect(text, row.range.start, Affinity::Before, 2.0)
            .expect("caret");
        assert!(caret.y >= row.top && caret.y < row.bottom());
    }

    let last = wrapped.rows.last().expect("last row");
    assert_eq!(
        wrapped.row_at_byte(text.len()),
        Some(wrapped.rows.len() - 1)
    );
    let end_caret = wrapped
        .cursor_rect(text, text.len(), Affinity::After, 2.0)
        .expect("end caret");
    assert!(end_caret.y >= last.top && end_caret.y < last.bottom());

    assert!(wrapped.hit_test(text, 0.0, wrapped.height).is_none());
    assert!(wrapped.hit_test(text, 0.0, -1.0).is_none());
    assert!(wrapped.hit_test(text, f32::NAN, 0.0).is_none());
    assert!(
        wrapped
            .cursor_rect(text, text.len() + 1, Affinity::Before, 2.0)
            .is_none()
    );
    assert!(
        wrapped
            .cursor_rect(text, 0, Affinity::Before, 0.0)
            .is_none()
    );
}

#[test]
fn row_boundaries_belong_to_the_following_row() {
    let text = "one two three four five six";
    let wrapped = engine()
        .shape_wrapped_line(text, &style(), 55.0)
        .expect("wrapped line");
    assert!(wrapped.rows.len() > 1);

    for (index, row) in wrapped.rows.iter().enumerate().skip(1) {
        assert_eq!(wrapped.row_at_byte(row.range.start), Some(index));
    }
    assert_eq!(
        wrapped.row_at_byte(text.len()),
        Some(wrapped.rows.len() - 1)
    );
    assert_eq!(wrapped.row_at_byte(text.len() + 1), None);
}

#[test]
fn empty_and_whitespace_only_lines_keep_row_ranges() {
    let empty = engine()
        .shape_wrapped_line("", &style(), 100.0)
        .expect("empty wrapped line");
    assert_eq!(empty.rows.len(), 1);
    assert_eq!(empty.rows[0].range, 0..0);
    assert!(empty.rows[0].line.is_empty());
    assert_eq!(empty.width, 0.0);
    assert!(empty.height > 0.0);
    assert_eq!(empty.row_at_y(0.0), Some(0));
    assert_eq!(empty.row_at_y(empty.height), None);
    let hit = empty.hit_test("", 20.0, 0.0).expect("empty hit");
    assert_eq!(hit.hit.byte, 0);
    assert!(empty.cursor_rect("", 0, Affinity::Before, 2.0).is_some());

    let text = "          ";
    let spaces = engine()
        .shape_wrapped_line(text, &style(), 20.0)
        .expect("wrapped spaces");
    assert_contiguous(text, &spaces);
    assert!(spaces.rows.len() > 1);
}

#[test]
fn wrapped_line_rejects_line_endings_and_invalid_widths() {
    let mut engine = engine();
    for width in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0] {
        assert_eq!(
            engine.shape_wrapped_line("text", &style(), width),
            Err(TextError::InvalidWrapWidth)
        );
    }
    assert_eq!(
        engine.shape_wrapped_line("a\nb", &style(), 100.0),
        Err(TextError::MultilineInput)
    );
    assert_eq!(
        engine.shape_wrapped_line("a\rb", &style(), 100.0),
        Err(TextError::MultilineInput)
    );
    let mut invalid = style();
    invalid.font_size = 0.0;
    assert_eq!(
        engine.shape_wrapped_line("text", &invalid, 100.0),
        Err(TextError::InvalidStyle("font_size must be positive"))
    );
    assert_eq!(
        TextError::InvalidWrapWidth.to_string(),
        "wrap width must be finite and positive"
    );
}

#[test]
fn right_to_left_rows_keep_logical_ranges() {
    let text = "مرحبا بالعالم هذا نص طويل لاختبار التفاف السطر";
    let wrapped = engine()
        .shape_wrapped_line(text, &style(), 80.0)
        .expect("wrapped RTL line");
    assert!(wrapped.rows.len() > 1);
    assert_contiguous(text, &wrapped);
    assert!(wrapped.rows.iter().all(|row| row.line.rtl));

    for (index, row) in wrapped.rows.iter().enumerate() {
        let hit = wrapped
            .hit_test(text, row.line.width, row.top + 1.0)
            .expect("RTL right edge hit");
        assert_eq!(hit.row, index);
        assert_eq!(hit.hit.byte, row.range.start);
    }
}

#[test]
fn wrapped_right_to_left_rows_report_the_advance_width() {
    // A right-to-left row is laid out from the wrap width, so its glyphs start
    // at a positive x. The row width must stay the advance width of the row
    // (the sum of its glyph advances), including the Arabic marks whose ink
    // hangs outside their advance.
    let text = "مَرْحَبًا بِالْعَالَمِ هذا نص طويل لاختبار التفاف السطر";
    let wrapped = engine()
        .shape_wrapped_line(text, &style(), 40.0)
        .expect("wrapped RTL line");
    assert!(wrapped.rows.len() > 1);
    assert!(wrapped.rows.iter().all(|row| row.line.rtl));
    for (index, row) in wrapped.rows.iter().enumerate() {
        let advance: f32 = row.line.glyphs.iter().map(|glyph| glyph.width).sum();
        assert!(
            (row.line.width - advance).abs() < 0.01,
            "row {index} reports width {} for an advance of {advance}",
            row.line.width
        );
    }
}

#[test]
fn wrapped_right_to_left_row_with_trailing_whitespace_keeps_the_advance() {
    // The trailing whitespace run is dropped from the glyph list at the soft
    // break, so the advance of the row is what the width has to report; the
    // caret at that width is the row's logical start.
    let text = "مرحبا بالعالم          ";
    let wrapped = engine()
        .shape_wrapped_line(text, &style(), 40.0)
        .expect("wrapped RTL line");
    assert!(wrapped.rows.len() > 1);
    for (index, row) in wrapped.rows.iter().enumerate() {
        let advance: f32 = row.line.glyphs.iter().map(|glyph| glyph.width).sum();
        assert!(
            (row.line.width - advance).abs() < 0.01,
            "row {index} reports width {} for an advance of {advance}",
            row.line.width
        );
        assert!(
            row.line.width <= 40.0 + 0.01,
            "row {index} exceeds the width"
        );

        let inside = wrapped
            .hit_test(text, row.line.width - 0.5, row.top + 1.0)
            .expect("hit inside the row");
        assert_eq!(inside.row, index);
        assert_eq!(inside.hit.byte, row.range.start);
        let outside = wrapped
            .hit_test(text, row.line.width + 50.0, row.top + 1.0)
            .expect("hit past the row");
        assert_eq!(outside.row, index);
        assert_eq!(outside.hit.byte, row.range.start);
    }
}

#[test]
fn row_text_rejects_mismatched_source() {
    let text = "hello wrapped world";
    let wrapped = engine()
        .shape_wrapped_line(text, &style(), 60.0)
        .expect("wrapped line");
    assert_eq!(
        wrapped.row_text(text, 0),
        Some(&text[..wrapped.rows[0].range.end])
    );
    assert!(wrapped.row_text(text, wrapped.rows.len()).is_none());
    assert!(wrapped.row_text("", 0).is_none());
}

#[test]
fn multi_byte_separators_preserve_utf8_char_boundaries_when_shaped_and_wrapped() {
    use meneau_text::TextEngine;

    let mut eng = engine();
    let style = style();
    let text_nel = "alpha\u{85}beta\u{85}gamma";
    let text_ps = "alpha\u{2029}beta\u{2029}gamma";

    for text in [text_nel, text_ps] {
        let line = eng.shape_line(text, &style).expect("shape line");
        for glyph in &line.glyphs {
            assert!(
                text.is_char_boundary(glyph.start) && text.is_char_boundary(glyph.end),
                "glyph {:?} breaks UTF-8 boundary in {text:?}",
                glyph.start..glyph.end
            );
        }

        // Narrow wrap width forces breaks right around the separators.
        let wrapped = eng
            .shape_wrapped_line(text, &style, 45.0)
            .expect("wrapped line");
        assert!(wrapped.rows.len() > 1);
        assert_contiguous(text, &wrapped);
        for (idx, row) in wrapped.rows.iter().enumerate() {
            assert!(
                wrapped.row_text(text, idx).is_some(),
                "row {idx} has non-boundary range {:?}",
                row.range
            );
            let slice = &text[row.range.clone()];
            for glyph in &row.line.glyphs {
                assert!(
                    slice.is_char_boundary(glyph.start) && slice.is_char_boundary(glyph.end),
                    "row {idx} glyph {:?} breaks UTF-8 boundary in {slice:?}",
                    glyph.start..glyph.end
                );
            }
        }
    }

    // Distinct separator byte lengths must not collide in the shape cache.
    let a = eng.shape_line("a\u{85}b", &style).expect("shape NEL");
    let b = eng.shape_line("a\u{2029}b", &style).expect("shape PS");
    let max_a = a.glyphs.iter().map(|g| g.end).max().unwrap_or(0);
    let max_b = b.glyphs.iter().map(|g| g.end).max().unwrap_or(0);
    assert_eq!(max_a, "a\u{85}b".len());
    assert_eq!(max_b, "a\u{2029}b".len());
}

#[test]
fn rtl_combining_and_indic_zwj_stay_on_grapheme_boundaries_across_narrow_widths() {
    let mut eng = engine();
    let style = style();
    let samples = [
        "مرحبا 👩\u{200d}👩\u{200d}👧\u{200d}👦 العالم",
        "שָׁלוֹם עוֹלָם",
        "שלום e\u{301} 👩\u{200d}👩\u{200d}👧\u{200d}👦 fin",
        "aक\u{94d}\u{200d}षb",
        "a \u{301}b",
        "\u{600} א",
        "אx\u{301}b",
    ];
    for text in samples {
        let boundaries: std::collections::HashSet<usize> = meneau_text::grapheme_indices(text)
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .collect();
        for width in [
            1.0f32, 4.0, 5.0, 12.0, 19.0, 20.0, 25.0, 30.0, 32.0, 39.0, 48.0, 80.0,
        ] {
            let wrapped = eng
                .shape_wrapped_line(text, &style, width)
                .expect("wrapped complex script");
            assert_contiguous(text, &wrapped);
            for (idx, row) in wrapped.rows.iter().enumerate() {
                assert!(
                    !row.range.is_empty(),
                    "sample {text:?} width {width} produced empty row {idx}: {:?}",
                    row.range
                );
                assert!(
                    boundaries.contains(&row.range.start) && boundaries.contains(&row.range.end),
                    "sample {text:?} width {width} row {idx} {:?} splits grapheme cluster",
                    row.range
                );
                let raw_slice = &text[row.range.clone()];
                let visible_slice = raw_slice.trim_end_matches(' ');
                let row_graphemes = meneau_text::grapheme_indices(visible_slice).count();
                if row_graphemes > 1 {
                    let visible_width = if visible_slice.len() == raw_slice.len() {
                        row.line.width
                    } else {
                        row.line
                            .glyphs
                            .iter()
                            .filter(|g| g.end <= visible_slice.len())
                            .map(|g| g.width)
                            .sum()
                    };
                    assert!(
                        visible_width <= width + 0.05,
                        "sample {text:?} width {width} multi-grapheme row {idx} ({raw_slice:?}) exceeds wrap width: {visible_width} (row width {})",
                        row.line.width
                    );
                }
            }
        }
    }
}
