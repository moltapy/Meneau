use meneau_core::Color;

#[test]
fn luminance_is_zero_for_black_and_one_for_white() {
    assert_eq!(Color::BLACK.relative_luminance(), 0.0);
    assert!((Color::WHITE.relative_luminance() - 1.0).abs() < 1e-6);
}

#[test]
fn contrast_is_symmetric_and_bounded() {
    let ratio = Color::BLACK.contrast_ratio(Color::WHITE);
    assert!((ratio - 21.0).abs() < 1e-4);
    assert_eq!(ratio, Color::WHITE.contrast_ratio(Color::BLACK));
    // A color against itself is exactly 1.0 on the nose only as long as both
    // luminances are bit-identical, and the sRGB transfer function goes through
    // `powf`, which Miri's soft float rounds differently from the host libm.
    let same = Color::rgb(30, 40, 50).contrast_ratio(Color::rgb(30, 40, 50));
    assert!(
        (same - 1.0).abs() < 1e-6,
        "contrast against itself was {same}"
    );
}

#[test]
fn contrast_increases_as_backgrounds_move_away_from_text() {
    let text = Color::rgb(228, 233, 241);
    let near = Color::rgb(200, 205, 215);
    let far = Color::rgb(15, 17, 21);

    assert!(text.contrast_ratio(far) > text.contrast_ratio(near));
}
