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

