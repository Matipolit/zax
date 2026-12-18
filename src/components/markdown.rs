//! Markdown: parsed with pulldown-cmark (strikethrough and task lists on, as Kapelle reads it)
//! into a small tree of blocks, then drawn as one text per paragraph or list item. Tables are
//! shown as their source; raw HTML and images are dropped (nothing is fetched).

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::text::{Span, span};

/// A block of Markdown.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Md {
    Para(Vec<Span>),
    /// Its level, 1 to 6.
    Heading(u8, Vec<Span>),
    /// `start`: an ordered list's first number; none for bullets.
    List { start: Option<u64>, items: Vec<MdItem> },
    Quote(Vec<Md>),
    Rule,
    Code { lang: String, text: String },
    /// A table, as its source.
    Table(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MdItem {
    /// A task item's box: checked or not.
    pub task: Option<bool>,
    pub blocks: Vec<Md>,
}

/// What blocks are being filled, outermost first.
enum Frame {
    Root(Vec<Md>),
    Quote(Vec<Md>),
    List { start: Option<u64>, items: Vec<MdItem> },
    Item(MdItem),
}

/// The text being read: a paragraph or a heading, and the styles open.
#[derive(Default)]
struct Inline {
    open: Option<(Option<u8>, Vec<Span>)>,
    bold: u32,
    italic: u32,
    strike: u32,
    links: Vec<String>,
}

impl Inline {
    fn styled(&self, s: Span) -> Span {
        let mut s = s;
        if self.bold > 0 {
            s = s.bold();
        }
        if self.italic > 0 {
            s = s.italic();
        }
        if self.strike > 0 {
            s = s.strike();
        }
        if let Some(l) = self.links.last() {
            s = s.link(l.clone());
        }
        s
    }

    /// Adds `s`, joined to the span before it if styled the same.
    fn push(&mut self, s: Span) {
        let spans = &mut self.open.get_or_insert((None, Vec::new())).1;
        match spans.last_mut() {
            Some(last) if last.style == s.style => last.text.push_str(&s.text),
            _ => spans.push(s),
        }
    }
}

/// The blocks of `source`. `code_link` makes inline code a link when it gives a target (a file
/// path); a link it is in already wins.
pub(crate) fn parse(source: &str, code_link: Option<&dyn Fn(&str) -> Option<String>>) -> Vec<Md> {
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    let mut frames = vec![Frame::Root(Vec::new())];
    let mut inline = Inline::default();
    let mut code: Option<(String, String)> = None;
    // Inside a table (shown as its source), an image (dropped with its alt text) or raw HTML.
    let mut table: Option<Range<usize>> = None;
    let mut image = 0u32;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        if let Some(t) = &mut table {
            if let Event::End(TagEnd::Table) = event {
                let text = source[t.start..range.end].trim_end().to_owned();
                table = None;
                push(&mut frames, Md::Table(text));
            }
            continue;
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    close_inline(&mut frames, &mut inline);
                    inline.open = Some((None, Vec::new()));
                }
                Tag::Heading { level, .. } => {
                    close_inline(&mut frames, &mut inline);
                    inline.open = Some((Some(heading(level)), Vec::new()));
                }
                Tag::BlockQuote(_) => {
                    close_inline(&mut frames, &mut inline);
                    frames.push(Frame::Quote(Vec::new()));
                }
                Tag::List(start) => {
                    close_inline(&mut frames, &mut inline);
                    frames.push(Frame::List { start, items: Vec::new() });
                }
                Tag::Item => {
                    close_inline(&mut frames, &mut inline);
                    frames.push(Frame::Item(MdItem { task: None, blocks: Vec::new() }));
                }
                Tag::CodeBlock(kind) => {
                    close_inline(&mut frames, &mut inline);
                    code = Some((language(&kind), String::new()));
                }
                Tag::Table(_) => {
                    close_inline(&mut frames, &mut inline);
                    table = Some(range);
                }
                Tag::Emphasis => inline.italic += 1,
                Tag::Strong => inline.bold += 1,
                Tag::Strikethrough => inline.strike += 1,
                Tag::Link { dest_url, .. } => inline.links.push(dest_url.into_string()),
                Tag::Image { .. } => image += 1,
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph | TagEnd::Heading(_) => close_inline(&mut frames, &mut inline),
                TagEnd::BlockQuote(_) => {
                    close_inline(&mut frames, &mut inline);
                    if let Some(Frame::Quote(blocks)) = pop(&mut frames) {
                        push(&mut frames, Md::Quote(blocks));
                    }
                }
                TagEnd::List(_) => {
                    close_inline(&mut frames, &mut inline);
                    if let Some(Frame::List { start, items }) = pop(&mut frames) {
                        push(&mut frames, Md::List { start, items });
                    }
                }
                TagEnd::Item => {
                    close_inline(&mut frames, &mut inline);
                    if let Some(Frame::Item(item)) = pop(&mut frames)
                        && let Some(Frame::List { items, .. }) = frames.last_mut()
                    {
                        items.push(item);
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, text)) = code.take() {
                        push(&mut frames, Md::Code { lang, text });
                    }
                }
                TagEnd::Emphasis => inline.italic = inline.italic.saturating_sub(1),
                TagEnd::Strong => inline.bold = inline.bold.saturating_sub(1),
                TagEnd::Strikethrough => inline.strike = inline.strike.saturating_sub(1),
                TagEnd::Link => {
                    inline.links.pop();
                }
                TagEnd::Image => image = image.saturating_sub(1),
                _ => {}
            },
            Event::Text(t) => {
                if let Some((_, body)) = &mut code {
                    body.push_str(&t);
                } else if image == 0 {
                    let s = inline.styled(span(t.into_string()));
                    inline.push(s);
                }
            }
            Event::Code(c) if image == 0 => {
                let mut s = inline.styled(span(c.to_string())).code();
                if s.style.link.is_none()
                    && let Some(target) = code_link.and_then(|f| f(&c))
                {
                    s = s.link(target);
                }
                inline.push(s);
            }
            Event::SoftBreak if image == 0 => inline.push(inline.styled(span(" "))),
            Event::HardBreak if image == 0 => inline.push(inline.styled(span("\n"))),
            Event::TaskListMarker(checked) => {
                if let Some(Frame::Item(item)) = frames.last_mut() {
                    item.task = Some(checked);
                }
            }
            Event::Rule => {
                close_inline(&mut frames, &mut inline);
                push(&mut frames, Md::Rule);
            }
            // Raw HTML, footnotes, math: dropped.
            _ => {}
        }
    }
    close_inline(&mut frames, &mut inline);
    // What a source cut short left open closes here.
    while frames.len() > 1 {
        match pop(&mut frames) {
            Some(Frame::Quote(blocks)) => push(&mut frames, Md::Quote(blocks)),
            Some(Frame::List { start, items }) => push(&mut frames, Md::List { start, items }),
            Some(Frame::Item(item)) => {
                if let Some(Frame::List { items, .. }) = frames.last_mut() {
                    items.push(item);
                }
            }
            _ => {}
        }
    }
    if let Some((lang, text)) = code {
        push(&mut frames, Md::Code { lang, text });
    }
    match frames.pop() {
        Some(Frame::Root(blocks)) => blocks,
        _ => Vec::new(),
    }
}

fn heading(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// A fence's language, lower-cased (its first word); empty when it has none.
fn language(kind: &CodeBlockKind) -> String {
    match kind {
        CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("").to_lowercase(),
        CodeBlockKind::Indented => String::new(),
    }
}

/// The innermost frame, unless it is the root.
fn pop(frames: &mut Vec<Frame>) -> Option<Frame> {
    if frames.len() > 1 { frames.pop() } else { None }
}

/// Adds a block to the innermost frame that holds blocks.
fn push(frames: &mut [Frame], block: Md) {
    match frames.last_mut() {
        Some(Frame::Root(blocks) | Frame::Quote(blocks)) => blocks.push(block),
        Some(Frame::Item(item)) => item.blocks.push(block),
        // Blocks come inside items; a stray one goes in a new item.
        Some(Frame::List { items, .. }) => items.push(MdItem { task: None, blocks: vec![block] }),
        None => {}
    }
}

/// Ends the paragraph or heading being read (a list item's text with no paragraph of its own
/// included), as a block of the innermost frame.
fn close_inline(frames: &mut [Frame], inline: &mut Inline) {
    if let Some((level, spans)) = inline.open.take() {
        if spans.is_empty() && level.is_none() {
            return;
        }
        push(frames, match level {
            Some(l) => Md::Heading(l, spans),
            None => Md::Para(spans),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(source: &str) -> Vec<Md> {
        parse(source, None)
    }

    fn para(spans: Vec<Span>) -> Md {
        Md::Para(spans)
    }

    #[test]
    fn inline_styles_become_spans() {
        assert_eq!(
            md("plain **bold** *it* ~~gone~~ `code` [a *link*](https://x.org)"),
            vec![para(vec![
                span("plain "),
                span("bold").bold(),
                span(" "),
                span("it").italic(),
                span(" "),
                span("gone").strike(),
                span(" "),
                span("code").code(),
                span(" "),
                span("a ").link("https://x.org"),
                span("link").italic().link("https://x.org"),
            ])]
        );
    }

    #[test]
    fn line_breaks_soft_and_hard() {
        assert_eq!(md("one\ntwo  \nthree"), vec![para(vec![span("one two\nthree")])]);
    }

    #[test]
    fn headings_lists_and_quotes_nest() {
        let blocks = md("# Title\n\n> quoted\n>\n> - in a list\n");
        assert_eq!(blocks[0], Md::Heading(1, vec![span("Title")]));
        let Md::Quote(inner) = &blocks[1] else { panic!("{blocks:?}") };
        assert_eq!(inner[0], para(vec![span("quoted")]));
        assert_eq!(inner[1], Md::List { start: None, items: vec![MdItem { task: None, blocks: vec![para(vec![span("in a list")])] }] });
    }

    #[test]
    fn tight_and_loose_items_both_hold_paragraphs() {
        let item = |t: &str| MdItem { task: None, blocks: vec![para(vec![span(t)])] };
        assert_eq!(md("- a\n- b\n"), vec![Md::List { start: None, items: vec![item("a"), item("b")] }]);
        assert_eq!(md("- a\n\n- b\n"), vec![Md::List { start: None, items: vec![item("a"), item("b")] }]);
        let nested = md("- a\n  - b\n");
        let Md::List { items, .. } = &nested[0] else { panic!() };
        assert_eq!(items[0].blocks[0], para(vec![span("a")]));
        assert!(matches!(&items[0].blocks[1], Md::List { items, .. } if items.len() == 1), "{nested:?}");
    }

    #[test]
    fn task_items_and_list_starts() {
        let Md::List { start, items } = &md("3. [x] done\n4. [ ] not yet\n")[0] else { panic!() };
        assert_eq!(*start, Some(3));
        assert_eq!(items.iter().map(|i| i.task).collect::<Vec<_>>(), vec![Some(true), Some(false)]);
        assert_eq!(items[0].blocks, vec![para(vec![span("done")])]);
    }

    #[test]
    fn a_fence_is_code_with_its_language() {
        assert_eq!(md("```Rust ignore\nfn x() {}\n```\n"), vec![Md::Code { lang: "rust".into(), text: "fn x() {}\n".into() }]);
        assert_eq!(md("    indented\n"), vec![Md::Code { lang: String::new(), text: "indented\n".into() }]);
    }

    #[test]
    fn a_table_is_its_source() {
        let source = "| a | b |\n|---|---|\n| 1 | 2 |\n";
        assert_eq!(md(source), vec![Md::Table(source.trim_end().into())]);
    }

    #[test]
    fn html_and_images_are_dropped() {
        assert_eq!(md("<div>raw</div>\n\nkept ![alt text](http://x/y.png) <b>tag</b>"), vec![para(vec![span("kept  tag")])]);
    }

    #[test]
    fn inline_code_becomes_a_link_when_the_hook_says() {
        let hook = |c: &str| c.contains('/').then(|| format!("file:{c}"));
        assert_eq!(parse("see `src/a.rs` or `x`", Some(&hook)), vec![para(vec![span("see "), span("src/a.rs").code().link("file:src/a.rs"), span(" or "), span("x").code()])]);
        assert_eq!(parse("[`src/a.rs`](https://y.org)", Some(&hook)), vec![para(vec![span("src/a.rs").code().link("https://y.org")])], "the link it is in wins");
    }

    #[test]
    fn partial_markdown_never_panics() {
        for source in ["```rust\nfn unfinished(", "**a", "- ", "1. ", "> ", "", "#", "[link](", "| a |\n|--", "- [ ]"] {
            let _ = md(source);
        }
        let deep = "> ".repeat(50) + "deep";
        let mut blocks = md(&deep);
        for _ in 0..50 {
            let Some(Md::Quote(inner)) = blocks.pop() else { panic!("50 quotes deep") };
            blocks = inner;
        }
        assert_eq!(blocks, vec![para(vec![span("deep")])]);
        assert_eq!(md("```rust\nfn unfinished("), vec![Md::Code { lang: "rust".into(), text: "fn unfinished(".into() }]);
    }
}
