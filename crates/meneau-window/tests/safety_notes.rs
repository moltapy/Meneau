//! Every unsafe block in the window layer states why it is sound.
//!
//! The window layer is the only crate that calls platform APIs directly, so
//! each unsafe block has to name the invariant that makes it sound. An
//! unsafe function has to state the same thing about the contract its
//! caller has to meet. The test reads the sources of the crate and fails
//! when a block or a declaration has no note above it.

use std::path::{Path, PathBuf};

/// Every Rust source file of the crate.
fn sources() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut directories = vec![root];
    while let Some(directory) = directories.pop() {
        let entries = std::fs::read_dir(&directory)
            .unwrap_or_else(|e| panic!("{}: {e}", directory.display()));
        for entry in entries {
            let entry = entry.expect("read window source entry");
            let path = entry.path();
            if entry.file_type().expect("read window file type").is_dir() {
                directories.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                files.push(path);
            }
        }
    }
    files.sort();
    assert!(!files.is_empty(), "no window sources found");
    files
}

/// Preserve standalone line comments for the audit. Mask other comments
/// and literals while retaining line numbers, including in raw strings.
fn audit_source(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let rest = &bytes[i..];
        if rest.starts_with(b"//") {
            // The audit reads comments only at the beginning of a trimmed line.
            i += rest.iter().position(|&c| c == b'\n').unwrap_or(rest.len());
            continue;
        } else if rest.starts_with(b"/*") {
            i += 2;
            let mut depth = 1;
            while depth != 0 && i < bytes.len() {
                if bytes[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if rest[0] == b'r' {
            let hashes = rest[1..].iter().take_while(|&&c| c == b'#').count();
            if rest.get(1 + hashes) != Some(&b'"') {
                i += 1;
                continue;
            }
            i += 2 + hashes;
            let end = bytes[i..]
                .windows(1 + hashes)
                .position(|s| s[0] == b'"' && s[1..].iter().all(|&c| c == b'#'));
            i += end.expect("unterminated raw string") + 1 + hashes;
        } else if rest[0] == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            i += 1;
        } else if rest.starts_with(b"'\\") && rest.get(3) == Some(&b'\'') {
            i += 4;
        } else if rest[0] == b'\'' && rest.get(2) == Some(&b'\'') {
            i += 3;
        } else {
            i += 1;
            continue;
        }
        for byte in &mut output[start..i] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    String::from_utf8(output).expect("masked UTF-8 source")
}

/// A note can cover one use. Accept a wrapped assignment between the
/// comment and the block, but never cross an intervening statement.
fn undocumented(text: &str, functions: bool) -> Vec<usize> {
    let text = audit_source(text);
    let lines: Vec<_> = text.lines().map(str::trim).collect();
    let mut missing = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let code = line.split("//").next().unwrap_or_default();
        let mut consumed = false;
        for (offset, _) in code.match_indices("unsafe") {
            let ident = |c: char| c == '_' || c.is_alphanumeric();
            let tail = &code[offset + "unsafe".len()..];
            if code[..offset].ends_with(ident) || tail.starts_with(ident) {
                continue;
            }
            let next = tail.trim_start();
            let next = if next.is_empty() {
                lines.get(index + 1).copied().unwrap_or_default()
            } else {
                next
            };
            let function = next.starts_with("fn ") || next.starts_with("extern ");
            let mut above = lines[..index].iter().rev().copied().peekable();
            if !function
                && above
                    .peek()
                    .is_some_and(|s| s.starts_with("let ") && s.ends_with('='))
            {
                above.next();
            }
            let noted = !consumed
                && above.take_while(|s| s.starts_with("//")).any(|s| {
                    s.strip_prefix("// SAFETY:")
                        .is_some_and(|note| !note.trim().is_empty())
                        || (function && s == "/// # Safety")
                });
            if functions == function && !noted {
                missing.push(index + 1);
            }
            consumed = true;
        }
    }
    missing
}

fn check_notes(functions: bool) {
    let mut missing = Vec::new();
    for file in sources() {
        let text =
            std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        for line in undocumented(&text, functions) {
            missing.push(format!("{}:{line}", file.display()));
        }
    }
    assert!(missing.is_empty(), "missing safety contract: {missing:?}");
}

#[test]
fn every_unsafe_block_has_a_safety_note() {
    check_notes(false);
}

#[test]
fn every_unsafe_function_documents_its_contract() {
    check_notes(true);
}

#[test]
fn comments_cannot_be_reused() {
    let source = "// SAFETY: valid pointer\nlet a =\nunsafe { first() }; unsafe{ second() }";
    assert_eq!(undocumented(source, false), [3]);
    assert_eq!(
        undocumented("// SAFETY: old\nother();\nunsafe\n{}", false),
        [3]
    );
    assert_eq!(
        undocumented("/// # Safety\nunsafe fn a() {}\npub unsafe fn b() {}", true),
        [3]
    );
}

#[test]
fn literals_and_nested_comments_are_not_code_or_safety_notes() {
    let source = r###"let s = "//"; unsafe { first() }
let s = "unsafe { \" ";
let c = '"'; /* unsafe { /* nested */ unsafe fn f() {} */
let s = r##"unsafe {
// SAFETY: fake
"##;
unsafe { second() }
let s = r"//"; unsafe fn unreviewed() {}
"###;
    assert_eq!(undocumented(source, false), [1, 7]);
    assert_eq!(undocumented(source, true), [8]);
}
