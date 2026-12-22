//! Lightweight built-in syntax highlighter for fenced Markdown code blocks.

use meneau_core::TextStyleSpan;
use meneau_theme::Theme;

/// Lightweight built-in syntax highlighter for fenced Markdown code blocks used
/// whenever an application does not supply a Tree-sitter [`Markdown::code_highlighter`].
pub(super) fn default_code_highlight_spans(
    language: &str,
    code: &str,
    theme: Theme,
) -> Vec<TextStyleSpan> {
    let lang = language.trim().to_ascii_lowercase();
    if lang.is_empty() || matches!(lang.as_str(), "text" | "txt" | "plain" | "plaintext") {
        return Vec::new();
    }
    let kw_color = theme.accent;
    let str_color = theme.success;
    let num_color = theme.warning;
    let comment_color = theme.muted;

    let mut spans = Vec::new();
    let bytes = code.as_bytes();
    let mut i = 0usize;
    let hash_comments = matches!(
        lang.as_str(),
        "py" | "python" | "sh" | "bash" | "zsh" | "yaml" | "yml" | "toml" | "rb" | "ruby" | "r"
    );

    while i < bytes.len() {
        // Line comments (`//` or `#`)
        if (bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/'))
            || (hash_comments && bytes[i] == b'#')
        {
            let start = i;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            spans.push(TextStyleSpan {
                range: start..i,
                color: Some(comment_color),
                weight: None,
                italic: Some(true),
                underline: None,
                strikethrough: None,
                background: None,
            });
            continue;
        }
        // Quoted strings
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                let b = bytes[i];
                i += 1;
                if b == quote || b == b'\n' {
                    break;
                }
            }
            spans.push(TextStyleSpan {
                range: start..i,
                color: Some(str_color),
                weight: None,
                italic: None,
                underline: None,
                strikethrough: None,
                background: None,
            });
            continue;
        }
        // Numeric literals
        if bytes[i].is_ascii_digit()
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
        {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            spans.push(TextStyleSpan {
                range: start..i,
                color: Some(num_color),
                weight: None,
                italic: None,
                underline: None,
                strikethrough: None,
                background: None,
            });
            continue;
        }
        // Keywords
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &code[start..i];
            if matches!(
                word,
                "fn" | "pub"
                    | "let"
                    | "mut"
                    | "const"
                    | "struct"
                    | "enum"
                    | "impl"
                    | "trait"
                    | "use"
                    | "mod"
                    | "match"
                    | "if"
                    | "else"
                    | "for"
                    | "while"
                    | "loop"
                    | "return"
                    | "async"
                    | "await"
                    | "def"
                    | "class"
                    | "import"
                    | "from"
                    | "as"
                    | "with"
                    | "try"
                    | "except"
                    | "finally"
                    | "raise"
                    | "yield"
                    | "lambda"
                    | "function"
                    | "var"
                    | "export"
                    | "default"
                    | "interface"
                    | "type"
                    | "new"
                    | "true"
                    | "false"
                    | "None"
                    | "True"
                    | "False"
                    | "null"
                    | "self"
                    | "Self"
                    | "func"
                    | "package"
                    | "select"
                    | "SELECT"
                    | "FROM"
                    | "WHERE"
            ) {
                spans.push(TextStyleSpan {
                    range: start..i,
                    color: Some(kw_color),
                    weight: Some(600),
                    italic: None,
                    underline: None,
                    strikethrough: None,
                    background: None,
                });
            }
            continue;
        }
        i += 1;
    }
    spans
}
