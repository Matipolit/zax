//! Menus and selects. A menu is a raised popup of items below its view, taking the keyboard:
//! Up and Down move the highlight (over items that can be chosen), Enter or Space choose, Escape
//! or a click elsewhere closes it. The highlight follows the pointer too, and eases (`quick`). A
//! select is a button showing the chosen option; it opens the menu of options, the chosen one
//! checked.

use std::cell::RefCell;
use std::rc::Rc;

use taffy::{AlignItems, FlexDirection, LengthPercentage, LengthPercentageAuto, Style};

use super::buttons::{DISABLED, button};
use super::chips::separator;
use crate::icons::{Glyph, Icon};
use crate::keys::{Key, KeyEvent};
use crate::motion;
use crate::reactive::{self, Scope, Signal};
use crate::theme::{over, radius, space};
use crate::ui::{BoxStyle, CursorShape, Handler, NodeId};
use crate::view::{Cx, IntoProp, Prop, View, ViewExt};
use crate::widgets::{Popup, attach_popup, column, icon, text};

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

/// One line of a menu: an item to choose, or a separator.
pub struct MenuItem(Entry);

enum Entry {
    Item { label: Prop<String>, icon: Option<(Glyph, Option<crate::ui::Color>)>, checked: Prop<bool>, enabled: Prop<bool>, on_select: Option<Handler>, extra: Extra },
    Separator,
}

/// What an item may show besides its label, icon and check.
#[derive(Default)]
struct Extra {
    /// Shown while the pointer rests on it.
    tooltip: Option<Prop<String>>,
    /// Dim words at its end, in a colour of their own if given ("3 waiting").
    detail: Option<(String, Option<crate::ui::Color>)>,
    /// Its label in bold (the one shown now).
    bold: bool,
}

/// An item labelled `label`; give it `.on_select(…)`.
pub fn item(label: impl IntoProp<String>) -> MenuItem {
    MenuItem(Entry::Item { label: label.into_prop(), icon: None, checked: Prop::Const(false), enabled: Prop::Const(true), on_select: None, extra: Extra::default() })
}

impl MenuItem {
    /// A hairline between groups of items.
    pub fn separator() -> MenuItem {
        MenuItem(Entry::Separator)
    }

    fn set(mut self, f: impl FnOnce(&mut Option<(Glyph, Option<crate::ui::Color>)>, &mut Prop<bool>, &mut Prop<bool>, &mut Option<Handler>)) -> MenuItem {
        if let Entry::Item { icon, checked, enabled, on_select, .. } = &mut self.0 {
            f(icon, checked, enabled, on_select);
        }
        self
    }

    /// An icon before its label, in the dim text colour.
    pub fn icon(self, glyph: impl Into<Glyph>) -> MenuItem {
        let glyph = glyph.into();
        self.set(|i, _, _, _| *i = Some((glyph, None)))
    }

    /// An icon before its label in a colour of its own (a brand's logo).
    pub fn icon_colored(self, glyph: impl Into<Glyph>, color: crate::ui::Color) -> MenuItem {
        let glyph = glyph.into();
        self.set(|i, _, _, _| *i = Some((glyph, Some(color))))
    }

    /// A check at its end while true: the current choice.
    pub fn checked(self, on: impl IntoProp<bool>) -> MenuItem {
        let on = on.into_prop();
        self.set(|_, c, _, _| *c = on)
    }

    /// Whether it can be chosen; disabled, it fades, and the keys pass over it.
    pub fn enabled(self, on: impl IntoProp<bool>) -> MenuItem {
        let on = on.into_prop();
        self.set(|_, _, e, _| *e = on)
    }

    fn extra(mut self, f: impl FnOnce(&mut Extra)) -> MenuItem {
        if let Entry::Item { extra, .. } = &mut self.0 {
            f(extra);
        }
        self
    }

    /// Words shown while the pointer rests on it (what a model is good at).
    pub fn tooltip(self, words: impl IntoProp<String>) -> MenuItem {
        let words = words.into_prop();
        self.extra(|e| e.tooltip = Some(words))
    }

    /// A few dim words at its end, before its check.
    pub fn detail(self, words: impl Into<String>) -> MenuItem {
        let words = words.into();
        self.extra(|e| e.detail = Some((words, None)))
    }

    /// `detail` in a colour of its own ("3 waiting" in amber).
    pub fn detail_colored(self, words: impl Into<String>, color: crate::ui::Color) -> MenuItem {
        let words = words.into();
        self.extra(|e| e.detail = Some((words, Some(color))))
    }

    /// Its label in bold (the one shown now).
    pub fn bold(self) -> MenuItem {
        self.extra(|e| e.bold = true)
    }

    /// What choosing it does; the menu closes after.
    pub fn on_select(self, f: impl FnMut() + 'static) -> MenuItem {
        let f: Handler = Rc::new(RefCell::new(f));
        self.set(|_, _, _, s| *s = Some(f))
    }
}

/// Opens the menu of `items` below `anchor` while `open` holds; see `ViewExt::menu`.
pub(crate) fn attach(cx: &Cx, anchor: NodeId, open: Signal<bool>, items: Rc<dyn Fn() -> Vec<MenuItem>>) {
    let menu_radius = cx.theme.menu.radius.unwrap_or(cx.theme.radii.medium);
    let spec = Popup::below().align_start().grab().radius(menu_radius);
    let content = Rc::new(move |cx: &mut Cx| build_menu(cx, anchor, open, items(), true));
    attach_popup(cx, anchor, open, spec, content);
    // Its view gone, the menu is closed: built again with the same signal, it doesn't open by
    // itself.
    reactive::on_cleanup(move || {
        if open.is_alive() {
            open.set(false);
        }
    });
}

/// Opens the menu `items` makes at the pointer when the secondary button goes down over `anchor`
/// (or over what it holds, unless that has a menu of its own); see `ViewExt::context_menu`.
pub(crate) fn attach_context(cx: &Cx, anchor: NodeId, items: Rc<dyn Fn() -> Vec<MenuItem>>) {
    let open = reactive::signal(false);
    let point = reactive::signal((0.0f32, 0.0f32));
    let press = move |c: crate::ui::Click| {
        point.set((c.x, c.y));
        // Open already (another right-click in it): it opens again where this one is.
        if open.get_untracked() {
            open.set(false);
        }
        open.set(true);
    };
    cx.ui.borrow_mut().add_button_handler(anchor, crate::ui::MouseButton::Secondary, crate::ui::On::Press, Rc::new(RefCell::new(press)), Scope::current());
    let menu_radius = cx.theme.menu.radius.unwrap_or(cx.theme.radii.medium);
    let spec = Popup::at(point).grab().radius(menu_radius);
    let content = Rc::new(move |cx: &mut Cx| build_menu(cx, anchor, open, items(), false));
    attach_popup(cx, anchor, open, spec, content);
    reactive::on_cleanup(move || {
        if open.is_alive() {
            open.set(false);
        }
    });
}

/// What choosing an item needs: its action, and whether it can be chosen now.
type Choice = (Option<Handler>, Signal<bool>);

fn build_menu(cx: &mut Cx, anchor: NodeId, open: Signal<bool>, items: Vec<MenuItem>, anchor_wide: bool) -> NodeId {
    let theme = cx.theme.clone();
    // At least 200 px, and (opened by a button) as wide as what opened it, on the grid.
    let width = if anchor_wide { (cx.ui.borrow().bounds(anchor).w.max(200.0) / 4.0).ceil() * 4.0 } else { 200.0 };
    let list = cx.ui.borrow_mut().new_box(
        BoxStyle::default(),
        Style {
            flex_direction: FlexDirection::Column,
            padding: taffy::Rect { left: lp(space::XS), right: lp(space::XS), top: lp(space::XS), bottom: lp(space::XS) },
            min_size: taffy::Size { width: LengthPercentageAuto::length(width), height: LengthPercentageAuto::auto() },
            ..Style::default()
        },
    );
    let highlight: Signal<Option<usize>> = reactive::signal(None);
    let choices: Rc<RefCell<Vec<Option<Choice>>>> = Default::default();
    // Chooses item `i`, if it can be: runs it, then closes the menu.
    let choose = {
        let choices = choices.clone();
        move |i: usize| {
            let Some(Some((handler, on))) = choices.borrow().get(i).cloned() else { return };
            if !on.get_untracked() || !open.get_untracked() {
                return;
            }
            if let Some(h) = handler {
                (h.borrow_mut())();
            }
            open.set(false);
        }
    };
    let menu_style = theme.menu;
    let outer_radius = menu_style.radius.unwrap_or(theme.radii.medium);
    let row_radius = radius::inside(outer_radius, space::XS);
    let [r, g, b, _] = theme.text;
    let clear = [r, g, b, 0.0];
    let lit = over(clear, theme.hover);
    let picked = [r, g, b, if theme.dark { 0.07 } else { 0.06 }];
    let mut nodes = Vec::with_capacity(items.len());
    for (i, MenuItem(entry)) in items.into_iter().enumerate() {
        let Entry::Item { label, icon: glyph, checked, enabled, on_select, extra } = entry else {
            nodes.push(column((separator(),)).padding_xy(2.0, space::XS).build(cx));
            choices.borrow_mut().push(None);
            continue;
        };
        let is_checked = Rc::new(checked_prop(checked));
        let row = cx.ui.borrow_mut().new_box(
            BoxStyle { radius: row_radius, ..BoxStyle::default() },
            Style {
                flex_direction: FlexDirection::Row,
                min_size: taffy::Size { width: LengthPercentageAuto::auto(), height: LengthPercentageAuto::length(menu_style.row_height) },
                padding: taffy::Rect { left: lp(menu_style.row_padding_x), right: lp(menu_style.row_padding_x), top: lp(0.0), bottom: lp(0.0) },
                gap: taffy::Size { width: lp(space::S), height: lp(0.0) },
                align_items: AlignItems::CENTER,
                ..Style::default()
            },
        );
        let mut parts = Vec::new();
        if menu_style.checked_accent_bar {
            let is_checked = is_checked.clone();
            let accent = theme.accent;
            let bar = cx.ui.borrow_mut().new_box(
                BoxStyle { background: Some([0.0; 4]), radius: 1.0, ..BoxStyle::default() },
                Style {
                    position: taffy::Position::Absolute,
                    inset: taffy::Rect { left: LengthPercentageAuto::length(0.0), right: LengthPercentageAuto::auto(), top: LengthPercentageAuto::length(5.0), bottom: LengthPercentageAuto::length(5.0) },
                    size: taffy::Size { width: taffy::Dimension::length(2.0), height: taffy::Dimension::auto() },
                    ..Style::default()
                },
            );
            let ui = cx.ui.clone();
            reactive::effect(move || {
                let c = if is_checked() { accent } else { [0.0; 4] };
                ui.borrow_mut().set_background(bar, Some(c));
            });
            parts.push(bar);
        }
        if let Some((glyph, color)) = glyph {
            parts.push(icon(glyph).size(14.0).color(color.unwrap_or(theme.text_dim)).build(cx));
        }
        let words = match (label, extra.bold) {
            (Prop::Const(s), false) => text(s).size(theme.type_scale.small.size).grow(1.0).build(cx),
            (Prop::Dyn(f), false) => text(move || f()).size(theme.type_scale.small.size).grow(1.0).build(cx),
            (Prop::Const(s), true) => crate::widgets::rich(vec![crate::text::span(s).weight(600)]).size(theme.type_scale.small).grow(1.0).build(cx),
            (Prop::Dyn(f), true) => crate::widgets::rich(move || vec![crate::text::span(f()).weight(600)]).size(theme.type_scale.small).grow(1.0).build(cx),
        };
        parts.push(words);
        if let Some((detail, color)) = extra.detail {
            let t = text(detail).size(theme.type_scale.caption.size);
            parts.push(match color {
                Some(c) => t.color(c).build(cx),
                None => t.dim().build(cx),
            });
        }
        {
            let is_checked = is_checked.clone();
            parts.push(icon(Icon::Check).size(14.0).color(theme.accent).visible(move || is_checked()).build(cx));
        }
        let (hover, on) = (reactive::signal(false), reactive::signal(true));
        {
            let mut ui = cx.ui.borrow_mut();
            ui.set_children(row, &parts);
            ui.set_hover_signal(row, hover);
            ui.set_cursor(row, CursorShape::Pointer);
            let choose = choose.clone();
            ui.set_on_click(row, Rc::new(RefCell::new(move || choose(i))), Scope::current());
        }
        let ui = cx.ui.clone();
        enabled.bind(move |e| {
            let mut ui = ui.borrow_mut();
            ui.set_enabled(row, e);
            ui.set_opacity(row, if e { 1.0 } else { DISABLED });
            on.set(e);
        });
        // The pointer lights what it is over; leaving, it puts out only its own light.
        reactive::effect(move || {
            if hover.get() {
                highlight.set(Some(i));
            } else if highlight.get_untracked() == Some(i) {
                highlight.set(None);
            }
        });
        let checked_fill = menu_style.checked_fill;
        let fill = motion::animated(
            Prop::Dyn(Rc::new(move || {
                if highlight.get() == Some(i) && on.get() {
                    lit
                } else if checked_fill && is_checked() {
                    picked
                } else {
                    clear
                }
            })),
            theme.motion.quick,
        );
        let ui = cx.ui.clone();
        reactive::effect(move || ui.borrow_mut().set_background(row, Some(fill.get())));
        if let Some(words) = extra.tooltip {
            crate::components::tooltip::attach(cx, row, words);
        }
        choices.borrow_mut().push(Some((on_select, on)));
        nodes.push(row);
    }
    // The keys: the list has the focus while the menu is open.
    let focus = reactive::signal(false);
    let keys = move |ev: &KeyEvent| {
        let n = choices.borrow().len();
        let can = |i: usize| choices.borrow().get(i).is_some_and(|c| c.as_ref().is_some_and(|(_, on)| on.get_untracked()));
        let step = |from: Option<usize>, down: bool| -> Option<usize> {
            let mut order: Vec<usize> = (0..n).collect();
            if !down {
                order.reverse();
            }
            let start = from.and_then(|f| order.iter().position(|&i| i == f)).map_or(0, |p| p + 1);
            order[start..].iter().copied().find(|&i| can(i)).or(from)
        };
        let now = highlight.get_untracked();
        match ev.key {
            Key::Down => highlight.set(step(now, true)),
            Key::Up => highlight.set(step(now, false)),
            Key::Home => highlight.set(step(None, true)),
            Key::End => highlight.set(step(None, false)),
            Key::Enter | Key::Char(' ') => {
                if let Some(i) = now {
                    choose(i);
                }
            }
            _ => return false,
        }
        true
    };
    let mut ui = cx.ui.borrow_mut();
    ui.set_children(list, &nodes);
    ui.set_focus_signal(list, focus);
    ui.set_on_key(list, Rc::new(RefCell::new(keys)), Scope::current());
    ui.set_focus(Some(list));
    list
}

fn checked_prop(p: Prop<bool>) -> impl Fn() -> bool + 'static {
    move || match &p {
        Prop::Const(v) => *v,
        Prop::Dyn(f) => f(),
    }
}

// Selects.

pub struct Select {
    options: Vec<String>,
    selected: Signal<usize>,
    small: bool,
    enabled: Prop<bool>,
}

/// One of `options` (`selected`, two-way, is its index), shown on a button with a chevron; a
/// click opens the menu of options, the chosen one checked.
pub fn select(options: impl IntoIterator<Item = impl Into<String>>, selected: Signal<usize>) -> Select {
    Select { options: options.into_iter().map(Into::into).collect(), selected, small: false, enabled: Prop::Const(true) }
}

impl Select {
    /// 28 px tall, with smaller text.
    pub fn small(mut self) -> Select {
        self.small = true;
        self
    }

    pub fn enabled(mut self, on: impl IntoProp<bool>) -> Select {
        self.enabled = on.into_prop();
        self
    }
}

impl View for Select {
    fn build(self, cx: &mut Cx) -> NodeId {
        let options = Rc::new(self.options);
        let selected = self.selected;
        let shown = options.clone();
        let mut b = button(move || shown.get(selected.get()).cloned().unwrap_or_default()).icon_end(Icon::ChevronDown).enabled(self.enabled);
        if self.small {
            b = b.small();
        }
        let id = b.build(cx);
        let open = reactive::signal(false);
        cx.ui.borrow_mut().set_on_click(id, Rc::new(RefCell::new(move || open.update(|o| *o = !*o))), Scope::current());
        let items = move || {
            options.iter().enumerate().map(|(i, o)| item(o.clone()).checked(move || selected.get() == i).on_select(move || selected.set(i))).collect()
        };
        attach(cx, id, open, Rc::new(items));
        id
    }
}
