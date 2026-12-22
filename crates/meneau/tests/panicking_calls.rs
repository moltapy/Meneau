//! Guard explicit panicking calls in library sources.
//!
//! The workspace rule is that code outside tests does not call `unwrap`,
//! `expect`, `panic!`, `unreachable!`, `todo!`, `unimplemented!`, or `assert!` except for
//! the documented OPEN entries below. This scans sibling sources for the
//! property directly: a new call fails the build, and the calls that are still
//! open are listed here so the debt cannot grow unnoticed.
//!
//! Test code is whatever a `#[cfg(...)]` attribute gates behind `test`, both
//! an inline block and a module in its own file.
//!
//! Examples and benches are out of scope. They are demonstration code where an
//! `expect` is the idiomatic way to show what a caller has to handle, and a
//! panic there cannot take an application down.

use std::fs;
use std::path::{Path, PathBuf};

/// The calls that panic on purpose, without any whitespace.
///
/// `unwrap_or`, `unwrap_or_else`, and `unwrap_or_default` return a value
/// instead of panicking, so they are not part of the rule. Lines are matched
/// with their whitespace removed, so a space before the parenthesis or around
/// the dot does not hide a call.
const CALLS: &[&str] = &[
    ".unwrap()",
    ".expect(",
    "panic!(",
    "unreachable!(",
    "todo!(",
    "unimplemented!(",
];

/// The calls that are still open, as `(file, trimmed source line)`.
///
/// `file` is relative to `crates/` and uses forward slashes. A listed call
/// that no longer exists fails the test, so fixing one means removing its
/// entry here.
const OPEN: &[(&str, &str)] = &[
    (
        "meneau-core/src/input.rs",
        ".expect(\"chained press has previous click\")",
    ),
    (
        "meneau-core/src/layout.rs",
        "let root = self.root.as_ref().expect(\"layout engine has a root\");",
    ),
    (
        "meneau-core/src/layout.rs",
        "let root = self.root.as_ref().expect(\"layout engine has a root\");",
    ),
    (
        "meneau-core/src/layout.rs",
        "let root = self.root.as_ref().expect(\"layout engine has a root\");",
    ),
    (
        "meneau-core/src/layout.rs",
        "self.layout.as_ref().expect(\"layout was computed\")",
    ),
    (
        "meneau-core/src/layout.rs",
        ".expect(\"layout exists after compute\")",
    ),
    (
        "meneau-core/src/layout.rs",
        ".expect(\"valid Taffy tree\"),",
    ),
    (
        "meneau-core/src/layout.rs",
        "None => taffy.new_leaf(style).expect(\"valid Taffy tree\"),",
    ),
    (
        "meneau-core/src/layout.rs",
        "taffy.add_child(node, child.node).expect(\"valid Taffy tree\");",
    ),
    (
        "meneau-core/src/layout.rs",
        ".expect(\"valid Taffy tree\");",
    ),
    (
        "meneau-core/src/layout.rs",
        ".expect(\"valid Taffy tree\");",
    ),
    (
        "meneau-core/src/layout.rs",
        ".expect(\"valid Taffy tree\");",
    ),
    (
        "meneau-core/src/layout.rs",
        ".expect(\"valid Taffy tree\");",
    ),
    (
        "meneau-core/src/layout.rs",
        "taffy.remove(retained.node).expect(\"valid Taffy tree\");",
    ),
    (
        "meneau-core/src/layout.rs",
        "measurement.expect(\"measurement input requires a handle\");",
    ),
    (
        "meneau-core/src/layout.rs",
        ".expect(\"valid Taffy tree\");",
    ),
    (
        "meneau-core/src/layout.rs",
        ".expect(\"layout exists after compute\");",
    ),
    (
        "meneau-core/src/layout.rs",
        ".expect(\"layout exists after compute\");",
    ),
    (
        "meneau-i18n/src/localizer.rs",
        ".expect(\"the catalog was just pushed\"))",
    ),
    (
        "meneau-ui/src/input/keymap.rs",
        ".expect(\"keymap bindings always contain at least one chord\")",
    ),
    (
        "meneau-ui/src/input/keymap_config.rs",
        "let key = chords.pop().expect(\"binding sequences are non-empty\");",
    ),
];

fn workspace_root() -> Option<PathBuf> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.parent()?.parent()?.to_path_buf();
    if manifest.ends_with("crates/meneau") {
        Some(root)
    } else {
        None
    }
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    line: usize,
}

// Consume one literal or comment, including embedded newlines. A lifetime
// such as 'a has no closing quote and must leave the following code visible.
fn non_code(src: &str) -> Option<usize> {
    if src.starts_with("//") {
        return Some(src.find('\n').unwrap_or(src.len()));
    }
    if let Some(mut tail) = src.strip_prefix("/*") {
        let mut depth = 1;
        while depth > 0 {
            if let Some(rest) = tail.strip_prefix("/*") {
                depth += 1;
                tail = rest;
            } else if let Some(rest) = tail.strip_prefix("*/") {
                depth -= 1;
                tail = rest;
            } else {
                tail = &tail[tail.chars().next().expect("unclosed comment").len_utf8()..];
            }
        }
        return Some(src.len() - tail.len());
    }
    let literal = src.strip_prefix(['b', 'c']).unwrap_or(src);
    let prefix = src.len() - literal.len();
    if let Some(tail) = literal.strip_prefix('r') {
        let raw = tail.trim_start_matches('#');
        if let Some(body) = raw.strip_prefix('"') {
            let end = format!("\"{}", &tail[..tail.len() - raw.len()]);
            return Some(src.len() - body.len() + body.find(&end).expect("raw string") + end.len());
        }
    }
    if let Some(tail) = literal.strip_prefix('\'') {
        if !tail.starts_with('\\') {
            let len = tail.chars().next()?.len_utf8();
            return tail[len..].starts_with('\'').then_some(prefix + len + 2);
        }
    } else if !literal.starts_with('"') {
        return None;
    }
    let mut escaped = false;
    for (offset, byte) in literal.bytes().enumerate().skip(1) {
        if !escaped && byte == literal.as_bytes()[0] {
            return Some(prefix + offset + 1);
        }
        escaped = !escaped && byte == b'\\';
    }
    panic!("unclosed literal");
}

fn tokens(mut src: &str) -> Vec<Token<'_>> {
    let mut line = 1;
    let mut result = Vec::new();
    while let Some(first) = src.chars().next() {
        let size = if first.is_whitespace() {
            first.len_utf8()
        } else if let Some(len) = non_code(src) {
            if first != '/' {
                result.push(Token { text: "\"\"", line });
            }
            len
        } else {
            let word = |c: char| c == '_' || c.is_alphanumeric();
            let len = if word(first) {
                src.len() - src.trim_start_matches(word).len()
            } else {
                first.len_utf8()
            };
            result.push(Token {
                text: &src[..len],
                line,
            });
            len
        };
        line += src[..size].bytes().filter(|&b| b == b'\n').count();
        src = &src[size..];
    }
    result
}

// True is a proof that the expression cannot hold in production. Unknown
// predicates, negations and malformed expressions provide no such proof.
fn gates_on_test(expr: &[Token<'_>]) -> bool {
    let Some((first, rest)) = expr.split_first() else {
        return false;
    };
    if rest.is_empty() {
        return first.text == "test";
    }
    if !matches!(first.text, "all" | "any")
        || rest.len() < 2
        || rest[0].text != "("
        || rest.last().unwrap().text != ")"
    {
        return false;
    }
    let all = first.text == "all";
    let mut required = !all;
    let mut depth = 0usize;
    let mut start = 1;
    for (i, token) in rest.iter().enumerate().skip(1) {
        match token.text {
            "(" => depth += 1,
            "," | ")" if depth == 0 => {
                if start < i {
                    let sub = gates_on_test(&rest[start..i]);
                    required = if all {
                        required || sub
                    } else {
                        required && sub
                    };
                } else if token.text == "," {
                    return false;
                }
                start = i + 1;
            }
            ")" => depth -= 1,
            _ => {}
        }
    }
    start > 1 && start == rest.len() && required
}

struct Scan {
    calls: Vec<(usize, String)>,
    test_modules: Vec<String>,
}

fn group_end(code: &[Token<'_>], start: usize) -> usize {
    let mut depth = 0;
    for (i, token) in code.iter().enumerate().skip(start) {
        match token.text {
            "[" | "{" | "(" => depth += 1,
            "]" | "}" | ")" => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced group at line {}", code[start].line)
}

fn scan(file: &str, text: &str) -> Scan {
    let tokens = tokens(text);
    let at = |i: usize| tokens.get(i).map_or("", |t| t.text);
    let mut test_modules = Vec::new();
    let mut production = Vec::new();
    let mut i = 0;
    let mut test_only = false;
    let mut depth = 0usize;
    while i < tokens.len() {
        let inner = at(i + 1) == "!";
        let bracket = i + 1 + usize::from(inner);
        if at(i) == "#" && at(bracket) == "[" {
            let end = group_end(&tokens, bracket);
            if at(bracket + 1) == "cfg"
                && at(bracket + 2) == "("
                && at(end - 2) == ")"
                && gates_on_test(&tokens[bracket + 3..end - 2])
            {
                if inner && depth == 0 {
                    break;
                }
                test_only = !inner;
            }
            i = end;
        } else if test_only {
            loop {
                match at(i) {
                    "mod" if at(i + 2) == ";" => {
                        test_modules.push(at(i + 1).to_owned());
                        i += 3;
                        break;
                    }
                    ";" => {
                        i += 1;
                        break;
                    }
                    "{" => {
                        i = group_end(&tokens, i);
                        break;
                    }
                    "[" | "(" => i = group_end(&tokens, i),
                    "" => panic!("{file}: incomplete test item"),
                    _ => i += 1,
                }
            }
            test_only = false;
        } else {
            match at(i) {
                "{" => depth += 1,
                "}" => depth = depth.checked_sub(1).expect("unmatched closing brace"),
                _ => {}
            }
            production.push(tokens[i]);
            i += 1;
        }
    }
    assert_eq!(depth, 0, "{file}: unbalanced braces");

    // Preserve the old line-based matching for CALLS. Check assert before
    // removing whitespace so that "return assert!" retains its boundary.
    let lines: Vec<_> = text.lines().collect();
    let mut compact = vec![String::new(); lines.len()];
    let mut calls = Vec::new();
    for token in &production {
        if token.text != "\"\"" {
            compact[token.line - 1].push_str(token.text);
        }
    }
    for (i, line) in compact.iter().enumerate() {
        if CALLS.iter().any(|call| line.contains(call)) {
            calls.push((i + 1, lines[i].trim().to_owned()));
        }
    }
    for call in production.windows(3) {
        if call[0].text == "assert"
            && call[1].text == "!"
            && matches!(call[2].text, "(" | "[" | "{")
        {
            let line = call[0].line;
            calls.push((line, lines[line - 1].trim().to_owned()));
        }
    }
    calls.sort_by_key(|(line, _)| *line);
    Scan {
        calls,
        test_modules,
    }
}

#[test]
fn assert_macro_uses_identifiers_and_spans_lines() {
    let text = r###"
        return assert!(x); std::assert ! { x }
        core::assert
            /* nested /* assert!() */ comment */ ! [x];
        assert_eq!(x,x); assert_ne!(x,y); debug_assert!(x); my_assert!(x);
        // assert!(false)
        let a = r##"quotes " and
            assert!(false)"##;
        let b = "escape \"
            assert!(false)";
        let c = '"'; let d = '\''; assert ! (true);
    "###;
    let lines: Vec<_> = scan("assert.rs", text)
        .calls
        .into_iter()
        .map(|x| x.0)
        .collect();
    assert_eq!(lines, [2, 2, 3, 11]);
}

#[test]
fn only_test_exclusive_cfg_removes_calls() {
    for (condition, production) in [
        ("test", false),
        ("all(test, feature = \"editing\")", false),
        ("all(test,\nany(windows, unix))", false),
        ("any(test, all(unix, test),)", false),
        ("any(windows, test)", true),
        ("any(test, windows)", true),
        ("not(test)", true),
        ("any(all(test, unix), not(test))", true),
        ("feature = \"test\"", true),
        ("unknown(test)", true),
    ] {
        let code = format!(
            "#[cfg({condition})] #[allow(dead_code)]\nfn f() {{ assert!(x); a.unwrap(); }}\n#[cfg({condition})] pub(crate) mod other; fn g() {{ panic!() }}"
        );
        let result = scan("cfg.rs", &code);
        assert_eq!(
            result.calls.len(),
            if production { 3 } else { 1 },
            "{condition}"
        );
        assert_eq!(result.test_modules.is_empty(), production, "{condition}");
    }
}

#[test]
fn whitespace_does_not_hide_a_panicking_call() {
    let source = concat!(
        "fn a(x: Option<u8>) -> u8 {\n",
        "    x.expect (\"m\")\n",
        "}\n",
        "fn b(x: Option<u8>) -> u8 {\n",
        "    x . unwrap ()\n",
        "}\n",
        "fn c() {\n",
        "    panic ! (\"no\")\n",
        "}\n",
    );

    let lines: Vec<usize> = scan("sample.rs", source)
        .calls
        .iter()
        .map(|(line, _)| *line)
        .collect();
    assert_eq!(lines, vec![2, 5, 8]);
}

#[test]
fn the_unwraps_that_return_a_value_are_not_reported() {
    let source = concat!(
        "fn a(x: Option<u8>) -> u8 {\n",
        "    x.unwrap_or(0) + x.unwrap_or_else(|| 1) + x.unwrap_or_default()\n",
        "}\n",
        "#[cfg(test)]\n",
        "mod tests {\n",
        "    fn b(x: Option<u8>) -> u8 {\n",
        "        x.unwrap()\n",
        "    }\n",
        "}\n",
    );

    assert!(scan("sample.rs", source).calls.is_empty());
}

#[test]
fn production_code_does_not_panic_on_purpose() {
    let Some(root) = workspace_root() else {
        // The crate was published without its siblings; there is nothing to
        // check.
        return;
    };
    let crates = root.join("crates");
    let mut files = Vec::new();
    for entry in fs::read_dir(&crates).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_dir() {
            continue;
        }
        let src = path.join("src");
        if path.join("Cargo.toml").is_file() || src.is_dir() {
            assert!(src.join("lib.rs").is_file(), "missing {}", src.display());
            sources(&src, &mut files);
        }
    }

    let mut scans = Vec::new();
    let mut test_only = Vec::new();
    for file in &files {
        let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let relative = file
            .strip_prefix(&crates)
            .map(|rest| rest.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let scan = scan(&relative, &text);
        let (parent, name) = relative.rsplit_once('/').unwrap();
        let directory = match name {
            "lib.rs" | "mod.rs" | "main.rs" => parent,
            _ => relative.strip_suffix(".rs").unwrap(),
        };
        for module in &scan.test_modules {
            let sibling = format!("{directory}/{module}.rs");
            let nested = format!("{directory}/{module}/mod.rs");
            assert!(
                crates.join(&sibling).is_file() || crates.join(&nested).is_file(),
                "missing {module} in {directory}"
            );
            test_only.extend([sibling, nested]);
        }
        scans.push((relative, scan.calls));
    }

    let mut open: Vec<(String, String)> = OPEN
        .iter()
        .map(|(file, line)| ((*file).to_string(), (*line).to_string()))
        .collect();
    let mut unexpected = Vec::new();
    for (relative, calls) in &scans {
        if test_only.contains(relative) {
            continue;
        }
        for (line, source) in calls {
            let position = open.iter().position(|(known_file, known_line)| {
                known_file == relative && known_line == source
            });
            match position {
                Some(index) => {
                    open.swap_remove(index);
                }
                None => unexpected.push(format!("{relative}:{line}: {source}")),
            }
        }
    }

    assert!(
        unexpected.is_empty(),
        "panicking calls outside test code that are not listed in OPEN:\n{}",
        unexpected.join("\n")
    );
    assert!(
        open.is_empty(),
        "these calls are listed in OPEN but no longer exist; remove them:\n{}",
        open.iter()
            .map(|(file, line)| format!("{file}: {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
