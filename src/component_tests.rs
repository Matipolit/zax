//! The components, headless: built through `Driver`, input in, what they show and cost out.

use std::cell::Cell;
use std::rc::Rc;

use crate::tests::*;
use crate::{Driver, Signal, Theme, ViewExt, column, rich, span, spinner, text, text_field};

/// A box around `label` that counts its clicks, reports press and hover, and is the box (the
/// text's parent) to disable.
fn clickable(label: &'static str) -> (Driver, Rc<Cell<u32>>, Signal<bool>, Signal<bool>) {
    let clicks = Rc::new(Cell::new(0));
    let mut signals = None;
    let c = clicks.clone();
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let (pressed, hovered) = (cx.signal(false), cx.signal(false));
        signals = Some((pressed, hovered));
        column((column((text(label),)).padding(16.0).cursor(crate::CursorShape::Pointer).on_click(move || c.set(c.get() + 1)).pressed(pressed).hovered(hovered),)).padding(20.0).align_start()
    });
    d.update();
    let (pressed, hovered) = signals.unwrap();
    (d, clicks, pressed, hovered)
}

fn parent_of(d: &Driver, label: &str) -> crate::NodeId {
    d.ui.borrow().parent(node(d, label)).unwrap()
}

#[test]
fn a_disabled_view_takes_no_click_or_press_but_still_hover() {
    let (mut d, clicks, pressed, hovered) = clickable("target");
    let target = parent_of(&d, "target");
    d.ui.borrow_mut().set_enabled(target, false);
    assert!(!d.ui.borrow().is_enabled(target));
    point_at(&mut d, "target");
    assert!(hovered.get_untracked(), "a disabled view still takes hover");
    d.press();
    assert!(!pressed.get_untracked(), "nor is it pressed");
    d.release();
    d.update();
    assert_eq!(clicks.get(), 0, "a disabled view takes no click");
    assert_eq!(d.ui.borrow().cursor(), crate::CursorShape::Default);
    d.ui.borrow_mut().set_enabled(target, true);
    click(&mut d, "target");
    assert_eq!(clicks.get(), 1, "enabled again, it does");
}

#[test]
fn inside_a_disabled_view_nothing_takes_a_click() {
    let (mut d, clicks, _, _) = clickable("inner");
    let inner = parent_of(&d, "inner");
    let outer = d.ui.borrow().parent(inner).unwrap();
    d.ui.borrow_mut().set_enabled(outer, false);
    assert!(!d.ui.borrow().is_enabled(inner), "disabled with its ancestor");
    click(&mut d, "inner");
    assert_eq!(clicks.get(), 0);
}

#[test]
fn a_disabled_text_field_takes_no_focus() {
    let mut d = Driver::new(1.0, (500, 200), Theme::default(), |_| column((text_field().placeholder("type here"),)).padding(20.0).align_start());
    d.update();
    let field = d.ui.borrow().parent(d.ui.borrow().parent(node(&d, "type here")).unwrap()).unwrap();
    d.ui.borrow_mut().set_enabled(field, false);
    click(&mut d, "type here");
    assert_eq!(d.ui.borrow().focused(), None, "a disabled field takes no focus");
}

#[test]
fn a_hairline_is_on_the_grid() {
    let lint = |h: f32| {
        let mut d = Driver::new(1.0, (300, 200), Theme::default(), move |_| column((column(Vec::<crate::AnyView>::new()).height(h).background([1.0; 4]),)).width(100.0));
        d.update();
        d.design_lint()
    };
    assert!(lint(1.0).is_empty(), "a 1 px rule is a hairline: {:?}", lint(1.0));
    assert!(!lint(2.0).is_empty(), "2 px is off the grid");
}

#[test]
fn tabular_figures_give_every_digit_one_width() {
    // A font whose figures are proportional by default, so that the feature is what evens them.
    let theme = Theme::new([0.2, 0.4, 0.9, 1.0], true, crate::tests::PROPORTIONAL_FIGURES, "");
    let width = |s: &'static str, tabular: bool| {
        let mut d = Driver::new(1.0, (600, 200), theme.clone(), move |_| {
            let sp = if tabular { span(s).tabular() } else { span(s) };
            column((rich(vec![sp]),)).align_start()
        });
        d.update();
        let b = d.ui.borrow().bounds(node(&d, s));
        b.w
    };
    assert_ne!(width("1111", false), width("8888", false), "this font's figures are proportional");
    assert_eq!(width("1111", true), width("8888", true), "tabular, every figure is as wide");
}

#[test]
fn a_spinner_takes_its_size() {
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |_| column((spinner().size(16.0, 16.0), text("after"))).align_start());
    d.update();
    let spinner = d.ui.borrow().children(d.ui.borrow().root().unwrap())[0];
    let b = d.ui.borrow().bounds(spinner);
    assert_eq!((b.w, b.h), (16.0, 16.0));
}


// Buttons.

use std::time::{Duration, Instant};

use crate::components::{button, icon_button};
use crate::theme::over;
use crate::{Icon, NodeId};

fn button_driver(make: impl FnOnce(&mut crate::Cx) -> crate::AnyView) -> Driver {
    let mut d = Driver::new(1.0, (500, 300), Theme::default(), |cx| column((make(cx),)).padding(20.0).align_start());
    d.update();
    d.ui.borrow_mut().take_damage();
    d
}

fn background(d: &Driver, id: NodeId) -> Option<crate::Color> {
    d.ui.borrow().background_of(id)
}

#[test]
fn a_button_eases_to_its_hover_colour_and_settles() {
    let mut d = button_driver(|_| crate::AnyView::new(button("Go")));
    let t = Theme::default();
    let b = parent_of(&d, "Go");
    assert_eq!(background(&d, b), Some(t.surface));
    point_at(&mut d, "Go");
    d.update();
    let start = Instant::now();
    d.animate(start + Duration::from_millis(30));
    d.update();
    let mid = background(&d, b).unwrap();
    assert!(mid != t.surface && mid != over(t.surface, t.hover), "between rest and hover: {mid:?}");
    settle(&mut d, start);
    assert_eq!(background(&d, b), Some(over(t.surface, t.hover)));
    assert!(!d.animating(), "and then still");
}

#[test]
fn a_press_shows_at_once() {
    let mut d = button_driver(|_| crate::AnyView::new(button("Go")));
    let t = Theme::default();
    let b = parent_of(&d, "Go");
    point_at(&mut d, "Go");
    settle(&mut d, Instant::now());
    d.press();
    d.update();
    assert_eq!(background(&d, b), Some(over(t.surface, t.pressed)), "pressed in the same update, no frame later");
}

#[test]
fn a_primary_button_is_the_accent() {
    let d = button_driver(|_| crate::AnyView::new(button("Send").primary()));
    let t = Theme::default();
    assert_eq!(background(&d, parent_of(&d, "Send")), Some(t.accent));
    assert!(glyph_colors(&d, node(&d, "Send")).iter().all(|c| *c == t.on_accent));
}

#[test]
fn a_ghost_button_has_no_background_until_hovered() {
    let mut d = button_driver(|_| crate::AnyView::new(button("More").ghost()));
    let b = parent_of(&d, "More");
    assert!(background(&d, b).is_none_or(|c| c[3] == 0.0), "clear at rest");
    point_at(&mut d, "More");
    d.update();
    settle(&mut d, Instant::now());
    assert!(background(&d, b).is_some_and(|c| c[3] > 0.0), "tinted while hovered");
}

#[test]
fn a_disabled_button_runs_nothing_and_fades() {
    let clicks = Rc::new(Cell::new(0));
    let mut enabled = None;
    let c = clicks.clone();
    let mut d = button_driver(|cx| {
        let e = cx.signal(false);
        enabled = Some(e);
        crate::AnyView::new(button("Save").enabled(e).on_click(move || c.set(c.get() + 1)))
    });
    let (e, b) = (enabled.unwrap(), parent_of(&d, "Save"));
    settle(&mut d, Instant::now());
    assert_eq!(d.ui.borrow().opacity_of(b), 0.45);
    click(&mut d, "Save");
    assert_eq!(clicks.get(), 0, "disabled, a click runs nothing");
    e.set(true);
    d.update();
    settle(&mut d, Instant::now());
    assert_eq!(d.ui.borrow().opacity_of(b), 1.0);
    click(&mut d, "Save");
    assert_eq!(clicks.get(), 1, "enabled again, it runs");
}

#[test]
fn an_icon_button_is_square() {
    let d = button_driver(|_| crate::AnyView::new(crate::row((icon_button(Icon::Copy), icon_button(Icon::X).small()))));
    let root = d.ui.borrow().root().unwrap();
    let row = d.ui.borrow().children(root)[0];
    let sizes: Vec<(f32, f32)> = d.ui.borrow().children(row).iter().map(|&c| {
        let b = d.ui.borrow().bounds(c);
        (b.w, b.h)
    }).collect();
    assert_eq!(sizes, vec![(36.0, 36.0), (28.0, 28.0)]);
}

#[test]
fn hovering_a_button_repaints_only_the_button() {
    let mut d = button_driver(|_| crate::AnyView::new(crate::row((button("One"), button("Two"))).gap(8.0)));
    let two = extent(&d, "Two");
    let one = d.ui.borrow().extent(parent_of(&d, "One"));
    point_at(&mut d, "One");
    let start = Instant::now();
    let mut all = damage(&mut d);
    for i in 1..40 {
        d.animate(start + Duration::from_millis(16 * i));
        for r in damage(&mut d).rects() {
            all.add(*r);
        }
    }
    assert!(!all.is_empty());
    assert!(all.rects().iter().all(|r| one.intersect(r) == *r), "only the hovered button: {:?} in {one:?}", all.rects());
    assert!(!touches(&all, two));
}

// Tooltips.

fn tooltip_driver() -> Driver {
    button_driver(|_| crate::AnyView::new(button("Save").tooltip("Saves the file")))
}

fn tip_shown(d: &Driver) -> bool {
    d.ui.borrow().find_text("Saves the file").is_some()
}

#[test]
fn a_tooltip_waits_for_the_pointer_to_rest() {
    let mut d = tooltip_driver();
    let before = Instant::now();
    point_at(&mut d, "Save");
    d.update();
    let due = d.next_deadline().expect("a delay while the pointer rests");
    let wait = due - before;
    assert!(wait >= Duration::from_millis(600) && wait < Duration::from_millis(700), "about 600 ms: {wait:?}");
    assert!(!tip_shown(&d), "nothing yet");
    run_for(&mut d, due, 200);
    assert!(tip_shown(&d), "then the tooltip");
}

#[test]
fn leaving_before_the_delay_cancels_it() {
    let mut d = tooltip_driver();
    point_at(&mut d, "Save");
    d.update();
    d.pointer_leave();
    d.update();
    assert_eq!(d.next_deadline(), None, "no delay left");
}

#[test]
fn a_press_closes_a_tooltip_and_it_stays_closed_while_the_pointer_stays() {
    let mut d = tooltip_driver();
    point_at(&mut d, "Save");
    d.update();
    let due = d.next_deadline().unwrap();
    run_for(&mut d, due, 200);
    assert!(tip_shown(&d));
    d.press();
    d.release();
    d.update();
    run_for(&mut d, due + Duration::from_millis(200), 400);
    assert!(!tip_shown(&d), "pressed, it went");
    assert_eq!(d.next_deadline(), None, "and doesn't come back while the pointer stays");
}

#[test]
fn a_shown_tooltip_costs_nothing() {
    let mut d = tooltip_driver();
    point_at(&mut d, "Save");
    d.update();
    let due = d.next_deadline().unwrap();
    run_for(&mut d, due, 600);
    assert!(tip_shown(&d));
    assert!(!d.animating(), "settled");
    assert_eq!(d.next_deadline(), None, "no timer");
}

#[test]
fn a_tooltips_view_removed_during_the_delay_opens_nothing() {
    let mut items = None;
    let mut d = Driver::new(1.0, (500, 300), Theme::default(), |cx| {
        let list = cx.signal(vec![1u32]);
        items = Some(list);
        column((crate::for_each(list, |i| *i, |_| button("Save").tooltip("Saves the file")),)).padding(20.0).width(300.0)
    });
    d.update();
    let items = items.unwrap();
    point_at(&mut d, "Save");
    d.update();
    let due = d.next_deadline().unwrap();
    items.set(Vec::new());
    d.update();
    run_for(&mut d, due, 300);
    assert!(!tip_shown(&d));
    assert_eq!(d.next_deadline(), None);
}

