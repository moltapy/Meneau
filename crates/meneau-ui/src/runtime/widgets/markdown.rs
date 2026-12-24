//! Declarative [`Markdown`] renderer built natively on [`UiElement`],
//! [`Div`](crate::runtime::Div), and [`RichText`](crate::runtime::RichText).
//!
//! Parses a practical CommonMark subset without external dependencies:
//! - ATX headings (`#` through `######`)
//! - Paragraphs with inline `**bold**`, `*italic*`, `` `code` ``,
//!   `~~strikethrough~~`, and `[label](url)` links
//! - Fenced code blocks (` ```lang ... ``` `)
//! - Blockquotes (`> ...`)
//! - Unordered (`- ` / `* ` / `+ `) and ordered (`1. `) lists
//! - GFM tables (`| col | col |` with `|---|---|` alignment headers)
//! - Horizontal rules (`---` / `***` / `___`)

mod highlight;
mod html;
mod math;
mod parser;

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{Color, Edges, Element, LayoutNode, Pixels, Rect, Scene, TextStyleSpan, px};
use meneau_theme::Theme;

use super::rich_text::{RichSpan, rich_text};
use super::selection::TextSelectionModel;
use crate::runtime::element::{AnyElement, IntoUiElement, UiElement, WindowContext, div, text};
use crate::runtime::store::{AppContext, Entity, SharedString};
use crate::runtime::transaction::UiAction;

use highlight::default_code_highlight_spans;
use math::{render_latex_unicode, split_top_level_fraction, strip_latex_environments};
pub use parser::{
    InlineToken, MarkdownBlock, TableAlignment, parse_inline_tokens, parse_markdown_blocks,
};
use parser::{inline_tokens_char_len, parse_markdown_blocks_cached};

type LinkHandler = Rc<RefCell<dyn FnMut(&str, &mut WindowContext, &mut AppContext)>>;
type CodeHighlighter = Rc<dyn Fn(&str, &str) -> Vec<TextStyleSpan>>;

#[derive(Clone)]
enum MarkdownLinkHandler {
    Legacy(LinkHandler),
    Action(UiAction<SharedString>),
}

/// Layout state for [`Markdown`].
pub struct MarkdownLayoutState {
    inner: AnyElement,
}

/// Declarative Markdown view built on [`UiElement`], [`Div`](crate::runtime::Div),
/// and [`RichText`](crate::runtime::RichText).
#[must_use]
pub struct Markdown {
    key: Option<crate::runtime::InteractKey>,
    source: SharedString,
    base_font_size: f32,
    body_weight: u16,
    block_gap: f32,
    width: Option<Pixels>,
    on_link: Option<MarkdownLinkHandler>,
    selectable: Option<Entity<TextSelectionModel>>,
    code_highlighter: Option<CodeHighlighter>,
}

/// Creates a new [`Markdown`] element from `source`.
pub fn markdown(source: impl Into<SharedString>) -> Markdown {
    Markdown::new(source)
}

impl Markdown {
    /// Stable identity within this window. Links use the key followed by /link/ and the target URL.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Creates a new [`Markdown`] element with `14px` body size and `10px` block spacing.
    pub fn new(source: impl Into<SharedString>) -> Self {
        Self {
            key: None,
            source: source.into(),
            base_font_size: 14.0,
            body_weight: 400,
            block_gap: 10.0,
            width: None,
            on_link: None,
            selectable: None,
            code_highlighter: None,
        }
    }

    /// Sets the base body font size in logical pixels.
    pub fn font_size(mut self, size: impl Into<Pixels>) -> Self {
        self.base_font_size = size.into().get().max(8.0);
        self
    }

    /// Sets the base body OpenType font weight (`1..=1000`, defaults to `400`).
    pub const fn weight(mut self, weight: u16) -> Self {
        self.body_weight = weight;
        self
    }

    /// Uses medium body font weight (`500`) for crisper readability on dark/light surfaces.
    pub const fn medium(mut self) -> Self {
        self.body_weight = 500;
        self
    }

    /// Sets vertical spacing between Markdown blocks in logical pixels.
    pub fn block_gap(mut self, gap: impl Into<Pixels>) -> Self {
        self.block_gap = gap.into().get().max(0.0);
        self
    }

    /// Sets an explicit logical width for the document column.
    pub fn w(mut self, width: impl Into<Pixels>) -> Self {
        self.width = Some(width.into());
        self
    }

    /// Registers a callback invoked when any Markdown link is clicked.
    pub fn on_link(
        mut self,
        handler: impl FnMut(&str, &mut WindowContext, &mut AppContext) + 'static,
    ) -> Self {
        self.on_link = Some(MarkdownLinkHandler::Legacy(Rc::new(RefCell::new(handler))));
        self
    }

    /// Registers a view-bound [`UiAction`] invoked with the link URL when any Markdown link is clicked.
    pub fn on_link_action(mut self, action: UiAction<SharedString>) -> Self {
        self.on_link = Some(MarkdownLinkHandler::Action(action));
        self
    }

    /// Enables pointer drag-selection across all blocks in this Markdown document.
    pub fn selectable(mut self, model: &Entity<TextSelectionModel>) -> Self {
        self.selectable = Some(model.clone());
        self
    }

    /// Registers a custom syntax highlighter for fenced code blocks (`(language, code) -> Vec<TextStyleSpan>`).
    pub fn code_highlighter(
        mut self,
        highlighter: impl Fn(&str, &str) -> Vec<TextStyleSpan> + 'static,
    ) -> Self {
        self.code_highlighter = Some(Rc::new(highlighter));
        self
    }

    /// Parses and returns the blocks of this Markdown document.
    pub fn blocks(&self) -> Vec<MarkdownBlock> {
        parse_markdown_blocks(self.source.as_str())
    }

    fn build_rich(
        &self,
        tokens: &[InlineToken],
        font_size: f32,
        bold: bool,
        base_color: Color,
        theme: Theme,
    ) -> AnyElement {
        let mut rt = rich_text()
            .size(font_size)
            .weight(if bold { 700 } else { self.body_weight })
            .color(base_color)
            .wrap(true);
        if let Some(key) = self.key.clone() {
            rt = rt.link_prefix(key);
        }
        if let Some(ref sel) = self.selectable {
            rt = rt.selectable(sel);
        }
        // Only blocks that actually contain a link need the handler: a
        // paragraph without one must not register link hit regions at all.
        if let Some(ref handler) = self.on_link
            && tokens
                .iter()
                .any(|token| matches!(token, InlineToken::Link { .. }))
        {
            match handler {
                MarkdownLinkHandler::Legacy(cb) => {
                    let shared = Rc::clone(cb);
                    rt = rt.on_link(move |url, window, cx| {
                        if let Ok(mut f) = shared.try_borrow_mut() {
                            f(url, window, cx);
                        }
                    });
                }
                MarkdownLinkHandler::Action(action) => {
                    rt = rt.on_link_action(action.clone());
                }
            }
        }
        for token in tokens {
            match token {
                InlineToken::Text(s) => {
                    rt = rt.span(RichSpan::new(s.clone()));
                }
                InlineToken::Bold(s) => {
                    // Preserve inline `code` segments embedded inside **bold** runs.
                    let mut rest = s.as_str();
                    while !rest.is_empty() {
                        if let Some(open) = rest.find('`')
                            && let Some(close) = rest[open + 1..].find('`')
                            && close > 0
                        {
                            if open > 0 {
                                rt = rt.span(RichSpan::new(rest[..open].to_owned()).bold());
                            }
                            let code = &rest[open + 1..open + 1 + close];
                            rt = rt.span(
                                RichSpan::new(code.to_owned())
                                    .bold()
                                    .color(theme.accent)
                                    .bg(theme.panel_active),
                            );
                            rest = &rest[open + 1 + close + 1..];
                        } else {
                            rt = rt.span(RichSpan::new(rest.to_owned()).bold());
                            break;
                        }
                    }
                }
                InlineToken::Italic(s) => {
                    rt = rt.span(RichSpan::new(s.clone()).italic());
                }
                InlineToken::Code(s) => {
                    rt = rt.span(
                        RichSpan::new(s.clone())
                            .color(theme.accent)
                            .bg(theme.panel_active),
                    );
                }
                InlineToken::Strikethrough(s) => {
                    rt = rt.span(RichSpan::new(s.clone()).strikethrough().color(theme.muted));
                }
                InlineToken::Math(expr) => {
                    let rendered = render_latex_unicode(expr);
                    rt = rt.span(
                        RichSpan::new(rendered)
                            .italic()
                            .color(theme.accent)
                            .bg(theme.panel_active.with_alpha(120)),
                    );
                }
                InlineToken::Styled {
                    text: s,
                    color,
                    bg,
                    bold: is_bold,
                    italic: is_italic,
                    underline: is_underline,
                    strikethrough: is_strike,
                } => {
                    let mut sp = RichSpan::new(s.clone());
                    if let Some(c) = color {
                        sp = sp.color(*c);
                    }
                    if let Some(b) = bg {
                        sp = sp.bg(*b);
                    }
                    if *is_bold {
                        sp = sp.bold();
                    }
                    if *is_italic {
                        sp = sp.italic();
                    }
                    if *is_underline {
                        sp = sp.underline();
                    }
                    if *is_strike {
                        sp = sp.strikethrough();
                    }
                    rt = rt.span(sp);
                }
                InlineToken::Link { label, url } => {
                    rt = rt.span(
                        RichSpan::new(label.clone())
                            .color(theme.accent)
                            .link(url.clone()),
                    );
                }
            }
        }
        rt.into_any_element()
    }

    fn build_inner(&self, cx: &AppContext) -> AnyElement {
        let theme = cx.theme();
        let blocks = parse_markdown_blocks_cached(self.source.as_str());
        let mut root = div().flex_col().gap(px(self.block_gap)).min_w(px(0.0));
        if let Some(key) = self.key.clone() {
            root = root.key(key);
        }
        if let Some(w) = self.width {
            root = root.w(w);
        } else {
            root = root.w_full();
        }

        for block in blocks.iter() {
            match block {
                MarkdownBlock::Heading { level, spans } => {
                    let scale = match level {
                        1 => 1.7,
                        2 => 1.42,
                        3 => 1.2,
                        _ => 1.05,
                    };
                    let size = (self.base_font_size * scale).round();
                    let child = self.build_rich(spans, size, true, theme.text, theme);
                    root = root.child(div().w_full().min_w(px(0.0)).flex_col().child(child));
                }
                MarkdownBlock::Paragraph(spans) => {
                    let child =
                        self.build_rich(spans, self.base_font_size, false, theme.text, theme);
                    root = root.child(child);
                }
                MarkdownBlock::CodeBlock { language, code } => {
                    let mut box_div = div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_col()
                        .gap(px(4.0))
                        .px(10.0)
                        .py(8.0)
                        .rounded(6.0)
                        .bg(theme.panel)
                        .border(1.0, theme.border);
                    if let Some(lang) = language {
                        box_div = box_div.child(
                            text(lang.clone())
                                .size((self.base_font_size - 3.0).max(10.0))
                                .color(theme.muted)
                                .monospace(),
                        );
                    }
                    let mut code_text = text(code.clone())
                        .size((self.base_font_size - 1.0).max(11.0))
                        .weight(self.body_weight)
                        .color(theme.text)
                        .monospace()
                        .wrap();
                    let lang_str = language.as_deref().unwrap_or("");
                    let hl_spans = if let Some(ref hl) = self.code_highlighter {
                        hl(lang_str, code)
                    } else {
                        default_code_highlight_spans(lang_str, code, theme)
                    };
                    if !hl_spans.is_empty() {
                        code_text = code_text.spans(hl_spans);
                    }
                    if let Some(ref sel) = self.selectable {
                        code_text = code_text.selectable(sel);
                    }
                    box_div = box_div.child(code_text);
                    root = root.child(box_div);
                }
                MarkdownBlock::MathBlock(expr) => {
                    root = root.child(self.build_math_block(expr, theme));
                }
                MarkdownBlock::BlockQuote(spans) => {
                    let child =
                        self.build_rich(spans, self.base_font_size, false, theme.muted, theme);
                    let quote = div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_col()
                        .px(12.0)
                        .py(4.0)
                        .border_widths(Edges::new(0.0, 0.0, 0.0, 3.0), theme.accent)
                        .child(child);
                    root = root.child(quote);
                }
                MarkdownBlock::ListItem { marker, spans } => {
                    let body =
                        self.build_rich(spans, self.base_font_size, false, theme.text, theme);
                    let row = div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_start()
                        .gap(px(8.0))
                        .px(4.0)
                        .child(
                            text(marker.clone())
                                .size(self.base_font_size)
                                .color(theme.muted)
                                .bold(),
                        )
                        .child(div().flex_1().min_w(px(0.0)).flex_col().child(body));
                    root = root.child(row);
                }
                MarkdownBlock::Table {
                    headers,
                    alignments,
                    rows,
                } => {
                    let col_count = headers.len().max(1);
                    let mut col_weights = vec![8.0f32; col_count];
                    for (c, header) in headers.iter().enumerate() {
                        col_weights[c] = col_weights[c].max(inline_tokens_char_len(header) as f32);
                    }
                    for row in rows {
                        for (c, cell) in row.iter().enumerate().take(col_count) {
                            col_weights[c] =
                                col_weights[c].max(inline_tokens_char_len(cell) as f32);
                        }
                    }
                    let scaled: Vec<f32> = col_weights
                        .into_iter()
                        .map(|w| w.clamp(8.0, 64.0).powf(0.68))
                        .collect();
                    let weight_sum: f32 = scaled.iter().sum::<f32>().max(1.0);
                    let col_fracs: Vec<f32> = scaled.into_iter().map(|w| w / weight_sum).collect();

                    let table_font = (self.base_font_size - 1.0).max(11.5);
                    let cell_border = theme.border.with_alpha(130);

                    let build_row = |cells: &[Vec<InlineToken>],
                                     is_header: bool,
                                     row_bg: Color,
                                     has_bottom: bool| {
                        let mut row_div = div().w_full().flex_row().items_stretch().bg(row_bg);
                        if has_bottom {
                            row_div = row_div.border_widths(
                                Edges::new(0.0, 0.0, 1.0, 0.0),
                                if is_header { theme.border } else { cell_border },
                            );
                        }
                        for (c, cell_tokens) in cells.iter().enumerate().take(col_count) {
                            let align = alignments.get(c).copied().unwrap_or(TableAlignment::Left);
                            let mut cell_div = div()
                                .w_fraction(col_fracs[c])
                                .min_w(px(0.0))
                                .flex_shrink(1.0)
                                .flex_col()
                                .px(11.0)
                                .py(if is_header { 8.5 } else { 7.5 });
                            cell_div = match align {
                                TableAlignment::Center => cell_div.items_center(),
                                TableAlignment::Right => cell_div.items_end(),
                                TableAlignment::Left => cell_div.items_stretch(),
                            };
                            if c + 1 < col_count {
                                cell_div = cell_div
                                    .border_widths(Edges::new(0.0, 1.0, 0.0, 0.0), cell_border);
                            }
                            let content = if cell_tokens.is_empty() {
                                text(" ")
                                    .size(table_font)
                                    .color(theme.text)
                                    .into_any_element()
                            } else {
                                self.build_rich(
                                    cell_tokens,
                                    table_font,
                                    is_header,
                                    theme.text,
                                    theme,
                                )
                            };
                            row_div = row_div.child(cell_div.child(content));
                        }
                        row_div
                    };

                    let mut table_box = div()
                        .w_full()
                        .flex_col()
                        .rounded(8.0)
                        .bg(theme.panel)
                        .border(1.0, theme.border)
                        .clip()
                        .child(build_row(headers, true, theme.header, !rows.is_empty()));

                    let row_count = rows.len();
                    for (r_idx, row_cells) in rows.iter().enumerate() {
                        let zebra_bg = if r_idx % 2 == 1 {
                            theme.panel_hover.with_alpha(65)
                        } else {
                            Color::TRANSPARENT
                        };
                        table_box = table_box.child(build_row(
                            row_cells,
                            false,
                            zebra_bg,
                            r_idx + 1 < row_count,
                        ));
                    }

                    root = root.child(table_box);
                }
                MarkdownBlock::Rule => {
                    root = root.child(div().h(px(1.0)).bg(theme.border));
                }
            }
        }

        root.into_any_element()
    }
}

impl UiElement for Markdown {
    type RequestLayoutState = MarkdownLayoutState;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (Element, Self::RequestLayoutState) {
        let mut inner = self.build_inner(cx);
        let el = inner.request_layout(window, cx);
        (el, MarkdownLayoutState { inner })
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        state: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) {
        state.inner.prepaint(bounds, node, window, cx);
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &LayoutNode,
        state: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        state.inner.paint(bounds, node, window, cx, scene);
    }
}

impl Markdown {
    fn build_math_block(&self, expr: &str, theme: Theme) -> AnyElement {
        let math_size = (self.base_font_size + 2.0).max(15.0);
        let mut col = div()
            .w_full()
            .min_w(px(0.0))
            .flex_col()
            .items_center()
            .gap(px(6.0))
            .px(16.0)
            .py(12.0)
            .rounded(8.0)
            .bg(theme.panel)
            .border(1.0, theme.border);

        // Split display math rows on LaTeX `\\` line breaks (e.g. aligned / cases environments).
        let cleaned = strip_latex_environments(expr);
        for row in cleaned.split(r"\\") {
            let row = row.trim();
            if row.is_empty() {
                continue;
            }
            if let Some((prefix, num, den, suffix)) = split_top_level_fraction(row) {
                let mut line_row = div()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .flex_wrap()
                    .gap(px(6.0));
                if !prefix.is_empty() {
                    let mut pre_t = text(render_latex_unicode(prefix))
                        .family("serif")
                        .size(math_size)
                        .italic()
                        .color(theme.text);
                    if let Some(ref sel) = self.selectable {
                        pre_t = pre_t.selectable(sel);
                    }
                    line_row = line_row.child(pre_t);
                }
                let mut num_t = text(render_latex_unicode(num))
                    .family("serif")
                    .size((math_size - 1.5).max(12.0))
                    .italic()
                    .color(theme.text);
                let mut den_t = text(render_latex_unicode(den))
                    .family("serif")
                    .size((math_size - 1.5).max(12.0))
                    .italic()
                    .color(theme.text);
                if let Some(ref sel) = self.selectable {
                    num_t = num_t.selectable(sel);
                    den_t = den_t.selectable(sel);
                }
                let frac_stack = div()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .px(4.0)
                    .child(num_t)
                    .child(div().w_full().min_w(px(22.0)).h(px(1.2)).bg(theme.text))
                    .child(den_t);
                line_row = line_row.child(frac_stack);
                if !suffix.is_empty() {
                    let mut suf_t = text(render_latex_unicode(suffix))
                        .family("serif")
                        .size(math_size)
                        .italic()
                        .color(theme.text);
                    if let Some(ref sel) = self.selectable {
                        suf_t = suf_t.selectable(sel);
                    }
                    line_row = line_row.child(suf_t);
                }
                col = col.child(line_row);
            } else {
                let rendered = render_latex_unicode(row);
                let mut eq = text(rendered)
                    .family("serif")
                    .size(math_size)
                    .italic()
                    .color(theme.text)
                    .wrap();
                if let Some(ref sel) = self.selectable {
                    eq = eq.selectable(sel);
                }
                col = col.child(eq);
            }
        }
        col.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_html_color_spans() {
        let tokens =
            parse_inline_tokens(r#"<span style="color:#B4553A">去晒太阳，</span>（陶土红）"#);
        assert!(matches!(
            &tokens[0],
            InlineToken::Styled {
                text,
                color: Some(c),
                ..
            } if text == "去晒太阳，" && *c == Color::rgb(0xB4, 0x55, 0x3A)
        ));
        assert_eq!(
            tokens.get(1),
            Some(&InlineToken::Text("（陶土红）".to_owned()))
        );
    }

    #[test]
    fn parses_and_renders_inline_and_display_latex_math() {
        let blocks = parse_markdown_blocks(
            "Price is $100.\n\nEnergy $E = mc^2$ and $\\alpha + \\beta \\leq \\infty$.\n\n$$\n\\frac{a + b}{2} = \\sqrt{x^2 + y^2}\n$$",
        );
        assert!(
            matches!(&blocks[0], MarkdownBlock::Paragraph(t) if matches!(t.first(), Some(InlineToken::Text(s)) if s.contains("$100")))
        );
        let MarkdownBlock::Paragraph(ref p2) = blocks[1] else {
            panic!("expected paragraph");
        };
        assert!(
            p2.iter()
                .any(|t| matches!(t, InlineToken::Math(e) if e == "E = mc^2"))
        );
        assert!(
            matches!(&blocks[2], MarkdownBlock::MathBlock(e) if e.contains(r"\frac{a + b}{2}"))
        );

        assert_eq!(render_latex_unicode(r"E = mc^2"), "E = mc²");
        assert_eq!(
            render_latex_unicode(r"\sum_{i=1}^n x_i \leq \infty"),
            "∑ᵢ₌₁ⁿ xᵢ ≤ ∞"
        );
    }
}
