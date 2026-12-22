//! Safe inline HTML subset (`<span>`, `<b>`, `<i>`, `<u>`, `<br>`, etc.) and CSS color parsing.

use meneau_core::Color;

use super::math::{to_unicode_subscript, to_unicode_superscript};
use super::parser::{InlineToken, parse_inline_tokens};

// ---------------------------------------------------------------------------
// Inline HTML parser (`<span style="color:#...">`, `<b>`, `<i>`, `<u>`, etc.)
// ---------------------------------------------------------------------------

pub(super) fn parse_inline_html(input: &str) -> Option<(usize, Vec<InlineToken>)> {
    let rest = input.strip_prefix('<')?;
    let gt = rest.find('>')?;
    let open_inner = rest[..gt].trim();
    if open_inner.is_empty() || open_inner.starts_with('/') {
        return None;
    }

    // Self-closing `<br>` / `<br/>` / `<br />`
    let tag_end = open_inner
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(open_inner.len());
    let tag_name = open_inner[..tag_end].to_ascii_lowercase();
    if tag_name == "br" {
        return Some((1 + gt + 1, vec![InlineToken::Text("\n".to_owned())]));
    }

    let supported = matches!(
        tag_name.as_str(),
        "span"
            | "b"
            | "strong"
            | "i"
            | "em"
            | "u"
            | "s"
            | "del"
            | "strike"
            | "code"
            | "mark"
            | "font"
            | "sub"
            | "sup"
            | "a"
            | "small"
    );
    if !supported {
        return None;
    }

    let attrs = open_inner[tag_end..].trim();
    let after_open = &input[1 + gt + 1..];
    // Find matching closing `</tag>` handling nested tags of the same name.
    let close_offset = find_matching_html_close(after_open, &tag_name)?;
    let inner_content = &after_open[..close_offset.0];
    let total_consumed = (1 + gt + 1) + close_offset.1;

    if tag_name == "a" {
        let href = extract_html_attr(attrs, "href").unwrap_or_default();
        let label = strip_html_tags_plain(inner_content);
        if !href.is_empty() && !label.is_empty() {
            return Some((total_consumed, vec![InlineToken::Link { label, url: href }]));
        }
    }
    if tag_name == "code" {
        return Some((
            total_consumed,
            vec![InlineToken::Code(decode_html_entities(inner_content))],
        ));
    }
    if tag_name == "sup" {
        let plain = decode_html_entities(&strip_html_tags_plain(inner_content));
        return Some((
            total_consumed,
            vec![InlineToken::Text(to_unicode_superscript(&plain))],
        ));
    }
    if tag_name == "sub" {
        let plain = decode_html_entities(&strip_html_tags_plain(inner_content));
        return Some((
            total_consumed,
            vec![InlineToken::Text(to_unicode_subscript(&plain))],
        ));
    }

    let mut color: Option<Color> = None;
    let mut bg: Option<Color> = None;
    let mut bold = matches!(tag_name.as_str(), "b" | "strong");
    let mut italic = matches!(tag_name.as_str(), "i" | "em");
    let mut underline = tag_name == "u";
    let mut strikethrough = matches!(tag_name.as_str(), "s" | "del" | "strike");

    if tag_name == "mark" {
        bg = Some(Color::rgba(235, 198, 92, 68));
    }
    if let Some(c_attr) = extract_html_attr(attrs, "color") {
        color = parse_css_color(&c_attr);
    }
    if let Some(style_attr) = extract_html_attr(attrs, "style") {
        for decl in style_attr.split(';') {
            let Some((prop, val)) = decl.split_once(':') else {
                continue;
            };
            let prop = prop.trim().to_ascii_lowercase();
            let val = val.trim();
            match prop.as_str() {
                "color" => {
                    if let Some(c) = parse_css_color(val) {
                        color = Some(c);
                    }
                }
                "background" | "background-color" => {
                    if let Some(c) = parse_css_color(val) {
                        bg = Some(c);
                    }
                }
                "font-weight" => {
                    if val.eq_ignore_ascii_case("bold")
                        || val.parse::<u16>().is_ok_and(|w| w >= 600)
                    {
                        bold = true;
                    }
                }
                "font-style" => {
                    if val.eq_ignore_ascii_case("italic") || val.eq_ignore_ascii_case("oblique") {
                        italic = true;
                    }
                }
                "text-decoration" | "text-decoration-line" => {
                    let lv = val.to_ascii_lowercase();
                    if lv.contains("underline") {
                        underline = true;
                    }
                    if lv.contains("line-through") {
                        strikethrough = true;
                    }
                }
                _ => {}
            }
        }
    }

    let inner_tokens = parse_inline_tokens(inner_content);
    let mut out = Vec::with_capacity(inner_tokens.len().max(1));
    for tok in inner_tokens {
        match tok {
            InlineToken::Text(t) => out.push(InlineToken::Styled {
                text: decode_html_entities(&t),
                color,
                bg,
                bold,
                italic,
                underline,
                strikethrough,
            }),
            InlineToken::Bold(t) => out.push(InlineToken::Styled {
                text: decode_html_entities(&t),
                color,
                bg,
                bold: true,
                italic,
                underline,
                strikethrough,
            }),
            InlineToken::Italic(t) => out.push(InlineToken::Styled {
                text: decode_html_entities(&t),
                color,
                bg,
                bold,
                italic: true,
                underline,
                strikethrough,
            }),
            InlineToken::Strikethrough(t) => out.push(InlineToken::Styled {
                text: decode_html_entities(&t),
                color,
                bg,
                bold,
                italic,
                underline,
                strikethrough: true,
            }),
            InlineToken::Styled {
                text: t,
                color: ic,
                bg: ibg,
                bold: ib,
                italic: ii,
                underline: iu,
                strikethrough: is_,
            } => out.push(InlineToken::Styled {
                text: t,
                color: ic.or(color),
                bg: ibg.or(bg),
                bold: ib || bold,
                italic: ii || italic,
                underline: iu || underline,
                strikethrough: is_ || strikethrough,
            }),
            other => out.push(other),
        }
    }
    Some((total_consumed, out))
}

fn find_matching_html_close(haystack: &str, tag_name: &str) -> Option<(usize, usize)> {
    let bytes = haystack.as_bytes();
    let mut i = 0usize;
    let mut depth = 1usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rest = &haystack[i + 1..];
            if let Some(gt) = rest.find('>') {
                let inside = rest[..gt].trim();
                if let Some(closing) = inside.strip_prefix('/') {
                    let name = closing.trim().to_ascii_lowercase();
                    if name == tag_name {
                        depth -= 1;
                        if depth == 0 {
                            return Some((i, i + 1 + gt + 1));
                        }
                    }
                } else if !inside.ends_with('/') {
                    let name_end = inside
                        .find(|c: char| c.is_whitespace() || c == '/')
                        .unwrap_or(inside.len());
                    if inside[..name_end].eq_ignore_ascii_case(tag_name) {
                        depth += 1;
                    }
                }
                i += 1 + gt + 1;
                continue;
            }
        }
        i += 1;
    }
    None
}

fn extract_html_attr(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(pos) = lower[search..].find(name) {
        let abs = search + pos;
        let boundary_ok = abs == 0
            || attrs.as_bytes()[abs - 1].is_ascii_whitespace()
            || attrs.as_bytes()[abs - 1] == b';';
        let after = attrs.get(abs + name.len()..)?;
        let trimmed = after.trim_start();
        if boundary_ok && let Some(val_part) = trimmed.strip_prefix('=') {
            let val_part = val_part.trim_start();
            if let Some(rest) = val_part.strip_prefix('"')
                && let Some(end) = rest.find('"')
            {
                return Some(rest[..end].to_owned());
            }
            if let Some(rest) = val_part.strip_prefix('\'')
                && let Some(end) = rest.find('\'')
            {
                return Some(rest[..end].to_owned());
            }
            let end = val_part
                .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .unwrap_or(val_part.len());
            if end > 0 {
                return Some(val_part[..end].to_owned());
            }
        }
        search = abs + name.len();
    }
    None
}

fn strip_html_tags_plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_html_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

/// Parses a CSS color value (`#RGB`, `#RRGGBB`, `#RRGGBBAA`, `rgb()`, `rgba()`, or named color).
pub fn parse_css_color(raw: &str) -> Option<Color> {
    let s = raw.trim().trim_end_matches("!important").trim();
    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                Some(Color::rgb(r, g, b))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Color::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Color::rgba(r, g, b, a))
            }
            _ => None,
        };
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() >= 3 {
            let r = parts[0].parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let g = parts[1].parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let b = parts[2].parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let a = if let Some(a_str) = parts.get(3) {
                let af = a_str.parse::<f32>().ok()?;
                if af <= 1.0 {
                    (af.clamp(0.0, 1.0) * 255.0).round() as u8
                } else {
                    af.clamp(0.0, 255.0) as u8
                }
            } else {
                255
            };
            return Some(Color::rgba(r, g, b, a));
        }
    }
    match lower.as_str() {
        "red" => Some(Color::rgb(229, 72, 77)),
        "crimson" => Some(Color::rgb(220, 20, 60)),
        "coral" => Some(Color::rgb(255, 127, 80)),
        "orange" => Some(Color::rgb(245, 158, 11)),
        "gold" | "yellow" => Some(Color::rgb(234, 179, 8)),
        "green" => Some(Color::rgb(34, 197, 94)),
        "teal" => Some(Color::rgb(20, 184, 166)),
        "cyan" | "aqua" => Some(Color::rgb(6, 182, 212)),
        "blue" => Some(Color::rgb(59, 130, 246)),
        "indigo" => Some(Color::rgb(99, 102, 241)),
        "purple" | "violet" => Some(Color::rgb(168, 85, 247)),
        "pink" | "magenta" => Some(Color::rgb(236, 72, 153)),
        "gray" | "grey" => Some(Color::rgb(148, 163, 184)),
        "white" => Some(Color::WHITE),
        "black" => Some(Color::BLACK),
        _ => None,
    }
}
