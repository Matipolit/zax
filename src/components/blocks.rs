//! Blocks content is shown in: panels (a sunken group, in one view or spread over a list's rows)
//! and disclosures (a header that opens a body, built the first time it opens).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use taffy::{AlignItems, Dimension, FlexDirection, LengthPercentage, Style};

use crate::icons::Icon;
use crate::motion;
use crate::reactive::{self, Scope, Signal};
use super::chips::separator;
use crate::text::{Span, span};
use crate::theme::{Theme, radius, space};
use crate::ui::{BoxStyle, CursorShape, LineTint, NodeId};
use crate::view::{AnyView, Cx, IntoProp, Prop, View, ViewExt, ViewSeq};
use crate::widgets::{column, icon, rich, row, scroll, text};

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

// Panels.

pub struct Panel<C> {
    children: C,
}

/// Its children one under another on `sunken`, rounded: a group set apart from what is around
/// it (the agent's work, a settings group).
pub fn panel<C: ViewSeq>(children: C) -> Panel<C> {
    Panel { children }
}

impl<C: ViewSeq> View for Panel<C> {
    fn build(self, cx: &mut Cx) -> NodeId {
        let id = new_panel(cx);
        let children = self.children.build_seq(cx);
        cx.ui.borrow_mut().set_children(id, &children);
        id
    }
}

fn new_panel(cx: &Cx) -> NodeId {
    let style = Style {
        flex_direction: FlexDirection::Column,
        padding: taffy::Rect { left: lp(space::M), right: lp(space::M), top: lp(space::M), bottom: lp(space::M) },
        gap: taffy::Size { width: lp(0.0), height: lp(space::S) },
        ..Style::default()
    };
    cx.ui.borrow_mut().new_box(BoxStyle { background: Some(cx.theme.sunken), radius: cx.theme.radii.medium, ..BoxStyle::default() }, style)
}

/// Which part of a panel spread over a list's rows a row is: only its ends are rounded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelPart {
    First,
    Middle,
    Last,
    /// A panel of one row.
    Only,
}

impl PanelPart {
    /// Its corners: top-left, top-right, bottom-right, bottom-left.
    pub fn corners(self) -> [f32; 4] {
        let m = radius::MEDIUM;
        match self {
            PanelPart::First => [m, m, 0.0, 0.0],
            PanelPart::Middle => [0.0; 4],
            PanelPart::Last => [0.0, 0.0, m, m],
            PanelPart::Only => [m; 4],
        }
    }
}

/// Makes `id` that part of a panel: `sunken`, with the part's corners.
pub(crate) fn apply_panel_part(cx: &Cx, id: NodeId, part: PanelPart, theme: &Theme) {
    let m = theme.radii.medium;
    let corners = match part {
        PanelPart::First => [m, m, 0.0, 0.0],
        PanelPart::Middle => [0.0; 4],
        PanelPart::Last => [0.0, 0.0, m, m],
        PanelPart::Only => [m; 4],
    };
    let mut ui = cx.ui.borrow_mut();
    ui.set_background(id, Some(theme.sunken));
    ui.set_corners(id, Some(corners));
}

// Disclosures.

pub struct Disclosure<H> {
    header: H,
    body: Rc<dyn Fn(&mut Cx) -> NodeId>,
    open: Option<Signal<bool>>,
}

/// A header with a chevron; a click on it opens the body below. The body is built the first time
/// it opens and kept after: the chevron turns and the body grows open to its height (`standard`),
/// clipped; closed, it takes no place.
pub fn disclosure<H: View, V: View + 'static>(header: H, body: impl Fn() -> V + 'static) -> Disclosure<H> {
    Disclosure { header, body: Rc::new(move |cx: &mut Cx| body().build(cx)), open: None }
}

impl<H> Disclosure<H> {
    /// Whether it is open, two-way: a click sets it, setting it opens or closes it.
    pub fn open(mut self, open: Signal<bool>) -> Disclosure<H> {
        self.open = Some(open);
        self
    }
}

impl<H: View> View for Disclosure<H> {
    fn build(self, cx: &mut Cx) -> NodeId {
        let header = self.header.build(cx);
        build_disclosure(cx, header, self.body, self.open)
    }
}

fn build_disclosure(cx: &mut Cx, header: NodeId, body: Rc<dyn Fn(&mut Cx) -> NodeId>, open: Option<Signal<bool>>) -> NodeId {
    let theme = cx.theme.clone();
    let open = open.unwrap_or_else(|| reactive::signal(false));
    let shown = motion::animated(Prop::Dyn(Rc::new(move || if open.get() { 1.0f32 } else { 0.0 })), theme.motion.standard);
    let chevron = icon(Icon::ChevronRight).size(16.0).color(theme.text_dim).rotation(move || 90.0 * shown.get()).build(cx);
    let (outer, holder) = {
        let mut ui = cx.ui.borrow_mut();
        let row = ui.new_box(
            BoxStyle::default(),
            Style { flex_direction: FlexDirection::Row, gap: taffy::Size { width: lp(space::S), height: lp(0.0) }, align_items: AlignItems::CENTER, ..Style::default() },
        );
        ui.set_children(row, &[chevron, header]);
        ui.set_cursor(row, CursorShape::Pointer);
        ui.set_on_click(row, Rc::new(RefCell::new(move || open.update(|o| *o = !*o))), Scope::current());
        let holder = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, size: taffy::Size { width: Dimension::auto(), height: Dimension::length(0.0) }, ..Style::default() });
        ui.set_clip(holder, true);
        let outer = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, ..Style::default() });
        ui.set_children(outer, &[row, holder]);
        (outer, holder)
    };
    // The body: built the first time it opens, in the disclosure's own scope (kept while closed).
    let owner = Scope::current();
    let measured = reactive::signal((0.0f32, 0.0f32));
    let built = Rc::new(Cell::new(false));
    let mut body_cx = cx.fork();
    reactive::effect(move || {
        if !open.get() || built.get() {
            return;
        }
        built.set(true);
        let inner = owner.run(|| body(&mut body_cx));
        let mut ui = body_cx.ui.borrow_mut();
        ui.update_style(inner, |s| s.flex_shrink = 0.0);
        ui.set_measure(inner, measured);
        ui.set_children(holder, &[inner]);
    });
    let ui = cx.ui.clone();
    reactive::effect(move || {
        let g = shown.get();
        let h = measured.get().1 * g;
        // Closed, it takes no place at all.
        let display = if g > 0.0 { taffy::Display::Flex } else { taffy::Display::None };
        ui.borrow_mut().update_style(holder, |s| {
            s.size.height = Dimension::length(h);
            s.display = display;
        });
    });
    outer
}

// Code blocks.

pub struct CodeBlock {
    code: Prop<String>,
    lang: Prop<String>,
    spans: Option<Prop<Vec<Span>>>,
    tints: Prop<Vec<LineTint>>,
    wrap: bool,
    size: Option<f32>,
    bare: bool,
}

/// Code on `sunken`: a header with its language and a copy button (a check shows for 1.5 s after
/// copying), then the code in monospace, selectable, scrolling sideways when wider than the
/// block. Its last line break isn't a line.
pub fn code_block(code: impl IntoProp<String>) -> CodeBlock {
    CodeBlock { code: code.into_prop(), lang: Prop::Const(String::new()), spans: None, tints: Prop::Const(Vec::new()), wrap: false, size: None, bare: false }
}

impl CodeBlock {
    /// Its language, as a fence names it (`text` is shown when there is none).
    pub fn lang(mut self, lang: impl IntoProp<String>) -> CodeBlock {
        self.lang = lang.into_prop();
        self
    }

    /// The code as coloured spans (highlighted), instead of plain; they are set in monospace.
    /// Their text is the code's; none shows the code plain.
    pub fn spans(mut self, spans: impl IntoProp<Vec<Span>>) -> CodeBlock {
        self.spans = Some(spans.into_prop());
        self
    }

    /// Runs of lines tinted behind the code (a diff's added and removed).
    pub fn tints(mut self, tints: impl IntoProp<Vec<LineTint>>) -> CodeBlock {
        self.tints = tints.into_prop();
        self
    }

    /// Long lines wrap instead of scrolling sideways (a diff).
    pub fn wrap(mut self) -> CodeBlock {
        self.wrap = true;
        self
    }

    /// Its code's font size, logical pixels (the theme's small size otherwise), on the type
    /// scale's line height for it (a size off the scale: a line of 1.5 times it, on the 4 px
    /// grid).
    pub fn size(mut self, size: f32) -> CodeBlock {
        self.size = Some(size);
        self
    }

    /// The code alone: no header, copy button, frame or padding, only its monospace text,
    /// selectable, with its spans and line tints, scrolling sideways unless wrapped (a tool's
    /// detail, a diff, inside something that frames it).
    pub fn bare(mut self) -> CodeBlock {
        self.bare = true;
        self
    }
}

/// How long a copy's check shows.
const COPIED: std::time::Duration = std::time::Duration::from_millis(1500);

fn reader<T: Clone + 'static>(p: Prop<T>) -> Rc<dyn Fn() -> T> {
    match p {
        Prop::Const(v) => Rc::new(move || v.clone()),
        Prop::Dyn(f) => f,
    }
}

/// The text shown for `code`: without its last line break.
fn shown(mut code: String) -> String {
    if code.ends_with('\n') {
        code.pop();
    }
    code
}

impl View for CodeBlock {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let code = reader(self.code);
        let lang = reader(self.lang);
        let label = move || {
            let l = lang();
            if l.is_empty() { "text".to_owned() } else { l }
        };
        let header = row((text(label).size(theme.type_scale.small.size).color(theme.text_dim).grow(1.0), CopyButton { code: code.clone() }))
            .padding_xy(space::M, space::XS)
            .align_center();
        // The code: one text, in monospace, its last line break not shown; wrapped, a line
        // breaks anywhere it must.
        let wrap = self.wrap;
        let set = move |s: Span| if wrap { s.mono().break_anywhere() } else { s.mono() };
        let spans: Rc<dyn Fn() -> Vec<Span>> = match self.spans {
            Some(p) => {
                let given = reader(p);
                let code = code.clone();
                Rc::new(move || {
                    // No spans (a language the colouring doesn't know): the code, plain.
                    let given = given();
                    if given.is_empty() {
                        return vec![set(span(shown(code())))];
                    }
                    let mut spans: Vec<Span> = given.into_iter().map(set).collect();
                    if let Some(last) = spans.last_mut() {
                        last.text = shown(std::mem::take(&mut last.text));
                    }
                    spans
                })
            }
            None => Rc::new(move || vec![set(span(shown(code())))]),
        };
        let size = match self.size {
            Some(size) => crate::theme::TypeSize { size, line: theme.type_scale.line_for(size).unwrap_or_else(|| (size * 1.5 / 4.0).round() * 4.0) },
            None => theme.type_scale.small,
        };
        let tinted = Tinted { spans, tints: self.tints, size };
        let pad = if self.bare { 0.0 } else { space::M };
        let body: AnyView = if self.wrap {
            AnyView::new(column((tinted,)).padding(pad))
        } else {
            AnyView::new(scroll(column((tinted,)).padding(pad).grow(1.0)).horizontal())
        };
        if self.bare {
            return body.build(cx);
        }
        column((header, separator(), body)).background(theme.sunken).border(theme.controls.border, theme.border).radius(theme.radii.medium).build(cx)
    }
}

/// The code's text, its line tints bound to it.
struct Tinted {
    spans: Rc<dyn Fn() -> Vec<Span>>,
    tints: Prop<Vec<LineTint>>,
    size: crate::theme::TypeSize,
}

impl View for Tinted {
    fn build(self, cx: &mut Cx) -> NodeId {
        let spans = self.spans;
        let id = rich(move || spans()).size(self.size).selectable().build(cx);
        let ui = cx.ui.clone();
        self.tints.bind(move |t| ui.borrow_mut().set_line_tints(id, t));
        id
    }
}

/// A small ghost "Copy" button whose icon cross-fades to a check for a while after copying.
struct CopyButton {
    code: Rc<dyn Fn() -> String>,
}

impl View for CopyButton {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let (stamp, copied) = (reactive::signal(0u32), reactive::signal(false));
        let clipboard = cx.clipboard();
        let code = self.code;
        let id = super::button("Copy")
            .small()
            .ghost()
            .on_click(move || {
                clipboard.copy(code());
                stamp.update(|s| *s = s.wrapping_add(1));
            })
            .build(cx);
        // The check for a while after each copy; a copy before it ends starts it again.
        reactive::effect(move || {
            if stamp.get() == 0 {
                return;
            }
            copied.set(true);
            reactive::timeout(COPIED, move || copied.set(false));
        });
        let over = |glyph: Icon, color| {
            icon(glyph).size(16.0).color(color).layout(|s: &mut Style| {
                s.position = taffy::Position::Absolute;
                let zero = taffy::LengthPercentageAuto::length(0.0);
                s.inset = taffy::Rect { left: zero, top: zero, right: taffy::LengthPercentageAuto::auto(), bottom: taffy::LengthPercentageAuto::auto() };
            })
        };
        let (copy, check) = (over(Icon::Copy, theme.text).build(cx), over(Icon::Check, theme.positive).build(cx));
        let side = Dimension::length(16.0);
        let stack = cx.ui.borrow_mut().new_box(BoxStyle::default(), Style { size: taffy::Size { width: side, height: side }, flex_shrink: 0.0, ..Style::default() });
        {
            let mut ui = cx.ui.borrow_mut();
            ui.set_children(stack, &[copy, check]);
            let mut children = ui.children(id);
            children.insert(0, stack);
            ui.set_children(id, &children);
            ui.set_opacity(check, 0.0);
        }
        let g = motion::animated(Prop::Dyn(Rc::new(move || if copied.get() { 1.0f32 } else { 0.0 })), theme.motion.quick);
        let ui = cx.ui.clone();
        reactive::effect(move || {
            let g = g.get();
            let mut ui = ui.borrow_mut();
            ui.set_opacity(copy, 1.0 - g);
            ui.set_opacity(check, g);
        });
        id
    }
}
