//! The application configuration holds every part in one document.

use meneau::{Config, FontFamily};

/// The document of every part, with the theme section the build reads.
#[cfg(feature = "theme-config")]
const DOCUMENT: &str = r#"
[text]
family = "monospace"
font_size = 13.0

[theme]
mode = "dark"

[keymap]
[[keymap.bindings]]
key = "ctrl+s"
action = "save"
"#;

/// The same document without the theme section, which a build without the
/// `theme-config` feature does not read.
#[cfg(not(feature = "theme-config"))]
const DOCUMENT: &str = r#"
[text]
family = "monospace"
font_size = 13.0

[keymap]
[[keymap.bindings]]
key = "ctrl+s"
action = "save"
"#;

#[test]
fn the_document_holds_every_part() {
    let config = Config::from_toml(DOCUMENT).expect("the document loads");
    assert_eq!(config.text.family, FontFamily::Monospace);
    assert_eq!(config.text.font_size, 13.0);
    assert_eq!(config.keymap.len(), 1);
}

#[cfg(feature = "theme-config")]
#[test]
fn the_document_holds_the_theme() {
    let config = Config::from_toml(DOCUMENT).expect("the document loads");
    assert_eq!(
        config.theme.mode,
        meneau::ThemePreference::Dark,
        "the theme mode is read"
    );
}

#[test]
fn a_missing_section_keeps_the_default() {
    let config = Config::from_toml("[text]\nfont_size = 20.0\n").expect("the document loads");
    assert_eq!(config.text.font_size, 20.0);
    assert_eq!(config.text.family, FontFamily::SansSerif);
    assert_eq!(config.keymap.len(), 0);
}

#[test]
fn the_document_round_trips() {
    let config = Config::from_toml(DOCUMENT).expect("the document loads");
    let source = config.to_toml().expect("the document writes");
    let again = Config::from_toml(&source).expect("the document loads again");
    assert_eq!(config.text, again.text);
    assert_eq!(config.keymap, again.keymap);
}

#[test]
fn a_broken_section_names_itself() {
    let error = Config::from_toml("[text]\nfont_size = \"large\"\n")
        .expect_err("the field is not a number");
    assert!(error.to_string().contains("[text]"), "{error}");
}

#[test]
fn a_broken_document_is_reported() {
    let error = Config::from_toml("not = [valid").expect_err("the document does not parse");
    assert!(error.to_string().contains("TOML"), "{error}");
}

#[test]
fn to_toml_validates_before_serializing() {
    let text = meneau::TextConfig::ui().with_font_size(-1.0);
    let config = Config::new().with_text(text);
    assert!(
        config.to_toml().is_err(),
        "invalid text config must not serialize"
    );
}

#[test]
fn builders_construct_config_without_struct_literals() {
    let text = meneau::TextConfig::code();
    let keymap = meneau::Keymap::<String>::new();
    let config = Config::new()
        .with_text(text.clone())
        .with_keymap(keymap.clone());
    assert_eq!(config.text, text);
    assert_eq!(config.keymap, keymap);
    #[cfg(feature = "theme-config")]
    {
        let theme = meneau::ThemeConfig::default();
        let themed = config.with_theme(theme.clone());
        assert_eq!(themed.theme, theme);
    }
}

#[test]
fn an_unknown_section_is_reported() {
    let error = Config::from_toml("[tex]\nfont_size = 20.0\n")
        .expect_err("the table is not one of the three sections");
    assert!(error.to_string().contains("[tex]"), "{error}");
}

#[test]
fn a_section_in_another_case_is_reported() {
    let error = Config::from_toml("[Theme]\nmode = \"dark\"\n")
        .expect_err("section names are case-sensitive");
    assert!(error.to_string().contains("[Theme]"), "{error}");
}

#[cfg(not(feature = "theme-config"))]
#[test]
fn the_theme_section_is_unknown_without_the_feature() {
    let error = Config::from_toml("[theme]\nmode = \"dark\"\n")
        .expect_err("the build does not read the theme section");
    assert!(error.to_string().contains("[theme]"), "{error}");
}
