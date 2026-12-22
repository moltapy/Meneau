//! CommonMark/GFM block and inline Markdown parser with single-document caching.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use meneau_core::Color;

use super::html::parse_inline_html;
use super::math::parse_inline_dollar_math;

/// Column alignment parsed from a GFM Markdown table delimiter row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TableAlignment {
    /// Left-aligned (`---` or `:---`).
    Left,
    /// Center-aligned (`:---:`).
    Center,
    /// Right-aligned (`---:`).
    Right,
}

/// Block-level AST produced by parsing Markdown source.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MarkdownBlock {
    /// ATX heading (`level` in `1..=6`).
    Heading {
        /// Heading level (`1..=6`).
        level: u8,
        /// Inline spans forming the heading text.
        spans: Vec<InlineToken>,
    },
    /// Normal paragraph.
    Paragraph(Vec<InlineToken>),
    /// Fenced code block.
    CodeBlock {
        /// Optional language tag after opening fence.
        language: Option<String>,
        /// Raw code body.
        code: String,
    },
    /// Blockquote containing inline spans.
    BlockQuote(Vec<InlineToken>),
    /// List item (`marker` is `"•"` for unordered or `"1."` for ordered).
    ListItem {
        /// Display marker (bullet or number).
        marker: String,
        /// Inline spans forming the item body.
        spans: Vec<InlineToken>,
    },
    /// GFM pipe-delimited table.
    Table {
        /// Header cells parsed as inline tokens.
        headers: Vec<Vec<InlineToken>>,
        /// Per-column horizontal alignment.
        alignments: Vec<TableAlignment>,
        /// Body rows; each row has the same column count as `headers`.
        rows: Vec<Vec<Vec<InlineToken>>>,
    },
    /// Display LaTeX math block (`$$ ... $$` or `\[ ... \]`).
    MathBlock(String),
    /// Horizontal thematic break.
    Rule,
}

/// Inline formatting token extracted from Markdown text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InlineToken {
    /// Plain text.
    Text(String),
    /// Bold text (`**...**` or `__...__`).
    Bold(String),
    /// Italic text (`*...*` or `_..._`).
    Italic(String),
    /// Monospace inline code (`` `...` ``).
    Code(String),
    /// Struck-through text (`~~...~~`).
    Strikethrough(String),
    /// Inline LaTeX math (`$...$` or `\(...\)`).
    Math(String),
    /// Inline HTML styled run (e.g. `<span style="color:#B4553A">...</span>`, `<u>`, `<mark>`).
    Styled {
        /// Visible text content.
        text: String,
        /// Optional foreground color override.
        color: Option<Color>,
        /// Optional background highlight color override.
        bg: Option<Color>,
        /// Bold font weight.
        bold: bool,
        /// Italic style.
        italic: bool,
        /// Underline decoration.
        underline: bool,
        /// Strikethrough decoration.
        strikethrough: bool,
    },
    /// Clickable link (`[label](url)`).
    Link {
        /// Visible link text.
        label: String,
        /// Link target URL.
        url: String,
    },
}

/// Cached variant of [`parse_markdown_blocks`] so repeated renders of the same
/// document (for example during smooth scrolling) avoid re-parsing Markdown on
/// every frame.
pub(super) fn parse_markdown_blocks_cached(source: &str) -> Arc<Vec<MarkdownBlock>> {
    struct CachedDoc {
        hash: u64,
        source: String,
        blocks: Arc<Vec<MarkdownBlock>>,
    }

    const MAX_CACHED_DOCS: usize = 128;

    thread_local! {
        static CACHE: RefCell<Vec<CachedDoc>> = const { RefCell::new(Vec::new()) };
    }

    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    let hash = hasher.finish();

    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(pos) = cache
            .iter()
            .position(|entry| entry.hash == hash && entry.source == source)
        {
            let entry = cache.remove(pos);
            let blocks = Arc::clone(&entry.blocks);
            cache.push(entry);
            return blocks;
        }
        let blocks = Arc::new(parse_markdown_blocks(source));
        if cache.len() >= MAX_CACHED_DOCS {
            cache.remove(0);
        }
        cache.push(CachedDoc {
            hash,
            source: source.to_owned(),
            blocks: Arc::clone(&blocks),
        });
        blocks
    })
}

/// Parses a Markdown document into [`MarkdownBlock`]s.
pub fn parse_markdown_blocks(source: &str) -> Vec<MarkdownBlock> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block: ```lang
        if let Some(rest) = trimmed.strip_prefix("```") {
            let language = {
                let lang = rest.trim();
                (!lang.is_empty()).then(|| lang.to_owned())
            };
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                if lines[i].trim().starts_with("```") {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MarkdownBlock::CodeBlock {
                language,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Display LaTeX math block: $$ ... $$ or \[ ... \]
        if let Some(after_open) = trimmed.strip_prefix("$$") {
            let after_trimmed = after_open.trim();
            if let Some(single) = after_trimmed.strip_suffix("$$")
                && !after_trimmed.is_empty()
            {
                blocks.push(MarkdownBlock::MathBlock(single.trim().to_owned()));
                i += 1;
                continue;
            }
            i += 1;
            let mut math_lines = Vec::new();
            if !after_trimmed.is_empty() {
                math_lines.push(after_trimmed);
            }
            while i < lines.len() {
                let cur = lines[i].trim();
                if let Some(before) = cur.strip_suffix("$$") {
                    if !before.trim().is_empty() {
                        math_lines.push(before.trim());
                    }
                    i += 1;
                    break;
                }
                math_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MarkdownBlock::MathBlock(
                math_lines.join("\n").trim().to_owned(),
            ));
            continue;
        }
        if let Some(after_open) = trimmed.strip_prefix(r"\[") {
            let after_trimmed = after_open.trim();
            if let Some(single) = after_trimmed.strip_suffix(r"\]")
                && !after_trimmed.is_empty()
            {
                blocks.push(MarkdownBlock::MathBlock(single.trim().to_owned()));
                i += 1;
                continue;
            }
            i += 1;
            let mut math_lines = Vec::new();
            if !after_trimmed.is_empty() {
                math_lines.push(after_trimmed);
            }
            while i < lines.len() {
                let cur = lines[i].trim();
                if let Some(before) = cur.strip_suffix(r"\]") {
                    if !before.trim().is_empty() {
                        math_lines.push(before.trim());
                    }
                    i += 1;
                    break;
                }
                math_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MarkdownBlock::MathBlock(
                math_lines.join("\n").trim().to_owned(),
            ));
            continue;
        }

        // Horizontal rule: --- / *** / ___
        if is_horizontal_rule(trimmed) {
            blocks.push(MarkdownBlock::Rule);
            i += 1;
            continue;
        }

        // ATX Heading: # .. ######
        if let Some((level, content)) = parse_heading(trimmed) {
            blocks.push(MarkdownBlock::Heading {
                level,
                spans: parse_inline_tokens(content),
            });
            i += 1;
            continue;
        }

        // Blockquote: > ...
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let current = lines[i].trim();
                if let Some(rest) = current.strip_prefix('>') {
                    quote_lines.push(rest.trim_start());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::BlockQuote(parse_inline_tokens(
                &join_soft_wrapped_lines(&quote_lines),
            )));
            continue;
        }

        // Unordered list item: - / * / + (joining soft-wrapped continuation lines)
        if let Some(rest) = parse_unordered_list(trimmed) {
            let mut item_lines = vec![rest];
            i += 1;
            while i < lines.len() {
                let current = lines[i].trim();
                if is_list_item_boundary(&lines, i, current) {
                    break;
                }
                item_lines.push(current);
                i += 1;
            }
            blocks.push(MarkdownBlock::ListItem {
                marker: "•".to_owned(),
                spans: parse_inline_tokens(&join_soft_wrapped_lines(&item_lines)),
            });
            continue;
        }

        // Ordered list item: 1. ... (joining soft-wrapped continuation lines)
        if let Some((marker, rest)) = parse_ordered_list(trimmed) {
            let mut item_lines = vec![rest];
            i += 1;
            while i < lines.len() {
                let current = lines[i].trim();
                if is_list_item_boundary(&lines, i, current) {
                    break;
                }
                item_lines.push(current);
                i += 1;
            }
            blocks.push(MarkdownBlock::ListItem {
                marker,
                spans: parse_inline_tokens(&join_soft_wrapped_lines(&item_lines)),
            });
            continue;
        }

        // GFM table: header row + delimiter row + 0..N body rows.
        if let Some((headers_raw, alignments)) = parse_table_header(&lines, i) {
            let col_count = headers_raw.len();
            let headers = headers_raw
                .into_iter()
                .map(|cell| parse_inline_tokens(&cell))
                .collect();
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let current = lines[i].trim();
                if current.is_empty()
                    || current.starts_with("```")
                    || is_horizontal_rule(current)
                    || parse_heading(current).is_some()
                    || current.starts_with('>')
                {
                    break;
                }
                let Some(mut cells) = split_table_cells(current) else {
                    break;
                };
                cells.truncate(col_count);
                while cells.len() < col_count {
                    cells.push(String::new());
                }
                rows.push(
                    cells
                        .into_iter()
                        .map(|cell| parse_inline_tokens(&cell))
                        .collect(),
                );
                i += 1;
            }
            blocks.push(MarkdownBlock::Table {
                headers,
                alignments,
                rows,
            });
            continue;
        }

        // Paragraph: join consecutive non-block lines.
        let mut para_lines = Vec::new();
        while i < lines.len() {
            let current = lines[i].trim();
            if current.is_empty()
                || current.starts_with("```")
                || current.starts_with("$$")
                || current.starts_with(r"\[")
                || is_horizontal_rule(current)
                || parse_heading(current).is_some()
                || current.starts_with('>')
                || parse_unordered_list(current).is_some()
                || interrupts_paragraph_as_ordered_list(current)
                || parse_table_header(&lines, i).is_some()
            {
                break;
            }
            para_lines.push(current);
            i += 1;
        }
        if !para_lines.is_empty() {
            blocks.push(MarkdownBlock::Paragraph(parse_inline_tokens(
                &join_soft_wrapped_lines(&para_lines),
            )));
        }
    }

    blocks
}

fn is_list_item_boundary(lines: &[&str], index: usize, trimmed: &str) -> bool {
    trimmed.is_empty()
        || trimmed.starts_with("```")
        || trimmed.starts_with("$$")
        || trimmed.starts_with(r"\[")
        || is_horizontal_rule(trimmed)
        || parse_heading(trimmed).is_some()
        || trimmed.starts_with('>')
        || parse_unordered_list(trimmed).is_some()
        || parse_ordered_list(trimmed).is_some()
        || parse_table_header(lines, index).is_some()
}

fn is_cjk_or_fullwidth(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
    )
}

fn join_soft_wrapped_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    for segment in lines {
        let piece = segment.trim();
        if piece.is_empty() {
            continue;
        }
        if !out.is_empty() {
            let prev_cjk = out.chars().next_back().is_some_and(is_cjk_or_fullwidth);
            let next_cjk = piece.chars().next().is_some_and(is_cjk_or_fullwidth);
            if !(prev_cjk && next_cjk) {
                out.push(' ');
            }
        }
        out.push_str(piece);
    }
    out
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let mut chars = trimmed.chars().filter(|c| !c.is_whitespace());
    let Some(first) = chars.next() else {
        return false;
    };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    let mut count = 1usize;
    for ch in chars {
        if ch != first {
            return false;
        }
        count += 1;
    }
    count >= 3
}

fn parse_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if rest.is_empty() {
        return Some((hashes as u8, ""));
    }
    let rest = rest.strip_prefix(' ')?;
    Some((hashes as u8, rest.trim()))
}

fn parse_unordered_list(trimmed: &str) -> Option<&str> {
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))?;
    Some(rest.trim())
}

fn parse_ordered_list(trimmed: &str) -> Option<(String, &str)> {
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 4 {
        return None;
    }
    let after = trimmed.get(digits..)?;
    let rest = after.strip_prefix(". ")?;
    let marker = format!("{}.", &trimmed[..digits]);
    Some((marker, rest.trim()))
}

/// Returns whether `trimmed` starts an ordered list item that may interrupt a
/// running paragraph.
///
/// CommonMark only lets a list interrupt a paragraph when it starts at `1.`
/// and the item is not empty. A later number such as `2024.` stays part of the
/// paragraph ("Version 2024. shipped..."), which is why the general
/// [`parse_ordered_list`] rule is not enough here.
fn interrupts_paragraph_as_ordered_list(trimmed: &str) -> bool {
    matches!(parse_ordered_list(trimmed), Some((ref marker, rest)) if marker == "1." && !rest.is_empty())
}

/// Splits a pipe-delimited GFM table row into trimmed cells, preserving
/// escaped pipes (`\|`) and pipes inside inline backtick code spans.
fn split_table_cells(trimmed: &str) -> Option<Vec<String>> {
    if !trimmed.contains('|') {
        return None;
    }
    let body = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let body = if body.ends_with('|') && !body.ends_with(r"\|") {
        &body[..body.len() - 1]
    } else {
        body
    };

    let mut cells = Vec::new();
    let mut current = String::new();
    let mut in_code = false;
    let mut escaped = false;
    let mut saw_pipe = trimmed.starts_with('|') || trimmed.ends_with('|');

    for ch in body.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && !in_code {
            escaped = true;
            continue;
        }
        if ch == '`' {
            in_code = !in_code;
            current.push(ch);
            continue;
        }
        if ch == '|' && !in_code {
            saw_pipe = true;
            cells.push(current.trim().to_owned());
            current.clear();
            continue;
        }
        current.push(ch);
    }
    if escaped {
        current.push('\\');
    }
    cells.push(current.trim().to_owned());

    if !saw_pipe || cells.is_empty() {
        return None;
    }
    Some(cells)
}

fn parse_table_delimiter(trimmed: &str) -> Option<Vec<TableAlignment>> {
    let cells = split_table_cells(trimmed)?;
    let mut alignments = Vec::with_capacity(cells.len());
    for cell in cells {
        let s = cell.trim();
        if s.is_empty() {
            return None;
        }
        let left = s.starts_with(':');
        let right = s.ends_with(':');
        let inner = s
            .strip_prefix(':')
            .unwrap_or(s)
            .strip_suffix(':')
            .unwrap_or_else(|| s.strip_prefix(':').unwrap_or(s));
        if inner.is_empty() || !inner.bytes().all(|b| b == b'-') {
            return None;
        }
        let align = match (left, right) {
            (true, true) => TableAlignment::Center,
            (false, true) => TableAlignment::Right,
            _ => TableAlignment::Left,
        };
        alignments.push(align);
    }
    Some(alignments)
}

fn parse_table_header(lines: &[&str], index: usize) -> Option<(Vec<String>, Vec<TableAlignment>)> {
    let header_line = lines.get(index)?.trim();
    let delim_line = lines.get(index + 1)?.trim();
    let headers = split_table_cells(header_line)?;
    let alignments = parse_table_delimiter(delim_line)?;
    if headers.is_empty() || headers.len() != alignments.len() {
        return None;
    }
    Some((headers, alignments))
}

pub(super) fn inline_tokens_char_len(tokens: &[InlineToken]) -> usize {
    tokens
        .iter()
        .map(|tok| match tok {
            InlineToken::Text(s)
            | InlineToken::Bold(s)
            | InlineToken::Italic(s)
            | InlineToken::Code(s)
            | InlineToken::Strikethrough(s)
            | InlineToken::Math(s) => s.chars().count(),
            InlineToken::Styled { text, .. } => text.chars().count(),
            InlineToken::Link { label, .. } => label.chars().count(),
        })
        .sum()
}

/// Finds a closing emphasis run for `delim` and returns `(content_end, closer_len)`.
///
/// `content_end` is the byte offset inside `haystack` where the emphasised content
/// stops; `closer_len` is the number of delimiter bytes that close the span.
/// When the run is longer than the delimiter an author wrote (the `***` that ends
/// `**bold and *italic***`), the extra delimiters stay inside the content as
/// literal text. Without this a longer run stranded a stray `Text("*")` token
/// after the span instead of closing it once.
fn find_closing_run(haystack: &str, delim: char, min_run: usize) -> Option<(usize, usize)> {
    debug_assert!(delim.is_ascii(), "emphasis delimiters are ASCII");
    let needle = delim as u8;
    let bytes = haystack.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != needle {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i] == needle {
            i += 1;
        }
        let run = i - start;
        if run >= min_run {
            return Some((start + run - min_run, min_run));
        }
    }
    None
}

/// Parses inline Markdown spans (`**bold**`, `*italic*`, `` `code` ``,
/// `~~strike~~`, and `[label](url)`).
pub fn parse_inline_tokens(input: &str) -> Vec<InlineToken> {
    let mut tokens = Vec::new();
    let mut plain = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    let flush_plain = |plain: &mut String, tokens: &mut Vec<InlineToken>| {
        if !plain.is_empty() {
            tokens.push(InlineToken::Text(std::mem::take(plain)));
        }
    };

    while i < bytes.len() {
        let rest = &input[i..];

        // Inline code: `...`
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
            && end > 0
        {
            flush_plain(&mut plain, &mut tokens);
            tokens.push(InlineToken::Code(after[..end].to_owned()));
            i += 1 + end + 1;
            continue;
        }

        // Inline HTML tags: <span style="...">...</span>, <b>, <i>, <u>, <s>, <mark>, <code>, <a>, <sub>, <sup>, <br>
        if rest.starts_with('<')
            && let Some((consumed, html_tokens)) = parse_inline_html(rest)
        {
            flush_plain(&mut plain, &mut tokens);
            tokens.extend(html_tokens);
            i += consumed;
            continue;
        }

        // Inline LaTeX math: \(...\)
        if let Some(after) = rest.strip_prefix(r"\(")
            && let Some(end) = after.find(r"\)")
            && end > 0
        {
            flush_plain(&mut plain, &mut tokens);
            tokens.push(InlineToken::Math(after[..end].trim().to_owned()));
            i += 2 + end + 2;
            continue;
        }

        // Escaped literal dollar: \$ -> $
        if rest.starts_with(r"\$") {
            plain.push('$');
            i += 2;
            continue;
        }

        // Inline LaTeX math: $...$ (skipping currency like $100)
        if rest.starts_with('$')
            && !rest.starts_with("$$")
            && let Some((consumed, expr)) = parse_inline_dollar_math(rest)
        {
            flush_plain(&mut plain, &mut tokens);
            tokens.push(InlineToken::Math(expr));
            i += consumed;
            continue;
        }

        // Bold: **...** or __...__
        if let Some(delim) = rest
            .starts_with("**")
            .then_some('*')
            .or_else(|| rest.starts_with("__").then_some('_'))
            && let Some(after) = rest.get(2..)
            && let Some((end, closer)) = find_closing_run(after, delim, 2)
            && end > 0
        {
            flush_plain(&mut plain, &mut tokens);
            tokens.push(InlineToken::Bold(after[..end].to_owned()));
            i += 2 + end + closer;
            continue;
        }

        // Strikethrough: ~~...~~
        if let Some(after) = rest.strip_prefix("~~")
            && let Some((end, closer)) = find_closing_run(after, '~', 2)
            && end > 0
        {
            flush_plain(&mut plain, &mut tokens);
            tokens.push(InlineToken::Strikethrough(after[..end].to_owned()));
            i += 2 + end + closer;
            continue;
        }

        // Link: [label](url)
        if let Some(after_open) = rest.strip_prefix('[')
            && let Some(close_bracket) = after_open.find("](")
        {
            let label = &after_open[..close_bracket];
            let url_part = &after_open[close_bracket + 2..];
            if let Some(close_paren) = url_part.find(')')
                && !label.is_empty()
                && close_paren > 0
            {
                flush_plain(&mut plain, &mut tokens);
                tokens.push(InlineToken::Link {
                    label: label.to_owned(),
                    url: url_part[..close_paren].to_owned(),
                });
                i += 1 + close_bracket + 2 + close_paren + 1;
                continue;
            }
        }

        // Italic: *...* or _..._
        if let Some(delim) = rest
            .starts_with('*')
            .then_some('*')
            .or_else(|| rest.starts_with('_').then_some('_'))
            && let Some(after) = rest.get(1..)
            && let Some((end, closer)) = find_closing_run(after, delim, 1)
            && end > 0
        {
            flush_plain(&mut plain, &mut tokens);
            tokens.push(InlineToken::Italic(after[..end].to_owned()));
            i += 1 + end + closer;
            continue;
        }

        // Advance one UTF-8 scalar character safely.
        if let Some(ch) = rest.chars().next() {
            plain.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    flush_plain(&mut plain, &mut tokens);
    tokens
}
