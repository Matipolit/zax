//! The components, headless: built through `Driver`, input in, what they show and cost out.

use std::cell::Cell;
use std::rc::Rc;

use crate::tests::*;
use crate::{Driver, Signal, Theme, ViewExt, column, rich, span, spinner, text, text_input};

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
fn a_disabled_text_input_in_a_box_takes_no_focus() {
    let mut d = Driver::new(1.0, (500, 200), Theme::default(), |_| column((text_input().placeholder("type here"),)).padding(20.0).align_start());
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


// Chips, badges, separators.

use crate::components::{Tone, badge, chip, separator};

#[test]
fn a_chip_appears_and_settles() {
    let mut d = button_driver(|_| crate::AnyView::new(chip("notes.md")));
    let c = parent_of(&d, "notes.md");
    assert!(d.ui.borrow().opacity_of(c) < 0.5, "it starts faint");
    assert!(d.ui.borrow().scale_of(c) < 1.0, "and small");
    settle(&mut d, Instant::now());
    assert_eq!((d.ui.borrow().opacity_of(c), d.ui.borrow().scale_of(c)), (1.0, 1.0));
    assert!(!d.animating());
}

#[test]
fn a_chips_remove_button_calls_on_remove() {
    let removed = Rc::new(Cell::new(0));
    let r = removed.clone();
    let mut d = button_driver(move |_| crate::AnyView::new(chip("notes.md").on_remove(move || r.set(r.get() + 1))));
    settle(&mut d, Instant::now());
    let c = parent_of(&d, "notes.md");
    let x = *d.ui.borrow().children(c).last().unwrap();
    let b = d.ui.borrow().bounds(x);
    assert_eq!((b.w, b.h), (20.0, 20.0), "a 20 px remove button");
    d.pointer_move(b.x + b.w / 2.0, b.y + b.h / 2.0);
    d.press();
    d.release();
    d.update();
    assert_eq!(removed.get(), 1);
    click(&mut d, "notes.md");
    assert_eq!(removed.get(), 1, "the label isn't the remove button");
}

#[test]
fn a_badges_tone_colours_its_text_and_background() {
    let d = button_driver(|_| crate::AnyView::new(badge("3 new").tone(Tone::Positive)));
    let t = Theme::default();
    assert_eq!(background(&d, parent_of(&d, "3 new")), Some(Tone::Positive.soft(&t)));
    assert!(glyph_colors(&d, node(&d, "3 new")).iter().all(|c| *c == t.positive));
}

#[test]
fn a_dot_badge_is_8_px() {
    let d = button_driver(|_| crate::AnyView::new(crate::row((badge("").tone(Tone::Negative).dot(), text("beside")))));
    let row = d.ui.borrow().parent(node(&d, "beside")).unwrap();
    let dot = d.ui.borrow().children(row)[0];
    let b = d.ui.borrow().bounds(dot);
    assert_eq!((b.w, b.h), (8.0, 8.0));
    assert_eq!(background(&d, dot), Some(Theme::default().negative));
}

#[test]
fn a_separator_is_a_hairline_across_its_column_or_row() {
    let d = button_driver(|_| {
        crate::AnyView::new(column((text("above"), separator(), crate::row((text("left"), separator().vertical(), text("right"))).height(40.0))).width(200.0).align_start())
    });
    let col = d.ui.borrow().parent(node(&d, "above")).unwrap();
    let rule = d.ui.borrow().children(col)[1];
    let b = d.ui.borrow().bounds(rule);
    assert_eq!((b.w, b.h), (200.0, 1.0), "across its column, though the column aligns its children at the start");
    let row = d.ui.borrow().parent(node(&d, "left")).unwrap();
    let rule = d.ui.borrow().children(row)[1];
    let b = d.ui.borrow().bounds(rule);
    assert_eq!((b.w, b.h), (1.0, 40.0), "down its row");
    assert_eq!(background(&d, rule), Some(Theme::default().border));
}

// Toggles and segmented choices.

use crate::components::{segmented, toggle};

/// A toggle beside a label; the toggle's track and knob.
fn toggle_driver() -> (Driver, Signal<bool>, NodeId, NodeId) {
    let mut sig = None;
    let d = button_driver(|cx| {
        let on = cx.signal(false);
        sig = Some(on);
        crate::AnyView::new(crate::row((toggle(on), text("Wi-Fi"))).gap(8.0))
    });
    let row = d.ui.borrow().parent(node(&d, "Wi-Fi")).unwrap();
    let track = d.ui.borrow().children(row)[0];
    let knob = d.ui.borrow().children(track)[0];
    (d, sig.unwrap(), track, knob)
}

fn click_node(d: &mut Driver, id: NodeId) {
    let b = d.ui.borrow().bounds(id);
    d.pointer_move(b.x + b.w / 2.0, b.y + b.h / 2.0);
    d.press();
    d.release();
    d.update();
}

#[test]
fn a_toggle_flips_on_click_and_its_knob_slides_then_settles() {
    let (mut d, on, track, knob) = toggle_driver();
    let t = Theme::default();
    let b = d.ui.borrow().bounds(track);
    assert_eq!((b.w, b.h), (36.0, 20.0));
    assert_eq!(d.ui.borrow().offset_of(knob), (0.0, 0.0));
    click_node(&mut d, track);
    assert!(on.get_untracked(), "a click turns it on");
    let start = Instant::now();
    d.animate(start + Duration::from_millis(50));
    d.update();
    let mid = d.ui.borrow().offset_of(knob).0;
    assert!(mid > 0.0 && mid < 16.0, "the knob on its way: {mid}");
    d.pointer_leave();
    settle(&mut d, start);
    assert_eq!(d.ui.borrow().offset_of(knob), (16.0, 0.0), "at the far end");
    assert_eq!(background(&d, track), Some(t.accent));
    assert!(!d.animating());
}

#[test]
fn a_toggle_clicked_twice_mid_slide_ends_where_it_started() {
    let (mut d, on, track, knob) = toggle_driver();
    click_node(&mut d, track);
    let start = Instant::now();
    d.animate(start + Duration::from_millis(50));
    d.update();
    click_node(&mut d, track);
    assert!(!on.get_untracked());
    settle(&mut d, start + Duration::from_millis(50));
    assert_eq!(d.ui.borrow().offset_of(knob), (0.0, 0.0));
}

#[test]
fn setting_a_toggles_signal_from_outside_moves_it() {
    let (mut d, on, _, knob) = toggle_driver();
    on.set(true);
    d.update();
    settle(&mut d, Instant::now());
    assert_eq!(d.ui.borrow().offset_of(knob), (16.0, 0.0));
}

/// A segmented choice of `options`; its choices (by their labels' parents) and pill.
fn segmented_driver(options: &[&'static str], chosen: usize) -> (Driver, Signal<usize>) {
    let mut sig = None;
    let options: Vec<&'static str> = options.to_vec();
    let d = button_driver(|cx| {
        let s = cx.signal(chosen);
        sig = Some(s);
        crate::AnyView::new(segmented(options.clone(), s))
    });
    (d, sig.unwrap())
}

fn pill_of(d: &Driver, first: &str) -> NodeId {
    let choice = parent_of(d, first);
    let inner = d.ui.borrow().parent(choice).unwrap();
    d.ui.borrow().children(inner)[0]
}

#[test]
fn segmented_choices_share_one_width() {
    let (d, _) = segmented_driver(&["A", "Longer", "Mid"], 0);
    let widths: Vec<f32> = ["A", "Longer", "Mid"].iter().map(|l| d.ui.borrow().bounds(parent_of(&d, l)).w).collect();
    assert!(widths.iter().all(|w| *w == widths[0]), "equal: {widths:?}");
    assert!(widths[0] >= d.ui.borrow().bounds(node(&d, "Longer")).w, "as wide as the widest label");
}

#[test]
fn choosing_a_segment_slides_the_pill_and_shapes_nothing() {
    let (mut d, selected) = segmented_driver(&["Ask", "Edit", "Auto"], 0);
    let pill = pill_of(&d, "Ask");
    let auto = d.ui.borrow().bounds(parent_of(&d, "Auto"));
    assert_eq!(d.ui.borrow().bounds(pill).x, d.ui.borrow().bounds(parent_of(&d, "Ask")).x, "under the chosen one");
    click(&mut d, "Auto");
    assert_eq!(selected.get_untracked(), 2);
    let shaped = d.ui.borrow().text.shaped;
    let start = Instant::now();
    for i in 1..60 {
        d.animate(start + Duration::from_millis(16 * i));
        d.update();
    }
    assert_eq!(d.ui.borrow().text.shaped, shaped, "the labels' colours ease without shaping them again");
    let p = d.ui.borrow().bounds(pill);
    assert_eq!((p.x, p.w), (auto.x, auto.w), "under Auto");
    assert!(!d.animating());
}

#[test]
fn a_selected_index_out_of_range_shows_no_pill_and_does_not_panic() {
    let (mut d, selected) = segmented_driver(&["One", "Two"], 5);
    let pill = pill_of(&d, "One");
    assert!(!d.ui.borrow().is_shown(pill));
    selected.set(1);
    d.update();
    settle(&mut d, Instant::now());
    assert!(d.ui.borrow().is_shown(pill));
}

#[test]
fn a_new_text_colour_recolours_its_glyphs_without_shaping_again() {
    let mut sig = None;
    let mut d = button_driver(|cx| {
        let c = cx.signal([1.0, 0.0, 0.0, 1.0]);
        sig = Some(c);
        crate::AnyView::new(text("coloured").color(move || c.get()))
    });
    let c = sig.unwrap();
    let shaped = d.ui.borrow().text.shaped;
    c.set([0.0, 0.0, 1.0, 1.0]);
    d.update();
    assert_eq!(d.ui.borrow().text.shaped, shaped, "no shaping for a colour");
    assert!(glyph_colors(&d, node(&d, "coloured")).iter().all(|g| *g == [0.0, 0.0, 1.0, 1.0]), "every glyph in the new colour");
}

// Menus and selects.

use crate::components::{MenuItem, item, select};
use crate::{Key, KeyEvent};

/// A button that opens a menu of Copy, a separator, Rename (disabled) and Delete; what was chosen.
fn menu_driver() -> (Driver, Signal<bool>, Log) {
    let log: Log = Default::default();
    let mut sig = None;
    let l = log.clone();
    let d = button_driver(|cx| {
        let open = cx.signal(false);
        sig = Some(open);
        crate::AnyView::new(button("Actions").on_click(move || open.update(|o| *o = !*o)).menu(open, move || {
            let said = |what: &'static str| {
                let l = l.clone();
                move || l.borrow_mut().push(what.to_owned())
            };
            vec![
                item("Copy").icon(Icon::Copy).on_select(said("Copy")),
                MenuItem::separator(),
                item("Rename").enabled(false).on_select(said("Rename")),
                item("Delete").on_select(said("Delete")),
            ]
        }))
    });
    (d, sig.unwrap(), log)
}

fn open_menu(d: &mut Driver) -> NodeId {
    click(d, "Actions");
    let popups = d.ui.borrow().popups();
    assert_eq!(popups.len(), 1, "the menu opened");
    let p = popups[0];
    d.pointer_surface(Some(p));
    p
}

fn row_of(d: &Driver, label: &str) -> NodeId {
    parent_of(d, label)
}

#[test]
fn a_menu_lists_its_items_and_choosing_one_runs_it_and_closes() {
    let (mut d, open, log) = menu_driver();
    open_menu(&mut d);
    for l in ["Copy", "Rename", "Delete"] {
        assert!(d.ui.borrow().find_text(l).is_some(), "{l} listed");
    }
    click(&mut d, "Delete");
    assert_eq!(*log.borrow(), ["Delete"]);
    assert!(!open.get_untracked(), "choosing closes it");
    run_for(&mut d, Instant::now(), 400);
    d.pointer_surface(None);
    open_menu(&mut d);
    click(&mut d, "Rename");
    assert_eq!(*log.borrow(), ["Delete"], "a disabled item runs nothing");
    assert!(open.get_untracked(), "and leaves the menu open");
}

#[test]
fn arrow_keys_move_the_highlight_and_enter_chooses() {
    let (mut d, open, log) = menu_driver();
    open_menu(&mut d);
    let t = Theme::default();
    let lit = |d: &Driver, label: &str| background(d, row_of(d, label)).is_some_and(|c| c[3] > 0.0);
    press_key(&mut d, KeyEvent::key(Key::Down));
    settle(&mut d, Instant::now());
    assert!(lit(&d, "Copy"), "Down lights the first item");
    press_key(&mut d, KeyEvent::key(Key::Down));
    settle(&mut d, Instant::now());
    assert!(lit(&d, "Delete") && !lit(&d, "Copy"), "then skips the separator and the disabled item");
    assert_eq!(background(&d, row_of(&d, "Delete")), Some(over([t.text[0], t.text[1], t.text[2], 0.0], t.hover)));
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert_eq!(*log.borrow(), ["Delete"]);
    assert!(!open.get_untracked());
}

#[test]
fn the_highlight_follows_the_pointer() {
    let (mut d, _, _) = menu_driver();
    open_menu(&mut d);
    point_at(&mut d, "Delete");
    d.update();
    settle(&mut d, Instant::now());
    assert!(background(&d, row_of(&d, "Delete")).is_some_and(|c| c[3] > 0.0));
    press_key(&mut d, KeyEvent::key(Key::Up));
    settle(&mut d, Instant::now());
    assert!(background(&d, row_of(&d, "Copy")).is_some_and(|c| c[3] > 0.0), "the keys go on from where the pointer was");
}

#[test]
fn an_open_menu_settles() {
    let (mut d, _, _) = menu_driver();
    open_menu(&mut d);
    run_for(&mut d, Instant::now(), 800);
    assert!(!d.animating());
    assert_eq!(d.next_deadline(), None);
}

fn select_driver_(chosen: usize, enabled: bool) -> (Driver, Signal<usize>) {
    let mut sig = None;
    let d = button_driver(|cx| {
        let s = cx.signal(chosen);
        sig = Some(s);
        crate::AnyView::new(select(["Opus", "Sonnet", "Haiku"], s).enabled(enabled))
    });
    (d, sig.unwrap())
}

#[test]
fn a_select_shows_its_choice_and_sets_it_from_the_menu() {
    let (mut d, chosen) = select_driver_(1, true);
    assert!(d.ui.borrow().find_text("Sonnet").is_some(), "shows its choice");
    click(&mut d, "Sonnet");
    let popups = d.ui.borrow().popups();
    assert_eq!(popups.len(), 1);
    d.pointer_surface(Some(popups[0]));
    // The chosen one is checked: its row ends with a shown check.
    let check_shown = |d: &Driver, label: &str| {
        let row = parent_of(d, label);
        let last = *d.ui.borrow().children(row).last().unwrap();
        d.ui.borrow().is_shown(last)
    };
    let in_menu = |d: &Driver, label: &str| {
        // The menu's own "Sonnet", not the select's label.
        let p = d.ui.borrow().popups()[0];
        d.ui.borrow().find_text_in(p, label).unwrap()
    };
    let sonnet_row = d.ui.borrow().parent(in_menu(&d, "Sonnet")).unwrap();
    let last = *d.ui.borrow().children(sonnet_row).last().unwrap();
    assert!(d.ui.borrow().is_shown(last), "the chosen option is checked");
    assert!(!check_shown(&d, "Haiku"));
    click(&mut d, "Haiku");
    assert_eq!(chosen.get_untracked(), 2);
    run_for(&mut d, Instant::now(), 400);
    assert!(d.ui.borrow().find_text("Haiku").is_some() && d.ui.borrow().popups().is_empty(), "shows the new choice, menu closed");
}

#[test]
fn a_disabled_select_does_not_open() {
    let (mut d, _) = select_driver_(0, false);
    click(&mut d, "Opus");
    assert!(d.ui.borrow().popups().is_empty());
}

#[test]
fn a_select_with_its_choice_out_of_range_shows_nothing_chosen() {
    let (mut d, _) = select_driver_(7, true);
    let b = d.ui.borrow().bounds(d.ui.borrow().children(d.ui.borrow().root().unwrap())[0]);
    d.pointer_move(b.x + b.w / 2.0, b.y + b.h / 2.0);
    d.press();
    d.release();
    d.update();
    assert_eq!(d.ui.borrow().popups().len(), 1, "it still opens");
}

#[test]
fn enter_on_a_disabled_item_under_the_pointer_runs_nothing() {
    let (mut d, open, log) = menu_driver();
    open_menu(&mut d);
    point_at(&mut d, "Rename");
    d.update();
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert!(log.borrow().is_empty());
    assert!(open.get_untracked());
}

// State marks and elapsed times.

use std::time::SystemTime;

use crate::components::{Status, describe, elapsed, next_change, state_mark};

#[test]
fn describe_matches_kapelle() {
    let s = Duration::from_secs;
    let both = |d: Duration| {
        let (a, b) = describe(d);
        (a, b)
    };
    assert_eq!(both(s(0)), ("0 s".into(), "just now".into()));
    assert_eq!(both(s(59)), ("59 s".into(), "just now".into()));
    assert_eq!(both(s(60)), ("1 min".into(), "1 min ago".into()));
    assert_eq!(both(s(14 * 60 + 5)), ("14 min".into(), "14 min ago".into()));
    assert_eq!(both(s(3 * 3600 + 12 * 60 + 9)), ("3 h 12 min".into(), "3 h 12 min ago".into()));
}

#[test]
fn next_change_matches_kapelle() {
    let ms = Duration::from_millis;
    assert_eq!(next_change(ms(41_300), false), ms(700));
    assert_eq!(next_change(ms(125_000), false), ms(55_000));
    assert_eq!(next_change(ms(30_000), true), ms(30_000), "ago says just now for the whole first minute");
    assert_eq!(next_change(ms(125_000), true), ms(55_000));
}

fn elapsed_driver(ago_secs: u64, active: bool, shown: bool) -> Driver {
    let since = SystemTime::now() - Duration::from_secs(ago_secs);
    button_driver(move |_| crate::AnyView::new(column((elapsed(since, active),)).visible(shown)))
}

fn elapsed_text(d: &Driver) -> String {
    let root = d.ui.borrow().root().unwrap();
    let mut out = None;
    for t in ["42 s", "43 s", "44 s"] {
        if d.ui.borrow().find_text_in(root, t).is_some() {
            out = Some(t.to_owned());
        }
    }
    out.unwrap_or_default()
}

#[test]
fn elapsed_wakes_only_when_its_text_changes() {
    let mut d = elapsed_driver(42, true, true);
    assert_eq!(elapsed_text(&d), "42 s");
    let due = d.next_deadline().expect("one timer, for the next change");
    let wait = due.saturating_duration_since(Instant::now());
    assert!(wait <= Duration::from_secs(1), "at most a second off: {wait:?}");
    d.run_timers(due);
    d.update();
    assert_eq!(elapsed_text(&d), "43 s");
    let next = d.next_deadline().unwrap();
    assert_eq!(next - due, Duration::from_secs(1), "the next change, a second on");
}

#[test]
fn inactive_or_hidden_elapsed_sets_no_timer() {
    let d = elapsed_driver(42, false, true);
    assert_eq!(elapsed_text(&d), "42 s");
    assert_eq!(d.next_deadline(), None, "inactive");
    let d = elapsed_driver(42, true, false);
    assert_eq!(d.next_deadline(), None, "hidden");
}

fn mark_driver(status: Status) -> (Driver, Signal<Status>, NodeId) {
    let mut sig = None;
    let d = button_driver(|cx| {
        let s = cx.signal(status);
        sig = Some(s);
        crate::AnyView::new(crate::row((state_mark(s), text("beside"))))
    });
    let row = d.ui.borrow().parent(node(&d, "beside")).unwrap();
    let mark = d.ui.borrow().children(row)[0];
    (d, sig.unwrap(), mark)
}

fn mark_colours(d: &Driver, mark: NodeId) -> Vec<crate::Color> {
    let inner = d.ui.borrow().children(mark)[0];
    let r = d.ui.borrow().extent(inner);
    instances(d, r).into_iter().map(|i| i.color).collect()
}

#[test]
fn a_state_mark_shows_its_status() {
    let t = Theme::default();
    let (d, _, mark) = mark_driver(Status::Running);
    let b = d.ui.borrow().bounds(mark);
    assert_eq!((b.w, b.h), (16.0, 16.0));
    assert!(d.next_deadline().is_some(), "running: the spinner turns");
    // Drivers on a thread share the reactive runtime: this one's spinner goes with it.
    drop(d);
    for (status, colour) in [(Status::NeedsYou, t.accent), (Status::Done, t.positive), (Status::Failed, t.negative), (Status::Stopped, t.warning)] {
        let (d, _, mark) = mark_driver(status);
        assert!(mark_colours(&d, mark).contains(&colour), "{status:?} in its colour");
        assert_eq!(d.next_deadline(), None, "{status:?} costs nothing");
    }
}

#[test]
fn a_state_mark_animates_only_on_change_and_settles() {
    let (mut d, status, mark) = mark_driver(Status::Done);
    assert!(!d.animating(), "built, it doesn't animate");
    status.set(Status::Failed);
    d.update();
    assert!(d.animating(), "a change does");
    let inner = d.ui.borrow().children(mark)[0];
    assert!(d.ui.borrow().scale_of(inner) < 0.7);
    settle(&mut d, Instant::now());
    let inner = d.ui.borrow().children(mark)[0];
    assert_eq!((d.ui.borrow().scale_of(inner), d.ui.borrow().opacity_of(inner)), (1.0, 1.0));
    assert!(mark_colours(&d, mark).contains(&Theme::default().negative));
    status.set(Status::Failed);
    d.update();
    assert!(!d.animating(), "the same status again changes nothing");
}

// Banners.

use crate::components::banner;

/// A banner; its card (the text's row) and the clipping box around it.
fn banner_driver(make: impl FnOnce(&mut crate::Cx) -> crate::AnyView) -> (Driver, NodeId, NodeId) {
    let d = button_driver(make);
    let card = parent_of(&d, "Connection lost");
    let outer = d.ui.borrow().parent(card).unwrap();
    (d, card, outer)
}

#[test]
fn a_banner_grows_in_and_settles() {
    let (mut d, card, outer) = banner_driver(|_| crate::AnyView::new(banner("Connection lost").width(300.0)));
    assert!(d.ui.borrow().bounds(outer).h < 1.0, "it starts closed");
    settle(&mut d, Instant::now());
    let (o, c) = (d.ui.borrow().bounds(outer), d.ui.borrow().bounds(card));
    assert!(c.h >= 40.0, "a card: {c:?}");
    assert_eq!(o.h, c.h, "open to its card's height");
    assert_eq!(d.ui.borrow().opacity_of(outer), 1.0);
    assert!(!d.animating());
}

#[test]
fn hiding_a_banner_shrinks_it_to_nothing() {
    let mut sig = None;
    let (mut d, _, outer) = banner_driver(|cx| {
        let shown = cx.signal(true);
        sig = Some(shown);
        crate::AnyView::new(banner("Connection lost").shown(shown).width(300.0))
    });
    settle(&mut d, Instant::now());
    sig.unwrap().set(false);
    d.update();
    settle(&mut d, Instant::now());
    assert_eq!(d.ui.borrow().bounds(outer).h, 0.0);
    assert!(!d.ui.borrow().is_shown(outer), "and paints nothing");
}

#[test]
fn a_banners_action_runs() {
    let runs = Rc::new(Cell::new(0));
    let r = runs.clone();
    let (mut d, _, _) = banner_driver(move |_| crate::AnyView::new(banner("Connection lost").action("Retry", move || r.set(r.get() + 1)).width(400.0)));
    settle(&mut d, Instant::now());
    click(&mut d, "Retry");
    assert_eq!(runs.get(), 1);
}

#[test]
fn a_banners_tone_picks_its_icon_and_colours() {
    let t = Theme::default();
    let (mut d, card, _) = banner_driver(|_| crate::AnyView::new(banner("Connection lost").tone(Tone::Positive).width(300.0)));
    settle(&mut d, Instant::now());
    assert_eq!(background(&d, card), Some(over(t.surface, Tone::Positive.soft(&t))));
    let glyph = d.ui.borrow().children(card)[0];
    let r = d.ui.borrow().extent(glyph);
    assert!(instances(&d, r).iter().any(|i| i.color == t.positive), "the icon in the tone's colour");
}

// Text inputs, text areas, selectable text.

use crate::components::{selectable, text_area};

#[test]
fn a_text_inputs_border_eases_to_the_accent_on_focus() {
    let mut d = button_driver(|_| crate::AnyView::new(text_input().placeholder("Name")));
    let t = Theme::default();
    let field = d.ui.borrow().parent(d.ui.borrow().parent(node(&d, "Name")).unwrap()).unwrap();
    assert_eq!(d.ui.borrow().border_of(field), (1.0, t.border_strong));
    click(&mut d, "Name");
    let start = Instant::now();
    d.animate(start + Duration::from_millis(30));
    d.update();
    let mid = d.ui.borrow().border_of(field).1;
    assert!(mid != t.border_strong && mid != t.accent, "on its way: {mid:?}");
    settle(&mut d, start);
    assert_eq!(d.ui.borrow().border_of(field), (1.0, t.accent));
}

#[test]
fn a_disabled_text_input_takes_no_focus() {
    let mut d = button_driver(|_| crate::AnyView::new(text_input().placeholder("Name").enabled(false)));
    click(&mut d, "Name");
    assert_eq!(d.ui.borrow().focused(), None);
}

/// A text area of at most 3 lines; its value, its field box and its scroll area.
fn area_driver() -> (Driver, Signal<String>, NodeId, NodeId) {
    let mut sig = None;
    let mut d = button_driver(|cx| {
        let v = cx.signal(String::new());
        sig = Some(v);
        crate::AnyView::new(text_area().value(v).placeholder("Write").max_lines(3).width(300.0))
    });
    settle(&mut d, Instant::now());
    let root = d.ui.borrow().root().unwrap();
    let field = d.ui.borrow().children(root)[0];
    let area = d.ui.borrow().children(field)[0];
    (d, sig.unwrap(), field, area)
}

fn height(d: &Driver, id: NodeId) -> f32 {
    d.ui.borrow().bounds(id).h
}

#[test]
fn a_text_area_grows_with_its_lines_up_to_max_lines_then_scrolls() {
    let (mut d, value, field, area) = area_driver();
    let line = Theme::default().type_scale.body.line;
    let pad = 2.0 * 8.0;
    assert_eq!(height(&d, field), line + pad, "one line when empty");
    value.set("a\nb".into());
    d.update();
    settle(&mut d, Instant::now());
    assert_eq!(height(&d, field), 2.0 * line + pad);
    value.set("a\nb\nc\nd\ne".into());
    d.update();
    settle(&mut d, Instant::now());
    assert_eq!(height(&d, field), 3.0 * line + pad, "no more than max_lines");
    assert!(d.ui.borrow_mut().scroll_by(area, 10.0), "past that it scrolls");
}

#[test]
fn typing_past_the_bottom_of_a_text_area_keeps_the_caret_in_view() {
    let (mut d, value, _, area) = area_driver();
    click(&mut d, "Write");
    for _ in 0..6 {
        typed(&mut d, "x");
        press_key(&mut d, KeyEvent::key(Key::Enter));
    }
    typed(&mut d, "end");
    settle(&mut d, Instant::now());
    assert!(value.get_untracked().ends_with("end"));
    let text = d.ui.borrow().focused().unwrap();
    let caret = d.ui.borrow().position_of(text, value.get_untracked().len()).unwrap();
    let a = d.ui.borrow().bounds(area);
    assert!(d.ui.borrow().scroll_offset(area) > 0.0, "it scrolled");
    assert!(caret.y >= a.y && caret.y + caret.h <= a.y + a.h + 0.5, "the caret's line shows: {caret:?} in {a:?}");
}

#[test]
fn clearing_a_text_area_from_outside_shrinks_it_and_scrolls_to_the_top() {
    let (mut d, value, field, area) = area_driver();
    value.set("1\n2\n3\n4\n5\n6".into());
    d.update();
    settle(&mut d, Instant::now());
    d.ui.borrow_mut().scroll_by(area, 100.0);
    value.set(String::new());
    d.update();
    settle(&mut d, Instant::now());
    let line = Theme::default().type_scale.body.line;
    assert_eq!(height(&d, field), line + 16.0);
    assert_eq!(d.ui.borrow().scroll_offset(area), 0.0);
}

#[test]
fn selectable_is_selectable_text() {
    let mut d = button_driver(|_| crate::AnyView::new(selectable("select me")));
    let id = node(&d, "select me");
    let b = d.ui.borrow().bounds(id);
    d.pointer_move(b.x + 1.0, b.y + b.h / 2.0);
    d.press();
    d.pointer_move(b.x + b.w - 1.0, b.y + b.h / 2.0);
    d.release();
    d.update();
    assert!(selection(&d, "select me").is_some_and(|r| !r.is_empty()));
}


#[test]
fn content_that_shrinks_under_the_offset_springs_back_to_the_edge() {
    let mut sig = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let n = cx.signal(30usize);
        sig = Some(n);
        crate::scroll(column((text(move || vec!["line"; n.get()].join("\n")),))).height(100.0)
    });
    d.update();
    let n = sig.unwrap();
    let area = d.ui.borrow().root().unwrap();
    assert!(d.ui.borrow_mut().scroll_by(area, 300.0));
    n.set(2);
    d.update();
    settle(&mut d, Instant::now());
    assert_eq!(d.ui.borrow().scroll_offset(area), 0.0, "back within what it holds");
}

// Final review: findings, each first as a failing test.

#[test]
fn a_tooltip_inside_a_clickable_row_leaves_it_the_click() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut d = button_driver(move |_| crate::AnyView::new(column((text("Info").tooltip("tip"), text("Plain"))).on_click(move || c.set(c.get() + 1))));
    click(&mut d, "Info");
    assert_eq!(clicks.get(), 1, "a click on the tooltip's view reaches the row");
    point_at(&mut d, "Info");
    d.update();
    assert!(d.next_deadline().is_some(), "and its tooltip still waits to show");
}

#[test]
fn a_tooltip_on_a_container_shows_over_its_buttons() {
    let mut d = button_driver(|_| crate::AnyView::new(crate::row((button("One"), button("Two"))).padding(4.0).tooltip("Both")));
    point_at(&mut d, "One");
    d.update();
    assert!(d.next_deadline().is_some(), "over a button inside it, the delay starts");
}

#[test]
fn an_elapsed_timer_run_late_shows_the_true_time_and_wakes_once() {
    let mut d = elapsed_driver(42, true, true);
    let due = d.next_deadline().unwrap();
    let late = due + Duration::from_secs(10);
    d.run_timers(late);
    d.update();
    let root = d.ui.borrow().root().unwrap();
    assert!(d.ui.borrow().find_text_in(root, "53 s").is_some() || d.ui.borrow().find_text_in(root, "52 s").is_some(), "the time it is, not the time it was due");
    assert!(d.next_deadline().unwrap() > late, "the next change is ahead, no catching up");
}

#[test]
fn a_new_line_in_a_growing_text_area_never_shows_blank_space() {
    let (mut d, _, _, area) = area_driver();
    click(&mut d, "Write");
    typed(&mut d, "x");
    press_key(&mut d, KeyEvent::key(Key::Enter));
    typed(&mut d, "y");
    let start = Instant::now();
    for i in 0..40 {
        let (offset, view, content) = {
            let ui = d.ui.borrow();
            let holder = ui.children(area)[0];
            (ui.scroll_offset(area), ui.bounds(area).h, ui.bounds(holder).h)
        };
        assert!(offset + view <= content + 0.5, "frame {i}: offset {offset} + view {view} past content {content}");
        d.animate(start + Duration::from_millis(16 * (i + 1)));
        d.update();
    }
}

#[test]
fn clearing_a_scrolled_text_area_shows_its_placeholder_at_once() {
    let (mut d, value, _, area) = area_driver();
    value.set("1\n2\n3\n4\n5\n6".into());
    d.update();
    settle(&mut d, Instant::now());
    d.ui.borrow_mut().scroll_by(area, 100.0);
    value.set(String::new());
    d.update();
    assert_eq!(d.ui.borrow().scroll_offset(area), 0.0, "in the same update");
}

#[test]
fn removing_a_menus_view_closes_it() {
    let mut handles = None;
    let mut d = button_driver(|cx| {
        let (open, items) = (cx.signal(false), cx.signal(vec![1u32]));
        handles = Some((open, items));
        crate::AnyView::new(column((crate::for_each(items, |i| *i, move |_| button("Actions").on_click(move || open.update(|o| *o = !*o)).menu(open, || vec![item("Copy")])),)).width(300.0))
    });
    let (open, items) = handles.unwrap();
    click(&mut d, "Actions");
    assert!(open.get_untracked());
    items.set(Vec::new());
    d.update();
    assert!(!open.get_untracked(), "its view gone, the menu is closed");
    items.set(vec![2]);
    d.update();
    assert!(d.ui.borrow().popups().is_empty(), "and doesn't come back by itself");
}

#[test]
fn a_hidden_banner_leaves_no_gap() {
    let mut sig = None;
    let mut d = button_driver(|cx| {
        let shown = cx.signal(true);
        sig = Some(shown);
        crate::AnyView::new(column((text("above"), banner("Connection lost").shown(shown).width(300.0), text("below"))).gap(12.0).align_start())
    });
    settle(&mut d, Instant::now());
    sig.unwrap().set(false);
    d.update();
    settle(&mut d, Instant::now());
    let (a, b) = (d.ui.borrow().bounds(node(&d, "above")), d.ui.borrow().bounds(node(&d, "below")));
    assert_eq!(b.y - (a.y + a.h), 12.0, "one gap between its neighbours");
}

#[test]
fn a_text_area_built_with_a_draft_opens_at_its_height() {
    let mut d = button_driver(|cx| {
        let v = cx.signal("1\n2\n3".to_owned());
        crate::AnyView::new(text_area().value(v).max_lines(5).width(300.0))
    });
    d.update();
    let root = d.ui.borrow().root().unwrap();
    let field = d.ui.borrow().children(root)[0];
    let line = Theme::default().type_scale.body.line;
    assert_eq!(height(&d, field), 3.0 * line + 16.0, "no growing on the way in");
    assert!(!d.animating());
}

// Step 4: corners and stripes.

fn box_driver(make: impl FnOnce(&mut crate::Cx) -> crate::AnyView) -> (Driver, NodeId) {
    let d = button_driver(make);
    let root = d.ui.borrow().root().unwrap();
    let b = d.ui.borrow().children(root)[0];
    (d, b)
}

const RED: crate::Color = [0.9, 0.1, 0.1, 1.0];
const BLUE: crate::Color = [0.1, 0.2, 0.9, 1.0];

#[test]
fn a_box_with_corners_draws_each_its_own_radius() {
    let (d, b) = box_driver(|_| crate::AnyView::new(column(Vec::<crate::AnyView>::new()).size(100.0, 40.0).background(RED).corners([8.0, 0.0, 4.0, 12.0])));
    let quads: Vec<_> = instances(&d, d.ui.borrow().extent(b)).into_iter().filter(|i| i.color == RED).collect();
    assert_eq!(quads.len(), 1);
    assert_eq!(quads[0].params[3], 1.0, "four radii");
    assert_eq!(quads[0].uv, [8.0, 0.0, 4.0, 12.0], "top-left, top-right, bottom-right, bottom-left, physical");
}

#[test]
fn a_stripe_is_drawn_down_the_left_edge_inside_the_box() {
    let (d, b) = box_driver(|_| crate::AnyView::new(column((text("quoted"),)).padding(16.0).stripe(BLUE)));
    let bounds = d.ui.borrow().bounds(b);
    let quads: Vec<_> = instances(&d, d.ui.borrow().extent(b)).into_iter().filter(|i| i.color == BLUE).collect();
    assert_eq!(quads.len(), 1);
    let [x0, y0, x1, y1] = quads[0].rect;
    assert_eq!((x0, y0, x1 - x0, y1 - y0), (bounds.x, bounds.y, 3.0, bounds.h));
    assert_eq!(quads[0].params[0], 0.0, "square ends: the stripes of rows one under the other meet with no notch");
}

#[test]
fn a_stripes_colour_change_repaints_only_the_box() {
    let mut sig = None;
    let (mut d, b) = box_driver(|cx| {
        let c = cx.signal(BLUE);
        sig = Some(c);
        crate::AnyView::new(column((column((text("quoted"),)).padding(16.0).stripe(move || c.get()), text("after"))).gap(8.0))
    });
    let quoted = d.ui.borrow().children(b)[0];
    let own = d.ui.borrow().extent(quoted);
    let after = extent(&d, "after");
    sig.unwrap().set(RED);
    let region = damage(&mut d);
    assert!(!region.is_empty() && region.rects().iter().all(|r| own.intersect(r) == *r), "{:?} in {own:?}", region.rects());
    assert!(!touches(&region, after));
}

// Step 4: a clipboard for handlers, line tints.

use crate::LineTint;

#[test]
fn a_clipboard_handle_copies_from_a_click() {
    let mut d = button_driver(|cx| {
        let clip = cx.clipboard();
        crate::AnyView::new(button("Copy it").on_click(move || clip.copy("hello")))
    });
    click(&mut d, "Copy it");
    assert_eq!(d.take_copy().as_deref(), Some("hello"));
}

const LINES: &str = "first\nsecond\nthird\nfourth";

fn tinted_driver() -> (Driver, NodeId) {
    let d = button_driver(|_| crate::AnyView::new(text(LINES).width(200.0)));
    let id = node(&d, LINES);
    (d, id)
}

#[test]
fn line_tints_cover_their_lines_across_the_whole_width() {
    let (mut d, id) = tinted_driver();
    d.ui.borrow_mut().set_line_tints(id, vec![LineTint { first: 1, count: 2, color: RED }]);
    d.update();
    let b = d.ui.borrow().bounds(id);
    let second = d.ui.borrow().position_of(id, 7).unwrap();
    let third = d.ui.borrow().position_of(id, 14).unwrap();
    let quads: Vec<_> = instances(&d, d.ui.borrow().extent(id)).into_iter().filter(|i| i.color == RED).collect();
    assert_eq!(quads.len(), 1, "one quad for the run");
    let [x0, y0, x1, y1] = quads[0].rect;
    assert_eq!((x0, x1), (b.x, b.x + b.w), "the text's whole width");
    assert_eq!((y0, y1), (second.y, third.y + third.h), "from the second line's top to the third's bottom");
}

#[test]
fn changing_line_tints_repaints_only_the_text() {
    let mut d = button_driver(|_| crate::AnyView::new(column((text(LINES).width(200.0), text("after"))).gap(8.0)));
    let id = node(&d, LINES);
    damage(&mut d);
    d.ui.borrow_mut().set_line_tints(id, vec![LineTint { first: 0, count: 1, color: RED }]);
    let region = damage(&mut d);
    let own = d.ui.borrow().extent(id);
    assert!(!region.is_empty() && region.rects().iter().all(|r| own.intersect(r) == *r));
    assert!(!touches(&region, extent(&d, "after")));
}

// Step 4: panels and disclosures.

use crate::components::{PanelPart, disclosure, panel};

#[test]
fn a_panel_is_a_sunken_column_rounded_at_its_ends() {
    let (d, p) = box_driver(|_| crate::AnyView::new(panel((text("one"), text("two")))));
    let t = Theme::default();
    assert_eq!(background(&d, p), Some(t.sunken));
    let (one, two) = (d.ui.borrow().bounds(node(&d, "one")), d.ui.borrow().bounds(node(&d, "two")));
    assert!(two.y > one.y, "a column");
    let quads: Vec<_> = instances(&d, d.ui.borrow().extent(p)).into_iter().filter(|i| i.color == t.sunken).collect();
    assert_eq!(quads[0].params[0], crate::radius::MEDIUM);
}

#[test]
fn panel_parts_round_only_their_ends() {
    let m = crate::radius::MEDIUM;
    for (part, want) in [(PanelPart::First, [m, m, 0.0, 0.0]), (PanelPart::Middle, [0.0; 4]), (PanelPart::Last, [0.0, 0.0, m, m]), (PanelPart::Only, [m; 4])] {
        let (d, b) = box_driver(move |_| crate::AnyView::new(column((text("row"),)).padding(8.0).panel_part(part)));
        let t = Theme::default();
        assert_eq!(background(&d, b), Some(t.sunken));
        let q = instances(&d, d.ui.borrow().extent(b)).into_iter().find(|i| i.color == t.sunken).unwrap();
        assert_eq!(q.uv, want, "{part:?}");
    }
}

/// A disclosure headed "Details" whose body says "Inside", counting its builds; then a text
/// "Next" under it.
fn disclosure_driver() -> (Driver, Signal<bool>, Rc<Cell<u32>>) {
    let builds = Rc::new(Cell::new(0));
    let b = builds.clone();
    let mut sig = None;
    let d = button_driver(|cx| {
        let open = cx.signal(false);
        sig = Some(open);
        crate::AnyView::new(column((
            disclosure(text("Details"), move || {
                b.set(b.get() + 1);
                column((text("Inside"), text("More inside")))
            })
            .open(open),
            text("Next"),
        )))
    });
    (d, sig.unwrap(), builds)
}

#[test]
fn a_disclosure_builds_its_body_on_first_open() {
    let (mut d, open, builds) = disclosure_driver();
    assert!(d.ui.borrow().find_text("Inside").is_none());
    assert_eq!(builds.get(), 0);
    click(&mut d, "Details");
    assert!(open.get_untracked(), "a click on its header opens it");
    assert_eq!(builds.get(), 1);
    assert!(d.ui.borrow().find_text("Inside").is_some());
}

#[test]
fn a_disclosure_opens_to_its_bodys_height_and_turns_its_chevron() {
    let (mut d, open, _) = disclosure_driver();
    let header = d.ui.borrow().parent(node(&d, "Details")).unwrap();
    let chevron = d.ui.borrow().children(header)[0];
    open.set(true);
    d.update();
    settle(&mut d, Instant::now());
    let (inside, more, next) = (d.ui.borrow().bounds(node(&d, "Inside")), d.ui.borrow().bounds(node(&d, "More inside")), d.ui.borrow().bounds(node(&d, "Next")));
    assert!(next.y >= more.y + more.h - 0.5 && inside.y > d.ui.borrow().bounds(header).y, "open to its whole body");
    assert_eq!(d.ui.borrow().rotation_of(chevron), 90.0);
    assert!(!d.animating());
}

#[test]
fn a_closed_disclosure_keeps_its_body_and_takes_no_place() {
    let (mut d, open, builds) = disclosure_driver();
    open.set(true);
    d.update();
    settle(&mut d, Instant::now());
    open.set(false);
    d.update();
    settle(&mut d, Instant::now());
    let header = d.ui.borrow().bounds(d.ui.borrow().parent(node(&d, "Details")).unwrap());
    let next = d.ui.borrow().bounds(node(&d, "Next"));
    assert_eq!(next.y, header.y + header.h, "the next view right under the header");
    open.set(true);
    d.update();
    settle(&mut d, Instant::now());
    assert_eq!(builds.get(), 1, "opened again, not built again");
}

#[test]
fn a_disclosure_toggled_mid_way_retargets_and_settles() {
    let (mut d, open, builds) = disclosure_driver();
    open.set(true);
    d.update();
    let start = Instant::now();
    d.animate(start + Duration::from_millis(60));
    d.update();
    open.set(false);
    d.update();
    settle(&mut d, start + Duration::from_millis(60));
    let header = d.ui.borrow().bounds(d.ui.borrow().parent(node(&d, "Details")).unwrap());
    assert_eq!(d.ui.borrow().bounds(node(&d, "Next")).y, header.y + header.h);
    assert_eq!(builds.get(), 1);
    assert!(!d.animating());
}

// Step 4: code blocks.

use crate::components::code_block;

const CODE: &str = "fn main() {\n    println!(\"hi\");\n}\n";
const SHOWN: &str = "fn main() {\n    println!(\"hi\");\n}";

fn code_driver(make: impl FnOnce() -> crate::components::CodeBlock) -> Driver {
    button_driver(move |_| crate::AnyView::new(make().width(400.0)))
}

/// The copy button's two icons, stacked: the copy, and the check.
fn copy_icons(d: &Driver) -> (NodeId, NodeId) {
    let button = parent_of(d, "Copy");
    let stack = d.ui.borrow().children(button)[0];
    let icons = d.ui.borrow().children(stack);
    (icons[0], icons[1])
}

#[test]
fn a_code_block_shows_its_language_or_text() {
    let d = code_driver(|| code_block(CODE).lang("rust"));
    assert!(d.ui.borrow().find_text("rust").is_some());
    let d = code_driver(|| code_block(CODE));
    assert!(d.ui.borrow().find_text("text").is_some(), "no language: text");
}

#[test]
fn a_code_blocks_last_newline_isnt_a_line() {
    let d = code_driver(|| code_block(CODE));
    assert!(d.ui.borrow().find_text(SHOWN).is_some());
}

#[test]
fn copying_puts_the_code_on_the_clipboard_and_shows_a_check_for_a_while() {
    let mut d = code_driver(|| code_block(CODE).lang("rust"));
    let start = Instant::now();
    click(&mut d, "Copy");
    assert_eq!(d.take_copy().as_deref(), Some(CODE));
    run_for(&mut d, start, 400);
    let (copy, check) = copy_icons(&d);
    assert_eq!((d.ui.borrow().opacity_of(copy), d.ui.borrow().opacity_of(check)), (0.0, 1.0), "the check, cross-faded in");
    let due = d.next_deadline().expect("the check's time");
    let wait = due.saturating_duration_since(start);
    assert!(wait >= Duration::from_millis(1400) && wait <= Duration::from_millis(1600), "{wait:?}");
    run_for(&mut d, due, 400);
    assert_eq!((d.ui.borrow().opacity_of(copy), d.ui.borrow().opacity_of(check)), (1.0, 0.0), "then the copy again");
    assert_eq!(d.next_deadline(), None);
    assert!(!d.animating());
}

#[test]
fn copying_twice_restarts_the_check() {
    let mut d = code_driver(|| code_block(CODE));
    click(&mut d, "Copy");
    let first = d.next_deadline().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    click(&mut d, "Copy");
    let second = d.next_deadline().unwrap();
    assert!(second > first, "the check's time starts again");
}

#[test]
fn a_long_line_scrolls_sideways_unless_wrapped() {
    let long = "x".repeat(400);
    let l = long.clone();
    let d = code_driver(move || code_block(l));
    let t = d.ui.borrow().bounds(node(&d, &long));
    assert!(t.w > 400.0, "one line, wider than the block: {t:?}");
    let l = long.clone();
    let d = code_driver(move || code_block(l).wrap());
    let t = d.ui.borrow().bounds(node(&d, &long));
    assert!(t.w <= 400.0 && t.h > 30.0, "wrapped: {t:?}");
}

#[test]
fn a_code_blocks_tints_and_spans_are_drawn() {
    let mut d = code_driver(|| {
        code_block("a\n-b\n+c").spans(vec![crate::span("a\n"), crate::span("-b\n").color(RED), crate::span("+c").color(BLUE)]).tints(vec![LineTint { first: 1, count: 1, color: [1.0, 0.0, 0.0, 0.2] }])
    });
    d.update();
    let id = node(&d, "a\n-b\n+c");
    let colours = glyph_colors(&d, id);
    assert!(colours.contains(&RED) && colours.contains(&BLUE), "the spans' colours");
    assert!(instances(&d, d.ui.borrow().extent(id)).iter().any(|i| i.color == [1.0, 0.0, 0.0, 0.2]), "the tint");
}

#[test]
fn a_code_block_is_one_text_layout() {
    let d = code_driver(|| code_block(CODE).lang("rust"));
    let card = d.ui.borrow().children(d.ui.borrow().root().unwrap())[0];
    fn texts(d: &Driver, id: NodeId) -> usize {
        let own = usize::from(d.ui.borrow().is_text(id));
        own + d.ui.borrow().children(id).iter().map(|&c| texts(d, c)).sum::<usize>()
    }
    assert_eq!(texts(&d, card), 3, "the language, the button's label, and the code");
}

#[test]
fn spans_ending_in_a_newline_dont_show_it() {
    let d = code_driver(|| code_block("a\nb\n").spans(vec![crate::span("a\n"), crate::span("b\n").color(RED)]));
    assert!(d.ui.borrow().find_text("a\nb").is_some());
}

// Step 4: markdown, drawn.

use crate::components::markdown;

const DOC: &str = "# Title\n\npara one with [a link](https://x.org)\n\n- a\n- b\n\n> quoted\n\n---\n\n```rust\nfn x() {}\n```\n";

/// A markdown view of a signal's source, and the links clicked.
fn md_driver(source: &str) -> (Driver, Signal<String>, Log) {
    let log: Log = Default::default();
    let l = log.clone();
    let mut sig = None;
    let src = source.to_owned();
    let d = button_driver(|cx| {
        let s = cx.signal(src);
        sig = Some(s);
        crate::AnyView::new(markdown(s).on_link(move |t| l.borrow_mut().push(t.to_owned())).width(500.0))
    });
    (d, sig.unwrap(), log)
}

fn count_texts(d: &Driver, id: NodeId) -> usize {
    usize::from(d.ui.borrow().is_text(id)) + d.ui.borrow().children(id).iter().map(|&c| count_texts(d, c)).sum::<usize>()
}

#[test]
fn markdown_draws_a_text_per_paragraph_and_item() {
    let (d, _, _) = md_driver("# Title\n\npara one\n\n- a\n- b\n\n> quoted\n");
    for t in ["Title", "para one", "a", "b", "quoted"] {
        assert!(d.ui.borrow().find_text(t).is_some(), "{t}");
    }
    let root = d.ui.borrow().root().unwrap();
    assert_eq!(count_texts(&d, root), 7, "five texts and two bullets, nothing per span");
}

#[test]
fn headings_take_the_type_scales_steps() {
    let (d, _, _) = md_driver("# Title\n\nbody");
    let t = Theme::default();
    assert_eq!(d.ui.borrow().bounds(node(&d, "Title")).h, t.type_scale.heading.line);
    assert_eq!(d.ui.borrow().bounds(node(&d, "body")).h, t.type_scale.body.line);
}

#[test]
fn a_quote_has_a_stripe() {
    let (d, _, _) = md_driver("> quoted");
    let quote = parent_of(&d, "quoted");
    let faint = Theme::default().text_faint;
    assert!(instances(&d, d.ui.borrow().extent(quote)).iter().any(|i| i.color == faint && i.rect[2] - i.rect[0] == 3.0));
}

#[test]
fn a_fence_is_a_code_block() {
    let (d, _, _) = md_driver("```rust\nfn x() {}\n```\n");
    assert!(d.ui.borrow().find_text("rust").is_some() && d.ui.borrow().find_text("fn x() {}").is_some());
}

#[test]
fn links_call_on_link() {
    let (mut d, _, log) = md_driver("see [a link](https://x.org)");
    let id = node(&d, "see a link");
    let l = d.ui.borrow().link_bounds(id)[0];
    d.pointer_move(l.x + l.w / 2.0, l.y + l.h / 2.0);
    d.press();
    d.release();
    d.update();
    assert_eq!(*log.borrow(), ["https://x.org"]);
}

#[test]
fn streaming_into_the_last_paragraph_shapes_it_alone() {
    let (mut d, source, _) = md_driver("first\n\nsecond");
    let (first, second) = (node(&d, "first"), node(&d, "second"));
    let shaped = d.ui.borrow().text.shaped;
    source.set("first\n\nsecond and more".into());
    d.update();
    assert_eq!(node(&d, "first"), first, "kept");
    assert_eq!(node(&d, "second and more"), second, "the same node, its text set");
    assert_eq!(d.ui.borrow().text.shaped - shaped, 1, "one paragraph shaped");
}

#[test]
fn a_new_paragraph_rebuilds_and_frees_the_old_nodes() {
    let (mut d, source, _) = md_driver(DOC);
    let before = d.ui.borrow().node_count();
    source.set(format!("{DOC}\nanother paragraph\n"));
    d.update();
    assert!(d.ui.borrow().find_text("another paragraph").is_some());
    source.set(DOC.into());
    d.update();
    assert_eq!(d.ui.borrow().node_count(), before, "nothing left behind");
}

#[test]
fn markdown_text_is_selectable_within_a_paragraph() {
    let (mut d, _, _) = md_driver("select me please");
    let b = d.ui.borrow().bounds(node(&d, "select me please"));
    d.pointer_move(b.x + 1.0, b.y + b.h / 2.0);
    d.press();
    d.pointer_move(b.x + b.w - 1.0, b.y + b.h / 2.0);
    d.release();
    d.update();
    assert!(selection(&d, "select me please").is_some_and(|r| !r.is_empty()));
}

#[test]
fn markdown_keeps_the_design_rules() {
    let (d, _, _) = md_driver(&format!("{DOC}\n1. [x] done\n2. [ ] not\n\n| a | b |\n|---|---|\n| 1 | 2 |\n"));
    assert_eq!(d.design_lint(), Vec::<String>::new());
}

#[test]
fn a_tables_hairline_is_over_its_cells() {
    let (mut d, _, log) = md_driver("| [head](https://x.org) | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n");
    let mut region = crate::damage::Region::new();
    region.add(crate::geom::Rect::new(0, 0, 600, 400));
    let quads: Vec<_> = d.ui.borrow().batches(&region).into_iter().flat_map(|b| b.instances).filter(|i| i.color == Theme::default().border || i.color == Theme::default().sunken).collect();
    let line = quads.iter().rposition(|i| i.color == Theme::default().border && i.params[1] == 1.0).expect("a hairline around it");
    let tints: Vec<usize> = quads.iter().enumerate().filter(|(_, i)| i.color == Theme::default().sunken).map(|(at, _)| at).collect();
    assert_eq!(tints.len(), 2, "the head's cells");
    assert!(tints.iter().all(|&at| at < line), "the head's tint is under the hairline: {tints:?}, {line}");
    click(&mut d, "head");
    assert_eq!(*log.borrow(), vec!["https://x.org".to_string()], "a cell under it still takes the pointer");
}

/// Taffy 0.17 places an absolutely positioned child whose insets are all auto relative to the
/// root, not to its parent (its location came out as (60, 60) for a parent at (20, 20) with 40 of
/// padding). Give absolute children explicit insets until that is fixed.
#[test]
#[ignore = "Taffy 0.17: an absolute child with auto insets is placed against the root"]
fn an_absolute_child_with_auto_insets_sits_at_its_parents_content_start() {
    let (d, outer) = box_driver(|_| {
        let abs = column(Vec::<crate::AnyView>::new()).size(10.0, 10.0).background(RED).layout(|s: &mut crate::taffy::Style| s.position = crate::taffy::Position::Absolute);
        crate::AnyView::new(column((abs,)).padding(40.0).size(100.0, 100.0))
    });
    let o = d.ui.borrow().bounds(outer);
    let child = d.ui.borrow().children(outer)[0];
    let c = d.ui.borrow().bounds(child);
    assert_eq!((c.x, c.y), (o.x + 40.0, o.y + 40.0), "{o:?} {c:?}");
}

#[test]
fn the_copy_buttons_icons_sit_in_it() {
    let d = code_driver(|| code_block(CODE));
    let button = d.ui.borrow().bounds(parent_of(&d, "Copy"));
    let (copy, check) = copy_icons(&d);
    for icon in [copy, check] {
        let b = d.ui.borrow().bounds(icon);
        assert!(b.x >= button.x && b.x + b.w <= button.x + button.w && b.y >= button.y && b.y + b.h <= button.y + button.h, "{b:?} in {button:?}");
    }
}

// Step 4 final review: findings, each first as a failing test.

#[test]
fn streaming_into_a_heading_keeps_it_bold_and_shapes_it_alone() {
    let (mut d, source, _) = md_driver("# Titl\n\nbody");
    let id = node(&d, "Titl");
    let shaped = d.ui.borrow().text.shaped;
    source.set("# Title\n\nbody".into());
    d.update();
    assert_eq!(node(&d, "Title"), id, "the same node");
    assert_eq!(d.ui.borrow().text.shaped - shaped, 1, "the heading alone shaped");
    let (fresh, _, _) = md_driver("# Title\n\nbody");
    let end = |d: &Driver, id: NodeId| d.ui.borrow().position_of(id, 5).unwrap().x - d.ui.borrow().bounds(id).x;
    assert_eq!(end(&d, id), end(&fresh, node(&fresh, "Title")), "as wide as a heading built bold");
    let heading = Theme::default().type_scale.heading;
    let regular = button_driver(move |_| crate::AnyView::new(rich(vec![span("Title")]).size(heading)));
    assert!(end(&d, id) > end(&regular, node(&regular, "Title")) + 1.0, "bold: wider than the same in regular weight");
    let shaped = d.ui.borrow().text.shaped;
    source.set("# Title\n\nbody more".into());
    d.update();
    assert_eq!(d.ui.borrow().text.shaped - shaped, 1, "the body alone shaped: the heading's spans are the same");
}

#[test]
fn streaming_into_a_list_item_or_a_fence_shapes_it_alone() {
    for (before, after, text) in [("- a\n- b", "- a\n- bc", "bc"), ("```\nfn x(\n", "```\nfn x() {\n", "fn x() {")] {
        let (mut d, source, _) = md_driver(before);
        let count = d.ui.borrow().node_count();
        let shaped = d.ui.borrow().text.shaped;
        source.set(after.into());
        d.update();
        assert!(d.ui.borrow().find_text(text).is_some());
        assert_eq!(d.ui.borrow().node_count(), count, "{after:?}: nothing built");
        assert_eq!(d.ui.borrow().text.shaped - shaped, 1, "{after:?}: one text shaped");
    }
}

#[test]
fn deeply_nested_markdown_is_drawn_without_overflowing_the_stack() {
    for source in ["- ".repeat(1000) + "deep", "> ".repeat(5000) + "deep"] {
        let (d, _, _) = md_driver(&source);
        assert!(d.ui.borrow().find_text("deep").is_some());
    }
}

#[test]
fn a_wide_list_number_doesnt_overlap_its_item() {
    let (d, _, _) = md_driver("2024. was a year\n2025. is another");
    let item = d.ui.borrow().bounds(node(&d, "was a year"));
    let number = d.ui.borrow().bounds(node(&d, "2024."));
    assert!(number.x + number.w + 4.0 <= item.x, "{number:?} then {item:?}");
    let other = d.ui.borrow().bounds(node(&d, "is another"));
    assert_eq!(other.x, item.x, "items aligned");
}

#[test]
fn a_tint_moved_by_a_reflow_is_repainted() {
    let mut sig = None;
    let mut d = button_driver(|cx| {
        let s = cx.signal("a\nb\nc".to_owned());
        sig = Some(s);
        crate::AnyView::new(text(move || s.get()).width(300.0))
    });
    let id = node(&d, "a\nb\nc");
    d.ui.borrow_mut().set_line_tints(id, vec![LineTint { first: 1, count: 1, color: RED }]);
    damage(&mut d);
    let tint = |d: &Driver| instances(d, d.ui.borrow().extent(id)).into_iter().find(|i| i.color == RED).map(|i| i.rect).unwrap();
    let [x0, y0, x1, y1] = tint(&d);
    let old = crate::Rect { x0: x0 as i32, y0: y0 as i32, x1: x1 as i32, y1: y1 as i32 };
    sig.unwrap().set(format!("{} \nb\nc", "wrapping words ".repeat(6)));
    let region = damage(&mut d);
    let [x0, y0, x1, y1] = tint(&d);
    let new = crate::Rect { x0: x0 as i32, y0: y0 as i32, x1: x1 as i32, y1: y1 as i32 };
    assert_ne!(old, new, "the tint moved");
    for r in [old, new] {
        let covered: i64 = region.rects().iter().map(|d| d.intersect(&r)).map(|i| i64::from(i.width().max(0)) * i64::from(i.height().max(0))).sum();
        assert_eq!(covered, i64::from(r.width()) * i64::from(r.height()), "{r:?} repainted: {:?}", region.rects());
    }
}

#[test]
fn a_tint_past_the_end_covers_to_the_end() {
    let (mut d, id) = tinted_driver();
    d.ui.borrow_mut().set_line_tints(id, vec![LineTint { first: 2, count: 5, color: RED }, LineTint { first: 1, count: usize::MAX, color: BLUE }]);
    d.update();
    let quads = instances(&d, d.ui.borrow().extent(id));
    let b = d.ui.borrow().bounds(id);
    let red = quads.iter().find(|i| i.color == RED).expect("lines 2 to the end");
    assert_eq!(red.rect[3], b.y + b.h);
    let blue = quads.iter().find(|i| i.color == BLUE).expect("to the end, no overflow");
    let second = d.ui.borrow().position_of(id, 6).unwrap();
    assert_eq!((blue.rect[1], blue.rect[3]), (second.y, b.y + b.h));
}

// Step 5: what any app's chat needs, kept general.

#[test]
fn a_new_list_item_builds_only_that_item() {
    let (mut d, source, _) = md_driver("intro\n\n- a\n- b");
    let kept = ["intro", "a", "b"].map(|t| node(&d, t));
    let shaped = d.ui.borrow().text.shaped;
    source.set("intro\n\n- a\n- b\n- c".into());
    d.update();
    assert_eq!(["intro", "a", "b"].map(|t| node(&d, t)), kept, "the items it had are kept");
    assert!(d.ui.borrow().find_text("c").is_some());
    assert_eq!(d.ui.borrow().text.shaped - shaped, 2, "the new item and its bullet shaped, nothing else");
    let (fresh, _, _) = md_driver("intro\n\n- a\n- b\n- c");
    assert_eq!(d.ui.borrow().node_count(), fresh.ui.borrow().node_count(), "as many nodes as built at once");
}

#[test]
fn a_selection_in_an_item_survives_the_next_item() {
    let (mut d, source, _) = md_driver("- first item\n- b");
    let id = node(&d, "first item");
    d.ui.borrow_mut().set_selection(id, 0..5);
    source.set("- first item\n- b\n- c".into());
    d.update();
    assert_eq!(selection(&d, "first item"), Some(0..5));
}

#[test]
fn a_block_that_changes_kind_rebuilds_alone() {
    let (mut d, source, _) = md_driver("first\n\nsecond");
    let first = node(&d, "first");
    source.set("first\n\n- second".into());
    d.update();
    assert_eq!(node(&d, "first"), first, "the block before it is kept");
    assert!(d.ui.borrow().find_text("•").is_some(), "the paragraph became a list");
    let (fresh, _, _) = md_driver("first\n\n- second");
    assert_eq!(d.ui.borrow().node_count(), fresh.ui.borrow().node_count(), "the paragraph's nodes are gone");
}

#[test]
fn nested_list_items_stream_in_place() {
    let (mut d, source, _) = md_driver("- a\n  - b");
    let kept = ["a", "b"].map(|t| node(&d, t));
    source.set("- a\n  - b\n  - c\n- d".into());
    d.update();
    assert_eq!(["a", "b"].map(|t| node(&d, t)), kept);
    assert!(d.ui.borrow().find_text("c").is_some() && d.ui.borrow().find_text("d").is_some());
}

#[test]
fn an_appended_number_widens_every_marker_column() {
    let nine: String = (1..=9).map(|i| format!("{i}. item{i}\n")).collect();
    let (mut d, source, _) = md_driver(&nine);
    let before = d.ui.borrow().bounds(node(&d, "item1")).x;
    source.set(format!("{nine}10. item10\n"));
    d.update();
    let (first, tenth) = (d.ui.borrow().bounds(node(&d, "item1")).x, d.ui.borrow().bounds(node(&d, "item10")).x);
    assert!(first > before, "wider for \"10.\": {before} then {first}");
    assert_eq!(first, tenth, "items aligned");
    assert!(d.ui.borrow().find_text("10.").is_some());
}

#[test]
fn items_removed_or_ticked_leave_nothing_behind() {
    let (mut d, source, _) = md_driver("- [ ] a\n- b\n- c");
    let b = node(&d, "b");
    source.set("- [x] a\n- b".into());
    d.update();
    assert_eq!(node(&d, "b"), b, "the item after a ticked box is kept");
    let (fresh, _, _) = md_driver("- [x] a\n- b");
    assert_eq!(d.ui.borrow().node_count(), fresh.ui.borrow().node_count(), "the old box and the removed item are gone");
    assert_eq!(d.design_lint(), Vec::<String>::new());
}

// Selecting across texts.

const P1: &str = "the first paragraph";
const P2: &str = "a second one between";
const P3: &str = "and the third at last";

/// Three selectable texts in a column, a selection group or not.
fn group_driver(group: bool) -> Driver {
    button_driver(move |_| {
        let texts: Vec<crate::AnyView> = [P1, P2, P3].into_iter().map(|t| crate::AnyView::new(crate::selectable(t))).collect();
        let c = column(texts).gap(16.0).width(400.0);
        if group { crate::AnyView::new(c.selection_group()) } else { crate::AnyView::new(c) }
    })
}

fn drag(d: &mut Driver, from: (f32, f32), to: (f32, f32)) {
    d.pointer_move(from.0, from.1);
    d.press();
    d.pointer_move(to.0, to.1);
    d.release();
    d.update();
}

#[test]
fn a_drag_runs_across_the_texts_of_a_group() {
    let mut d = group_driver(true);
    let (from, to) = (at_byte(&d, P1, 4), at_byte(&d, P3, 7));
    drag(&mut d, from, to);
    assert_eq!(selection(&d, P1), Some(4..P1.len()));
    assert_eq!(selection(&d, P2), Some(0..P2.len()), "the one between, whole");
    assert_eq!(selection(&d, P3), Some(0..7));
    for t in [P1, P2, P3] {
        assert!(!selection_quads(&d, t).is_empty(), "{t} shows its part");
    }
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_eq!(d.take_copy().as_deref(), Some("first paragraph\n\na second one between\n\nand the"));
}

#[test]
fn outside_a_group_a_drag_stays_in_its_text() {
    let mut d = group_driver(false);
    let (from, to) = (at_byte(&d, P1, 4), at_byte(&d, P3, 7));
    drag(&mut d, from, to);
    assert_eq!(selection(&d, P2), Some(0..0));
    assert!(selection_quads(&d, P2).is_empty());
}

#[test]
fn a_drag_upward_selects_from_the_anchor_back() {
    let mut d = group_driver(true);
    let (from, to) = (at_byte(&d, P3, 7), at_byte(&d, P1, 4));
    drag(&mut d, from, to);
    assert_eq!(selection(&d, P1), Some(4..P1.len()));
    assert_eq!(selection(&d, P2), Some(0..P2.len()));
    assert_eq!(selection(&d, P3), Some(0..7));
}

#[test]
fn coming_back_into_the_anchor_lets_go_of_the_others() {
    let mut d = group_driver(true);
    let (from, far, back) = (at_byte(&d, P1, 4), at_byte(&d, P3, 7), at_byte(&d, P1, 9));
    d.pointer_move(from.0, from.1);
    d.press();
    d.pointer_move(far.0, far.1);
    d.update();
    d.pointer_move(back.0, back.1);
    d.release();
    d.update();
    assert_eq!(selection(&d, P1), Some(4..9));
    assert!(selection(&d, P2).is_some_and(|r| r.is_empty()));
    assert!(selection_quads(&d, P3).is_empty(), "nothing left showing below");
}

#[test]
fn over_a_gap_the_selection_ends_at_the_text_above() {
    let mut d = group_driver(true);
    let b1 = d.ui.borrow().bounds(node(&d, P1));
    let gap = (b1.x + 10.0, b1.y + b1.h + 8.0);
    let (from, to) = (at_byte(&d, P3, 3), gap);
    drag(&mut d, from, to);
    assert_eq!(selection(&d, P1), Some(P1.len()..P1.len()), "the end of the one above: none of it");
    assert_eq!(selection(&d, P2), Some(0..P2.len()));
    assert_eq!(selection(&d, P3), Some(0..3));
}

#[test]
fn shift_and_a_press_extend_across() {
    let mut d = group_driver(true);
    let at = at_byte(&d, P1, 4);
    press_at(&mut d, at);
    d.modifiers(crate::keys::Mods { shift: true, ..crate::keys::Mods::NONE });
    let at = at_byte(&d, P3, 7);
    press_at(&mut d, at);
    d.modifiers(crate::keys::Mods::NONE);
    assert_eq!(selection(&d, P1), Some(4..P1.len()));
    assert_eq!(selection(&d, P3), Some(0..7));
}

#[test]
fn a_double_press_drag_goes_by_whole_words_across() {
    let mut d = group_driver(true);
    let start = at_byte(&d, P1, 5);
    let now = std::time::Instant::now();
    d.pointer_move(start.0, start.1);
    d.press_at(now);
    d.release();
    d.press_at(now);
    let to = at_byte(&d, P3, 9);
    d.pointer_move(to.0, to.1);
    d.release();
    d.update();
    assert_eq!(selection(&d, P1), Some(4..P1.len()), "from the start of the word pressed");
    assert_eq!(selection(&d, P3), Some(0..13), "to the end of the word reached (\"third\")");
}

#[test]
fn ctrl_a_takes_the_whole_group_and_escape_clears_it() {
    let mut d = group_driver(true);
    let at = at_byte(&d, P2, 3);
    press_at(&mut d, at);
    press_key(&mut d, KeyEvent::typed("a").ctrl());
    for t in [P1, P2, P3] {
        assert_eq!(selection(&d, t), Some(0..t.len()), "{t}");
    }
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_eq!(d.take_copy(), Some(format!("{P1}\n\n{P2}\n\n{P3}")));
    press_key(&mut d, KeyEvent::key(Key::Escape));
    for t in [P1, P2, P3] {
        assert!(selection(&d, t).is_some_and(|r| r.is_empty()), "{t}");
        assert!(selection_quads(&d, t).is_empty(), "{t}");
    }
}

#[test]
fn a_press_outside_the_group_clears_it() {
    let mut d = group_driver(true);
    let (from, to) = (at_byte(&d, P1, 4), at_byte(&d, P3, 7));
    drag(&mut d, from, to);
    let b3 = d.ui.borrow().bounds(node(&d, P3));
    press_at(&mut d, (b3.x + 10.0, b3.y + b3.h + 40.0));
    for t in [P1, P2, P3] {
        assert!(selection_quads(&d, t).is_empty(), "{t}");
    }
    assert!(selection(&d, P2).is_some_and(|r| r.is_empty()));
}

/// A long list of selectable rows in a scroll area, a selection group.
fn group_rows(n: usize) -> (Driver, crate::Rows<String>) {
    let mut rows = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let r = crate::Rows::new((0..n).map(row_text));
        rows = Some(r);
        let _ = cx;
        crate::scroll(crate::for_rows(r, |s: Signal<String>| crate::selectable(move || s.get()))).selection_group()
    });
    d.update();
    (d, rows.unwrap())
}

#[test]
fn ctrl_a_in_a_long_list_copies_the_rows_far_from_the_view_too() {
    let (mut d, _) = group_rows(500);
    let at = at_byte(&d, &row_text(0), 2);
    press_at(&mut d, at);
    press_key(&mut d, KeyEvent::typed("a").ctrl());
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    let copied = d.take_copy().unwrap();
    assert!(copied.starts_with(&row_text(0)) && copied.ends_with(&row_text(499)), "{}", &copied[copied.len().saturating_sub(40)..]);
    assert_eq!(copied.matches("\n\n").count(), 499);
}

#[test]
fn rows_inserted_or_removed_inside_a_selection_take_part() {
    let (mut d, rows) = group_rows(6);
    let (from, to) = (at_byte(&d, &row_text(1), 2), at_byte(&d, &row_text(4), 3));
    drag(&mut d, from, to);
    rows.insert(3, "a row put in between".into());
    d.update();
    assert_eq!(selection(&d, "a row put in between"), Some(0..20), "selected with those around it");
    rows.remove(2);
    d.update();
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_eq!(d.take_copy(), Some(format!("{}\n\na row put in between\n\n{}\n\n{}", &row_text(1)[2..], row_text(3), &row_text(4)[..3])));
    // Its anchor's row gone, the selection goes, and nothing breaks.
    rows.remove(1);
    d.update();
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_ne!(d.take_copy().as_deref().map(|c| c.contains("\n\n")), Some(true));
}

#[test]
fn a_drag_runs_from_markdown_paragraphs_into_list_items() {
    let mut d = button_driver(|_| crate::AnyView::new(markdown("intro text\n\n- item one\n- item two").width(400.0).selection_group()));
    let (from, to) = (at_byte(&d, "intro text", 6), at_byte(&d, "item two", 4));
    drag(&mut d, from, to);
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_eq!(d.take_copy().as_deref(), Some("text\n\nitem one\n\nitem"));
}

#[test]
fn a_part_is_copied_without_its_line_breaks_at_either_end() {
    let mut d = button_driver(|_| crate::AnyView::new(column((crate::selectable("one\n"), crate::selectable("\ntwo"))).gap(16.0).width(300.0).selection_group()));
    let at = at_byte(&d, "one\n", 1);
    press_at(&mut d, at);
    press_key(&mut d, KeyEvent::typed("a").ctrl());
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_eq!(d.take_copy().as_deref(), Some("one\n\ntwo"));
}

#[test]
fn a_group_inside_a_group_keeps_its_texts() {
    let mut d = button_driver(|_| {
        let inner = column((crate::selectable(P2),)).selection_group();
        crate::AnyView::new(column((crate::selectable(P1), inner, crate::selectable(P3))).gap(16.0).width(400.0).selection_group())
    });
    let (from, to) = (at_byte(&d, P1, 4), at_byte(&d, P3, 7));
    drag(&mut d, from, to);
    assert_eq!(selection(&d, P3), Some(0..7), "across the inner group");
    assert!(selection_quads(&d, P2).is_empty(), "its text is its own group's");
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_eq!(d.take_copy().as_deref(), Some("first paragraph\n\nand the"));
}

// Scrolling while selecting.

#[test]
fn a_selection_held_below_its_scroll_area_scrolls_it_and_reaches_further() {
    let (mut d, _) = group_rows(500);
    let area = d.ui.borrow().root().unwrap();
    let from = at_byte(&d, &row_text(0), 2);
    d.pointer_move(from.0, from.1);
    d.press();
    d.pointer_move(from.0, 340.0);
    d.update();
    assert!(d.animating(), "held 40 below the edge, it wants frames");
    let start = std::time::Instant::now();
    for i in 1..=30 {
        d.animate(start + Duration::from_millis(16 * i));
        d.update();
    }
    let offset = d.ui.borrow().scroll_offset(area);
    // 40 out: 20 px a frame, about 30 frames.
    assert!((560.0..=640.0).contains(&offset), "{offset}");
    // Rows far from the view aren't made: only those made are looked at.
    let reached = (0..500).filter(|&i| d.ui.borrow().find_text(&row_text(i)).is_some() && selection(&d, &row_text(i)).is_some_and(|r| !r.is_empty())).count();
    assert!(reached > 15, "the selection follows the rows coming up: {reached}");
    // Back inside, it stops.
    d.pointer_move(from.0, 150.0);
    d.update();
    assert!(!d.animating());
    d.release();
}

#[test]
fn a_selection_held_past_an_area_that_cant_move_wants_no_frames() {
    let (mut d, _) = group_rows(500);
    let from = at_byte(&d, &row_text(0), 2);
    d.pointer_move(from.0, from.1);
    d.press();
    d.pointer_move(from.0, -30.0);
    d.update();
    let start = std::time::Instant::now();
    d.animate(start + Duration::from_millis(16));
    d.update();
    assert!(!d.animating(), "at its top already: nothing to wait for");
    d.release();
    // Let go below the edge, nothing more moves.
    let (mut d, _) = group_rows(500);
    d.pointer_move(from.0, from.1);
    d.press();
    d.pointer_move(from.0, 340.0);
    d.update();
    d.release();
    d.update();
    assert!(!d.animating());
}

// Suggestions at the caret.

use crate::components::{Suggestions, suggestion};

/// Kapelle's `/` commands: while the caret is in a first word that starts with a slash, the
/// commands that begin with what follows it.
fn slash(text: &str, caret: usize) -> Option<Suggestions> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    if !text.starts_with('/') || caret < 1 || caret > end {
        return None;
    }
    let query = &text[1..end];
    let items = ["clear", "compact", "config", "help"].into_iter().filter(|c| c.starts_with(query)).map(|c| suggestion(format!("/{c}")).detail("does a thing").insert(format!("/{c} "))).collect();
    Some(Suggestions { range: 0..end, items })
}

fn suggest_driver() -> (Driver, Signal<String>) {
    let mut sig = None;
    let mut d = Driver::new(1.0, (500, 400), Theme::default(), |cx| {
        let v = cx.signal(String::new());
        sig = Some(v);
        column((crate::text_area().value(v).suggest(slash).autofocus(true), text("elsewhere"))).padding(20.0).gap(200.0).align_start()
    });
    d.update();
    (d, sig.unwrap())
}

fn type_text(d: &mut Driver, s: &str) {
    for c in s.chars() {
        press_key(d, KeyEvent::typed(&c.to_string()));
    }
}

/// Its fade over, whether no popup is left.
fn closed(d: &mut Driver) -> bool {
    run_for(d, Instant::now(), 400);
    d.ui.borrow().popups().is_empty()
}

fn shown(d: &Driver, label: &str) -> bool {
    d.ui.borrow().popups().iter().any(|&p| !d.ui.borrow().popup_is_dismissed(p)) && d.ui.borrow().find_text(label).is_some()
}

#[test]
fn a_slash_opens_the_suggestions_beside_its_word() {
    let (mut d, _) = suggest_driver();
    type_text(&mut d, "/c");
    let popups = d.ui.borrow().popups();
    assert_eq!(popups.len(), 1, "opened");
    for l in ["/clear", "/compact", "/config"] {
        assert!(shown(&d, l), "{l}");
    }
    assert!(d.ui.borrow().find_text("/help").is_none(), "only those that match");
    let text = d.ui.borrow().focused().unwrap();
    let word = d.ui.borrow().position_of(text, 0).unwrap();
    let anchor = d.ui.borrow().popup_info(popups[0]).unwrap().anchor;
    assert_eq!(anchor[0], word.x.round() as i32, "at the word's start, not the field's");
    type_text(&mut d, "l");
    assert!(d.ui.borrow().find_text("/compact").is_none(), "filtered as it is typed");
    assert_eq!(d.ui.borrow().popup_info(popups[0]).unwrap().anchor[0], anchor[0], "and it stays where the word starts");
}

#[test]
fn arrows_move_the_highlight_and_enter_takes_it() {
    let (mut d, value) = suggest_driver();
    type_text(&mut d, "/c");
    press_key(&mut d, KeyEvent::key(Key::Down));
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert_eq!(value.get_untracked(), "/compact ", "the second, in place of the word; no line break");
    let text = d.ui.borrow().focused().unwrap();
    assert_eq!(d.ui.borrow().selection(text), Some(9..9), "the caret after it");
    assert!(closed(&mut d), "closed: the caret left the word");
}

#[test]
fn up_from_the_first_goes_to_the_last_and_tab_takes_it() {
    let (mut d, value) = suggest_driver();
    type_text(&mut d, "/c");
    press_key(&mut d, KeyEvent::key(Key::Up));
    press_key(&mut d, KeyEvent::key(Key::Tab));
    assert_eq!(value.get_untracked(), "/config ");
}

#[test]
fn escape_closes_them_until_the_word_is_gone() {
    let (mut d, value) = suggest_driver();
    type_text(&mut d, "/c");
    press_key(&mut d, KeyEvent::key(Key::Escape));
    assert!(closed(&mut d));
    type_text(&mut d, "o");
    assert!(closed(&mut d), "still closed");
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert_eq!(value.get_untracked(), "/co\n", "closed, Enter is the field's again");
    value.set(String::new());
    d.update();
    type_text(&mut d, "/h");
    assert!(shown(&d, "/help"), "a new word opens them again");
}

#[test]
fn clicking_one_takes_it_and_keeps_the_focus() {
    let (mut d, value) = suggest_driver();
    type_text(&mut d, "/c");
    let text = d.ui.borrow().focused().unwrap();
    let p = d.ui.borrow().popups()[0];
    d.pointer_surface(Some(p));
    click(&mut d, "/clear");
    d.pointer_surface(None);
    assert_eq!(value.get_untracked(), "/clear ");
    assert_eq!(d.ui.borrow().focused(), Some(text), "the field keeps the focus");
}

#[test]
fn leaving_the_field_closes_them() {
    let (mut d, _) = suggest_driver();
    type_text(&mut d, "/c");
    click(&mut d, "elsewhere");
    assert!(closed(&mut d));
    assert!(!d.animating(), "and nothing moves after");
}

/// Names after an `@`, anywhere in the text.
fn mention(text: &str, caret: usize) -> Option<Suggestions> {
    let at = text[..caret].rfind('@')?;
    let word = &text[at + 1..caret];
    if word.contains(char::is_whitespace) {
        return None;
    }
    let items = ["alice", "albert", "bob"].into_iter().filter(|n| n.starts_with(word)).map(|n| suggestion(format!("@{n}"))).collect();
    Some(Suggestions { range: at..caret, items })
}

#[test]
fn a_mention_mid_line_opens_beside_its_at_sign_and_stays_there() {
    let mut sig = None;
    let mut d = Driver::new(1.0, (500, 300), Theme::default(), |cx| {
        let v = cx.signal(String::new());
        sig = Some(v);
        column((crate::text_input().value(v).suggest(mention).autofocus(true),)).padding(20.0).align_start()
    });
    d.update();
    type_text(&mut d, "hello @a");
    let text = d.ui.borrow().focused().unwrap();
    let p = d.ui.borrow().popups()[0];
    let sign = d.ui.borrow().position_of(text, 6).unwrap().x.round() as i32;
    assert_eq!(d.ui.borrow().popup_info(p).unwrap().anchor[0], sign);
    type_text(&mut d, "l");
    assert_eq!(d.ui.borrow().popup_info(p).unwrap().anchor[0], sign, "still at the @");
    assert!(shown(&d, "@alice") && shown(&d, "@albert") && d.ui.borrow().find_text("@bob").is_none());
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert_eq!(sig.unwrap().get_untracked(), "hello @alice");
}

#[test]
fn moving_the_caret_into_the_word_opens_them_and_out_closes_them() {
    let (mut d, _) = suggest_driver();
    type_text(&mut d, "/c x");
    assert!(closed(&mut d), "the caret past the word");
    press_key(&mut d, KeyEvent::key(Key::Home));
    press_key(&mut d, KeyEvent::key(Key::Right));
    assert!(shown(&d, "/clear"), "back in it");
    press_key(&mut d, KeyEvent::key(Key::End));
    assert!(closed(&mut d), "out again");
}

// A list with a selected row.

use crate::components::pick_list;

fn pick_driver(n: usize) -> (Driver, crate::Rows<String>, Signal<Option<String>>) {
    let (mut rows, mut sel) = (None, None);
    let mut d = Driver::new(1.0, (400, 500), Theme::default(), |cx| {
        let r = crate::Rows::new((0..n).map(|i| format!("thread {i}")));
        let s = cx.signal(None::<String>);
        rows = Some(r);
        sel = Some(s);
        column((pick_list(r, s, |t: &String| t.clone(), |t: Signal<String>| text(move || t.get())).width(300.0),)).padding(20.0).align_start()
    });
    d.update();
    (d, rows.unwrap(), sel.unwrap())
}

/// The selection highlight's quad, if it shows: top and bottom (its sides are its row's).
fn highlight(d: &Driver) -> Option<(f32, f32)> {
    let soft = Theme::default().accent_soft;
    let quad = instances(d, crate::Rect::new(0, 0, 400, 500)).into_iter().find(|i| i.color == soft)?;
    let row = d.ui.borrow().bounds(parent_of(d, "thread 0"));
    assert_eq!((quad.rect[0], quad.rect[2]), (row.x, row.x + row.w), "as wide as the rows");
    Some((quad.rect[1], quad.rect[3]))
}

/// The box of the row holding `label`, top and bottom.
fn row_box(d: &Driver, label: &str) -> (f32, f32) {
    let b = d.ui.borrow().bounds(parent_of(d, label));
    (b.y, b.y + b.h)
}

#[test]
fn clicking_a_row_selects_it_and_the_highlight_slides_there() {
    let (mut d, _, sel) = pick_driver(6);
    assert_eq!(highlight(&d), None, "nothing selected, no highlight");
    click(&mut d, "thread 3");
    assert_eq!(sel.get_untracked().as_deref(), Some("thread 3"));
    assert_eq!(highlight(&d), Some(row_box(&d, "thread 3")), "the first selection shows at once");
    click(&mut d, "thread 0");
    assert_eq!(sel.get_untracked().as_deref(), Some("thread 0"));
    let start = Instant::now();
    d.animate(start + Duration::from_millis(16));
    d.update();
    let (y, _) = highlight(&d).unwrap();
    assert!(y > row_box(&d, "thread 0").0 && y < row_box(&d, "thread 3").0, "on its way: {y}");
    assert!(d.animating());
    // A spring of 0.3 s: at rest within 0.8 s.
    run_for(&mut d, start, 800);
    assert_eq!(highlight(&d), Some(row_box(&d, "thread 0")), "there");
    assert!(!d.animating(), "and still");
}

#[test]
fn a_row_growing_above_the_selected_one_moves_the_highlight_at_once() {
    let (mut d, rows, _) = pick_driver(6);
    click(&mut d, "thread 3");
    run_for(&mut d, Instant::now(), 400);
    rows.set(1, "thread 1\nnow two lines".into());
    d.update();
    assert_eq!(highlight(&d), Some(row_box(&d, "thread 3")), "with its row, no slide");
    assert!(!d.animating());
}

#[test]
fn selecting_from_outside_slides_and_none_hides_it() {
    let (mut d, _, sel) = pick_driver(6);
    sel.set(Some("thread 2".into()));
    d.update();
    assert_eq!(highlight(&d), Some(row_box(&d, "thread 2")));
    sel.set(None);
    d.update();
    assert_eq!(highlight(&d), None);
}

#[test]
fn removing_the_selected_row_hides_the_highlight() {
    let (mut d, rows, _) = pick_driver(6);
    click(&mut d, "thread 2");
    rows.remove(2);
    d.update();
    assert_eq!(highlight(&d), None);
}

#[test]
fn the_pointer_tints_the_row_under_it() {
    let (mut d, _, _) = pick_driver(3);
    point_at(&mut d, "thread 1");
    run_for(&mut d, Instant::now(), 300);
    let t = Theme::default();
    let [r, g, b, _] = t.text;
    assert_eq!(background(&d, parent_of(&d, "thread 1")), Some(over([r, g, b, 0.0], t.hover)));
    assert_eq!(background(&d, parent_of(&d, "thread 0")).map(|c| c[3]), Some(0.0));
}

#[test]
fn up_and_down_move_the_selection_once_the_list_has_the_focus() {
    let (mut d, _, sel) = pick_driver(4);
    click(&mut d, "thread 1");
    press_key(&mut d, KeyEvent::key(Key::Down));
    assert_eq!(sel.get_untracked().as_deref(), Some("thread 2"));
    press_key(&mut d, KeyEvent::key(Key::Up));
    press_key(&mut d, KeyEvent::key(Key::Up));
    press_key(&mut d, KeyEvent::key(Key::Up));
    assert_eq!(sel.get_untracked().as_deref(), Some("thread 0"), "stops at the first");
    press_key(&mut d, KeyEvent::key(Key::End));
    assert_eq!(sel.get_untracked().as_deref(), Some("thread 3"));
}

#[test]
fn a_pick_list_keeps_the_design_rules() {
    let (mut d, _, _) = pick_driver(4);
    click(&mut d, "thread 1");
    run_for(&mut d, Instant::now(), 400);
    assert_eq!(d.design_lint(), Vec::<String>::new());
}

#[test]
fn the_highlight_stays_on_its_row_when_rows_above_it_come_near_with_other_heights() {
    // Rows far above are stacked at an estimate; laid out as they come near, the rows below them
    // move in the list while the view holds still.
    let (mut rows, mut sel) = (None, None);
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let r = crate::Rows::new((0..300).map(|i| if i < 150 { format!("thread {i}\ntwo lines") } else { format!("thread {i}") }));
        let s = cx.signal(None::<String>);
        rows = Some(r);
        sel = Some(s);
        crate::scroll(pick_list(r, s, |t: &String| t.clone(), |t: Signal<String>| text(move || t.get())))
    });
    d.update();
    let _ = rows;
    d.pointer_move(200.0, 150.0);
    d.scroll(9300.0);
    d.update();
    let label = (150..300).map(|i| format!("thread {i}")).find(|t| d.ui.borrow().find_text(t).is_some_and(|n| { let b = d.ui.borrow().bounds(n); b.y > 100.0 && b.y < 200.0 })).expect("a row in view");
    click(&mut d, &label);
    run_for(&mut d, Instant::now(), 400);
    let before = row_box(&d, &label);
    for _ in 0..3 {
        d.scroll(-30.0);
        d.update();
    }
    let after = row_box(&d, &label);
    assert!(after.1 < 300.0, "still in view: {after:?}");
    let soft = Theme::default().accent_soft;
    let quad = instances(&d, crate::Rect::new(0, 0, 400, 300)).into_iter().find(|i| i.color == soft).map(|i| (i.rect[1], i.rect[3]));
    assert_ne!(before, after, "it scrolled");
    assert_eq!(quad, Some(after), "the highlight is still on its row");
}

#[test]
fn a_long_line_with_spaces_scrolls_sideways_too() {
    let long = "word ".repeat(100).trim_end().to_owned();
    let l = long.clone();
    let d = code_driver(move || code_block(l));
    let t = d.ui.borrow().bounds(node(&d, &long));
    assert!(t.w > 400.0 && t.h < 30.0, "one line, not wrapped at its spaces: {t:?}");
    let source = format!("```\n{long}\n```");
    let (d, _, _) = md_driver(&source);
    let t = d.ui.borrow().bounds(node(&d, &long));
    assert!(t.h < 30.0, "in Markdown too: {t:?}");
}

// Step 5 final review: findings, each first as a failing test.

#[test]
fn a_replacement_off_a_character_boundary_doesnt_panic() {
    let mut sig = None;
    let mut d = Driver::new(1.0, (500, 300), Theme::default(), |cx| {
        let v = cx.signal("aé".to_owned());
        sig = Some(v);
        column((crate::text_input().value(v).autofocus(true),)).padding(20.0)
    });
    d.update();
    let text = d.ui.borrow().focused().unwrap();
    d.ui.borrow_mut().edit_replace(text, 2..3, "x");
    d.update();
    assert_eq!(sig.unwrap().get_untracked(), "ax", "both ends moved down to a character's start");
}

#[test]
fn a_source_is_given_its_caret_on_a_character_boundary() {
    let seen = Rc::new(Cell::new(true));
    let s = seen.clone();
    let mut sig = None;
    let mut d = Driver::new(1.0, (500, 300), Theme::default(), |cx| {
        let v = cx.signal(String::new());
        sig = Some(v);
        let source = move |t: &str, c: usize| {
            s.set(s.get() && t.is_char_boundary(c));
            None
        };
        column((crate::text_input().value(v).suggest(source).autofocus(true),)).padding(20.0)
    });
    d.update();
    type_text(&mut d, "abc");
    sig.unwrap().set("éé".into());
    d.update();
    assert!(seen.get(), "the caret, kept from \"abc\", is past é's first byte");
}

#[test]
fn edge_scrolling_stops_at_the_release_even_if_the_pressed_text_is_gone() {
    let (mut d, rows) = group_rows(500);
    let from = at_byte(&d, &row_text(0), 2);
    d.pointer_move(from.0, from.1);
    d.press();
    d.pointer_move(from.0, 340.0);
    d.update();
    rows.remove(0);
    d.update();
    d.release();
    d.update();
    assert!(!d.animating(), "nothing scrolls on");
}

#[test]
fn a_group_selection_keeps_going_when_its_end_text_is_built_anew() {
    let mut sig = None;
    let mut d = button_driver(|cx| {
        let s = cx.signal("intro text\n\nsecond part".to_owned());
        sig = Some(s);
        crate::AnyView::new(markdown(s).width(400.0).selection_group())
    });
    let (from, to) = (at_byte(&d, "intro text", 6), at_byte(&d, "second part", 3));
    drag(&mut d, from, to);
    sig.unwrap().set("intro text\n\n- second part".into());
    d.update();
    assert_eq!(selection(&d, "intro text"), Some(6..10), "still selected from where it began");
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert!(d.take_copy().is_some_and(|c| c.starts_with("text\n\n")), "and copied across");
}

#[test]
fn a_drag_in_a_long_group_doesnt_walk_the_tree_for_each_motion() {
    let (mut d, _) = group_rows(1000);
    let from = at_byte(&d, &row_text(0), 2);
    d.pointer_move(from.0, from.1);
    d.press();
    let to = at_byte(&d, &row_text(3), 2);
    d.pointer_move(to.0, to.1);
    let walks = d.ui.borrow().group_walks();
    for i in 0..20 {
        d.pointer_move(to.0 + i as f32, to.1);
    }
    assert_eq!(d.ui.borrow().group_walks(), walks, "the members are kept between motions");
    d.release();
}

#[test]
fn the_highlight_hides_for_a_key_no_row_has() {
    let (mut d, _, sel) = pick_driver(4);
    click(&mut d, "thread 1");
    sel.set(Some("gone".into()));
    d.update();
    assert_eq!(highlight(&d), None);
}

#[test]
fn a_row_selected_far_from_the_view_takes_the_highlight_at_once_when_it_comes() {
    let (mut sel, mut d) = (None, None);
    let dr = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let r = crate::Rows::new((0..300).map(|i| format!("thread {i}")));
        let s = cx.signal(None::<String>);
        sel = Some(s);
        crate::scroll(pick_list(r, s, |t: &String| t.clone(), |t: Signal<String>| text(move || t.get())))
    });
    d.replace(dr);
    let mut d = d.unwrap();
    d.update();
    click(&mut d, "thread 0");
    run_for(&mut d, Instant::now(), 800);
    press_key(&mut d, KeyEvent::key(Key::End));
    assert_eq!(sel.unwrap().get_untracked().as_deref(), Some("thread 299"));
    let soft = Theme::default().accent_soft;
    let lit = |d: &Driver| instances(d, crate::Rect::new(0, 0, 400, 300)).into_iter().find(|i| i.color == soft).map(|i| (i.rect[1], i.rect[3]));
    assert_eq!(lit(&d), None, "not left on the row before");
    d.pointer_move(200.0, 150.0);
    d.scroll(20000.0);
    d.update();
    assert_eq!(lit(&d), Some(row_box(&d, "thread 299")), "there when it comes, no slide");
}

#[test]
fn suggestions_that_stay_the_same_build_nothing_as_you_type() {
    let mut d = Driver::new(1.0, (500, 400), Theme::default(), |_| {
        let source = |t: &str, c: usize| t.starts_with('/').then(|| Suggestions { range: 0..c, items: vec![suggestion("/one"), suggestion("/two")] });
        column((crate::text_input().suggest(source).autofocus(true),)).padding(20.0)
    });
    d.update();
    type_text(&mut d, "/");
    let shaped = d.ui.borrow().text.shaped;
    type_text(&mut d, "a");
    assert_eq!(d.ui.borrow().text.shaped - shaped, 1, "the field's text alone");
}

#[test]
fn edge_scrolling_resumes_a_frame_at_a_time() {
    let (mut d, rows) = group_rows(40);
    let area = d.ui.borrow().root().unwrap();
    d.pointer_move(200.0, 150.0);
    d.scroll(5000.0);
    d.update();
    let label = (0..40).rev().map(row_text).find(|t| d.ui.borrow().find_text(t).is_some_and(|n| d.ui.borrow().bounds(n).y < 250.0)).unwrap();
    let from = at_byte(&d, &label, 2);
    d.pointer_move(from.0, from.1);
    d.press();
    d.pointer_move(from.0, 340.0);
    d.update();
    // Its end, estimated from the jump, is made good as the last rows are laid out; then it stalls.
    let start = Instant::now();
    for k in 1..=20 {
        d.animate(start + Duration::from_millis(16 * k));
        d.update();
    }
    assert!(!d.ui.borrow().animating(), "at the end: stalled");
    for i in 0..10 {
        rows.push(format!("new row {i}"));
    }
    d.update();
    let before = d.ui.borrow().scroll_offset(area);
    d.pointer_move(from.0, 340.0);
    d.animate(start + Duration::from_millis(2400));
    d.update();
    let step = d.ui.borrow().scroll_offset(area) - before;
    assert!(step > 0.0 && step <= 21.0, "one frame's step, not a jump: {step}");
    d.release();
}

#[test]
fn dragging_in_a_one_line_field_doesnt_scroll_the_page() {
    let mut d = Driver::new(1.0, (500, 300), Theme::default(), |cx| {
        let v = cx.signal("some words in a field".to_owned());
        crate::scroll(column((crate::text_input().value(v), column(Vec::<crate::AnyView>::new()).height(2000.0))).padding(20.0))
    });
    d.update();
    let from = at_byte(&d, "some words in a field", 3);
    d.pointer_move(from.0, from.1);
    d.press();
    d.pointer_move(from.0, 320.0);
    d.update();
    assert!(!d.ui.borrow().animating(), "nothing scrolls (the border's ease aside)");
    d.release();
}

#[test]
fn edge_scrolling_stops_when_the_held_text_goes_without_a_release() {
    let (mut d, rows) = group_rows(500);
    let from = at_byte(&d, &row_text(0), 2);
    d.pointer_move(from.0, from.1);
    d.press();
    d.pointer_move(from.0, 340.0);
    d.update();
    rows.remove(0);
    d.update();
    d.animate(Instant::now() + Duration::from_millis(16));
    d.update();
    assert!(!d.ui.borrow().animating(), "no release came, but nothing is held to follow");
}

// Messages from other threads.

#[test]
fn a_message_from_another_thread_reaches_its_handler_at_the_next_update() {
    let got: Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
    let g = got.clone();
    let mut tx = None;
    let mut d = button_driver(|cx| {
        let shown = cx.signal(0u32);
        tx = Some(cx.channel(move |n: u32| {
            g.borrow_mut().push(n);
            shown.set(n);
        }));
        crate::AnyView::new(text(move || format!("got {}", shown.get())))
    });
    let tx = tx.unwrap();
    assert!(!crate::app::woken(), "nothing sent, nothing to wake for");
    let t = std::thread::spawn({
        let tx = tx.clone();
        move || {
            tx.send(1);
            tx.send(2);
        }
    });
    t.join().unwrap();
    assert!(crate::app::woken(), "the loop is woken");
    assert!(got.borrow().is_empty(), "nothing runs off the UI thread");
    d.update();
    assert_eq!(*got.borrow(), [1, 2], "in order, on this thread");
    assert!(d.ui.borrow().find_text("got 2").is_some(), "and what it set shows");
    assert!(!crate::app::woken());
}

#[test]
fn a_channel_whose_scope_is_gone_takes_no_more() {
    let ran = Rc::new(Cell::new(0));
    let r = ran.clone();
    let mut tx = None;
    let mut d = button_driver(|cx| {
        let scope = crate::reactive::Scope::current().child();
        tx = Some(scope.run(|| cx.channel(move |_: ()| r.set(r.get() + 1))));
        scope.dispose();
        crate::AnyView::new(text("x"))
    });
    let tx = tx.unwrap();
    assert!(!tx.send(()), "refused: no one to take it");
    d.update();
    assert_eq!(ran.get(), 0);
    assert!(!crate::app::woken());
}

// The window: closing, hiding, showing, quitting.

#[test]
fn the_app_decides_what_a_close_request_does() {
    let asked = Rc::new(Cell::new(0));
    let a = asked.clone();
    let mut d = button_driver(|cx| {
        cx.on_close(move || {
            a.set(a.get() + 1);
            false
        });
        crate::AnyView::new(text("x"))
    });
    assert!(!d.close_requested(), "it said no: the window stays");
    assert_eq!(asked.get(), 1);
    let mut plain = button_driver(|_| crate::AnyView::new(text("x")));
    assert!(plain.close_requested(), "unasked, closing quits");
}

#[test]
fn hiding_showing_and_quitting_are_asked_of_the_loop_and_shown_says_so() {
    use crate::WindowRequest;
    let mut win = None;
    let mut d = button_driver(|cx| {
        win = Some(cx.window());
        crate::AnyView::new(text("x"))
    });
    let w = win.unwrap();
    let shown = w.shown();
    assert!(shown.get_untracked());
    w.hide();
    assert!(!shown.get_untracked());
    assert_eq!(d.take_window_requests(), [WindowRequest::Hide]);
    w.show(Some("token".into()));
    assert!(shown.get_untracked());
    w.quit();
    assert_eq!(d.take_window_requests(), [WindowRequest::Show(Some("token".into())), WindowRequest::Quit]);
    assert_eq!(d.take_window_requests(), []);
}

// Password fields.

fn password_driver() -> (Driver, Signal<String>) {
    let mut sig = None;
    let mut d = Driver::new(1.0, (500, 300), Theme::default(), |cx| {
        let v = cx.signal(String::new());
        sig = Some(v);
        column((crate::text_input().value(v).password().autofocus(true),)).padding(20.0)
    });
    d.update();
    (d, sig.unwrap())
}

#[test]
fn a_password_field_shows_a_dot_per_character_and_keeps_the_text() {
    let (mut d, value) = password_driver();
    type_text(&mut d, "héll");
    let shaped = d.ui.borrow().text.shaped;
    type_text(&mut d, "o");
    assert_eq!(d.ui.borrow().text.shaped - shaped, 1, "a key shapes the dots once: its value coming back changes nothing");
    assert_eq!(value.get_untracked(), "héllo");
    assert!(d.ui.borrow().find_text("•••••").is_some(), "a dot per character");
    assert!(d.ui.borrow().find_text("héllo").is_none(), "never the text");
    press_key(&mut d, KeyEvent::key(Key::Backspace));
    assert_eq!(value.get_untracked(), "héll");
    press_key(&mut d, KeyEvent::key(Key::Home));
    press_key(&mut d, KeyEvent::key(Key::Right));
    type_text(&mut d, "x");
    assert_eq!(value.get_untracked(), "hxéll", "edits land where the dots say");
    press_key(&mut d, KeyEvent::key(Key::End).shift());
    type_text(&mut d, "y");
    assert_eq!(value.get_untracked(), "hxy", "a selection of dots replaces those characters");
}

#[test]
fn a_password_is_neither_copied_nor_cut() {
    let (mut d, value) = password_driver();
    type_text(&mut d, "secret");
    press_key(&mut d, KeyEvent::typed("a").ctrl());
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    press_key(&mut d, KeyEvent::typed("x").ctrl());
    assert_eq!(d.take_copy(), None);
    assert_eq!(value.get_untracked(), "secret");
}

#[test]
fn a_password_set_from_outside_shows_as_dots() {
    let (mut d, value) = password_driver();
    value.set("ab".into());
    d.update();
    assert!(d.ui.borrow().find_text("••").is_some());
    press_key(&mut d, KeyEvent::key(Key::Home));
    type_text(&mut d, "x");
    assert_eq!(value.get_untracked(), "xab");
    d.paste("cd");
    d.update();
    assert_eq!(value.get_untracked(), "xcdab");
}

// Strokes: lines through points.

use crate::{Stroke, strokes};

fn strokes_driver(scale: f32, lines: Signal<Vec<Stroke>>) -> Driver {
    let mut d = Driver::new(scale, ((400.0 * scale) as u32, (200.0 * scale) as u32), Theme::default(), move |_| column((strokes(move || lines.get()).size(100.0, 50.0),)).padding(20.0).align_start());
    d.update();
    d
}

fn segments(d: &Driver) -> Vec<crate::render::Instance> {
    instances(d, crate::Rect::new(0, 0, 1000, 1000)).into_iter().filter(|i| i.params[2] == 3.0).collect()
}

#[test]
fn a_stroke_draws_a_segment_per_pair_of_points() {
    let lines = crate::reactive::signal(vec![Stroke { points: vec![(0.0, 10.0), (50.0, 10.0), (100.0, 40.0)], width: 2.0, color: RED }]);
    let d = strokes_driver(1.0, lines);
    let s = segments(&d);
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].uv, [20.0, 30.0, 70.0, 30.0], "endpoints, physical, in the window");
    assert_eq!(s[1].uv, [70.0, 30.0, 120.0, 60.0]);
    assert_eq!(s[0].params[0], 1.0, "half its width");
    assert!(s.iter().all(|i| i.color == RED));
    let [x0, y0, x1, y1] = s[1].rect;
    assert!(x0 <= 69.0 && y0 <= 29.0 && x1 >= 121.0 && y1 >= 61.0, "its quad covers its ends and caps: {:?}", s[1].rect);
}

#[test]
fn strokes_follow_the_scale() {
    let lines = crate::reactive::signal(vec![Stroke { points: vec![(0.0, 0.0), (40.0, 20.0)], width: 2.0, color: RED }]);
    let d = strokes_driver(1.25, lines);
    let s = segments(&d);
    assert_eq!(s[0].uv, [25.0, 25.0, 75.0, 50.0]);
    assert_eq!(s[0].params[0], 1.25);
}

#[test]
fn new_points_repaint_the_box_and_nothing_else() {
    let lines = crate::reactive::signal(vec![Stroke { points: vec![(0.0, 0.0), (40.0, 20.0)], width: 2.0, color: RED }]);
    let mut d = strokes_driver(1.0, lines);
    damage(&mut d);
    lines.set(vec![Stroke { points: vec![(0.0, 40.0), (100.0, 0.0)], width: 2.0, color: RED }]);
    let region = damage(&mut d);
    // The box, 100 × 50 at (20, 20), and a few pixels for the line's caps and edges.
    let b = crate::Rect { x0: 16, y0: 16, x1: 124, y1: 74 };
    assert!(!region.is_empty());
    assert!(region.rects().iter().all(|r| r.x0 >= b.x0 && r.y0 >= b.y0 && r.x1 <= b.x1 && r.y1 <= b.y1), "{:?}", region.rects());
    assert_eq!(segments(&d).len(), 1);
    lines.set(Vec::new());
    d.update();
    assert!(segments(&d).is_empty());
}

// Switch: a view rebuilt when its key changes.

#[test]
fn a_switch_rebuilds_its_view_when_its_key_changes_and_only_then() {
    let builds = Rc::new(Cell::new(0));
    let b = builds.clone();
    let looks = Rc::new(Cell::new(0));
    let l = looks.clone();
    let (mut page, mut other) = (None, None);
    let mut d = button_driver(|cx| {
        let p = cx.signal(10u32);
        let o = cx.signal(0u32);
        page = Some(p);
        other = Some(o);
        let looked = l.clone();
        crate::AnyView::new(crate::switch(move || {
            looked.set(looked.get() + 1);
            p.get() / 10
        }, move |k: u32| {
            b.set(b.get() + 1);
            // Read while building: not a reason to build again.
            let _ = o.get();
            text(format!("page {k}"))
        }))
    });
    let (page, other) = (page.unwrap(), other.unwrap());
    assert!(d.ui.borrow().find_text("page 1").is_some());
    let count = d.ui.borrow().node_count();
    let looked = looks.get();
    other.set(5);
    d.update();
    assert_eq!(looks.get(), looked, "what building read isn't watched");
    page.set(11);
    d.update();
    assert_eq!(builds.get(), 1, "the same key, nothing built");
    page.set(20);
    d.update();
    assert_eq!(builds.get(), 2);
    assert!(d.ui.borrow().find_text("page 2").is_some() && d.ui.borrow().find_text("page 1").is_none());
    assert_eq!(d.ui.borrow().node_count(), count, "the old view's nodes are gone");
}

#[test]
fn a_switch_showing_nothing_takes_no_gap_in_its_column() {
    let mut shown = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let s = cx.signal(false);
        shown = Some(s);
        column((text("above"), crate::switch(move || s.get(), |on| if on { crate::AnyView::new(text("middle")) } else { crate::AnyView::new(crate::empty()) }), crate::empty(), text("below"))).gap(10.0).align_start()
    });
    d.update();
    let shown = shown.unwrap();
    let gap = |d: &Driver| {
        let ui = d.ui.borrow();
        let (above, below) = (ui.bounds(ui.find_text("above").unwrap()), ui.bounds(ui.find_text("below").unwrap()));
        below.y - (above.y + above.h)
    };
    assert_eq!(gap(&d), 10.0, "one gap, as if neither nothing were there");
    shown.set(true);
    d.update();
    let middle = d.ui.borrow().bounds(node(&d, "middle"));
    assert_eq!(gap(&d), 20.0 + middle.h, "something shown: its gaps back");
    shown.set(false);
    d.update();
    assert_eq!(gap(&d), 10.0);
}

// Elided text: one line, cut short with an ellipsis.

const LONG_LINE: &str = "a long line of words that will never fit in the box";

fn elide_driver(width: Signal<f32>) -> Driver {
    let mut d = Driver::new(1.0, (600, 200), Theme::default(), move |_| column((crate::row((text(LONG_LINE).elide().grow(1.0), crate::button("Go"))).gap(8.0).align_center().width(width),)).padding(20.0).align_start());
    d.update();
    d
}

#[test]
fn an_eliding_button_gives_way_in_a_narrow_row_and_the_others_keep_their_size() {
    const LONG: &str = "Default (recommended) and then some more words";
    let mut d = Driver::new(1.0, (600, 200), Theme::default(), |_| {
        column((crate::row((crate::button(LONG).small().ghost().elide(), crate::button("Send").small().primary())).gap(4.0).width(220.0),)).padding(20.0).align_start()
    });
    d.update();
    let ui = d.ui.borrow();
    let send = ui.bounds(parent_of(&d, "Send"));
    let long = ui.bounds(parent_of(&d, LONG));
    let row = ui.bounds(ui.parent(parent_of(&d, "Send")).unwrap());
    assert!(send.x + send.w <= row.x + row.w + 0.5, "Send stays in its row: {send:?} {row:?}");
    assert!(long.x + long.w <= send.x, "the long one gives way: {long:?} {send:?}");
    let label = ui.bounds(node(&d, LONG));
    assert!(label.x + label.w <= long.x + long.w + 0.5, "its label is cut to it: {label:?} {long:?}");
    assert_eq!(ui.text_glyphs(node(&d, LONG)).len() < LONG.len(), true, "cut short");
}

#[test]
fn an_elided_text_stays_on_one_line_inside_its_box() {
    let width = crate::reactive::signal(200.0f32);
    let mut d = elide_driver(width);
    let id = node(&d, LONG_LINE);
    let b = d.ui.borrow().bounds(id);
    let line = Theme::default().type_scale.body.line;
    assert_eq!(b.h, line, "one line");
    let button = d.ui.borrow().bounds(parent_of(&d, "Go"));
    assert!(b.x + b.w <= button.x, "it gives way to the button: {b:?} {button:?}");
    let glyphs = d.ui.borrow().text_glyphs(id);
    let right = glyphs.iter().map(|g| g.rect[2]).fold(0.0f32, f32::max);
    assert!(right <= b.w + 0.5, "its glyphs stay in its box: {right} > {}", b.w);
    let cut = glyphs.len();
    let plain = button_driver(|_| crate::AnyView::new(text(LONG_LINE)));
    let whole = plain.ui.borrow().text_glyphs(node(&plain, LONG_LINE)).len();
    assert!(cut < whole, "cut short: {cut} of {whole}");
    width.set(560.0);
    d.update();
    assert_eq!(d.ui.borrow().text_glyphs(id).len(), whole, "room enough: all of it, no ellipsis");
    width.set(200.0);
    d.update();
    assert_eq!(d.ui.borrow().text_glyphs(id).len(), cut, "and cut again the same");
}

#[test]
fn an_elided_text_that_changes_is_cut_again() {
    let mut sig = None;
    let mut d = button_driver(|cx| {
        let s = cx.signal(LONG_LINE.to_owned());
        sig = Some(s);
        crate::AnyView::new(text(move || s.get()).elide().width(150.0))
    });
    let other = "another line, just as long, that will not fit either";
    sig.unwrap().set(other.into());
    d.update();
    let id = node(&d, other);
    let right = d.ui.borrow().text_glyphs(id).iter().map(|g| g.rect[2]).fold(0.0f32, f32::max);
    assert!(right <= 150.5, "cut to its box again: {right}");
}

// Review of the lifecycle branch: findings, first as failing tests.

#[test]
fn a_hidden_window_runs_no_spinner() {
    let mut win = None;
    let mut d = button_driver(|cx| {
        win = Some(cx.window());
        crate::AnyView::new(spinner())
    });
    assert!(d.next_deadline().is_some(), "shown, it spins");
    win.unwrap().hide();
    d.update();
    assert!(d.next_deadline().is_none(), "hidden, nothing wakes");
}

#[test]
fn a_channel_whose_scope_is_gone_drops_its_handler_at_once() {
    let held = Rc::new(());
    let h = held.clone();
    let mut d = button_driver(|cx| {
        let scope = crate::reactive::Scope::current().child();
        let _tx = scope.run(|| cx.channel(move |_: ()| {
            let _ = &h;
        }));
        scope.dispose();
        crate::AnyView::new(text("x"))
    });
    d.update();
    assert_eq!(Rc::strong_count(&held), 1, "what the handler held is let go");
}

#[test]
fn an_elided_text_with_spans_cut_at_a_space_keeps_its_spans_within_the_text() {
    let mut d = button_driver(|_| crate::AnyView::new(rich(vec![span("bold words "), span("and the rest of a long line").weight(600)]).elide().width(90.0)));
    d.update();
    let id = d.ui.borrow().find_text("bold words and the rest of a long line").unwrap();
    assert!(d.ui.borrow().text_glyphs(id).iter().map(|g| g.rect[2]).fold(0.0f32, f32::max) <= 90.5);
}

#[test]
fn a_click_that_comes_with_the_pointer_entering_still_clicks() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut d = button_driver(move |_| crate::AnyView::new(icon_button(Icon::Settings).on_click(move || c.set(c.get() + 1)).tooltip("Settings")));
    d.pointer_leave();
    d.update();
    // Enter, press and release in one batch, nothing between.
    let at = {
        let ui = d.ui.borrow();
        let root = ui.root().unwrap();
        let button = ui.children(ui.children(root)[0])[0];
        let r = ui.bounds(button);
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    };
    d.pointer_move(at.0, at.1);
    d.press();
    d.release();
    d.update();
    assert_eq!(clicks.get(), 1);
}

#[test]
fn markdown_streaming_shows_an_end_mark_after_its_last_text() {
    let on = crate::reactive::signal(true);
    let mut src = None;
    let mut d = button_driver(|cx| {
        let s = cx.signal("para one\n\n- item".to_owned());
        src = Some(s);
        crate::AnyView::new(markdown(s).end_mark(on).width(400.0))
    });
    assert!(d.ui.borrow().find_text("item\u{258D}").is_some(), "after the last item's text");
    assert!(d.ui.borrow().find_text("para one").is_some(), "not after the others");
    src.unwrap().set("para one\n\n```\ncode\n```".into());
    d.update();
    assert!(d.ui.borrow().find_text("para one").is_some(), "ending in code: none");
    src.unwrap().set("para one".into());
    on.set(false);
    d.update();
    assert!(d.ui.borrow().find_text("para one").is_some(), "streaming over: gone");
}

#[test]
fn markdown_takes_a_colour_for_all_its_text() {
    let red = [1.0, 0.0, 0.0, 1.0];
    let d = button_driver(|_| crate::AnyView::new(markdown("plain and **bold**").color(red).italic().width(400.0)));
    let id = node(&d, "plain and bold");
    let glyphs = d.ui.borrow().text_glyphs(id);
    assert!(!glyphs.is_empty() && glyphs.iter().all(|g| g.color == red), "every glyph red");
}

#[test]
fn a_path_elided_in_the_middle_keeps_its_file_name() {
    let path = "/home/someone/projects/a-long-project-name/src/components/widgets.rs";
    let d = button_driver(|_| crate::AnyView::new(text(path).elide_middle().width(200.0)));
    let ui = d.ui.borrow();
    let shown = ui.shown_text(ui.find_text(path).unwrap()).unwrap();
    assert!(shown.ends_with("/widgets.rs") && shown.starts_with("/home") && shown.contains('\u{2026}'), "{shown}");
}

#[test]
fn a_multiline_elided_text_stays_on_one_line_across_widths() {
    let raw = "first line\r\nsecond line\nthird line with more words";
    let width = crate::reactive::signal(140.0f32);
    let mut d = Driver::new(1.0, (600, 200), Theme::default(), move |_| {
        column((
            rich(vec![span("first line\r\n").weight(600), span("second line\nthird line with more words")]).elide_middle().width(width),
            text("below"),
        ))
        .padding(20.0)
        .align_start()
    });
    d.update();
    let line = Theme::default().type_scale.body.line;
    let id = d.ui.borrow().find_text(raw).unwrap();
    let below = d.ui.borrow().find_text("below").unwrap();
    for w in [140.0, 520.0, 140.0] {
        width.set(w);
        d.update();
        let ui = d.ui.borrow();
        let b = ui.bounds(id);
        let under = ui.bounds(below);
        assert_eq!(b.h, line, "one line at width {w}: {b:?}");
        assert!(under.y >= b.y + b.h - 0.5, "nothing below overlapped at width {w}: {b:?} {under:?}");
        let shown = ui.shown_text(id).unwrap();
        assert!(!shown.contains('\n') && !shown.contains('\r'), "no breaks in {shown:?}");
        let glyphs = ui.text_glyphs(id);
        let right = glyphs.iter().map(|g| g.rect[2]).fold(0.0f32, f32::max);
        let bottom = glyphs.iter().map(|g| g.rect[3]).fold(0.0f32, f32::max);
        assert!(right <= b.w + 0.5 && bottom <= b.h + 0.5, "glyphs stay in box at width {w}: ({right}, {bottom}) vs {b:?}");
    }
}

#[test]
fn a_wrapping_row_flows_onto_more_lines() {
    let d = button_driver(|_| crate::AnyView::new(crate::row((text("first chip"), text("second chip"), text("third chip"))).gap(8.0).wrap().width(180.0)));
    let ui = d.ui.borrow();
    let (a, c) = (ui.bounds(ui.find_text("first chip").unwrap()), ui.bounds(ui.find_text("third chip").unwrap()));
    assert!(c.y > a.y + a.h - 0.5, "the third on a line below: {a:?} {c:?}");
    assert!((c.x - a.x).abs() < 0.5, "from the start: {a:?} {c:?}");
}

// Editing: undo, keys, control, Tab, suggestions that act, menu extras.

use crate::Mods;
use std::cell::RefCell;

fn field_driver(make: impl FnOnce(Signal<String>, crate::FieldControl) -> crate::AnyView + 'static) -> (Driver, Signal<String>, crate::FieldControl) {
    let mut out = None;
    let mut d = Driver::new(1.0, (500, 400), Theme::default(), |cx| {
        let v = cx.signal(String::new());
        let c = crate::FieldControl::new();
        out = Some((v, c.clone()));
        column((make(v, c), crate::button("Other"))).padding(20.0).gap(20.0).align_start()
    });
    d.update();
    let (v, c) = out.unwrap();
    (d, v, c)
}

#[test]
fn ctrl_z_takes_back_a_word_at_a_time_and_ctrl_shift_z_does_it_again() {
    let (mut d, value, c) = field_driver(|v, c| crate::AnyView::new(crate::text_area().value(v).control(c)));
    c.focus();
    type_text(&mut d, "hello world");
    press_key(&mut d, KeyEvent::typed("z").ctrl());
    assert_eq!(value.get_untracked(), "hello ");
    press_key(&mut d, KeyEvent::typed("z").ctrl());
    assert_eq!(value.get_untracked(), "");
    press_key(&mut d, KeyEvent { key: Key::Char('Z'), mods: Mods::CTRL_SHIFT, text: None, repeat: false });
    assert_eq!(value.get_untracked(), "hello ");
    press_key(&mut d, KeyEvent::typed("y").ctrl());
    assert_eq!(value.get_untracked(), "hello world");
}

#[test]
fn shift_insert_pastes_and_ctrl_insert_copies() {
    let (mut d, value, c) = field_driver(|v, c| crate::AnyView::new(crate::text_input().value(v).control(c)));
    c.focus();
    type_text(&mut d, "abc");
    c.select_all();
    press_key(&mut d, KeyEvent::key(Key::Insert).ctrl());
    assert_eq!(d.take_copy().as_deref(), Some("abc"));
    press_key(&mut d, KeyEvent::key(Key::Insert).shift());
    assert!(d.wants_paste(), "a paste asked for");
    d.paste("xyz");
    d.update();
    assert_eq!(value.get_untracked(), "xyz");
}

#[test]
fn a_field_control_focuses_puts_the_caret_and_inserts() {
    let blurred = Rc::new(Cell::new(0u32));
    let b = blurred.clone();
    let (mut d, value, c) = field_driver(move |v, c| crate::AnyView::new(crate::text_area().value(v).control(c).on_blur(move || b.set(b.get() + 1))));
    value.set("draft".into());
    d.update();
    assert!(!c.focused().get_untracked());
    c.focus();
    d.update();
    assert!(c.focused().get_untracked(), "it has the keyboard");
    assert!(d.ui.borrow().text_focus().unwrap().get_untracked(), "a field has the keyboard");
    c.caret_to_end();
    c.insert("\n> quoted");
    d.update();
    assert_eq!(value.get_untracked(), "draft\n> quoted");
    press_key(&mut d, KeyEvent::typed("z").ctrl());
    assert_eq!(value.get_untracked(), "draft", "an insert is a step");
    click(&mut d, "Other");
    assert_eq!(blurred.get(), 1, "leaving it runs on_blur once");
    assert!(!d.ui.borrow().text_focus().unwrap().get_untracked());
}

#[test]
fn tab_moves_the_focus_with_a_ring_and_enter_clicks() {
    let clicks = Rc::new(Cell::new(0u32));
    let k = clicks.clone();
    let mut d = Driver::new(1.0, (500, 300), Theme::default(), move |_| {
        column((crate::text_input().autofocus(true), button("First").on_click(move || k.set(k.get() + 1)), button("Second").on_click(|| {}))).padding(20.0).gap(8.0).align_start()
    });
    d.update();
    press_key(&mut d, KeyEvent::key(Key::Tab));
    let first = d.ui.borrow().ring();
    assert!(first.is_some(), "Tab from the field to the first button, ringed");
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert_eq!(clicks.get(), 1, "Enter clicks it");
    press_key(&mut d, KeyEvent::typed(" "));
    assert_eq!(clicks.get(), 2, "and Space");
    press_key(&mut d, KeyEvent::key(Key::Tab));
    assert!(d.ui.borrow().ring().is_some_and(|r| Some(r) != first), "on to the second");
    press_key(&mut d, KeyEvent::key(Key::Tab).shift());
    assert_eq!(d.ui.borrow().ring(), first, "Shift+Tab goes back");
    d.pointer_move(400.0, 280.0);
    d.press();
    d.release();
    d.update();
    assert_eq!(d.ui.borrow().ring(), None, "a press puts the ring out");
}

fn acting(text: &str, caret: usize) -> Option<Suggestions> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    if !text.starts_with('/') || caret < 1 || caret > end {
        return None;
    }
    let mut items: Vec<_> = (0..20).map(|i| suggestion(format!("/cmd{i:02}")).hint("<arg>").insert(format!("/cmd{i:02} "))).collect();
    items.insert(0, suggestion("/clear").acts().insert("/clear"));
    Some(Suggestions { range: 0..end, items: items.into_iter().filter(|s| s.label.starts_with(&text[..end])).collect() })
}

#[test]
fn a_long_list_of_suggestions_all_show_and_one_that_acts_passes_enter_on() {
    let sent = Rc::new(RefCell::new(Vec::<String>::new()));
    let s = sent.clone();
    let mut sig = None;
    let mut d = Driver::new(1.0, (500, 600), Theme::default(), |cx| {
        let v = cx.signal(String::new());
        sig = Some(v);
        let area = crate::text_area().value(v).suggest(acting).autofocus(true).on_key(move |ev| {
            if ev.key == Key::Enter && ev.mods == Mods::NONE {
                s.borrow_mut().push(v.get_untracked());
                return true;
            }
            false
        });
        column((text("top"), area)).padding(20.0).gap(400.0).align_start()
    });
    d.update();
    let value = sig.unwrap();
    type_text(&mut d, "/");
    assert!(shown(&d, "/cmd19"), "past eight, all of them, in a list that scrolls");
    assert!(d.ui.borrow().find_text("<arg>").is_some(), "with their hints");
    for _ in 0..19 {
        press_key(&mut d, KeyEvent::key(Key::Down));
    }
    press_key(&mut d, KeyEvent::key(Key::Tab));
    assert_eq!(value.get_untracked(), "/cmd18 ", "the highlight went down the list");
    assert!(sent.borrow().is_empty(), "taking an ordinary one sends nothing");
    value.set(String::new());
    d.update();
    type_text(&mut d, "/cl");
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert_eq!(*sent.borrow(), ["/clear"], "one that acts is put in, then Enter goes on");
}

#[test]
fn a_menu_item_shows_a_coloured_detail_and_bold_label() {
    let amber = [1.0, 0.6, 0.0, 1.0];
    let mut d = button_driver(|cx| {
        let open = cx.signal(true);
        crate::AnyView::new(button("Profiles").menu(open, move || vec![item("Work").bold().checked(true), item("Home").detail_colored("3 waiting", amber).tooltip("Your home profile")]))
    });
    d.update();
    assert!(d.ui.borrow().find_text("3 waiting").is_some());
    let id = node(&d, "3 waiting");
    assert!(d.ui.borrow().text_glyphs(id).iter().all(|g| g.color == amber));
}

// The pointer: other buttons, context menus, drags, the wheel.

use crate::{Drag, DragPhase, MouseButton, Wheel};

#[test]
fn a_right_click_opens_a_menu_at_the_pointer_and_leaves_the_selection() {
    let log: Rc<std::cell::RefCell<Vec<String>>> = Default::default();
    let l = log.clone();
    let mut d = Driver::new(1.0, (500, 400), Theme::default(), move |_| {
        let l = l.clone();
        column((crate::selectable("some words to select").context_menu(move || {
            let l = l.clone();
            vec![item("Copy").on_select(move || l.borrow_mut().push("Copy".into()))]
        }),))
        .padding(20.0)
        .align_start()
    });
    d.update();
    let t = node(&d, "some words to select");
    let b = d.ui.borrow().bounds(t);
    // Select it all with a triple press, then right-click inside it.
    d.pointer_move(b.x + 10.0, b.y + 5.0);
    for _ in 0..3 {
        d.press();
        d.release();
    }
    d.update();
    let before = d.ui.borrow().selection(t);
    assert!(before.as_ref().is_some_and(|r| !r.is_empty()), "selected: {before:?}");
    d.pointer_move(b.x + 40.0, b.y + 8.0);
    d.press_button(MouseButton::Secondary);
    d.release_button(MouseButton::Secondary);
    d.update();
    let popups = d.ui.borrow().popups();
    assert_eq!(popups.len(), 1, "a menu opened");
    let anchor = d.ui.borrow().popup_info(popups[0]).unwrap().anchor;
    assert_eq!((anchor[0], anchor[1]), ((b.x + 40.0).round() as i32, (b.y + 8.0).round() as i32), "at the pointer");
    assert_eq!(d.ui.borrow().selection(t), before, "the selection stays");
}

#[test]
fn a_drag_is_told_its_start_moves_and_end_even_outside_its_view() {
    let seen: Rc<std::cell::RefCell<Vec<Drag>>> = Default::default();
    let s = seen.clone();
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), move |_| {
        let s = s.clone();
        column((column(()).size(8.0, 200.0).cursor(crate::CursorShape::ColResize).on_drag(move |g| s.borrow_mut().push(g)),)).padding(20.0).align_start()
    });
    d.update();
    d.pointer_move(24.0, 50.0);
    d.press();
    d.pointer_move(60.0, 50.0);
    d.pointer_move(300.0, 280.0);
    d.release();
    let seen = seen.borrow();
    let phases: Vec<DragPhase> = seen.iter().map(|g| g.phase).collect();
    assert_eq!(phases, [DragPhase::Start, DragPhase::Move, DragPhase::Move, DragPhase::End]);
    assert_eq!(seen[0].start, (4.0, 30.0), "from its corner");
    assert_eq!(seen[1].delta, (36.0, 0.0));
    assert_eq!(seen[2].total(), (276.0, 230.0), "past its box and on");
}

#[test]
fn ctrl_wheel_goes_to_a_view_that_takes_it_and_alt_scrolls_sideways() {
    let zoom: Rc<Cell<f32>> = Rc::default();
    let z = zoom.clone();
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), move |_| {
        let z = z.clone();
        let long: String = (0..100).map(|i| format!("line {i} {}\n", "wide ".repeat(30))).collect();
        crate::scroll(text(long)).both().grow(1.0).on_wheel(move |w: Wheel| {
            if w.mods.ctrl {
                z.set(z.get() - w.notches.1);
                return true;
            }
            false
        })
    });
    d.update();
    d.pointer_move(100.0, 100.0);
    d.modifiers(crate::Mods::CTRL);
    d.wheel(0.0, -1.0, Instant::now());
    assert_eq!(zoom.get(), 1.0, "Ctrl and the wheel: the view took it");
    d.modifiers(crate::Mods { alt: true, ..crate::Mods::NONE });
    assert!(d.wheel(0.0, 1.0, Instant::now()), "Alt and the wheel scroll sideways");
    d.modifiers(crate::Mods::SHIFT);
    assert!(d.wheel(0.0, 1.0, Instant::now()), "Shift and the wheel scroll a page");
}

// Wayland: drops, the primary selection, the window's title, screenshots' PNG.

#[test]
fn a_drop_goes_to_the_view_under_it_that_takes_drops_and_lights_its_watchers() {
    use crate::ui::{DropKind, Dropped};
    let got: Rc<std::cell::RefCell<Vec<Dropped>>> = Default::default();
    let g = got.clone();
    let mut hover = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let h = cx.signal(false);
        hover = Some(h);
        let g = g.clone();
        column((text("above").height(100.0), column((text("drop here"),)).height(150.0).on_drop(move |d| g.borrow_mut().push(d)).drop_hover(h))).align_start()
    });
    d.update();
    let hover = hover.unwrap();
    assert!(!d.drag_enter(50.0, 50.0, Some(DropKind::Uris)), "nothing takes drops above");
    assert!(!hover.get_untracked());
    assert!(d.drag_motion(50.0, 150.0), "the view below takes it");
    assert!(hover.get_untracked(), "its watcher lit");
    assert!(d.drag_drop());
    assert!(!hover.get_untracked(), "out once dropped");
    d.dropped(Dropped::read(DropKind::Uris, b"# a comment\r\nfile:///home/me/My%20File.txt\r\nhttps://example.com/x\r\n"));
    let got = got.borrow();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].paths, [std::path::PathBuf::from("/home/me/My File.txt")]);
    assert_eq!(got[0].urls, ["https://example.com/x"]);
}

#[test]
fn selecting_text_puts_it_in_the_primary_selection_and_a_middle_press_on_a_field_pastes_it() {
    let mut d = Driver::new(1.0, (500, 300), Theme::default(), |_| column((crate::selectable("pick me"), text_input())).padding(20.0).gap(20.0).align_start());
    d.update();
    let t = node(&d, "pick me");
    let b = d.ui.borrow().bounds(t);
    d.pointer_move(b.x + 5.0, b.y + 5.0);
    d.press();
    d.release();
    d.press();
    d.release();
    d.update();
    assert_eq!(d.take_primary().as_deref(), Some("pick"), "a double press selects a word, and it goes to the primary selection");
    // The field below.
    d.pointer_move(b.x + 20.0, b.y + 60.0);
    assert!(d.middle_press(), "a middle press on a field");
    assert!(d.wants_primary_paste(), "asks for the primary selection");
}

#[test]
fn a_title_and_full_screen_asked_for_reach_the_run_loop() {
    let mut win = None;
    let d = Driver::new(1.0, (300, 200), Theme::default(), |cx| {
        win = Some(cx.window());
        column(())
    });
    let w = win.unwrap();
    w.set_title("Chat — Kapelle");
    w.set_fullscreen(true);
    let asked = d.ui.borrow_mut().take_window_requests();
    assert!(asked.contains(&crate::WindowRequest::Title("Chat — Kapelle".into())), "{asked:?}");
    assert!(asked.contains(&crate::WindowRequest::Fullscreen(true)), "{asked:?}");
}

#[test]
fn a_screenshots_png_is_well_formed() {
    let rgba: Vec<u8> = (0..3 * 2).flat_map(|i| [i as u8 * 40, 10, 200, 255]).collect();
    let png = crate::shot::png(3, 2, &rgba);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png[12..16], b"IHDR");
    // CRC-32 and Adler-32 against known values.
    assert_eq!(crate::shot::crc32(b"IEND"), 0xAE42_6082);
    assert_eq!(crate::shot::adler32(b"Wikipedia"), 0x11E6_0398);
    assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));
}

// Pictures and gradients.

#[test]
fn a_picture_takes_its_natural_size_shrunk_to_its_column_and_paints_one_quad() {
    use crate::{Fit, ImageData};
    let data = ImageData::from_rgba(800, 400, vec![200; 800 * 400 * 4]);
    let shown = crate::reactive::signal(true);
    let mut d = Driver::new(1.25, (400, 400), Theme::default(), move |_| {
        let data = data.clone();
        column((crate::switch(move || shown.get(), move |on| if on { crate::AnyView::new(crate::image(data.clone()).fit(Fit::Contain).max_height(160.0).radius(8.0)) } else { crate::AnyView::new(column(())) }),)).width(300.0)
    });
    d.update();
    let ui = d.ui.borrow();
    let root = ui.root().unwrap();
    let pic = ui.children(ui.children(root)[0])[0];
    let b = ui.bounds(pic);
    // 800×400 device pixels at 1.25: 640×320 logical, shrunk to 300 wide (the column) and so
    // 150 high (under its 160 most).
    assert_eq!((b.w, b.h), (300.0, 150.0));
    drop(ui);
    let mut ui = d.ui.borrow_mut();
    let damage = ui.take_damage();
    let quads: Vec<_> = ui.batches(&damage).into_iter().flat_map(|b| b.instances).filter(|i| i.image_slot().is_some()).collect();
    assert!(!quads.is_empty(), "drawn");
    assert_eq!(quads[0].rect, [0.0, 0.0, 375.0, 188.0], "its box in device pixels, whole");
    assert_eq!(quads[0].params[0], 10.0, "its corners, scaled");
    let work = ui.images.get_mut().take_work();
    assert_eq!(work.uploads.len(), 1, "its texture made once");
    drop(ui);
    shown.set(false);
    d.update();
    let work = d.ui.borrow().images.borrow_mut().take_work();
    assert_eq!(work.released.len(), 1, "gone with its view");
}

#[test]
fn a_viewers_zoom_repaints_its_box_and_lays_nothing_out() {
    use crate::{Fit, ImageData};
    let data = ImageData::from_rgba(1000, 1000, vec![255; 1000 * 1000 * 4]);
    let zoom = crate::reactive::signal(1.0f32);
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), move |_| {
        column((crate::image(data.clone()).fit(move || Fit::Zoom { zoom: zoom.get(), center: (500.0, 500.0) }).size(200.0, 100.0),))
    });
    d.update();
    d.ui.borrow_mut().take_damage();
    d.ui.borrow().take_visits();
    zoom.set(2.0);
    d.update();
    assert_eq!(d.ui.borrow().take_visits().passes, 0, "no layout");
    let damage = d.ui.borrow_mut().take_damage();
    assert!(damage.rects().iter().all(|r| r.x1 <= 200 && r.y1 <= 100), "only its box: {:?}", damage.rects());
}

#[test]
fn a_gradient_fills_its_box_from_top_to_bottom() {
    let (top, bottom) = ([0.0, 0.0, 0.0, 0.0], [0.1, 0.2, 0.3, 1.0]);
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), move |_| column((column(()).size(100.0, 40.0).background_gradient((top, bottom)),)));
    let mut ui = d.ui.borrow_mut();
    let damage = ui.take_damage();
    let g: Vec<_> = ui.batches(&damage).into_iter().flat_map(|b| b.instances).filter(|i| i.is_gradient()).collect();
    assert_eq!(g.len(), 1);
    assert_eq!((g[0].color, g[0].uv), (top, bottom));
    drop(ui);
    d.update();
}

#[test]
fn what_is_selected_says_where_in_its_text() {
    let mut clipboard = None;
    let mut d = Driver::new(1.0, (400, 200), Theme::default(), |cx| {
        clipboard = Some(cx.clipboard());
        column((crate::selectable("first line\nsecond line"),)).padding(20.0).align_start()
    });
    d.update();
    let id = node(&d, "first line\nsecond line");
    d.ui.borrow_mut().set_focus(Some(id));
    d.ui.borrow_mut().set_selection(id, 11..17);
    let c = clipboard.unwrap();
    let s = c.selected().expect("a selection");
    assert_eq!((s.text.as_str(), s.range), ("second", Some(11..17)));
    assert_eq!(s.whole.as_deref(), Some("first line\nsecond line"));
    c.clear_selection();
    assert!(c.selected().is_none(), "cleared");
}

#[test]
fn a_fields_right_press_offers_cut_copy_and_paste() {
    let mut value = None;
    let mut d = Driver::new(1.0, (500, 400), Theme::default(), |cx| {
        let v = cx.signal("some words".to_string());
        value = Some(v);
        column((text_input().value(v),)).padding(20.0).align_start()
    });
    d.update();
    let value = value.unwrap();
    let id = node(&d, "some words");
    d.ui.borrow_mut().set_focus(Some(id));
    d.ui.borrow_mut().set_selection(id, 0..4);
    let b = d.ui.borrow().bounds(id);
    d.pointer_move(b.x + 10.0, b.y + 5.0);
    d.press_button(crate::MouseButton::Secondary);
    d.release_button(crate::MouseButton::Secondary);
    d.update();
    for label in ["Cut", "Copy", "Paste", "Select all"] {
        assert!(d.ui.borrow().find_text(label).is_some(), "{label} offered");
    }
    assert_eq!(d.ui.borrow().selection(id), Some(0..4), "the selection stays");
    let popup = d.ui.borrow().popups()[0];
    d.pointer_surface(Some(popup));
    click(&mut d, "Cut");
    assert_eq!(d.take_copy().as_deref(), Some("some"));
    assert_eq!(value.get_untracked(), " words");
}

#[test]
fn a_log_that_drops_its_first_lines_keeps_the_selection_and_the_lines_in_view() {
    let lines = |from: usize, to: usize| (from..to).map(|i| format!("line {i}\n")).collect::<String>();
    let mut log = None;
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |cx| {
        let s = cx.signal(lines(0, 40));
        log = Some(s);
        crate::scroll(rich(move || vec![span(s.get())]).selectable()).grow(1.0)
    });
    d.update();
    let log = log.unwrap();
    let id = node(&d, &lines(0, 40));
    d.ui.borrow_mut().set_focus(Some(id));
    // "line 12" selected, the view scrolled to show it.
    let start = lines(0, 12).len();
    d.ui.borrow_mut().set_selection(id, start..start + 7);
    d.pointer_move(100.0, 100.0);
    d.scroll(200.0);
    d.update();
    let before = d.ui.borrow().position_of(id, start).unwrap().y;
    // Five lines drop off the top, five come at the end.
    log.set(lines(5, 45));
    d.update();
    let ui = d.ui.borrow();
    let id = ui.find_text(&lines(5, 45)).unwrap();
    let r = ui.selection(id).unwrap();
    assert_eq!(&lines(5, 45)[r.clone()], "line 12", "the same characters");
    let after = ui.position_of(id, r.start).unwrap().y;
    assert!((after - before).abs() < 0.5, "the same place on screen: {before} then {after}");
}

#[test]
fn a_row_in_a_list_that_takes_a_click_opens_its_menu_on_a_right_press() {
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |_| {
        let rows = crate::Rows::new(vec!["first".to_string(), "second".to_string()]);
        crate::scroll(crate::for_rows(rows, |r: Signal<String>| {
            crate::row((text(move || r.get()),)).padding(8.0).on_click(|| {}).context_menu(|| vec![item("Rename"), item("Delete")])
        }))
        .grow(1.0)
    });
    d.update();
    let b = d.ui.borrow().bounds(node(&d, "second"));
    d.pointer_move(b.x + 5.0, b.y + 5.0);
    d.press_button(crate::MouseButton::Secondary);
    d.release_button(crate::MouseButton::Secondary);
    d.update();
    assert_eq!(d.ui.borrow().popups().len(), 1, "its menu");
    assert!(d.ui.borrow().find_text("Rename").is_some());
}

// Inert views and screens.

#[test]
fn an_inert_view_takes_no_pointer_no_tab_and_gives_up_the_focus() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut inert = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let on = cx.signal(false);
        inert = Some(on);
        let c = c.clone();
        column((column((button("under").on_click(move || c.set(c.get() + 1)), text_input())).inert(on), button("free").on_click(|| {}))).gap(8.0).align_start()
    });
    d.update();
    let on = inert.unwrap();
    // The field has the keyboard, then its column goes inert.
    press_key(&mut d, crate::KeyEvent::key(crate::Key::Tab));
    press_key(&mut d, crate::KeyEvent::key(crate::Key::Tab));
    assert!(d.ui.borrow().focused().is_some());
    on.set(true);
    d.update();
    assert_eq!(d.ui.borrow().focused(), None, "the focus leaves what went inert");
    click(&mut d, "under");
    assert_eq!(clicks.get(), 0, "no press reaches it");
    press_key(&mut d, crate::KeyEvent::key(crate::Key::Tab));
    let free = parent_of(&d, "free");
    assert_eq!(d.ui.borrow().focused(), Some(free), "Tab passes it by");
    on.set(false);
    d.update();
    click(&mut d, "under");
    assert_eq!(clicks.get(), 1);
}

#[test]
fn a_whole_screen_hides_what_it_covers_and_escape_goes_back_to_the_field_that_had_the_keyboard() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut open = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let o = cx.signal(false);
        open = Some(o);
        let c = c.clone();
        let base = column((button("under").on_click(move || c.set(c.get() + 1)), text_input())).grow(1.0);
        crate::screens(base, vec![crate::screen(column((text("the page"),)).grow(1.0)).open(o).on_back(move || o.set(false))])
    });
    d.update();
    let open = open.unwrap();
    let field = {
        press_key(&mut d, crate::KeyEvent::key(crate::Key::Tab));
        press_key(&mut d, crate::KeyEvent::key(crate::Key::Tab));
        d.ui.borrow().focused().unwrap()
    };
    open.set(true);
    d.update();
    assert!(!d.ui.borrow().is_shown(node(&d, "under")), "what a whole screen covers isn't drawn");
    assert!(d.ui.borrow().is_shown(node(&d, "the page")));
    click(&mut d, "under");
    assert_eq!(clicks.get(), 0, "nor does it take a press");
    // The keyboard is the screen's: Escape goes back, and the field has it again.
    press_key(&mut d, crate::KeyEvent::key(crate::Key::Escape));
    assert!(!open.get_untracked());
    assert!(d.ui.borrow().is_shown(node(&d, "under")));
    assert_eq!(d.ui.borrow().focused(), Some(field), "the keyboard goes back where it was");
    click(&mut d, "under");
    assert_eq!(clicks.get(), 1);
}

#[test]
fn a_card_screen_goes_back_on_a_press_beside_it_and_lets_nothing_under_it_hear_a_key() {
    let heard = Rc::new(Cell::new(0));
    let h = heard.clone();
    let mut open = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let o = cx.signal(false);
        open = Some(o);
        let h = h.clone();
        cx.on_key(move |_| {
            h.set(h.get() + 1);
            true
        });
        let card = column((text("a question"), button("Yes"))).padding(16.0).width(200.0);
        crate::screens(column((text("under"),)).grow(1.0), vec![crate::screen(card).card().open(o).on_back(move || o.set(false))])
    });
    d.update();
    let open = open.unwrap();
    press_key(&mut d, crate::KeyEvent::typed("x"));
    assert_eq!(heard.get(), 1, "the window hears keys");
    open.set(true);
    d.update();
    assert!(d.ui.borrow().is_shown(node(&d, "under")), "a card leaves what is under it drawn, dimmed");
    press_key(&mut d, crate::KeyEvent::typed("x"));
    assert_eq!(heard.get(), 1, "nothing under the card hears a key");
    click(&mut d, "a question");
    assert!(open.get_untracked(), "a press on the card is the card's");
    d.pointer_move(5.0, 5.0);
    d.press();
    d.release();
    d.update();
    assert!(!open.get_untracked(), "a press beside it goes back");
}

#[test]
fn a_scroll_area_in_a_switch_is_held_to_its_place_and_scrolls() {
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |_| {
        let content = || column((0..60).map(|i| crate::AnyView::new(text(format!("row {i}")))).collect::<Vec<_>>());
        // The switch is given no size of its own: it takes its view's (grow, no least height).
        column((column((crate::switch(|| 0, move |_| crate::scroll(content()).grow(1.0)),)).height(200.0).width(300.0),)).align_start()
    });
    d.update();
    let ui = d.ui.borrow();
    let area = ui.parent(ui.parent(node(&d, "row 0")).unwrap()).unwrap();
    let b = ui.bounds(area);
    assert!((b.h - 200.0).abs() < 0.5, "the column's height, not its content's: {b:?}");
}

#[test]
fn theme_geometry_configures_controls_toggles_and_menus() {
    use crate::{Controls, MenuStyle, Radii, ToggleStyle};
    let custom = Theme::default()
        .radii(Radii::soft())
        .toggle(ToggleStyle { width: 44.0, height: 24.0, knob: 18.0, inset: 3.0, ..ToggleStyle::pill() })
        .menu(MenuStyle { row_height: 40.0, ..MenuStyle::spacious() })
        .controls(Controls { button_height: 40.0, field_height: 40.0, ..Controls::soft() });
    assert_eq!(custom.clone().light().radii, Radii::soft(), "light() keeps custom geometry");

    let mut on = None;
    let mut open = None;
    let mut d = Driver::new(1.0, (500, 400), custom, |cx| {
        let s = cx.signal(false);
        let o = cx.signal(true);
        on = Some(s);
        open = Some(o);
        column((
            button("Save").menu(o, || vec![item("One").checked(true)]),
            text_input().placeholder("field"),
            crate::row((toggle(s), text("Switch"))).gap(8.0),
        ))
        .padding(16.0)
        .gap(12.0)
        .align_start()
    });
    d.update();
    let t0 = Instant::now();
    settle(&mut d, t0);

    let btn = parent_of(&d, "Save");
    assert_eq!(d.ui.borrow().bounds(btn).h, 40.0, "button follows controls.button_height");
    let item_row = parent_of(&d, "One");
    assert!((d.ui.borrow().bounds(item_row).h - 40.0).abs() < 0.01, "menu row follows menu.row_height");

    let sw_row = parent_of(&d, "Switch");
    let track = d.ui.borrow().children(sw_row)[0];
    let knob = d.ui.borrow().children(track)[0];
    let tb = d.ui.borrow().bounds(track);
    assert_eq!((tb.w, tb.h), (44.0, 24.0), "toggle follows theme.toggle size");
    on.unwrap().set(true);
    d.update();
    settle(&mut d, t0 + Duration::from_secs(2));
    assert_eq!(d.ui.borrow().offset_of(knob), (20.0, 0.0), "knob travel matches width - knob - 2*inset");
    let _ = open;
}

#[test]
fn wide_image_keeps_constant_width_and_x_while_scrolling() {
    let data = crate::ImageData::from_premultiplied(1920, 150, vec![255u8; 1920 * 150 * 4]);
    let mut d = Driver::new(1.25, (800, 400), Theme::default(), move |_| {
        crate::scroll(column((crate::image(data.clone()).fit(crate::Fit::Contain), column(Vec::<crate::AnyView>::new()).height(1000.0))).width(800.0)).height(400.0)
    });
    d.update();
    let img_quad = |d: &mut Driver| {
        let mut ui = d.ui.borrow_mut();
        let damage = ui.take_damage();
        ui.batches(&damage).into_iter().flat_map(|b| b.instances).find(|i| i.image_slot().is_some()).expect("an image quad").rect
    };
    let area = d.ui.borrow().root().unwrap();
    let first = img_quad(&mut d);
    let (w0, h0) = (first[2] - first[0], first[3] - first[1]);
    for step in 1..=10 {
        d.ui.borrow_mut().scroll_by(area, 0.37);
        d.update();
        let q = img_quad(&mut d);
        assert_eq!(q[0], first[0], "x0 must not jitter at step {step}");
        assert_eq!(q[2] - q[0], w0, "width must not jitter at step {step}");
        assert_eq!(q[3] - q[1], h0, "height must not jitter at step {step}");
    }
}

#[test]
fn hover_within_stays_while_the_pointer_is_on_what_the_view_holds() {
    let (mut within, mut hovered) = (None, None);
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let (inside, over) = (cx.signal(false), cx.signal(false));
        (within, hovered) = (Some(inside), Some(over));
        // A row that shows a button only while the pointer is within it, as a sidebar's row
        // shows its ⋯.
        let more = crate::switch(move || inside.get(), move |on| {
            let c = c.clone();
            if on { crate::AnyView::new(button("More").on_click(move || c.set(c.get() + 1))) } else { crate::AnyView::new(column(())) }
        });
        column((crate::row((text("title"), more)).gap(8.0).padding(8.0).on_click(|| {}).hover_within(inside).hovered(over),)).padding(20.0).align_start()
    });
    d.update();
    let (within, hovered) = (within.unwrap(), hovered.unwrap());
    point_at(&mut d, "title");
    d.update();
    assert!(within.get_untracked() && hovered.get_untracked());
    // On to the button: still within, though no longer the row's own hover.
    point_at(&mut d, "More");
    d.update();
    assert!(within.get_untracked(), "the pointer on the button is within the row");
    assert!(!hovered.get_untracked(), "the button, not the row, takes the pointer");
    // The button stayed where it was, and takes the click.
    click(&mut d, "More");
    d.update();
    assert_eq!(clicks.get(), 1);
    d.pointer_leave();
    d.update();
    assert!(!within.get_untracked());
}

#[test]
fn a_spinner_and_an_elapsed_time_keep_their_size_beside_a_long_text() {
    let (mut spun, mut timed) = (None, None);
    let since = SystemTime::now() - Duration::from_secs(44);
    let long = "export PATH=\"$HOME/.local/share/pnpm/bin:$PATH\"; ls -la frontend/src/rendering/models/ && pnpm --dir frontend test";
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |cx| {
        let (spinner_size, time_size) = (cx.signal((0.0, 0.0)), cx.signal((0.0, 0.0)));
        (spun, timed) = (Some(spinner_size), Some(time_size));
        // A strip's line: the text gives way, the spinner and the time don't.
        crate::row((spinner().size(16.0, 16.0).measure(spinner_size), text(long), elapsed(since, false).measure(time_size))).gap(8.0).align_center().width(300.0)
    });
    d.update();
    let (spun, timed) = (spun.unwrap().get_untracked(), timed.unwrap().get_untracked());
    assert_eq!(spun, (16.0, 16.0), "the spinner was squeezed");
    let line = Theme::default().type_scale.small.line;
    assert!(timed.1 <= line + 0.5, "the time broke over lines: {timed:?}");
}
