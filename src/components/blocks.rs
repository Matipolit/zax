//! Blocks content is shown in: panels (a sunken group, in one view or spread over a list's rows)
//! and disclosures (a header that opens a body, built the first time it opens).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use taffy::{AlignItems, Dimension, FlexDirection, LengthPercentage, Style};

use crate::icons::Icon;
use crate::motion;
use crate::reactive::{self, Scope, Signal};
use crate::theme::{Theme, radius, space};
use crate::ui::{BoxStyle, CursorShape, NodeId};
use crate::view::{Cx, Prop, View, ViewSeq};
use crate::widgets::icon;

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
    cx.ui.borrow_mut().new_box(BoxStyle { background: Some(cx.theme.sunken), radius: radius::MEDIUM, ..BoxStyle::default() }, style)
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
    let mut ui = cx.ui.borrow_mut();
    ui.set_background(id, Some(theme.sunken));
    ui.set_corners(id, Some(part.corners()));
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
