use meneau_core::Color;
use meneau_theme::{Theme, ThemeMode};

fn assert_contrast(label: &str, foreground: Color, background: Color) {
    let ratio = foreground.contrast_ratio(background);
    assert!(
        ratio >= 4.5,
        "{label}: contrast {ratio:.2} is below WCAG AA"
    );
}

fn tokens(theme: &Theme) -> [Color; 20] {
    [
        theme.background,
        theme.panel,
        theme.panel_hover,
        theme.panel_active,
        theme.header,
        theme.header_active,
        theme.footer,
        theme.border,
        theme.text,
        theme.muted,
        theme.code_text,
        theme.accent,
        theme.on_accent,
        theme.hover,
        theme.selected,
        theme.on_selected,
        theme.focus,
        theme.success,
        theme.warning,
        theme.error,
    ]
}

#[test]
fn default_is_dark() {
    assert_eq!(Theme::default(), Theme::dark());
    assert_eq!(Theme::default().mode(), ThemeMode::Dark);
}

#[test]
fn constructors_and_mode_conversion_agree() {
    assert_eq!(Theme::new(ThemeMode::Dark), Theme::dark());
    assert_eq!(Theme::new(ThemeMode::Light), Theme::light());
    assert_eq!(Theme::from(ThemeMode::Light), Theme::light());
    assert_eq!(Theme::light().with_mode(ThemeMode::Dark), Theme::dark());
}

#[test]
fn toggle_round_trips() {
    let mut theme = Theme::dark();
    theme.toggle();
    assert_eq!(theme, Theme::light());
    theme.toggle();
    assert_eq!(theme, Theme::dark());
}

#[test]
fn dark_surfaces_are_darker_than_light_surfaces() {
    let dark = Theme::dark();
    let light = Theme::light();
    assert!(dark.background.relative_luminance() < light.background.relative_luminance());
    assert!(dark.panel.relative_luminance() < light.panel.relative_luminance());
    assert!(dark.text.relative_luminance() > light.text.relative_luminance());
}

#[test]
fn text_roles_meet_aa_on_surfaces() {
    for theme in [Theme::dark(), Theme::light()] {
        let surfaces = [
            theme.background,
            theme.panel,
            theme.panel_hover,
            theme.panel_active,
            theme.header,
            theme.header_active,
            theme.footer,
            theme.hover,
            theme.focus,
        ];
        for surface in surfaces {
            assert_contrast("text", theme.text, surface);
            assert_contrast("muted", theme.muted, surface);
            assert_contrast("code text", theme.code_text, surface);
            assert_contrast("success", theme.success, surface);
            assert_contrast("warning", theme.warning, surface);
            assert_contrast("error", theme.error, surface);
        }
        assert_contrast("text on accent", theme.on_accent, theme.accent);
        assert_contrast("text on selection", theme.on_selected, theme.selected);
        assert!(theme.accent.contrast_ratio(theme.background) >= 3.0);
    }
}

#[test]
fn every_token_is_opaque() {
    for theme in [Theme::dark(), Theme::light()] {
        for token in tokens(&theme) {
            assert_eq!(token.a, 255);
        }
    }
}

#[cfg(test)]
mod high_contrast {
    use meneau_core::Color;
    use meneau_theme::{Theme, ThemeContrast, ThemeMode, ThemeToken};

    fn assert_at_least(label: &str, foreground: Color, background: Color, minimum: f32) {
        let ratio = foreground.contrast_ratio(background);
        assert!(
            ratio >= minimum,
            "{label}: contrast {ratio:.2} is below {minimum:.1}"
        );
    }

    #[test]
    fn high_contrast_is_reported_and_preserved_by_mode_changes() {
        let mut high = Theme::high_contrast(ThemeMode::Dark);
        assert_eq!(high.contrast(), ThemeContrast::High);
        high.toggle();
        assert_eq!(high.mode(), ThemeMode::Light);
        assert_eq!(high.contrast(), ThemeContrast::High);
        assert_eq!(high, Theme::high_contrast(ThemeMode::Light));
        high.set_contrast(ThemeContrast::Normal);
        assert_eq!(high, Theme::light());
        high.set_contrast(ThemeContrast::High);
        assert_eq!(high, Theme::high_contrast(ThemeMode::Light));
    }

    #[test]
    fn high_contrast_text_and_status_roles_meet_aaa() {
        for theme in [
            Theme::high_contrast(ThemeMode::Dark),
            Theme::high_contrast(ThemeMode::Light),
        ] {
            let surfaces = [
                theme.background,
                theme.panel,
                theme.panel_hover,
                theme.panel_active,
                theme.header,
                theme.header_active,
                theme.footer,
                theme.hover,
                theme.focus,
            ];
            for surface in surfaces {
                for token in [
                    ThemeToken::Text,
                    ThemeToken::Muted,
                    ThemeToken::CodeText,
                    ThemeToken::Success,
                    ThemeToken::Warning,
                    ThemeToken::Error,
                ] {
                    assert_at_least(token.as_str(), theme.color(token), surface, 7.0);
                }
            }
            assert_at_least("on accent", theme.on_accent, theme.accent, 4.5);
            assert_at_least("on selection", theme.on_selected, theme.selected, 7.0);
            assert_at_least("accent boundary", theme.accent, theme.background, 3.0);
            assert_at_least("border boundary", theme.border, theme.panel, 3.0);
        }
    }

    #[test]
    fn high_contrast_strengthens_boundaries_and_secondary_text() {
        let normal = Theme::dark();
        let high = Theme::high_contrast(ThemeMode::Dark);
        assert!(
            high.border.contrast_ratio(high.panel) > normal.border.contrast_ratio(normal.panel)
        );
        assert!(
            high.muted.contrast_ratio(high.background)
                > normal.muted.contrast_ratio(normal.background)
        );
    }

    #[test]
    fn every_token_maps_to_its_field() {
        let theme = Theme::light();
        let fields = [
            theme.background,
            theme.panel,
            theme.panel_hover,
            theme.panel_active,
            theme.header,
            theme.header_active,
            theme.footer,
            theme.border,
            theme.text,
            theme.muted,
            theme.code_text,
            theme.accent,
            theme.on_accent,
            theme.hover,
            theme.selected,
            theme.on_selected,
            theme.focus,
            theme.success,
            theme.warning,
            theme.error,
        ];
        for (token, field) in ThemeToken::ALL.into_iter().zip(fields) {
            assert_eq!(theme.color(token), field, "token {token}");
        }
    }

    #[test]
    fn setting_a_token_changes_only_that_token() {
        let mut theme = Theme::dark();
        let red = Color::rgb(255, 0, 0);
        theme.set_color(ThemeToken::Panel, red);
        assert_eq!(theme.panel, red);
        assert_eq!(theme.background, Theme::dark().background);
        assert_eq!(theme.text, Theme::dark().text);
    }
}
