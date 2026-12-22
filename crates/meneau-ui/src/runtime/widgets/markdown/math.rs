//! Inline/display LaTeX math parsing and Unicode mathematical rendering.

// ---------------------------------------------------------------------------
// LaTeX Math parser & Unicode/structured renderer
// ---------------------------------------------------------------------------

pub(super) fn parse_inline_dollar_math(rest: &str) -> Option<(usize, String)> {
    let after = rest.strip_prefix('$')?;
    let first = after.chars().next()?;
    // CommonMark/KaTeX rule: `$ ` is currency, not opening math.
    if first.is_whitespace() || first == '$' {
        return None;
    }
    let bytes = after.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'$' {
            if i == 0 {
                return None;
            }
            let prev = after[..i].chars().next_back()?;
            if prev.is_whitespace() {
                return None;
            }
            let expr = &after[..i];
            // Avoid mis-parsing currency ranges like "$10 to $20": if the opening char
            // is a digit and there are no math operators/commands inside, skip it.
            let looks_currency = first.is_ascii_digit()
                && !expr.contains('\\')
                && !expr.contains('^')
                && !expr.contains('_')
                && !expr.contains('=')
                && !expr.contains('+')
                && !expr.contains('-');
            if looks_currency {
                return None;
            }
            return Some((1 + i + 1, expr.trim().to_owned()));
        }
        i += 1;
    }
    None
}

pub(super) fn strip_latex_environments(expr: &str) -> String {
    let mut s = expr.trim().to_owned();
    for env in [
        "aligned",
        "align",
        "align*",
        "equation",
        "equation*",
        "gather",
        "gather*",
        "cases",
    ] {
        s = s
            .replace(&format!("\\begin{{{env}}}"), "")
            .replace(&format!("\\end{{{env}}}"), "");
    }
    s.replace('&', " ")
}

fn read_brace_group(input: &str) -> Option<(&str, &str)> {
    let trimmed = input.trim_start();
    if let Some(after_open) = trimmed.strip_prefix('{') {
        let mut depth = 1usize;
        let bytes = after_open.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == b'{' {
                depth += 1;
            } else if bytes[i] == b'}' {
                depth -= 1;
                if depth == 0 {
                    return Some((&after_open[..i], &after_open[i + 1..]));
                }
            }
            i += 1;
        }
        return None;
    }
    // Single-token fallback (e.g. `\frac12` or `x^2`)
    let mut chars = trimmed.chars();
    let ch = chars.next()?;
    let len = ch.len_utf8();
    Some((&trimmed[..len], &trimmed[len..]))
}

pub(super) fn split_top_level_fraction(row: &str) -> Option<(&str, &str, &str, &str)> {
    let pos = row.find(r"\frac").or_else(|| row.find(r"\dfrac"))?;
    let cmd_len = if row[pos..].starts_with(r"\dfrac") {
        6
    } else {
        5
    };
    let prefix = row[..pos].trim();
    let after_cmd = &row[pos + cmd_len..];
    let (num, after_num) = read_brace_group(after_cmd)?;
    let (den, suffix) = read_brace_group(after_num)?;
    // Only use stacked layout when neither numerator nor denominator has another nested fraction.
    if num.contains(r"\frac") || den.contains(r"\frac") {
        return None;
    }
    Some((prefix, num.trim(), den.trim(), suffix.trim()))
}

/// Converts a LaTeX math expression into clean Unicode mathematical typography.
pub fn render_latex_unicode(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    let mut rest = expr.trim();

    while !rest.is_empty() {
        if let Some(after_bs) = rest.strip_prefix('\\') {
            // Spacing commands: \, \; \: \! \quad \qquad
            if let Some(ch) = after_bs.chars().next()
                && !ch.is_ascii_alphabetic()
            {
                match ch {
                    ',' | ';' | ':' | ' ' => out.push(' '),
                    '!' => {}
                    '\\' => out.push('\n'),
                    '{' | '}' | '%' | '$' | '_' | '#' | '&' => out.push(ch),
                    _ => out.push(ch),
                }
                rest = &after_bs[ch.len_utf8()..];
                continue;
            }
            let cmd_end = after_bs
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(after_bs.len());
            let cmd = &after_bs[..cmd_end];
            rest = &after_bs[cmd_end..];

            match cmd {
                "frac" | "dfrac" | "tfrac" => {
                    if let Some((num, r1)) = read_brace_group(rest)
                        && let Some((den, r2)) = read_brace_group(r1)
                    {
                        let n = render_latex_unicode(num);
                        let d = render_latex_unicode(den);
                        let n_wrap = n.contains(' ') || n.contains('+') || n.contains('-');
                        let d_wrap = d.contains(' ') || d.contains('+') || d.contains('-');
                        if n_wrap {
                            out.push('(');
                            out.push_str(&n);
                            out.push(')');
                        } else {
                            out.push_str(&n);
                        }
                        out.push('/');
                        if d_wrap {
                            out.push('(');
                            out.push_str(&d);
                            out.push(')');
                        } else {
                            out.push_str(&d);
                        }
                        rest = r2;
                        continue;
                    }
                }
                "sqrt" => {
                    let mut root_deg = None;
                    let trimmed = rest.trim_start();
                    if let Some(after_br) = trimmed.strip_prefix('[')
                        && let Some(close) = after_br.find(']')
                    {
                        root_deg = Some(after_br[..close].trim());
                        rest = &after_br[close + 1..];
                    }
                    if let Some((inner, r1)) = read_brace_group(rest) {
                        if let Some(deg) = root_deg {
                            out.push_str(&to_unicode_superscript(deg));
                        }
                        let body = render_latex_unicode(inner);
                        out.push('√');
                        if body.chars().count() > 1 {
                            out.push('(');
                            out.push_str(&body);
                            out.push(')');
                        } else {
                            out.push_str(&body);
                        }
                        rest = r1;
                        continue;
                    }
                    out.push('√');
                }
                "text" | "textrm" | "mathrm" | "mathbf" | "boldsymbol" | "operatorname"
                | "mathsf" | "mathtt" | "mathcal" | "mathit" => {
                    if let Some((inner, r1)) = read_brace_group(rest) {
                        out.push_str(&render_latex_unicode(inner));
                        rest = r1;
                        continue;
                    }
                }
                "mathbb" => {
                    if let Some((inner, r1)) = read_brace_group(rest) {
                        for ch in inner.chars() {
                            out.push(match ch {
                                'R' => 'ℝ',
                                'N' => 'ℕ',
                                'Z' => 'ℤ',
                                'Q' => 'ℚ',
                                'C' => 'ℂ',
                                'H' => 'ℍ',
                                'P' => 'ℙ',
                                'E' => '𝔼',
                                _ => ch,
                            });
                        }
                        rest = r1;
                        continue;
                    }
                }
                "vec" | "hat" | "bar" | "overline" | "tilde" | "dot" => {
                    if let Some((inner, r1)) = read_brace_group(rest) {
                        let rendered = render_latex_unicode(inner);
                        out.push_str(&rendered);
                        out.push(match cmd {
                            "vec" => '\u{20D7}',
                            "hat" => '\u{0302}',
                            "bar" | "overline" => '\u{0304}',
                            "tilde" => '\u{0303}',
                            _ => '\u{0307}',
                        });
                        rest = r1;
                        continue;
                    }
                }
                "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "displaystyle"
                | "textstyle" | "limits" | "nolimits" => {
                    let t = rest.trim_start();
                    if let Some(after_dot) = t.strip_prefix('.') {
                        rest = after_dot;
                    }
                }
                "quad" => out.push_str("  "),
                "qquad" => out.push_str("    "),
                other => {
                    if let Some(sym) = latex_symbol_lookup(other) {
                        out.push_str(sym);
                    } else {
                        out.push_str(other);
                    }
                }
            }
            continue;
        }

        if let Some(after_sup) = rest.strip_prefix('^')
            && let Some((group, r1)) = read_brace_group(after_sup)
        {
            let rendered = render_latex_unicode(group);
            out.push_str(&to_unicode_superscript(&rendered));
            rest = r1;
            continue;
        }

        if let Some(after_sub) = rest.strip_prefix('_')
            && let Some((group, r1)) = read_brace_group(after_sub)
        {
            let rendered = render_latex_unicode(group);
            out.push_str(&to_unicode_subscript(&rendered));
            rest = r1;
            continue;
        }

        if rest.starts_with('{') || rest.starts_with('}') {
            rest = &rest[1..];
            continue;
        }

        if let Some(ch) = rest.chars().next() {
            if ch == '-' {
                out.push('−');
            } else {
                out.push(ch);
            }
            rest = &rest[ch.len_utf8()..];
        } else {
            break;
        }
    }
    out
}

fn latex_symbol_lookup(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        // Greek lowercase
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        // Greek uppercase
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        // Operators & calculus
        "sum" => "∑",
        "prod" => "∏",
        "coprod" => "∐",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "partial" => "∂",
        "nabla" => "∇",
        "infty" => "∞",
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "div" => "÷",
        "cdot" => "·",
        "circ" => "∘",
        "bullet" => "•",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "star" => "⋆",
        "dagger" => "†",
        // Relations
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "propto" => "∝",
        "ll" => "≪",
        "gg" => "≫",
        "perp" => "⊥",
        "parallel" => "∥",
        // Set theory & logic
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "cup" | "bigcup" => "∪",
        "cap" | "bigcap" => "∩",
        "emptyset" | "varnothing" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "neg" | "lnot" => "¬",
        "land" | "wedge" => "∧",
        "lor" | "vee" => "∨",
        "therefore" => "∴",
        "because" => "∵",
        // Arrows
        "to" | "rightarrow" => "→",
        "leftarrow" | "gets" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "uparrow" => "↑",
        "downarrow" => "↓",
        // Delimiters & dots
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "dots" | "ldots" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "degree" => "°",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        // Named functions (keep clean upright names)
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "cot" => "cot",
        "sec" => "sec",
        "csc" => "csc",
        "arcsin" => "arcsin",
        "arccos" => "arccos",
        "arctan" => "arctan",
        "sinh" => "sinh",
        "cosh" => "cosh",
        "tanh" => "tanh",
        "log" => "log",
        "ln" => "ln",
        "exp" => "exp",
        "lim" => "lim",
        "sup" => "sup",
        "inf" => "inf",
        "max" => "max",
        "min" => "min",
        "arg" => "arg",
        "det" => "det",
        "dim" => "dim",
        "gcd" => "gcd",
        "Pr" => "Pr",
        _ => return None,
    })
}

pub(super) fn to_unicode_superscript(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut all_mapped = true;
    for ch in s.chars() {
        if let Some(sup) = match ch {
            '0' => Some('⁰'),
            '1' => Some('¹'),
            '2' => Some('²'),
            '3' => Some('³'),
            '4' => Some('⁴'),
            '5' => Some('⁵'),
            '6' => Some('⁶'),
            '7' => Some('⁷'),
            '8' => Some('⁸'),
            '9' => Some('⁹'),
            '+' => Some('⁺'),
            '-' | '−' => Some('⁻'),
            '=' => Some('⁼'),
            '(' => Some('⁽'),
            ')' => Some('⁾'),
            'n' => Some('ⁿ'),
            'i' => Some('ⁱ'),
            'x' => Some('ˣ'),
            'y' => Some('ʸ'),
            'k' => Some('ᵏ'),
            'm' => Some('ᵐ'),
            't' => Some('ᵗ'),
            'T' => Some('ᵀ'),
            'a' => Some('ᵃ'),
            'b' => Some('ᵇ'),
            'c' => Some('ᶜ'),
            'd' => Some('ᵈ'),
            'e' => Some('ᵉ'),
            'f' => Some('ᶠ'),
            'g' => Some('ᵍ'),
            'h' => Some('ʰ'),
            'j' => Some('ʲ'),
            'l' => Some('ˡ'),
            'o' => Some('ᵒ'),
            'p' => Some('ᵖ'),
            'r' => Some('ʳ'),
            's' => Some('ˢ'),
            'u' => Some('ᵘ'),
            'v' => Some('ᵛ'),
            'w' => Some('ʷ'),
            'z' => Some('ᶻ'),
            ' ' => Some(' '),
            _ => None,
        } {
            out.push(sup);
        } else {
            all_mapped = false;
            break;
        }
    }
    if all_mapped && !out.is_empty() {
        out
    } else if s.chars().count() == 1 {
        format!("^{s}")
    } else {
        format!("^({s})")
    }
}

pub(super) fn to_unicode_subscript(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut all_mapped = true;
    for ch in s.chars() {
        if let Some(sub) = match ch {
            '0' => Some('₀'),
            '1' => Some('₁'),
            '2' => Some('₂'),
            '3' => Some('₃'),
            '4' => Some('₄'),
            '5' => Some('₅'),
            '6' => Some('₆'),
            '7' => Some('₇'),
            '8' => Some('₈'),
            '9' => Some('₉'),
            '+' => Some('₊'),
            '-' | '−' => Some('₋'),
            '=' => Some('₌'),
            '(' => Some('₍'),
            ')' => Some('₎'),
            'a' => Some('ₐ'),
            'e' => Some('ₑ'),
            'h' => Some('ₕ'),
            'i' => Some('ᵢ'),
            'j' => Some('ⱼ'),
            'k' => Some('ₖ'),
            'l' => Some('ₗ'),
            'm' => Some('ₘ'),
            'n' => Some('ₙ'),
            'o' => Some('ₒ'),
            'p' => Some('ₚ'),
            'r' => Some('ᵣ'),
            's' => Some('ₛ'),
            't' => Some('ₜ'),
            'u' => Some('ᵤ'),
            'v' => Some('ᵥ'),
            'x' => Some('ₓ'),
            ' ' => Some(' '),
            _ => None,
        } {
            out.push(sub);
        } else {
            all_mapped = false;
            break;
        }
    }
    if all_mapped && !out.is_empty() {
        out
    } else if s.chars().count() == 1 {
        format!("_{s}")
    } else {
        format!("_({s})")
    }
}
