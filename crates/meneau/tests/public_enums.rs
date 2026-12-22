//! Every public enum across all workspace crates stays `#[non_exhaustive]`.
//!
//! This reads the source of the sibling crates and checks the property
//! directly, so an enum that loses its `#[non_exhaustive]` fails the build
//! instead of quietly becoming a SemVer breaking change in 1.x releases.

use std::fs;
use std::path::{Path, PathBuf};

/// Declared exhaustive exceptions (currently empty: all public enums are open).
const EXHAUSTIVE: &[(&str, &str)] = &[];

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

/// Returns the public enums of one file with the line and whether the enum
/// carries `#[non_exhaustive]`.
fn public_enums(text: &str) -> Vec<(usize, String, bool)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.starts_with("    ") || !line.starts_with("pub enum ") {
            continue;
        }
        let name: String = line["pub enum ".len()..]
            .chars()
            .take_while(|character| character.is_alphanumeric() || *character == '_')
            .collect();
        let mut open = false;
        let mut cursor = index;
        while cursor > 0 {
            cursor -= 1;
            let candidate = lines[cursor].trim();
            if candidate.starts_with("#[") {
                if candidate.starts_with("#[non_exhaustive]") {
                    open = true;
                    break;
                }
                continue;
            }
            if candidate.starts_with("///") || candidate.starts_with("//") {
                continue;
            }
            break;
        }
        found.push((index + 1, name, open));
    }
    found
}

#[test]
fn every_public_enum_is_open_or_a_declared_exception() {
    let Some(root) = workspace_root() else {
        // The crate was published without its siblings; there is nothing to
        // check.
        return;
    };
    let crates = root.join("crates");
    let mut files = Vec::new();
    sources(&crates, &mut files);

    let mut missing = Vec::new();
    let mut wrongly_open = Vec::new();
    let mut seen = Vec::new();
    for file in &files {
        let text = fs::read_to_string(file).expect("source");
        let crate_name = file
            .strip_prefix(&crates)
            .ok()
            .and_then(|rest| rest.components().next())
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .unwrap_or_default();
        for (line, name, open) in public_enums(&text) {
            let declared = EXHAUSTIVE.contains(&(crate_name.as_str(), name.as_str()));
            if declared {
                seen.push(format!("{crate_name}::{name}"));
                if open {
                    wrongly_open.push(format!(
                        "{crate_name}::{name} at {}:{line} must stay exhaustive",
                        file.display()
                    ));
                }
            } else if !open {
                missing.push(format!(
                    "{crate_name}::{name} at {}:{line} is not #[non_exhaustive]",
                    file.display()
                ));
            }
        }
    }

    assert!(
        missing.is_empty(),
        "public enums that are not open:\n{}",
        missing.join("\n")
    );
    assert!(
        wrongly_open.is_empty(),
        "protocol enums that must stay exhaustive:\n{}",
        wrongly_open.join("\n")
    );
    for (crate_name, name) in EXHAUSTIVE {
        let expected = format!("{crate_name}::{name}");
        assert!(
            seen.contains(&expected),
            "{expected} no longer exists; update the exception list"
        );
    }
}
