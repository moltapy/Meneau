//! Every public error type follows the same strategy.
//!
//! An error type is a standard error that can travel between threads, and a
//! variant that wraps another error names it as the source, so an
//! application can walk from the outermost error to the cause. The test
//! reads the source of the sibling crates and checks the property directly,
//! so an error type that drops the derive fails the build instead of
//! quietly becoming the one type without a source chain.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use meneau_config::ConfigError;
use meneau_core::ImageError;
use meneau_i18n::{LocaleError, LocalizerError};
use meneau_text::TextError;
use meneau_ui::{
    CommandRegistryError, KeyChordParseError, KeymapConfigError, KeymapSerializeError,
    WhenExprParseError,
};

/// Asserts that a type is a standard error that can travel between threads.
fn assert_error<T: Error + Send + Sync + 'static>() {}

#[test]
fn every_error_type_is_a_standard_error() {
    assert_error::<meneau::ActionError>();
    assert_error::<meneau::DesktopError>();
    assert_error::<meneau::PathError>();
    assert_error::<meneau::SurfaceError>();
    assert_error::<ConfigError>();
    assert_error::<ImageError>();
    assert_error::<meneau::ScenePatchError>();
    assert_error::<LocaleError>();
    assert_error::<LocalizerError>();
    assert_error::<TextError>();
    assert_error::<CommandRegistryError>();
    assert_error::<KeyChordParseError>();
    assert_error::<KeymapConfigError>();
    assert_error::<KeymapSerializeError>();
    assert_error::<WhenExprParseError>();
}

#[cfg(feature = "theme-config")]
#[test]
fn the_theme_error_types_are_standard_errors() {
    assert_error::<meneau_theme::ThemeConfigError>();
    assert_error::<meneau_theme::ThemeTokenParseError>();
}

#[test]
fn a_wrapped_chord_error_is_the_source() {
    let error = KeymapConfigError::Chord {
        binding: 0,
        chord: "Ctrl+".to_owned(),
        source: KeyChordParseError::Empty,
    };
    let source = error.source().expect("the chord error is the source");
    assert!(source.downcast_ref::<KeyChordParseError>().is_some());
}

#[test]
fn a_wrapped_when_error_is_the_source() {
    let source = ""
        .parse::<meneau_ui::WhenExpr>()
        .expect_err("an empty condition");
    let error = KeymapConfigError::When { binding: 0, source };
    let source = error.source().expect("the condition error is the source");
    assert!(source.downcast_ref::<WhenExprParseError>().is_some());
}

#[cfg(feature = "theme-config")]
#[test]
fn a_toml_error_is_the_source() {
    let error = meneau_theme::ThemeConfig::from_toml("not = [valid")
        .expect_err("the document does not parse");
    let source = error.source().expect("the TOML error is the source");
    assert!(
        source
            .downcast_ref::<meneau_theme::ThemeConfigError>()
            .is_none(),
        "the source is the TOML error, not the theme error: {source}"
    );
}

fn workspace_root() -> Option<PathBuf> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.parent()?.parent()?.to_path_buf();
    if root.join("Cargo.toml").is_file() && root.join("crates").is_dir() {
        Some(root)
    } else {
        None
    }
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

/// Returns the public error types of one file with the line and whether the
/// type derives the error derive.
fn error_types(text: &str) -> Vec<(usize, String, bool)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.starts_with("    ") {
            continue;
        }
        let declaration = if let Some(rest) = line.strip_prefix("pub enum ") {
            rest
        } else if let Some(rest) = line.strip_prefix("pub struct ") {
            rest
        } else {
            continue;
        };
        let name: String = declaration
            .chars()
            .take_while(|character| character.is_alphanumeric() || *character == '_')
            .collect();
        if !name.ends_with("Error") {
            continue;
        }
        // The derive sits above the type, with the documentation in between.
        let mut derived = false;
        let mut cursor = index;
        while cursor > 0 {
            cursor -= 1;
            let previous = lines[cursor].trim();
            if previous.starts_with("#[derive(") {
                derived = previous.contains("thiserror::Error");
                break;
            }
            if previous.starts_with("#[") || previous.starts_with("///") || previous.is_empty() {
                continue;
            }
            break;
        }
        found.push((index + 1, name, derived));
    }
    found
}

#[test]
fn every_public_error_type_derives_the_error_derive() {
    let Some(root) = workspace_root() else {
        return;
    };
    let crates = root.join("crates");
    let mut files = Vec::new();
    sources(&crates, &mut files);
    let mut missing = Vec::new();
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for (line, name, derived) in error_types(&text) {
            if !derived {
                missing.push(format!("{}:{line}: {name}", file.display()));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "these error types do not derive the error derive:\n{}",
        missing.join("\n")
    );
}
