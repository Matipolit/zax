//! Markdown: parsed with pulldown-cmark (strikethrough and task lists on, as Kapelle reads it)
//! into a small tree of blocks, then drawn as one text per paragraph, list item or table cell.
//! Raw HTML and images are dropped (nothing is fetched).

use std::cell::RefCell;
use std::rc::Rc;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use taffy::{AlignItems, Dimension, FlexDirection, LengthPercentage, LengthPercentageAuto, Style};

use super::blocks::code_block;
use super::chips::separator;
use crate::icons::Icon;
use crate::reactive::{self, Scope, Signal};
use crate::text::{Span, span};
use crate::theme::{Theme, TypeSize, radius, space};
use crate::ui::{BoxStyle, Color, NodeId};
use crate::view::{Cx, IntoProp, Prop, View};
use crate::widgets::{icon, rich, scroll};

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
    Table(MdTable),
}

/// A table: its columns' alignment, its head's cells and its rows' (a cell is its spans).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MdTable {
    pub align: Vec<Align>,
    pub head: Vec<Vec<Span>>,
    pub rows: Vec<Vec<Vec<Span>>>,
}

/// How a table's column is aligned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Align {
    #[default]
    Start,
    Center,
    End,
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

/// What makes inline code a link: its target, if any.
pub(crate) type CodeHook = dyn Fn(&str) -> Option<String>;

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
        // A heading is bold through: built or updated in place, its spans are the same.
        if self.bold > 0 || matches!(self.open, Some((Some(_), _))) {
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
pub(crate) fn parse(source: &str, code_link: Option<&CodeHook>) -> Vec<Md> {
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    let mut frames = vec![Frame::Root(Vec::new())];
    let mut inline = Inline::default();
    let mut code: Option<(String, String)> = None;
    // The table being read, and whether in its head; inside an image (dropped with its alt
    // text).
    let mut table: Option<(MdTable, bool)> = None;
    let mut image = 0u32;
    // Containers opened past `MAX_FRAMES` (quotes, lists, items nested that deep) aren't opened:
    // what they hold goes in the deepest one, so drawing never recurses without end.
    let mut skipped = 0u32;
    for event in Parser::new_ext(source, options) {
        match &event {
            Event::Start(Tag::BlockQuote(_) | Tag::List(_) | Tag::Item) if skipped > 0 || frames.len() >= MAX_FRAMES => {
                close_inline(&mut frames, &mut inline);
                skipped += 1;
                continue;
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item) if skipped > 0 => {
                close_inline(&mut frames, &mut inline);
                skipped -= 1;
                continue;
            }
            _ => {}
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
                Tag::Table(aligns) => {
                    close_inline(&mut frames, &mut inline);
                    let align = aligns
                        .iter()
                        .map(|a| match a {
                            Alignment::Center => Align::Center,
                            Alignment::Right => Align::End,
                            Alignment::Left | Alignment::None => Align::Start,
                        })
                        .collect();
                    table = Some((MdTable { align, ..MdTable::default() }, false));
                }
                Tag::TableHead => {
                    if let Some((_, head)) = &mut table {
                        *head = true;
                    }
                }
                Tag::TableRow => {
                    if let Some((t, false)) = &mut table {
                        t.rows.push(Vec::new());
                    }
                }
                Tag::TableCell => inline.open = Some((None, Vec::new())),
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
                TagEnd::TableCell => {
                    let cell = inline.open.take().map(|(_, spans)| spans).unwrap_or_default();
                    match &mut table {
                        Some((t, true)) => t.head.push(cell),
                        Some((t, false)) => {
                            if let Some(row) = t.rows.last_mut() {
                                row.push(cell);
                            }
                        }
                        None => {}
                    }
                }
                TagEnd::TableHead => {
                    if let Some((_, head)) = &mut table {
                        *head = false;
                    }
                }
                TagEnd::Table => {
                    if let Some((t, _)) = table.take() {
                        push(&mut frames, Md::Table(t));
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
    // A table cut short shows what it has.
    if let Some((t, _)) = table {
        push(&mut frames, Md::Table(t));
    }
    match frames.pop() {
        Some(Frame::Root(blocks)) => blocks,
        _ => Vec::new(),
    }
}

/// How deep blocks nest at most (the root, then quotes, lists and items).
const MAX_FRAMES: usize = 16;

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

// Drawing.

/// A block as built: its node, the scope its effects and signals live in, and what a new source
/// sets in place. A new source is matched to it block by block: one of the same kind is updated
/// (a paragraph's text set, a list's items matched in turn), any other is built anew alone. Text
/// streaming into a reply then shapes only what changed, and a list growing an item builds that
/// item: the others, and any selection in them, stay.
struct Built {
    node: NodeId,
    scope: Scope,
    kind: BuiltKind,
}

enum BuiltKind {
    /// A paragraph (`None`) or a heading of that level.
    Text(Option<u8>, Signal<Vec<Span>>),
    Code(String, Signal<String>),
    /// Its shape (columns and rows); its cells' texts.
    Table((usize, usize), Vec<Signal<Vec<Span>>>),
    Rule,
    Quote(Vec<Built>),
    List(BuiltList),
}

struct BuiltList {
    start: Option<u64>,
    items: Vec<BuiltItem>,
    /// Each item's marker column, and its text's measured size (none for a task's box): every
    /// column is as wide as the widest.
    markers: Signal<Vec<Marker>>,
}

type Marker = (NodeId, Option<Signal<(f32, f32)>>);

struct BuiltItem {
    task: Option<bool>,
    row: NodeId,
    /// The column its blocks stack in.
    body: NodeId,
    scope: Scope,
    blocks: Vec<Built>,
}

/// What a new source changes, block by block, in `built` (the children of `parent`): those of
/// the same kind are updated, others built anew in place, the rest added or removed.
fn reconcile(cx: &mut Cx, built: &mut Vec<Built>, new: &[Md], parent: NodeId, owner: Scope, look: &Look) {
    let mut moved = false;
    for (i, md) in new.iter().enumerate() {
        if i >= built.len() {
            built.push(build(cx, md, owner, look));
            moved = true;
        } else if !update(cx, &mut built[i], md, look) {
            let fresh = build(cx, md, owner, look);
            let old = std::mem::replace(&mut built[i], fresh);
            drop_built(cx, old);
            moved = true;
        }
    }
    for old in built.drain(new.len().min(built.len())..) {
        drop_built(cx, old);
        moved = true;
    }
    if moved {
        let nodes: Vec<NodeId> = built.iter().map(|b| b.node).collect();
        cx.ui.borrow_mut().set_children(parent, &nodes);
    }
}

/// Sets what `md` says in `b`, if it is a block of the same kind; returns whether it was.
fn update(cx: &mut Cx, b: &mut Built, md: &Md, look: &Look) -> bool {
    match (&mut b.kind, md) {
        (BuiltKind::Text(None, s), Md::Para(spans)) => s.set(spans.clone()),
        (BuiltKind::Text(Some(l), s), Md::Heading(level, spans)) if *l == *level => s.set(spans.clone()),
        (BuiltKind::Code(l, s), Md::Code { lang, text }) if l == lang => s.set(text.clone()),
        (BuiltKind::Table(shape, cells), Md::Table(t)) if *shape == table_shape(t) => {
            for (s, spans) in cells.iter().zip(table_cells(t)) {
                s.set(spans.clone());
            }
        }
        (BuiltKind::Rule, Md::Rule) => {}
        (BuiltKind::Quote(inner), Md::Quote(blocks)) => reconcile(cx, inner, blocks, b.node, b.scope, look),
        (BuiltKind::List(list), Md::List { start, items }) if list.start == *start => update_list(cx, list, b.node, b.scope, items, look),
        _ => return false,
    }
    true
}

/// A list's items matched in turn: an item with the same box has its blocks reconciled; one
/// whose box changed is built anew, as are those added; those gone are removed.
fn update_list(cx: &mut Cx, list: &mut BuiltList, node: NodeId, scope: Scope, items: &[MdItem], look: &Look) {
    let mut moved = false;
    for (i, item) in items.iter().enumerate() {
        match list.items.get_mut(i) {
            Some(b) if b.task == item.task => reconcile(cx, &mut b.blocks, &item.blocks, b.body, b.scope, look),
            Some(_) => {
                let (fresh, marker) = build_item(cx, list.start, i, item, scope, look);
                list.markers.update(|m| m[i] = marker);
                let old = std::mem::replace(&mut list.items[i], fresh);
                drop_item(cx, old);
                moved = true;
            }
            None => {
                let (fresh, marker) = build_item(cx, list.start, i, item, scope, look);
                list.markers.update(|m| m.push(marker));
                list.items.push(fresh);
                moved = true;
            }
        }
    }
    if list.items.len() > items.len() {
        // Out of the widths' reach before their nodes go.
        list.markers.update(|m| m.truncate(items.len()));
        for old in list.items.drain(items.len()..) {
            drop_item(cx, old);
        }
        moved = true;
    }
    if moved {
        let rows: Vec<NodeId> = list.items.iter().map(|i| i.row).collect();
        cx.ui.borrow_mut().set_children(node, &rows);
    }
}

fn drop_built(cx: &Cx, b: Built) {
    b.scope.dispose();
    cx.ui.borrow_mut().remove(b.node);
}

fn drop_item(cx: &Cx, i: BuiltItem) {
    i.scope.dispose();
    cx.ui.borrow_mut().remove(i.row);
}

pub struct Markdown {
    source: Prop<String>,
    size: Option<TypeSize>,
    on_link: Option<LinkFn>,
    code_link: Option<CodeLink>,
    highlight: Option<Highlight>,
    italic: bool,
    color: Option<Prop<Color>>,
    dim: bool,
    end_mark: Option<Prop<bool>>,
}

/// What colours a code block: its code and language in, its spans out (none: plain).
type Highlight = Rc<dyn Fn(&str, &str) -> Vec<Span>>;

type LinkFn = Rc<RefCell<dyn FnMut(&str)>>;
type CodeLink = Rc<dyn Fn(&str) -> Option<String>>;

/// Markdown: paragraphs, headings, lists (task lists too), quotes, rules, code fences (as
/// `code_block`s), inline code, bold, italic, strikethrough and links; tables, a cell a text, one line each so rows line up.
/// One text per paragraph or list item, selectable within it. A new source changes only the
/// blocks that changed: text streaming in sets their texts, and a new item builds that item.
pub fn markdown(source: impl IntoProp<String>) -> Markdown {
    Markdown { source: source.into_prop(), size: None, on_link: None, code_link: None, highlight: None, italic: false, color: None, dim: false, end_mark: None }
}

impl Markdown {
    /// Its text's size (body unless told); headings step up from it.
    pub fn size(mut self, size: TypeSize) -> Markdown {
        self.size = Some(size);
        self
    }

    /// Runs `f` with a link's target when one is clicked.
    pub fn on_link(mut self, f: impl FnMut(&str) + 'static) -> Markdown {
        self.on_link = Some(Rc::new(RefCell::new(f)));
        self
    }

    /// Colours its code blocks with what `hook` makes of a block's code and language (spans
    /// covering the whole code; none leaves it plain).
    pub fn highlight(mut self, hook: impl Fn(&str, &str) -> Vec<Span> + 'static) -> Markdown {
        self.highlight = Some(Rc::new(hook));
        self
    }

    /// Makes inline code a link to what `hook` gives (a file path's target), if anything.
    pub fn link_for_code(mut self, hook: impl Fn(&str) -> Option<String> + 'static) -> Markdown {
        self.code_link = Some(Rc::new(hook));
        self
    }

    /// All of its text in italic (a thought, a note); code blocks stay upright.
    pub fn italic(mut self) -> Markdown {
        self.italic = true;
        self
    }

    /// Its text in `color` (a value, a signal or a closure) where a span says no other (links
    /// keep theirs); code blocks keep theirs.
    pub fn color(mut self, color: impl IntoProp<Color>) -> Markdown {
        self.color = Some(color.into_prop());
        self
    }

    /// Its text in the theme's dim colour (see `color`).
    pub fn dim(mut self) -> Markdown {
        self.dim = true;
        self
    }

    /// While `on` holds (a reply still streaming), an accent bar `▍` stands after its last text:
    /// the last paragraph, heading, list item or quote's text (after a code block, a table or a
    /// rule at the end, none). It moves as the text grows and goes when `on` turns false.
    pub fn end_mark(mut self, on: impl IntoProp<bool>) -> Markdown {
        self.end_mark = Some(on.into_prop());
        self
    }
}

/// What a block is drawn with.
#[derive(Clone)]
struct Look {
    theme: Rc<Theme>,
    size: TypeSize,
    on_link: Option<LinkFn>,
    highlight: Option<Highlight>,
    italic: bool,
    /// The text's colour where a span says no other.
    color: Option<Rc<dyn Fn() -> Color>>,
}

impl View for Markdown {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let color: Option<Rc<dyn Fn() -> Color>> = match (self.color, self.dim) {
            (Some(Prop::Const(c)), _) => Some(Rc::new(move || c)),
            (Some(Prop::Dyn(f)), _) => Some(f),
            (None, true) => {
                let dim = theme.text_dim;
                Some(Rc::new(move || dim))
            }
            (None, false) => None,
        };
        let mark = span(END_MARK).color(theme.accent);
        let look = Look { size: self.size.unwrap_or(theme.type_scale.body), theme, on_link: self.on_link, highlight: self.highlight, italic: self.italic, color };
        let end_mark = self.end_mark;
        let column = cx.ui.borrow_mut().new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, gap: taffy::Size { width: lp(0.0), height: lp(space::M) }, ..Style::default() });
        let owner = Scope::current();
        let code_link = self.code_link;
        let mut cx = cx.fork();
        let mut shown: Vec<Built> = Vec::new();
        let source = self.source;
        reactive::effect(move || {
            let text = match &source {
                Prop::Const(s) => s.clone(),
                Prop::Dyn(f) => f(),
            };
            let mut blocks = parse(&text, code_link.as_deref());
            if end_mark.as_ref().is_some_and(|on| match on {
                Prop::Const(on) => *on,
                Prop::Dyn(f) => f(),
            }) {
                put_end_mark(&mut blocks, mark.clone());
            }
            reconcile(&mut cx, &mut shown, &blocks, column, owner, &look);
        });
        column
    }
}

/// What stands after a streaming reply's last text.
const END_MARK: &str = "\u{258D}";

/// Adds `mark` after the last text of `blocks`, if they end in text (a paragraph, a heading, or
/// one inside the last list item or quote); after a code block, a table or a rule, nothing.
fn put_end_mark(blocks: &mut [Md], mark: Span) -> bool {
    match blocks.last_mut() {
        Some(Md::Para(spans) | Md::Heading(_, spans)) => {
            spans.push(mark);
            true
        }
        Some(Md::Quote(inner)) => put_end_mark(inner, mark),
        Some(Md::List { items, .. }) => items.last_mut().is_some_and(|item| put_end_mark(&mut item.blocks, mark)),
        _ => false,
    }
}

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

/// Builds `md` in a scope of its own under `owner`.
fn build(cx: &mut Cx, md: &Md, owner: Scope, look: &Look) -> Built {
    let scope = owner.child();
    let (node, kind) = scope.run(|| build_block(cx, md, scope, look));
    Built { node, scope, kind }
}

/// A paragraph's (or item's) text: its spans in a signal, selectable, its links handed on.
fn text_block(cx: &mut Cx, spans: Vec<Span>, size: TypeSize, look: &Look) -> (NodeId, Signal<Vec<Span>>) {
    let s = reactive::signal(spans);
    let italic = look.italic;
    let mut r = rich(move || if italic { s.get().into_iter().map(Span::italic).collect() } else { s.get() }).size(size).selectable();
    if let Some(color) = look.color.clone() {
        r = r.color(move || color());
    }
    if let Some(f) = &look.on_link {
        let f = f.clone();
        r = r.on_link(move |t| (f.borrow_mut())(t));
    }
    (r.build(cx), s)
}

fn build_block(cx: &mut Cx, block: &Md, scope: Scope, look: &Look) -> (NodeId, BuiltKind) {
    let theme = look.theme.clone();
    match block {
        Md::Para(spans) => {
            let (node, s) = text_block(cx, spans.clone(), look.size, look);
            (node, BuiltKind::Text(None, s))
        }
        Md::Heading(level, spans) => {
            let size = theme.type_scale.heading_step(look.size.size, *level as u16).unwrap_or(look.size);
            let (node, s) = text_block(cx, spans.clone(), size, look);
            (node, BuiltKind::Text(Some(*level), s))
        }
        Md::List { start, items } => {
            let mut built = Vec::with_capacity(items.len());
            let mut markers = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                let (b, marker) = build_item(cx, *start, i, item, scope, look);
                built.push(b);
                markers.push(marker);
            }
            let markers = reactive::signal(markers);
            // Every marker column as wide as the widest marker and a gap, 24 at least: "2024." doesn't
            // run into its item, and the items stay aligned.
            let ui = cx.ui.clone();
            reactive::effect(move || {
                markers.with(|markers| {
                    let widest = markers.iter().filter_map(|(_, m)| m.map(|m| m.get().0)).fold(0.0f32, f32::max);
                    let w = (((widest + space::S) / 4.0).ceil() * 4.0).max(MARKER);
                    let mut ui = ui.borrow_mut();
                    for &(column, _) in markers {
                        ui.update_style(column, |s| s.size.width = Dimension::length(w));
                    }
                });
            });
            let mut ui = cx.ui.borrow_mut();
            let list = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, gap: taffy::Size { width: lp(0.0), height: lp(space::XS) }, ..Style::default() });
            let rows: Vec<NodeId> = built.iter().map(|b: &BuiltItem| b.row).collect();
            ui.set_children(list, &rows);
            (list, BuiltKind::List(BuiltList { start: *start, items: built, markers }))
        }
        Md::Quote(inner) => {
            let built: Vec<Built> = inner.iter().map(|b| build(cx, b, scope, look)).collect();
            let mut ui = cx.ui.borrow_mut();
            let quote = ui.new_box(
                BoxStyle { stripe: Some(theme.text_faint), ..BoxStyle::default() },
                Style { flex_direction: FlexDirection::Column, padding: taffy::Rect { left: lp(space::L), right: lp(0.0), top: lp(0.0), bottom: lp(0.0) }, gap: taffy::Size { width: lp(0.0), height: lp(space::M) }, ..Style::default() },
            );
            let nodes: Vec<NodeId> = built.iter().map(|b| b.node).collect();
            ui.set_children(quote, &nodes);
            (quote, BuiltKind::Quote(built))
        }
        Md::Rule => (separator().build(cx), BuiltKind::Rule),
        Md::Code { lang, text } => {
            let s = reactive::signal(text.clone());
            let mut block = code_block(move || s.get()).lang(lang.clone());
            if let Some(hook) = look.highlight.clone() {
                let lang = lang.clone();
                block = block.spans(move || s.with(|code| hook(code, &lang)));
            }
            (block.build(cx), BuiltKind::Code(lang.clone(), s))
        }
        Md::Table(t) => build_table(cx, t, look),
    }
}

/// A table's columns and rows (the head counted), which decide whether a new source updates it in
/// place: a cell streaming in sets its text; a new row or column builds it anew.
fn table_shape(t: &MdTable) -> (usize, usize) {
    let columns = t.head.len().max(t.rows.iter().map(Vec::len).max().unwrap_or(0));
    (columns, t.rows.len() + 1)
}

/// Every cell of a table in its shape, head first, row by row; a row short of cells has empty
/// ones.
fn table_cells(t: &MdTable) -> Vec<Vec<Span>> {
    let (columns, _) = table_shape(t);
    let row = |cells: &Vec<Vec<Span>>| (0..columns).map(|c| cells.get(c).cloned().unwrap_or_default()).collect::<Vec<_>>();
    std::iter::once(&t.head).chain(&t.rows).flat_map(row).collect()
}

/// A table: a column per column of cells, each as wide as its widest, in an area that scrolls
/// sideways when they're wider than it; cells keep to one line, so rows line up. The head is
/// bold on `sunken`, every other row tinted, a hairline around it all.
fn build_table(cx: &mut Cx, t: &MdTable, look: &Look) -> (NodeId, BuiltKind) {
    let theme = look.theme.clone();
    let shape = table_shape(t);
    let (columns, rows) = shape;
    let cells = table_cells(t);
    let mut signals = Vec::with_capacity(cells.len());
    let mut nodes = vec![Vec::with_capacity(rows); columns];
    let [r, g, b, _] = theme.text;
    let stripe = [r, g, b, 0.04];
    for (i, spans) in cells.into_iter().enumerate() {
        let (row, column) = (i / columns.max(1), i % columns.max(1));
        let spans = if row == 0 { spans.into_iter().map(|s| s.bold()).collect() } else { spans };
        let (text, s) = text_block(cx, spans, look.size, look);
        signals.push(s);
        let background = if row == 0 { Some(theme.sunken) } else if row % 2 == 0 { Some(stripe) } else { None };
        let cell = cx.ui.borrow_mut().new_box(BoxStyle { background, ..BoxStyle::default() }, Style { padding: taffy::Rect { left: lp(space::M), right: lp(space::M), top: lp(space::XS), bottom: lp(space::XS) }, ..Style::default() });
        // A tinted cell in a corner follows the table's rounded corner.
        if background.is_some() {
            let r = radius::SMALL;
            let (top, bottom, left, right) = (row == 0, row + 1 == rows, column == 0, column + 1 == columns);
            let corners = [if top && left { r } else { 0.0 }, if top && right { r } else { 0.0 }, if bottom && right { r } else { 0.0 }, if bottom && left { r } else { 0.0 }];
            if corners.iter().any(|&c| c > 0.0) {
                cx.ui.borrow_mut().set_corners(cell, Some(corners));
            }
        }
        cx.ui.borrow_mut().set_children(cell, &[text]);
        nodes[column].push(cell);
    }
    let mut ui = cx.ui.borrow_mut();
    let grid = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Row, flex_shrink: 0.0, ..Style::default() });
    // The hairline is a box over the cells: as the grid's own, their tints would cover it.
    let zero = LengthPercentageAuto::length(0.0);
    let frame = ui.new_box(
        BoxStyle { border: 1.0, border_color: theme.border, radius: radius::SMALL, ..BoxStyle::default() },
        Style { position: taffy::Position::Absolute, inset: taffy::Rect { left: zero, right: zero, top: zero, bottom: zero }, ..Style::default() },
    );
    ui.set_inert(frame, true);
    let mut parts: Vec<NodeId> = nodes
        .into_iter()
        .enumerate()
        .map(|(c, cells)| {
            let align = match t.align.get(c).copied().unwrap_or_default() {
                Align::Start => AlignItems::START,
                Align::Center => AlignItems::CENTER,
                Align::End => AlignItems::END,
            };
            // Cells stretch across their column for the tints; their text keeps to the side.
            let column = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, flex_shrink: 0.0, ..Style::default() });
            for &cell in &cells {
                ui.update_style(cell, |s| {
                    s.flex_direction = FlexDirection::Column;
                    s.align_items = align;
                });
            }
            ui.set_children(column, &cells);
            column
        })
        .collect();
    parts.push(frame);
    ui.set_children(grid, &parts);
    drop(ui);
    // The grid holds its own width (a column wider than the area scrolls); a box after it keeps
    // the area from stretching it.
    let area = scroll(Raw(grid)).horizontal().build(cx);
    (area, BuiltKind::Table(shape, signals))
}

/// A node already built, as a view.
struct Raw(NodeId);

impl View for Raw {
    fn build(self, _: &mut Cx) -> NodeId {
        self.0
    }
}

/// Item `i` of a list, in a scope of its own under `owner`: its marker column and its blocks.
fn build_item(cx: &mut Cx, start: Option<u64>, i: usize, item: &MdItem, owner: Scope, look: &Look) -> (BuiltItem, Marker) {
    let scope = owner.child();
    scope.run(|| {
        let marker = marker(cx, start, i, item.task, look);
        let blocks: Vec<Built> = item.blocks.iter().map(|b| build(cx, b, scope, look)).collect();
        let mut ui = cx.ui.borrow_mut();
        let body = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, flex_grow: 1.0, gap: taffy::Size { width: lp(0.0), height: lp(space::S) }, ..Style::default() });
        let inner: Vec<NodeId> = blocks.iter().map(|b| b.node).collect();
        ui.set_children(body, &inner);
        let row = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Row, align_items: AlignItems::START, ..Style::default() });
        ui.set_children(row, &[marker.0, body]);
        (BuiltItem { task: item.task, row, body, scope, blocks }, marker)
    })
}

/// The marker column of a list item (a bullet, its number, or a task's box), and its text's
/// measured size, if it has text.
fn marker(cx: &mut Cx, start: Option<u64>, i: usize, task: Option<bool>, look: &Look) -> (NodeId, Option<Signal<(f32, f32)>>) {
    let theme = &look.theme;
    let line = look.size.line;
    let column = cx.ui.borrow_mut().new_box(
        BoxStyle::default(),
        Style { size: taffy::Size { width: Dimension::length(MARKER), height: Dimension::length(line) }, flex_shrink: 0.0, align_items: AlignItems::CENTER, ..Style::default() },
    );
    let mut measured = None;
    let inner = match task {
        Some(done) => {
            let side = Dimension::length(16.0);
            let (bg, border) = if done { (Some(theme.accent), 0.0) } else { (None, 1.0) };
            let b = cx.ui.borrow_mut().new_box(
                BoxStyle { background: bg, border, border_color: theme.text_faint, radius: radius::SMALL, ..BoxStyle::default() },
                Style { size: taffy::Size { width: side, height: side }, align_items: AlignItems::CENTER, justify_content: taffy::JustifyContent::CENTER, ..Style::default() },
            );
            if done {
                let check = icon(Icon::Check).size(12.0).color(theme.on_accent).build(cx);
                cx.ui.borrow_mut().set_children(b, &[check]);
            }
            b
        }
        None => {
            let mark = match start {
                Some(n) => format!("{}.", n + i as u64),
                None => "•".to_owned(),
            };
            let m = reactive::signal((0.0f32, 0.0f32));
            measured = Some(m);
            let id = rich(vec![span(mark)]).size(look.size).color(theme.text_dim).build(cx);
            cx.ui.borrow_mut().set_measure(id, m);
            id
        }
    };
    cx.ui.borrow_mut().set_children(column, &[inner]);
    (column, measured)
}

/// How wide a list's marker column is.
const MARKER: f32 = 24.0;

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
        assert_eq!(blocks[0], Md::Heading(1, vec![span("Title").bold()]), "bold through");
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
    fn a_table_is_its_cells() {
        let source = "| a | **b** |\n|:--|--:|\n| 1 | `2` |\n| 3 |\n";
        let Md::Table(t) = &md(source)[0] else { panic!() };
        assert_eq!(t.align, vec![Align::Start, Align::End]);
        assert_eq!(t.head, vec![vec![span("a")], vec![span("b").bold()]]);
        assert_eq!(t.rows, vec![vec![vec![span("1")], vec![span("2").code()]], vec![vec![span("3")], vec![]]], "a short row filled with empty cells");
        assert_eq!(table_shape(t), (2, 3));
        assert_eq!(table_cells(t).len(), 6);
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
        let mut depth = 0;
        while let [Md::Quote(inner)] = blocks.as_slice() {
            blocks = inner.clone();
            depth += 1;
        }
        assert_eq!(depth, MAX_FRAMES - 1, "nested no deeper than that");
        assert_eq!(blocks, vec![para(vec![span("deep")])], "what was deeper goes in the deepest");
        assert_eq!(md("```rust\nfn unfinished("), vec![Md::Code { lang: "rust".into(), text: "fn unfinished(".into() }]);
    }
}
