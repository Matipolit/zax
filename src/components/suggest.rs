//! Suggestions: a field's popup of completions for the word at its caret (commands after a `/`,
//! names after an `@`, paths). The field asks a source with its text and caret; while the source
//! offers something and the field has the focus, the popup shows it beside the word it would
//! replace. Up and Down move the highlight (round from either end), Enter or Tab takes it,
//! Escape closes the popup until the source offers nothing again; a click takes one too, and the
//! field keeps its focus. The keys go to the field as ever while it is closed. The popup takes
//! no keyboard: typing goes on in the field, and filters it.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use taffy::{AlignItems, FlexDirection, LengthPercentage, LengthPercentageAuto, Style};

use crate::keys::{Key, KeyEvent};
use crate::motion;
use crate::reactive::{self, Scope, Signal};
use crate::theme::{over, radius, space};
use crate::ui::{BoxStyle, CursorShape, NodeId, Side};
use crate::view::{Cx, Prop, View};
use crate::widgets::{Popup, attach_popup, text};

/// One thing to offer: what it shows (`label`, and a dimmer `detail` after it) and what taking it
/// puts in place of the word (`insert`; the label unless told).
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub label: String,
    pub detail: String,
    pub insert: String,
}

/// A suggestion showing `label`, which taking puts in place of the word.
pub fn suggestion(label: impl Into<String>) -> Suggestion {
    let label = label.into();
    Suggestion { insert: label.clone(), label, detail: String::new() }
}

impl Suggestion {
    /// A few dim words after its label.
    pub fn detail(mut self, detail: impl Into<String>) -> Suggestion {
        self.detail = detail.into();
        self
    }

    /// What taking it puts in the text (its label otherwise).
    pub fn insert(mut self, insert: impl Into<String>) -> Suggestion {
        self.insert = insert.into();
        self
    }
}

/// What a source offers for a text and caret: the bytes the one taken replaces, and the
/// suggestions, best first. None of them: nothing shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestions {
    pub range: Range<usize>,
    pub items: Vec<Suggestion>,
}

/// A field's source of suggestions: its text and caret (a byte) in.
pub(crate) type Source = Rc<dyn Fn(&str, usize) -> Option<Suggestions>>;

/// At most this many show; the source's order says which.
pub const MOST: usize = 8;

/// Gives field `field` (which takes keys before its text, `text`) the suggestions `source`
/// offers, in a popup on `side` of the word they replace.
pub(crate) fn attach(cx: &Cx, field: NodeId, text: NodeId, value: Signal<String>, focus: Signal<bool>, source: Source, side: Side) {
    let caret = reactive::signal(0usize);
    cx.ui.borrow_mut().set_edit_caret(text, caret);
    // What is offered now, and whether Escape closed it (until nothing is offered).
    let offered: Signal<Option<Suggestions>> = reactive::signal(None);
    let dismissed = reactive::signal(false);
    reactive::effect(move || {
        let now = if focus.get() { value.with(|t| source(t, t.floor_char_boundary(caret.get()))) } else { None };
        let now = now.filter(|s| !s.items.is_empty()).map(|mut s| {
            s.items.truncate(MOST);
            s
        });
        if now.is_none() {
            dismissed.set(false);
        }
        offered.set(now);
    });
    let open = reactive::signal(false);
    reactive::effect(move || open.set(offered.with(Option::is_some) && !dismissed.get()));
    // Its word's start: the popup stands beside it.
    let start = reactive::signal(0usize);
    reactive::effect(move || {
        if let Some(r) = offered.with(|o| o.as_ref().map(|s| s.range.start)) {
            start.set(r);
        }
    });
    // The suggestions alone (the word they replace changes with each key; they may not): the
    // rows are built again only when these change, and the first is highlighted again.
    let items: Signal<Vec<Suggestion>> = reactive::signal(Vec::new());
    reactive::effect(move || {
        if let Some(now) = offered.with(|o| o.as_ref().map(|s| s.items.clone())) {
            items.set(now);
        }
    });
    let highlight = reactive::signal(0usize);
    reactive::effect(move || {
        items.with(|_| ());
        highlight.set(0);
    });
    let ui = cx.ui.clone();
    let take: Rc<dyn Fn(usize)> = Rc::new(move |i: usize| {
        let Some((range, insert)) = offered.with_untracked(|o| o.as_ref().and_then(|s| s.items.get(i).map(|item| (s.range.clone(), item.insert.clone())))) else { return };
        ui.borrow_mut().edit_replace(text, range, &insert);
    });
    let keys = {
        let take = take.clone();
        move |ev: &KeyEvent| {
            if !open.get_untracked() || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
                return false;
            }
            let n = offered.with_untracked(|o| o.as_ref().map_or(0, |s| s.items.len()));
            let at = highlight.get_untracked();
            match ev.key {
                Key::Down => highlight.set((at + 1) % n),
                Key::Up => highlight.set((at + n - 1) % n),
                Key::Enter | Key::Tab => take(at),
                Key::Escape => dismissed.set(true),
                _ => return false,
            }
            true
        }
    };
    cx.ui.borrow_mut().set_on_key(field, Rc::new(RefCell::new(keys)), Scope::current());
    let spec = match side {
        Side::Above => Popup::above(),
        _ => Popup::below(),
    };
    let content = Rc::new(move |cx: &mut Cx| build_list(cx, items, highlight, take.clone()));
    attach_popup(cx, text, open, spec.align_start().at_text(start), content);
}

/// The popup's list: a row per suggestion, built again when they change (and kept while it
/// fades out).
fn build_list(cx: &mut Cx, items: Signal<Vec<Suggestion>>, highlight: Signal<usize>, take: Rc<dyn Fn(usize)>) -> NodeId {
    let theme = cx.theme.clone();
    let list = cx.ui.borrow_mut().new_box(
        BoxStyle::default(),
        Style {
            flex_direction: FlexDirection::Column,
            padding: taffy::Rect { left: lp(space::XS), right: lp(space::XS), top: lp(space::XS), bottom: lp(space::XS) },
            min_size: taffy::Size { width: LengthPercentageAuto::length(240.0), height: LengthPercentageAuto::auto() },
            ..Style::default()
        },
    );
    let owner = Scope::current();
    let mut built: Option<Scope> = None;
    let mut cx = cx.fork();
    reactive::effect(move || {
        let items = items.get();
        if let Some(old) = built.take() {
            old.dispose();
        }
        let scope = owner.child();
        let rows: Vec<NodeId> = scope.run(|| items.iter().enumerate().map(|(i, item)| build_row(&mut cx, i, item, highlight, take.clone(), &theme)).collect());
        let mut ui = cx.ui.borrow_mut();
        for old in ui.children(list) {
            ui.remove(old);
        }
        ui.set_children(list, &rows);
        built = Some(scope);
    });
    list
}

fn build_row(cx: &mut Cx, i: usize, item: &Suggestion, highlight: Signal<usize>, take: Rc<dyn Fn(usize)>, theme: &crate::Theme) -> NodeId {
    let row = cx.ui.borrow_mut().new_box(
        BoxStyle { radius: radius::inside(radius::LARGE, space::XS), ..BoxStyle::default() },
        Style {
            flex_direction: FlexDirection::Row,
            min_size: taffy::Size { width: LengthPercentageAuto::auto(), height: LengthPercentageAuto::length(36.0) },
            padding: taffy::Rect { left: lp(space::M), right: lp(space::M), top: lp(0.0), bottom: lp(0.0) },
            gap: taffy::Size { width: lp(space::M), height: lp(0.0) },
            align_items: AlignItems::CENTER,
            ..Style::default()
        },
    );
    let mut parts = vec![text(item.label.clone()).build(cx)];
    if !item.detail.is_empty() {
        parts.push(text(item.detail.clone()).size(theme.type_scale.small.size).dim().build(cx));
    }
    let hover = reactive::signal(false);
    {
        let mut ui = cx.ui.borrow_mut();
        ui.set_children(row, &parts);
        ui.set_hover_signal(row, hover);
        ui.set_cursor(row, CursorShape::Pointer);
        ui.set_on_click(row, Rc::new(RefCell::new(move || take(i))), Scope::current());
    }
    reactive::effect(move || {
        if hover.get() {
            highlight.set(i);
        }
    });
    let [r, g, b, _] = theme.text;
    let clear = [r, g, b, 0.0];
    let lit = over(clear, theme.hover);
    let fill = motion::animated(Prop::Dyn(Rc::new(move || if highlight.get() == i { lit } else { clear })), theme.motion.quick);
    let ui = cx.ui.clone();
    reactive::effect(move || ui.borrow_mut().set_background(row, Some(fill.get())));
    row
}

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}
