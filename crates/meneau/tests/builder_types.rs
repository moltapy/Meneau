//! A builder type cannot be forgotten.
//!
//! A builder method takes the type by value and hands the same type back.
//! Calling one and dropping the result loses the configuration the call was
//! meant to apply, so every public type with such a method carries
//! `#[must_use]`. This reads the source of the sibling crates and checks the
//! property directly, so a new builder that forgets the attribute fails the
//! build instead of quietly losing a configuration.

use std::fs;
use std::path::{Path, PathBuf};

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

/// The name in an `impl` header, without its generics or trait.
fn impl_target(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("impl")?;
    if rest.starts_with('<') {
        return None;
    }
    let rest = rest.trim_start();
    let end = rest
        .find(|character: char| !(character.is_alphanumeric() || character == '_'))
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    Some(&rest[..end])
}

/// The name of a public type declaration.
///
/// A struct and an enum can both carry builder methods, so both count.
fn type_name(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    for prefix in ["pub struct ", "pub enum "] {
        let Some(rest) = trimmed.strip_prefix(prefix) else {
            continue;
        };
        let end = rest
            .find(|character: char| !(character.is_alphanumeric() || character == '_'))
            .unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        return Some(&rest[..end]);
    }
    None
}

/// Whether the declaration above `index` carries `#[must_use]`.
fn carries_must_use(lines: &[&str], index: usize) -> bool {
    let mut cursor = index;
    while cursor > 0 {
        cursor -= 1;
        let candidate = lines[cursor].trim();
        if candidate.starts_with("#[") {
            if candidate.starts_with("#[must_use") {
                return true;
            }
            continue;
        }
        if candidate.starts_with("///") || candidate.starts_with("//") {
            continue;
        }
        break;
    }
    false
}

/// The signature of the method that starts on `index`, with its newlines and
/// indentation collapsed into single spaces.
///
/// rustfmt wraps a signature with three or more parameters across several
/// lines, so `-> Self` is often not on the line that starts the method. The
/// signature ends where the body opens, or at the semicolon of a declaration
/// without a body.
fn signature(lines: &[&str], index: usize) -> Option<String> {
    let first = lines[index].trim();
    if !first.starts_with("pub fn ") && !first.starts_with("pub const fn ") {
        return None;
    }
    let mut signature = String::from(first);
    let mut cursor = index;
    while !signature.contains('{') && !signature.ends_with(';') && cursor + 1 < lines.len() {
        cursor += 1;
        signature.push(' ');
        signature.push_str(lines[cursor].trim());
    }
    Some(signature)
}

/// Whether the method takes the type by value and returns it.
fn is_builder_method(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.starts_with("pub fn ") && !trimmed.starts_with("pub const fn ") {
        return false;
    }
    let Some(open) = trimmed.find('(') else {
        return false;
    };
    let Some(close) = trimmed[open..].find(')').map(|offset| open + offset) else {
        return false;
    };
    let arguments = &trimmed[open + 1..close];
    if !arguments.contains("self") {
        return false;
    }
    if arguments.contains("&self") || arguments.contains("&mut self") {
        return false;
    }
    trimmed.contains("-> Self")
}

#[test]
fn a_wrapped_signature_still_counts_as_a_builder_method() {
    let lines = [
        "impl Div {",
        "    pub fn on_click(",
        "        self,",
        "        handler: impl FnOnce(),",
        "    ) -> Self {",
        "        self",
        "    }",
        "}",
    ];

    let joined = signature(&lines, 1).expect("a method starts on that line");
    assert!(is_builder_method(&joined));
    assert!(is_builder_method(
        "pub fn width(self, value: f32) -> Self {"
    ));
    assert!(!is_builder_method("pub fn width(&self) -> Self {"));
    assert!(!is_builder_method("pub fn width(self) -> f32 {"));
    assert!(signature(&lines, 0).is_none());
}

#[test]
fn every_public_builder_type_is_must_use() {
    let Some(root) = workspace_root() else {
        // The crate was published without its siblings; there is nothing to
        // check.
        return;
    };
    let crates = root.join("crates");
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(&crates) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let src = path.join("src");
        if src.is_dir() {
            sources(&src, &mut files);
        }
    }

    // The types that carry a builder method, and where they were seen.
    let mut builders: Vec<(String, String)> = Vec::new();
    let mut annotated: Vec<String> = Vec::new();
    for file in &files {
        let text = fs::read_to_string(file).expect("source");
        let crate_name = file
            .strip_prefix(&crates)
            .ok()
            .and_then(|rest| rest.components().next())
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let mut current: Option<String> = None;
        for (index, line) in lines.iter().enumerate() {
            if line.starts_with('}') {
                current = None;
                continue;
            }
            if let Some(name) = type_name(line) {
                let qualified = format!("{crate_name}::{name}");
                if carries_must_use(&lines, index) {
                    annotated.push(qualified);
                }
                continue;
            }
            if let Some(target) = impl_target(line) {
                current = Some(target.to_string());
                continue;
            }
            if let Some(signature) = signature(&lines, index)
                && is_builder_method(&signature)
                && let Some(target) = current.clone()
            {
                builders.push((
                    format!("{crate_name}::{target}"),
                    file.display().to_string(),
                ));
            }
        }
    }

    let mut missing: Vec<String> = Vec::new();
    for (name, file) in &builders {
        if !annotated.contains(name) {
            missing.push(format!("{name} in {file}"));
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "builder types that are not #[must_use]:\n{}",
        missing.join("\n")
    );
}
