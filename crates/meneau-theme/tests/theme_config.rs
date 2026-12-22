use meneau_core::{Color, SystemColorScheme};
use meneau_theme::{
    Theme, ThemeConfig, ThemeConfigError, ThemeContrast, ThemeMode, ThemePatch, ThemePreference,
    ThemeToken,
};

fn patch(pairs: &[(ThemeToken, Color)]) -> ThemePatch {
    pairs.iter().copied().collect()
}

#[test]
fn a_patch_that_breaks_the_contrast_in_every_mode_is_rejected() {
    let mut config = ThemeConfig::new().with_mode(ThemePreference::Dark);
    // Text at the luminance of the dark panel cannot be read.
    config.set_component(
        "button",
        patch(&[(ThemeToken::Text, Color::rgb(30, 30, 30))]),
    );

    let error = config
        .validate()
        .expect_err("the patch breaks the contrast in every mode");
    match error {
        ThemeConfigError::LowContrast(violation) => {
            assert_eq!(violation.component.as_deref(), Some("button"));
            assert_eq!(violation.foreground, ThemeToken::Text);
            assert!(violation.ratio < violation.minimum);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn an_all_mode_patch_that_breaks_one_system_mode_is_rejected() {
    let mut config = ThemeConfig::new().with_mode(ThemePreference::System);
    // A dark panel works in the dark palette but not in the light one. The
    // patch is applied in both palettes, so `component_theme(Light, "button")`
    // would hand back a palette that fails the floor.
    config.set_component(
        "button",
        patch(&[(ThemeToken::Panel, Color::rgb(10, 20, 30))]),
    );

    let violations = config.contrast_violations();
    assert!(
        violations
            .iter()
            .any(|violation| violation.component.as_deref() == Some("button")
                && violation.mode == ThemeMode::Light)
    );
    assert!(
        violations
            .iter()
            .all(|violation| violation.mode != ThemeMode::Dark),
        "the dark palette keeps its contrast"
    );
    match config
        .validate()
        .expect_err("a system configuration can produce the light palette")
    {
        ThemeConfigError::LowContrast(violation) => {
            assert_eq!(violation.component.as_deref(), Some("button"));
            assert_eq!(violation.mode, ThemeMode::Light);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn an_all_mode_patch_that_breaks_both_system_modes_is_rejected() {
    let mut config = ThemeConfig::new().with_mode(ThemePreference::System);
    // A dark panel with dark text cannot be read in either palette.
    config.set_component(
        "button",
        patch(&[
            (ThemeToken::Panel, Color::rgb(10, 20, 30)),
            (ThemeToken::Text, Color::rgb(20, 20, 20)),
        ]),
    );
    let violations = config.contrast_violations();
    assert!(
        violations
            .iter()
            .any(|violation| violation.component.as_deref() == Some("button")
                && violation.mode == ThemeMode::Dark)
    );
    assert!(matches!(
        config.validate(),
        Err(ThemeConfigError::LowContrast(_))
    ));
}

#[test]
fn a_pinned_mode_accepts_a_patch_that_only_breaks_the_other_palette() {
    // Pinned to light: the dark palette is never produced, so the dark-only
    // break cannot reach a caller and the patch stays valid.
    let mut pinned = ThemeConfig::new().with_mode(ThemePreference::Light);
    // A light panel keeps the light palette readable but would not keep the
    // dark palette readable, and the dark palette is never produced here.
    pinned.set_component(
        "button",
        patch(&[(ThemeToken::Panel, Color::rgb(245, 247, 250))]),
    );
    assert!(pinned.contrast_violations().is_empty());
    assert!(pinned.validate().is_ok());
    assert_eq!(
        pinned
            .component_theme(SystemColorScheme::Light, "button")
            .panel,
        Color::rgb(245, 247, 250)
    );

    // The same patch in a pinned light configuration that breaks the light
    // palette itself is still rejected.
    let mut broken = ThemeConfig::new().with_mode(ThemePreference::Light);
    broken.set_component(
        "button",
        patch(&[(ThemeToken::Text, Color::rgb(240, 240, 240))]),
    );
    assert!(matches!(
        broken.validate(),
        Err(ThemeConfigError::LowContrast(_))
    ));
}

#[test]
fn patch_applies_only_present_tokens() {
    let red = Color::rgb(255, 0, 0);
    let themed = Theme::dark().with_patch(&patch(&[(ThemeToken::Panel, red)]));
    assert_eq!(themed.panel, red);
    assert_eq!(themed.background, Theme::dark().background);
    assert_eq!(themed.text, Theme::dark().text);
    assert_eq!(themed.mode(), ThemeMode::Dark);
}

#[test]
fn component_theme_resolves_system_preference_and_patch() {
    let mut config = ThemeConfig::new()
        .with_mode(ThemePreference::System)
        .with_contrast(ThemeContrast::Normal);
    let accent = Color::rgb(1, 2, 3);
    config.set_component("button", patch(&[(ThemeToken::Accent, accent)]));

    assert_eq!(config.theme(SystemColorScheme::Light), Theme::light());
    let button = config.component_theme(SystemColorScheme::Light, "button");
    assert_eq!(button.accent, accent);
    assert_eq!(button.text, Theme::light().text);
    assert_eq!(button.mode(), ThemeMode::Light);
    assert_eq!(
        config.component_theme(SystemColorScheme::Light, "missing"),
        Theme::light()
    );
}

#[test]
fn mode_specific_component_overrides_preserve_contrast_in_system_mode() {
    let config = ThemeConfig::default()
        .with_mode_component(
            ThemeMode::Dark,
            "sidebar",
            patch(&[(ThemeToken::Panel, Color::rgb(12, 16, 24))]),
        )
        .with_mode_component(
            ThemeMode::Light,
            "sidebar",
            patch(&[(ThemeToken::Panel, Color::rgb(245, 247, 250))]),
        );
    assert!(config.validate().is_ok());
    assert!(config.contrast_violations().is_empty());
    assert_eq!(
        config
            .component_theme(SystemColorScheme::Dark, "sidebar")
            .panel,
        Color::rgb(12, 16, 24)
    );
    assert_eq!(
        config
            .component_theme(SystemColorScheme::Light, "sidebar")
            .panel,
        Color::rgb(245, 247, 250)
    );
    let toml = config.to_toml().expect("round-trip serialize");
    let reloaded = ThemeConfig::from_toml(&toml).expect("round-trip reload");
    assert_eq!(reloaded, config);
}

#[test]
fn explicit_preference_ignores_the_system_scheme() {
    let config = ThemeConfig::new().with_mode(ThemePreference::Dark);
    assert_eq!(config.theme(SystemColorScheme::Light), Theme::dark());
    let config = ThemeConfig::new().with_mode(ThemePreference::Light);
    assert_eq!(config.theme(SystemColorScheme::Dark), Theme::light());
    assert_eq!(
        ThemePreference::System.resolve(SystemColorScheme::Dark),
        ThemeMode::Dark
    );
    assert_eq!(ThemePreference::Dark.explicit(), Some(ThemeMode::Dark));
    assert_eq!(ThemePreference::System.explicit(), None);
}

#[test]
fn high_contrast_base_is_selected_before_patches() {
    let config = ThemeConfig::new()
        .with_mode(ThemePreference::Dark)
        .with_contrast(ThemeContrast::High);
    assert_eq!(
        config.theme(SystemColorScheme::Light),
        Theme::high_contrast(ThemeMode::Dark)
    );
}

#[test]
fn serializes_and_reloads_modes_contrast_and_components() {
    let mut config = ThemeConfig::new()
        .with_mode(ThemePreference::Dark)
        .with_contrast(ThemeContrast::High);
    config.set_component(
        "button",
        patch(&[
            (ThemeToken::Panel, Color::rgb(10, 20, 30)),
            (ThemeToken::Text, Color::rgba(255, 255, 255, 240)),
        ]),
    );

    let source = config.to_toml().expect("theme config serializes");
    assert!(source.contains("mode = \"dark\""), "{source}");
    assert!(source.contains("contrast = \"high\""), "{source}");
    assert!(source.contains("[components.button]"), "{source}");
    assert!(source.contains("panel = \"#0a141e\""), "{source}");
    assert!(source.contains("text = \"#fffffff0\""), "{source}");

    let reloaded = ThemeConfig::from_toml(&source).expect("theme config reloads");
    assert_eq!(reloaded, config);
    assert_eq!(
        reloaded.theme(SystemColorScheme::Light),
        config.theme(SystemColorScheme::Light)
    );
}

#[test]
fn empty_config_round_trips_as_defaults() {
    let source = ThemeConfig::default()
        .to_toml()
        .expect("empty config writes");
    let reloaded = ThemeConfig::from_toml(&source).expect("empty config reloads");
    assert_eq!(reloaded, ThemeConfig::default());
    assert_eq!(reloaded.mode, ThemePreference::System);
    assert_eq!(reloaded.contrast, ThemeContrast::Normal);
    assert!(reloaded.components.is_empty());
    assert_eq!(
        ThemeConfig::from_toml("").expect("empty source uses defaults"),
        ThemeConfig::default()
    );
}

#[test]
fn rejects_unknown_tokens_unknown_fields_and_invalid_colors() {
    let unknown_token =
        ThemeConfig::from_toml("mode = \"dark\"\n[components.button]\nnot-a-token = \"#000000\"\n")
            .expect_err("unknown token is rejected");
    assert!(matches!(unknown_token, ThemeConfigError::TomlDe(_)));
    assert!(
        unknown_token
            .to_string()
            .contains("unknown theme token `not-a-token`"),
        "{unknown_token}"
    );

    let unknown_field =
        ThemeConfig::from_toml("palette = \"dark\"\n").expect_err("unknown field is rejected");
    assert!(matches!(unknown_field, ThemeConfigError::TomlDe(_)));

    for color in ["#fff", "#gggggg", "0000000", "#000000000"] {
        let source = format!("[components.button]\npanel = \"{color}\"\n");
        let error = ThemeConfig::from_toml(&source).expect_err("invalid color is rejected");
        assert!(matches!(error, ThemeConfigError::TomlDe(_)), "{color}");
        assert!(error.to_string().contains("expected a color"), "{error}");
    }
}

#[test]
fn accepts_colors_with_or_without_a_hash() {
    // Pinned to dark so the patch is only checked against the palette it
    // applies to; this test is about parsing, not contrast.
    let config = ThemeConfig::from_toml(
        "mode = \"dark\"\n[components.button]\npanel = \"0A0B0C\"\nborder = \"#0d0e0fff\"\n",
    )
    .expect("colors parse");
    let button = config.component_theme(SystemColorScheme::Dark, "button");
    assert_eq!(button.panel, Color::rgb(10, 11, 12));
    assert_eq!(button.border, Color::rgba(13, 14, 15, 255));
}

#[test]
fn validation_rejects_bad_component_keys_and_empty_patches() {
    let mut config = ThemeConfig::default();
    config.set_component("", patch(&[(ThemeToken::Text, Color::WHITE)]));
    assert!(matches!(
        config.validate(),
        Err(ThemeConfigError::EmptyComponentName)
    ));

    let mut config = ThemeConfig::default();
    config.set_component(" button", patch(&[(ThemeToken::Text, Color::WHITE)]));
    assert!(matches!(
        config.validate(),
        Err(ThemeConfigError::UntrimmedComponentName(name)) if name == " button"
    ));

    let mut config = ThemeConfig::default();
    config.set_component("button", ThemePatch::new());
    assert!(matches!(
        config.validate(),
        Err(ThemeConfigError::EmptyComponentPatch(name)) if name == "button"
    ));
    assert!(config.to_toml().is_err());
}

#[test]
fn duplicate_component_entries_collapse_last_wins() {
    let mut config = ThemeConfig::default();
    config.set_component("button", patch(&[(ThemeToken::Panel, Color::BLACK)]));
    let previous = config.set_component("button", patch(&[(ThemeToken::Panel, Color::WHITE)]));
    assert_eq!(previous.unwrap().get(ThemeToken::Panel), Some(Color::BLACK));
    let themed = config.component_theme(SystemColorScheme::Dark, "button");
    assert_eq!(themed.panel, Color::WHITE);
}

#[test]
fn remove_component_restores_the_base_palette() {
    let mut config = ThemeConfig::default();
    config.set_component("button", patch(&[(ThemeToken::Panel, Color::BLACK)]));
    assert_eq!(
        config
            .component_theme(SystemColorScheme::Dark, "button")
            .panel,
        Color::BLACK
    );
    config.remove_component("button");
    assert_eq!(
        config.component_theme(SystemColorScheme::Dark, "button"),
        Theme::dark()
    );
}

#[test]
fn a_checked_apply_rejects_a_patch_that_breaks_the_contrast() {
    let mut theme = Theme::dark();
    let mut patch = ThemePatch::new();
    // Text at the luminance of the dark panel cannot be read.
    patch.insert(ThemeToken::Text, Color::rgb(30, 30, 30));

    let error = patch
        .apply_checked(&mut theme)
        .expect_err("the patch breaks the contrast of the dark palette");
    match error {
        ThemeConfigError::LowContrast(violation) => {
            assert_eq!(violation.component, None);
            assert_eq!(violation.foreground, ThemeToken::Text);
            assert!(violation.ratio < violation.minimum);
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(
        theme.text,
        Theme::dark().text,
        "a rejected patch leaves the palette alone"
    );
}

#[test]
fn a_checked_apply_keeps_a_patch_that_meets_the_contrast() {
    let mut theme = Theme::dark();
    let mut patch = ThemePatch::new();
    patch.insert(ThemeToken::Panel, Color::rgb(12, 14, 18));

    patch
        .apply_checked(&mut theme)
        .expect("the patch keeps the contrast of the dark palette");
    assert_eq!(theme.panel, Color::rgb(12, 14, 18));
}

#[test]
fn a_checked_patched_theme_rejects_what_the_unchecked_path_applies() {
    let mut patch = ThemePatch::new();
    patch.insert(ThemeToken::Text, Color::rgb(30, 30, 30));

    assert!(Theme::dark().with_patch_checked(&patch).is_err());
    assert_eq!(
        Theme::dark().with_patch(&patch).text,
        Color::rgb(30, 30, 30),
        "the unchecked path still applies the patch"
    );
}

#[test]
fn the_checked_component_theme_rejects_a_palette_that_breaks_the_contrast() {
    let mut config = ThemeConfig::new().with_mode(ThemePreference::Dark);
    config.set_component(
        "button",
        patch(&[(ThemeToken::Text, Color::rgb(30, 30, 30))]),
    );

    let error = config
        .component_theme_checked(SystemColorScheme::Dark, "button")
        .expect_err("the patch breaks the contrast of the dark palette");
    match error {
        ThemeConfigError::LowContrast(violation) => {
            assert_eq!(violation.component.as_deref(), Some("button"));
            assert_eq!(violation.mode, ThemeMode::Dark);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn the_checked_component_theme_matches_the_unchecked_one() {
    let mut config = ThemeConfig::new().with_mode(ThemePreference::Dark);
    config.set_component(
        "button",
        patch(&[(ThemeToken::Panel, Color::rgb(12, 14, 18))]),
    );

    let checked = config
        .component_theme_checked(SystemColorScheme::Dark, "button")
        .expect("the patch keeps the contrast of the dark palette");
    assert_eq!(
        checked,
        config.component_theme(SystemColorScheme::Dark, "button")
    );
}
