//! Screens over a window's base view: a page that covers it (settings, a file), a card asking
//! something over it dimmed. The topmost screen open has the pointer, the keyboard and Tab; what
//! it covers stays built (its state kept: a list's place, a draft) but is inert, and what a whole
//! screen covers isn't drawn either. Escape goes back (the screen's `on_back`), and so does a press
//! beside a card. Opening a screen takes the keyboard to it; closing it gives the keyboard back
//! to what had it before, if that can still take it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use taffy::{AlignItems, FlexDirection, JustifyContent, LengthPercentageAuto, Position, Style};

use crate::keys::{Key, KeyEvent, Mods};
use crate::reactive::{self, Scope, Signal};
use crate::ui::{BoxStyle, NodeId};
use crate::view::{AnyView, Cx, IntoProp, Prop, View};

/// How much of what is under it a screen covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    /// All of it, on the theme's canvas: what is under it isn't drawn.
    Whole,
    /// A card in the middle, over what is under it dimmed; a press beside the card goes back.
    Card,
}

/// A screen of `screens`: a view, when it is open, how it covers what is under it, and what
/// going back from it does.
pub struct Screen {
    view: AnyView,
    open: Prop<bool>,
    cover: Cover,
    back: Option<Rc<dyn Fn()>>,
}

/// A screen showing `view`, covering the whole window while `.open(…)` holds.
pub fn screen(view: impl View + 'static) -> Screen {
    Screen { view: AnyView::new(view), open: Prop::Const(false), cover: Cover::Whole, back: None }
}

impl Screen {
    /// Whether it shows: a value, signal or closure.
    pub fn open(mut self, open: impl IntoProp<bool>) -> Screen {
        self.open = open.into_prop();
        self
    }

    /// A card in the middle over what is under it, dimmed, instead of a whole page. The view is
    /// the card (its look is the app's); a press on it is its own.
    pub fn card(mut self) -> Screen {
        self.cover = Cover::Card;
        self
    }

    /// What going back does (Escape, a press beside a card): usually closing it, which is the
    /// app's to do (the screen may refuse, as a page running something might). Without it,
    /// Escape does nothing: a question that waits for an answer.
    pub fn on_back(mut self, back: impl Fn() + 'static) -> Screen {
        self.back = Some(Rc::new(back));
        self
    }
}

pub struct Screens {
    base: AnyView,
    screens: Vec<Screen>,
}

/// `base` with `screens` over it, the later ones above the earlier. See the module's comment.
pub fn screens(base: impl View + 'static, screens: Vec<Screen>) -> Screens {
    Screens { base: AnyView::new(base), screens }
}

/// A screen as built: its own box, whether it is open, how it covers, and what had the keyboard
/// before it opened.
struct Built {
    root: NodeId,
    open: Signal<bool>,
    cover: Cover,
    came_from: Cell<Option<NodeId>>,
}

impl View for Screens {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let base = self.base.build(cx);
        let container = cx.ui.borrow_mut().new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, ..Style::default() });
        let zero = LengthPercentageAuto::length(0.0);
        let dim = if theme.dark { [0.0, 0.0, 0.0, 0.55] } else { [0.0, 0.0, 0.0, 0.32] };
        let plain: Style = Style::default();
        let mut built = Vec::new();
        let mut children = vec![base];
        for screen in self.screens {
            let view = screen.view.build(cx);
            let card = screen.cover == Cover::Card;
            let root = {
                let mut ui = cx.ui.borrow_mut();
                let root = ui.new_box(
                    BoxStyle { background: Some(if card { dim } else { theme.canvas }), ..BoxStyle::default() },
                    Style {
                        position: Position::Absolute,
                        inset: taffy::Rect { left: zero, right: zero, top: zero, bottom: zero },
                        flex_direction: FlexDirection::Column,
                        align_items: if card { AlignItems::CENTER } else { plain.align_items },
                        justify_content: if card { JustifyContent::CENTER } else { plain.justify_content },
                        ..Style::default()
                    },
                );
                if card {
                    // A press on the card is the card's; beside it, it goes back.
                    let holder = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, ..Style::default() });
                    ui.set_children(holder, &[view]);
                    ui.set_on_click(holder, Rc::new(RefCell::new(|| {})), Scope::current());
                    ui.set_children(root, &[holder]);
                    if let Some(back) = screen.back.clone() {
                        ui.set_on_click(root, Rc::new(RefCell::new(move || back())), Scope::current());
                    }
                } else {
                    ui.set_children(root, &[view]);
                }
                // It can hold the keyboard itself, so that its keys come first: Escape goes back,
                // and a card lets nothing under it hear a key.
                ui.set_focus_signal(root, reactive::signal(false));
                let back = screen.back.clone();
                let keys = move |ev: &KeyEvent| {
                    if ev.is(Key::Escape, Mods::NONE) {
                        if let Some(back) = &back {
                            back();
                        }
                        return true;
                    }
                    card && ev.key != Key::Tab
                };
                ui.set_on_key(root, Rc::new(RefCell::new(keys)), Scope::current());
                ui.set_visible(root, false);
                root
            };
            let open = reactive::signal(false);
            screen.open.bind(move |on| open.set(on));
            children.push(root);
            built.push(Built { root, open, cover: screen.cover, came_from: Cell::new(None) });
        }
        cx.ui.borrow_mut().set_children(container, &children);
        let ui = cx.ui.clone();
        let mut top_before: Option<usize> = None;
        reactive::effect(move || {
            let open: Vec<bool> = built.iter().map(|b| b.open.get()).collect();
            reactive::untrack(|| {
                let mut ui = ui.borrow_mut();
                let top = open.iter().rposition(|&o| o);
                // The topmost whole screen open: nothing under it is drawn.
                let whole = (0..built.len()).rev().find(|&i| open[i] && built[i].cover == Cover::Whole);
                // What had the keyboard, before anything new is made inert.
                let focused = ui.focused().filter(|&f| ui.is_alive(f));
                ui.set_visible(base, whole.is_none());
                ui.set_inert(base, top.is_some());
                for (i, b) in built.iter().enumerate() {
                    ui.set_visible(b.root, open[i] && whole.is_none_or(|w| i >= w));
                    ui.set_inert(b.root, top != Some(i));
                }
                if top != top_before {
                    match top {
                        // One opened above what was on top: the keyboard goes to it.
                        Some(t) if top_before.is_none_or(|before| t > before) => {
                            built[t].came_from.set(focused.filter(|&f| !ui.is_under(f, built[t].root)));
                            ui.set_focus(Some(built[t].root));
                        }
                        // The top one closed: the keyboard goes back to what had it before.
                        _ => {
                            let back = top_before.and_then(|before| built.get(before)).and_then(|b| b.came_from.take());
                            let back = back.filter(|&f| ui.is_alive(f) && !ui.is_inert(f));
                            ui.set_focus(back.or(top.map(|t| built[t].root)));
                        }
                    }
                    top_before = top;
                }
            });
        });
        container
    }
}
