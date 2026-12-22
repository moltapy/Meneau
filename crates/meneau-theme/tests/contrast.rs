use meneau_theme::{
    ContrastRequirement, NON_TEXT_CONTRAST, TEXT_CONTRAST_AA, TEXT_CONTRAST_AAA, Theme,
    ThemeContrast, ThemeMode, ThemeToken, contrast_requirements,
};

#[test]
fn the_factory_palettes_meet_their_contrast_requirements() {
    for theme in [
        Theme::dark(),
        Theme::light(),
        Theme::high_contrast(ThemeMode::Dark),
        Theme::high_contrast(ThemeMode::Light),
    ] {
        let violations = theme.contrast_violations();
        assert!(violations.is_empty(), "{theme:?} misses {violations:?}");
    }
}

#[test]
fn a_high_contrast_palette_demands_more_text_contrast() {
    let normal = contrast_requirements(ThemeContrast::Normal);
    let high = contrast_requirements(ThemeContrast::High);
    let minimum_for = |requirements: &[ContrastRequirement], token: ThemeToken| {
        requirements
            .iter()
            .find(|requirement| requirement.foreground == token)
            .map(|requirement| requirement.minimum)
    };

    assert_eq!(
        minimum_for(&normal, ThemeToken::Text),
        Some(TEXT_CONTRAST_AA)
    );
    assert_eq!(
        minimum_for(&high, ThemeToken::Text),
        Some(TEXT_CONTRAST_AAA)
    );
    // A boundary only promises the non-text minimum in the high-contrast
    // palette; the standard palette draws borders as separators.
    assert!(normal.iter().all(|r| r.foreground != ThemeToken::Border));
    assert!(high.iter().any(|requirement| {
        requirement.foreground == ThemeToken::Border && requirement.minimum == NON_TEXT_CONTRAST
    }));
}

#[test]
fn a_palette_that_loses_contrast_is_reported() {
    let mut theme = Theme::dark();
    theme.set_color(ThemeToken::Text, theme.panel);
    let violations = theme.contrast_violations();
    assert!(
        violations
            .iter()
            .any(|violation| violation.foreground == ThemeToken::Text
                && violation.background == ThemeToken::Panel)
    );
}

#[test]
fn translucent_text_fails_alpha_aware_contrast_check() {
    let mut theme = Theme::dark();
    // Almost-invisible white text over dark background must fail WCAG AA.
    theme.set_color(ThemeToken::Text, meneau_core::Color::rgba(255, 255, 255, 4));
    let violations = theme.contrast_violations();
    assert!(
        violations
            .iter()
            .any(|v| v.foreground == ThemeToken::Text && v.background == ThemeToken::Background),
        "expected translucent text contrast violation, got {violations:?}"
    );
}
