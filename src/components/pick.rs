//! A list to pick from: rows of `Rows<T>`, one of them selected by its key. A click selects a row
//! and gives the list the focus; then Up and Down (Home and End) move the selection. The pointer
//! tints the row under it (`quick`). One highlight stands behind the selected row and slides to
//! the next one chosen (`standard`); a row that moves (one above it grew) takes it along at once.
//! The first selection shows at once, and none hides it, as does a key no row has. A row selected
//! far from the view (not laid out) takes the highlight at once when it comes near.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use taffy::{AlignItems, Dimension, FlexDirection, LengthPercentage, LengthPercentageAuto, Position, Style};

use crate::geom::LRect;
use crate::keys::{Key, KeyEvent};
use crate::motion::{self, Transition};
use crate::reactive::{self, Scope, Signal};
use crate::theme::{Theme, over, radius, space};
use crate::ui::{BoxStyle, CursorShape, NodeId};
use crate::view::{AnyView, Cx, Prop, View};
use crate::widgets::{Rows, for_rows};

pub struct PickList<T: 'static, K: 'static> {
    rows: Rows<T>,
    selected: Signal<Option<K>>,
    key: Rc<dyn Fn(&T) -> K>,
    view: Rc<dyn Fn(Signal<T>) -> AnyView>,
}

/// A list of `rows`, each shown by `view`; the one whose `key` is `selected` (two-way) is
/// highlighted. Keys tell rows apart while rows come and go (a thread's id, not its index).
pub fn pick_list<T, K, V>(rows: Rows<T>, selected: Signal<Option<K>>, key: impl Fn(&T) -> K + 'static, view: impl Fn(Signal<T>) -> V + 'static) -> PickList<T, K>
where
    T: PartialEq + 'static,
    K: PartialEq + Clone + 'static,
    V: View + 'static,
{
    PickList { rows, selected, key: Rc::new(key), view: Rc::new(move |row| AnyView::new(view(row))) }
}

/// A row as the list knows it: its node, whether it is the selected one (reading the selection
/// and its value), and its box in the list.
type Entry = (NodeId, Rc<dyn Fn() -> bool>, Signal<LRect>);

/// What every row shares: the rows there are (and a count bumped as they come and go), and the
/// list's node.
#[derive(Clone)]
struct Shared {
    rows: Rc<RefCell<Vec<Entry>>>,
    changed: Signal<u32>,
    list: Signal<Option<NodeId>>,
}

impl<T, K> View for PickList<T, K>
where
    T: PartialEq + 'static,
    K: PartialEq + Clone + 'static,
{
    fn build(self, cx: &mut Cx) -> NodeId {
        let shared = Shared { rows: Default::default(), changed: reactive::signal(0), list: reactive::signal(None) };
        let (selected, key, view, rows) = (self.selected, self.key, self.view, self.rows);
        let row_view = {
            let (shared, key) = (shared.clone(), key.clone());
            move |row: Signal<T>| {
                let mine = {
                    let key = key.clone();
                    Rc::new(move || selected.with(|s| s.as_ref().is_some_and(|k| row.with(|r| key(r) == *k))))
                };
                let choose = {
                    let key = key.clone();
                    Rc::new(move || selected.set(Some(row.with_untracked(|r| key(r)))))
                };
                PickRow { inner: view(row), mine, choose, shared: shared.clone() }
            }
        };
        let list = for_rows(rows, row_view).build(cx);
        // Moves the selection `by` rows (or to an end), from the selected one.
        let step = move |by: isize| {
            let n = rows.len();
            if n == 0 {
                return;
            }
            let now = selected.with_untracked(|s| s.clone()).and_then(|k| (0..n).position(|i| rows.row(i).with_untracked(|r| key(r) == k)));
            let to = match (now, by) {
                (_, isize::MIN) => 0,
                (_, isize::MAX) => n - 1,
                (None, _) => 0,
                (Some(i), by) => i.saturating_add_signed(by).min(n - 1),
            };
            selected.set(Some(rows.row(to).with_untracked(|r| key(r))));
        };
        frame(cx, list, &shared, Rc::new(step))
    }
}

/// The list's frame: the highlight behind the list, following the selected row; the focus and the
/// keys. Not generic.
fn frame(cx: &mut Cx, list: NodeId, shared: &Shared, step: Rc<dyn Fn(isize)>) -> NodeId {
    let theme = cx.theme.clone();
    let zero = || LengthPercentageAuto::length(0.0);
    let (container, highlight) = {
        let mut ui = cx.ui.borrow_mut();
        let container = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, ..Style::default() });
        // Explicit insets: Taffy places an absolute child with auto ones against the root, and
        // takes a right inset against it too; its width is its row's.
        let highlight = ui.new_box(
            BoxStyle { background: Some(theme.accent_soft), radius: radius::MEDIUM, ..BoxStyle::default() },
            Style { position: Position::Absolute, inset: taffy::Rect { left: zero(), right: LengthPercentageAuto::auto(), top: zero(), bottom: LengthPercentageAuto::auto() }, ..Style::default() },
        );
        ui.set_children(container, &[highlight, list]);
        (container, highlight)
    };
    shared.list.set(Some(list));
    // Where the highlight is: the selected row's box, if it has one (a row far from the view has
    // none until it comes near); the row it was last on; and whether it is to slide there.
    let target: Signal<Option<LRect>> = reactive::signal(None);
    let toward = reactive::signal(0.0f32);
    let last: Rc<Cell<Option<NodeId>>> = Default::default();
    let slide = Rc::new(Cell::new(false));
    let (rows, changed) = (shared.rows.clone(), shared.changed);
    {
        let slide = slide.clone();
        reactive::effect(move || {
            changed.get();
            let found = rows.borrow().iter().find(|(_, mine, _)| mine()).map(|&(row, _, place)| (row, place));
            // A row is never less than 32 tall: none is a row not placed yet.
            let at = found.map(|(row, place)| (row, place.get())).filter(|(_, r)| r.h > 0.0);
            match at {
                Some((row, r)) => {
                    // Another row chosen while the highlight shows: it slides; else it is there
                    // at once (its first showing, or its row moved).
                    let showing = target.get_untracked().is_some();
                    slide.set(showing && last.get().is_some_and(|l| l != row));
                    last.set(Some(row));
                    toward.set(r.y);
                    target.set(Some(r));
                }
                None => {
                    last.set(None);
                    target.set(None);
                }
            }
        });
    }
    let standard = theme.motion.standard;
    let y = motion::animated_by(Prop::Dyn(Rc::new(move || toward.get())), move |_| if slide.replace(false) { standard } else { Transition::None });
    let ui = cx.ui.clone();
    reactive::effect(move || {
        let t = target.get();
        let mut ui = ui.borrow_mut();
        ui.set_visible(highlight, t.is_some());
        let (w, h) = t.map_or((0.0, 0.0), |r| (r.w, r.h));
        ui.update_style(highlight, |s| s.size = taffy::Size { width: Dimension::length(w), height: Dimension::length(h) });
    });
    let ui = cx.ui.clone();
    reactive::effect(move || ui.borrow_mut().set_offset(highlight, (0.0, y.get())));
    let focus = reactive::signal(false);
    let keys = move |ev: &KeyEvent| {
        if ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
            return false;
        }
        match ev.key {
            Key::Down => step(1),
            Key::Up => step(-1),
            Key::Home => step(isize::MIN),
            Key::End => step(isize::MAX),
            _ => return false,
        }
        true
    };
    let mut ui = cx.ui.borrow_mut();
    ui.set_focus_signal(container, focus);
    ui.set_on_key(container, Rc::new(RefCell::new(keys)), Scope::current());
    container
}

/// A row: its view in a box that the pointer tints, a click on which selects it.
struct PickRow {
    inner: AnyView,
    mine: Rc<dyn Fn() -> bool>,
    choose: Rc<dyn Fn()>,
    shared: Shared,
}

impl View for PickRow {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let inner = self.inner.build(cx);
        let row = cx.ui.borrow_mut().new_box(
            BoxStyle { radius: radius::MEDIUM, ..BoxStyle::default() },
            Style {
                flex_direction: FlexDirection::Row,
                min_size: taffy::Size { width: LengthPercentageAuto::auto(), height: LengthPercentageAuto::length(32.0) },
                padding: taffy::Rect { left: lp(space::M), right: lp(space::M), top: lp(space::XS), bottom: lp(space::XS) },
                align_items: AlignItems::CENTER,
                ..Style::default()
            },
        );
        let (hover, place) = (reactive::signal(false), reactive::signal(LRect::default()));
        {
            let mut ui = cx.ui.borrow_mut();
            ui.set_children(row, &[inner]);
            ui.set_hover_signal(row, hover);
            ui.set_cursor(row, CursorShape::Pointer);
            let choose = self.choose;
            ui.set_on_click(row, Rc::new(RefCell::new(move || choose())), Scope::current());
            ui.set_place_watch(row, place);
        }
        // A press on it gives the list the focus (for the keys).
        let list = self.shared.list;
        let ui = cx.ui.clone();
        reactive::effect(move || {
            let container = list.get().and_then(|l| ui.borrow().parent(l));
            if let Some(c) = container {
                ui.borrow_mut().set_focus_target(row, c);
            }
        });
        tint(cx, row, hover, &theme);
        // The list knows it while it lives.
        let Shared { rows, changed, .. } = self.shared;
        rows.borrow_mut().push((row, self.mine, place));
        changed.update(|c| *c = c.wrapping_add(1));
        reactive::on_cleanup(move || {
            rows.borrow_mut().retain(|(r, _, _)| *r != row);
            if changed.is_alive() {
                changed.update(|c| *c = c.wrapping_add(1));
            }
        });
        row
    }
}

/// The pointer's tint on a row, eased.
fn tint(cx: &Cx, row: NodeId, hover: Signal<bool>, theme: &Theme) {
    let [r, g, b, _] = theme.text;
    let clear = [r, g, b, 0.0];
    let lit = over(clear, theme.hover);
    let fill = motion::animated(Prop::Dyn(Rc::new(move || if hover.get() { lit } else { clear })), theme.motion.quick);
    let ui = cx.ui.clone();
    reactive::effect(move || ui.borrow_mut().set_background(row, Some(fill.get())));
}

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}
