//! CommonMark input projected as ordinary text and layout nodes.
use crate::{RichText, SpanStyle, Stack, WidgetExt};
use meneau_kernel::accesskit::Role;
use meneau_view::{Node, ViewBuilder};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Default)]
struct Block {
    content: RichText,
    heading: Option<HeadingLevel>,
    quote: usize,
    code: bool,
    lists: Vec<Option<u64>>,
    marker: Option<String>,
}

impl Block {
    fn flush<A>(&mut self, ui: &ViewBuilder<'_, A>, nodes: &mut Vec<Node>) {
        if self.content.as_str().is_empty() && self.marker.is_none() {
            return;
        }
        let theme = ui.theme();
        let mut text = ui.text(std::mem::take(&mut self.content)).wrap();
        if let Some(level) = self.heading {
            text = match level {
                HeadingLevel::H1 => text.h1(),
                HeadingLevel::H2 => text.h2(),
                HeadingLevel::H3 => text
                    .font_size(theme.metrics.body.saturating_add(3))
                    .line_height(theme.metrics.line.saturating_add(4))
                    .bold(),
                _ => text.semibold(),
            };
        }
        if self.code {
            text = text.font("monospace");
        }
        if self.quote > 0 {
            text = text.secondary();
        }
        if self.quote == 0 && !self.code && self.lists.is_empty() && self.heading.is_none() {
            nodes.push(text.build());
            return;
        }
        let mut children = Vec::new();
        if self.quote > 0 {
            children.push(ui.text("│").secondary().build());
        }
        if !self.lists.is_empty() {
            let marker = self.marker.take().unwrap_or_default();
            let width = (18 * self.lists.len().min(5) as u16)
                .max((marker.chars().count() as u16).saturating_mul(theme.metrics.body));
            children.push(ui.text(marker).width(width).secondary().build());
        }
        children.push(text.grow().build());
        let mut row = ui.row(children).gap(theme.metrics.gap);
        if self.heading.is_some() {
            row = row.role(Role::Heading);
        }
        if self.code {
            row = row.card();
        }
        nodes.push(row.build());
    }
}

pub(crate) fn project<'u, 'v, A>(ui: &'u ViewBuilder<'v, A>, source: &str) -> Stack<'u, 'v, A> {
    let t = ui.theme();
    let mut nodes = Vec::new();
    let mut block = Block::default();
    let mut style = SpanStyle::default();
    let mut parents = Vec::new();
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(source, options) {
        match event {
            Event::Start(
                tag @ (Tag::Strong | Tag::Emphasis | Tag::Link { .. } | Tag::Strikethrough),
            ) => {
                parents.push(style);
                style = match tag {
                    Tag::Strong => style.bold(),
                    Tag::Emphasis => style.italic(),
                    Tag::Link { .. } => style.accent().underline(),
                    _ => style.strike(),
                };
            }
            Event::End(
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Link | TagEnd::Strikethrough,
            ) => {
                style = parents.pop().unwrap_or_default();
            }
            Event::Start(Tag::Heading { level, .. }) => block.heading = Some(level),
            Event::Start(Tag::BlockQuote(_)) => {
                if !block.content.as_str().is_empty() {
                    block.flush(ui, &mut nodes);
                }
                block.quote += 1;
            }
            Event::Start(Tag::CodeBlock(_)) => {
                if !block.content.as_str().is_empty() {
                    block.flush(ui, &mut nodes);
                }
                block.code = true;
            }
            Event::Start(Tag::List(start)) => {
                block.flush(ui, &mut nodes);
                block.lists.push(start);
            }
            Event::Start(Tag::Item) => {
                block.marker = Some(match block.lists.last_mut() {
                    Some(Some(n)) => {
                        let label = format!("{n}.");
                        *n = n.saturating_add(1);
                        label
                    }
                    _ => "•".to_owned(),
                });
            }
            Event::End(
                end @ (TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::CodeBlock
                | TagEnd::BlockQuote(_)
                | TagEnd::Item
                | TagEnd::List(_)),
            ) => {
                block.flush(ui, &mut nodes);
                match end {
                    TagEnd::Heading(_) => block.heading = None,
                    TagEnd::CodeBlock => block.code = false,
                    TagEnd::BlockQuote(_) => block.quote -= 1,
                    TagEnd::List(_) => {
                        block.lists.pop();
                    }
                    _ => {}
                }
            }
            Event::TaskListMarker(done) => {
                block.marker = Some(if done { "[x]" } else { "[ ]" }.into())
            }
            Event::Text(text) => block.content.push(text, style),
            Event::Code(text) => block
                .content
                .push(text, style.background(t.selected).color(t.on_selected)),
            Event::SoftBreak => block.content.push(" ", style),
            Event::HardBreak => block.content.push("\n", style),
            Event::Rule => {
                block.flush(ui, &mut nodes);
                nodes.push(ui.divider());
            }
            // Images contribute only alt text. No HTML execution, URL loading or implicit navigation.
            _ => {}
        }
    }
    block.flush(ui, &mut nodes);
    ui.column(nodes).gap(t.metrics.gap).full_width()
}
