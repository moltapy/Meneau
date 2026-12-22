use std::sync::{LazyLock, Mutex, MutexGuard};

use meneau_config::TextConfig;
use meneau_text::{CosmicTextEngine, LineKey, TextStyle, VisualLineCache, VisualLineInput};

static ENGINE: LazyLock<Mutex<CosmicTextEngine>> =
    LazyLock::new(|| Mutex::new(CosmicTextEngine::new()));

fn engine() -> MutexGuard<'static, CosmicTextEngine> {
    ENGINE.lock().expect("text engine lock")
}

fn style() -> TextStyle {
    TextStyle::from_config(&TextConfig::default())
}

#[test]
fn visible_window_uses_real_wrapping_and_reuses_shaped_lines() {
    let style = style();
    let mut engine = engine();
    let mut cache = VisualLineCache::new(8);
    let lines = [
        VisualLineInput::new(
            LineKey::new(90_000),
            "the quick brown fox jumps over the lazy dog",
            &style,
        ),
        VisualLineInput::new(LineKey::new(90_001), "short", &style),
    ];

    let window = cache
        .layout_window(&mut *engine, &lines, 80.0)
        .expect("visual window");
    assert_eq!(window.line_count(), 2);
    assert!(window.lines()[0].wrapped().rows.len() > 1);
    assert_eq!(
        window.height(),
        window
            .lines()
            .iter()
            .map(|line| line.wrapped().height)
            .sum::<f32>()
    );
    assert_eq!(window.row_count(), window.rows().count());
    assert_eq!(cache.stats().shaped_lines, 2);
    assert_eq!(cache.stats().hits, 0);

    let rows: Vec<_> = window.rows().collect();
    for pair in rows.windows(2) {
        assert!((pair[0].top + pair[0].height - pair[1].top).abs() < 0.001);
    }
    for (index, line) in window.lines().iter().enumerate() {
        let wrapped = line.wrapped();
        assert_eq!(wrapped.rows.first().map(|row| row.range.start), Some(0));
        assert_eq!(
            wrapped.rows.last().map(|row| row.range.end),
            Some(lines[index].text.len())
        );
        for pair in wrapped.rows.windows(2) {
            assert_eq!(pair[0].range.end, pair[1].range.start);
        }
    }

    let cached = cache
        .layout_window(&mut *engine, &lines, 80.0)
        .expect("cached visual window");
    assert_eq!(cached.height(), window.height());
    assert_eq!(cache.stats().shaped_lines, 2);
    assert_eq!(cache.stats().hits, 2);
    assert_eq!(cache.len(), 2);
}

#[test]
fn a_windows_worth_of_lines_shapes_only_that_window() {
    let style = style();
    let mut engine = engine();
    let mut cache = VisualLineCache::new(32);
    let lines: Vec<_> = (0..12)
        .map(|index| {
            VisualLineInput::new(
                LineKey::new(1_000 + index),
                "one visible logical line",
                &style,
            )
        })
        .collect();

    let window = cache
        .layout_window(&mut *engine, &lines, 120.0)
        .expect("window");
    assert_eq!(window.line_count(), 12);
    assert_eq!(cache.stats().shaped_lines, 12);
    assert_eq!(cache.stats().misses, 12);
    assert!(window.height() > 0.0);
}
