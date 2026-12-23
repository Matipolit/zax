//! The public API, headless: views built through `Driver`, input in, exact damage out.

use std::time::{Duration, Instant};

use crate::damage::Region;
use crate::geom::Rect;
use crate::reactive;
use crate::ui::NodeId;
use crate::{AnyView, Cx, Driver, Key, KeyEvent, editor, Rows, Signal, Theme, View, ViewExt, button, column, for_each, for_rows, row, scroll, spinner, text, text_input};

/// The demo's window, as the design's target code writes it.
pub(crate) fn demo(cx: &mut Cx, spin: bool, focus: bool) -> impl View + use<> {
    let count = cx.signal(0);
    let spinning = cx.signal(spin);
    column((
        text("zax").size(24.0),
        text("Only what changes is drawn, and only when it changes.").dim(),
        row((
            button("Click me").on_click(move || count.update(|c| *c += 1)),
            text(move || format!("Clicked {} times", count.get())),
        ))
        .gap(16.0)
        .align_center(),
        row((
            button(move || if spinning.get() { "Stop" } else { "Spin" }).on_click(move || spinning.update(|s| *s = !*s)),
            spinner().visible(spinning),
        ))
        .gap(16.0)
        .align_center(),
        text_input().placeholder("Click to focus; the caret blinks").autofocus(focus),
    ))
    .padding(24.0)
    .gap(12.0)
    .align_start()
}

pub(crate) fn driver(spin: bool, focus: bool) -> Driver {
    let d = Driver::new(1.25, (1000, 800), Theme::default(), move |cx| demo(cx, spin, focus));
    d.ui.borrow_mut().take_damage();
    d
}

pub(crate) fn node(d: &Driver, text: &str) -> NodeId {
    d.ui.borrow().find_text(text).unwrap_or_else(|| panic!("no text {text:?}"))
}

/// Moves the pointer to the middle of the text's box.
pub(crate) fn point_at(d: &mut Driver, text: &str) {
    let b = d.ui.borrow().bounds(node(d, text));
    d.pointer_move(b.x + b.w / 2.0, b.y + b.h / 2.0);
}

pub(crate) fn click(d: &mut Driver, text: &str) {
    point_at(d, text);
    d.press();
    d.release();
    d.update();
}

pub(crate) fn damage(d: &mut Driver) -> Region {
    d.update();
    d.ui.borrow_mut().take_damage()
}

pub(crate) fn touches(region: &Region, r: Rect) -> bool {
    region.rects().iter().any(|x| x.intersects(&r))
}

pub(crate) fn extent(d: &Driver, text: &str) -> Rect {
    d.ui.borrow().extent(node(d, text))
}

#[test]
fn the_demo_lays_out_as_rows_and_a_column() {
    let d = driver(false, false);
    let ui = d.ui.borrow();
    let title = ui.bounds(node(&d, "zax"));
    let click_me = ui.bounds(node(&d, "Click me"));
    let label = ui.bounds(node(&d, "Clicked 0 times"));
    assert_eq!((title.x, title.y), (24.0, 24.0));
    assert!(click_me.y > title.y + title.h, "the button row is below the title");
    assert!(label.x > click_me.x + click_me.w, "the label is right of the button");
}

#[test]
fn a_click_on_the_counter_damages_the_button_and_the_label_only() {
    let mut d = driver(false, false);
    point_at(&mut d, "Click me");
    damage(&mut d);
    let (title, field, spin) = (extent(&d, "zax"), extent(&d, "Click to focus; the caret blinks"), extent(&d, "Spin"));
    let before = extent(&d, "Clicked 0 times");
    d.press();
    d.release();
    let region = damage(&mut d);
    assert!(touches(&region, before), "the label: {region:?}");
    assert!(touches(&region, extent(&d, "Clicked 1 times")));
    for other in [title, field, spin] {
        assert!(!touches(&region, other), "{other:?} was damaged: {region:?}");
    }
}

#[test]
fn hovering_a_button_damages_only_that_button() {
    let mut d = driver(false, false);
    let label = extent(&d, "Clicked 0 times");
    point_at(&mut d, "Click me");
    // The tint eases in over the next frames: all they repaint.
    let mut region = damage(&mut d);
    let start = Instant::now();
    for i in 1..30 {
        d.animate(start + Duration::from_millis(16 * i));
        for r in damage(&mut d).rects() {
            region.add(*r);
        }
    }
    assert!(touches(&region, extent(&d, "Click me")));
    assert!(!touches(&region, label));
    assert!(!touches(&region, extent(&d, "Spin")));
    // Moving within the button changes nothing.
    let b = d.ui.borrow().bounds(node(&d, "Click me"));
    d.pointer_move(b.x + 1.0, b.y + 1.0);
    assert!(damage(&mut d).is_empty());
}

#[test]
fn an_idle_window_does_nothing() {
    let mut d = driver(false, false);
    assert_eq!(d.next_deadline(), None, "no timer runs");
    assert!(damage(&mut d).is_empty());
    assert!(!d.ui.borrow_mut().layout());
}

#[test]
fn a_hidden_spinner_runs_no_timer_and_a_shown_one_does() {
    let mut d = driver(false, false);
    assert_eq!(d.next_deadline(), None);
    click(&mut d, "Spin");
    assert!(d.next_deadline().is_some(), "spinning");
    click(&mut d, "Stop");
    assert_eq!(d.next_deadline(), None, "stopped");
}

#[test]
fn a_spinner_step_damages_only_the_spinner() {
    let mut d = driver(true, false);
    d.pointer_leave();
    damage(&mut d);
    let now = d.next_deadline().unwrap() + Duration::from_millis(100);
    assert_eq!(d.run_timers(now), 1);
    let region = damage(&mut d);
    assert!(!region.is_empty());
    for other in ["zax", "Stop", "Clicked 0 times", "Click to focus; the caret blinks"] {
        assert!(!touches(&region, extent(&d, other)), "{other} was damaged: {region:?}");
    }
    // The spinner's box is small: less than 40×40 physical pixels.
    assert!(region.area() < 40 * 40, "{region:?}");
}

#[test]
fn focusing_the_field_starts_the_caret_and_clicking_elsewhere_stops_it() {
    let mut d = driver(false, false);
    assert_eq!(d.next_deadline(), None);
    click(&mut d, "Click to focus; the caret blinks");
    assert!(d.next_deadline().is_some(), "the caret blinks");
    d.pointer_move(900.0 / 1.25, 700.0 / 1.25);
    d.press();
    d.release();
    d.update();
    assert_eq!(d.next_deadline(), None, "unfocused, nothing blinks");
}

#[test]
fn a_caret_blink_damages_only_the_caret() {
    let mut d = driver(false, true);
    damage(&mut d);
    let now = d.next_deadline().unwrap() + Duration::from_millis(1);
    d.run_timers(now);
    let region = damage(&mut d);
    assert!(!region.is_empty());
    assert!(region.area() < 10 * 40, "a caret's sliver: {region:?}");
    assert!(!touches(&region, extent(&d, "Clicked 0 times")));
}

#[test]
fn autofocus_starts_focused() {
    let d = driver(false, true);
    assert!(d.next_deadline().is_some());
}

#[test]
fn dropping_the_driver_frees_everything_it_made() {
    let before = reactive::counts();
    let d = driver(true, true);
    assert_ne!(reactive::counts(), before);
    drop(d);
    assert_eq!(reactive::counts(), before);
}

// for_each

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    id: u32,
    text: String,
}

pub(crate) fn rows(items: &[(u32, &str)]) -> Vec<Row> {
    items.iter().map(|(id, t)| Row { id: *id, text: (*t).to_owned() }).collect()
}

pub(crate) fn list_driver(items: Vec<Row>) -> (Driver, Signal<Vec<Row>>) {
    let mut list = None;
    let d = Driver::new(1.0, (800, 600), Theme::default(), |cx| {
        let items = cx.signal(items);
        list = Some(items);
        for_each(items, |r: &Row| r.id, |r: Signal<Row>| text(move || r.with(|r| r.text.clone())))
    });
    d.ui.borrow_mut().take_damage();
    (d, list.unwrap())
}

#[test]
fn a_list_builds_a_view_per_item_in_order() {
    let (d, _) = list_driver(rows(&[(1, "one"), (2, "two"), (3, "three")]));
    let ui = d.ui.borrow();
    let ys: Vec<f32> = ["one", "two", "three"].iter().map(|t| ui.bounds(ui.find_text(t).unwrap()).y).collect();
    assert!(ys[0] < ys[1] && ys[1] < ys[2], "{ys:?}");
}

#[test]
fn appending_to_a_list_keeps_the_items_it_had() {
    let (mut d, list) = list_driver(rows(&[(1, "one"), (2, "two")]));
    let (one, two) = (node(&d, "one"), node(&d, "two"));
    let (e1, e2) = (extent(&d, "one"), extent(&d, "two"));
    list.update(|v| v.extend(rows(&[(3, "three")])));
    let region = damage(&mut d);
    assert_eq!((node(&d, "one"), node(&d, "two")), (one, two), "not rebuilt");
    assert!(!touches(&region, e1) && !touches(&region, e2), "kept items aren't repainted: {region:?}");
    assert!(touches(&region, extent(&d, "three")));
}

#[test]
fn removing_an_item_disposes_what_it_made_and_moves_what_followed() {
    let (mut d, list) = list_driver(rows(&[(1, "one"), (2, "two"), (3, "three")]));
    let before = reactive::counts();
    let y3 = d.ui.borrow().bounds(node(&d, "three")).y;
    let gone = node(&d, "two");
    list.update(|v| v.retain(|r| r.id != 2));
    damage(&mut d);
    assert!(!d.ui.borrow().is_alive(gone));
    assert!(d.ui.borrow().bounds(node(&d, "three")).y < y3, "three moved up");
    let after = reactive::counts();
    assert!(after.0 < before.0 && after.1 < before.1, "its signal and effect went: {before:?} → {after:?}");
}

#[test]
fn reordering_a_list_moves_its_items_without_rebuilding_them() {
    let (mut d, list) = list_driver(rows(&[(1, "one"), (2, "two")]));
    let (one, two) = (node(&d, "one"), node(&d, "two"));
    list.set(rows(&[(2, "two"), (1, "one")]));
    damage(&mut d);
    let ui = d.ui.borrow();
    assert_eq!((ui.find_text("one"), ui.find_text("two")), (Some(one), Some(two)));
    assert!(ui.bounds(two).y < ui.bounds(one).y);
}

#[test]
fn a_row_moved_keeps_its_view_and_the_others_theirs() {
    let mut rows = None;
    let mut d = Driver::new(1.0, (300, 300), Theme::default(), |_| {
        let r = Rows::new(["one", "two", "three", "four"].map(String::from));
        rows = Some(r);
        for_rows(r, |s: Signal<String>| text(move || s.get()))
    });
    d.update();
    let rows = rows.unwrap();
    let before: Vec<NodeId> = ["one", "two", "three", "four"].iter().map(|t| node(&d, t)).collect();
    rows.move_row(2, 0);
    d.update();
    let after: Vec<NodeId> = ["one", "two", "three", "four"].iter().map(|t| node(&d, t)).collect();
    assert_eq!(before, after, "no view made again");
    let y = |t: &str| d.ui.borrow().bounds(node(&d, t)).y;
    assert!(y("three") < y("one") && y("one") < y("two") && y("two") < y("four"));
}

#[test]
fn a_changed_item_updates_in_place_and_alone() {
    let (mut d, list) = list_driver(rows(&[(1, "one"), (2, "two")]));
    let one = node(&d, "one");
    let e2 = extent(&d, "two");
    list.update(|v| v[0].text = "uno".into());
    let region = damage(&mut d);
    assert_eq!(node(&d, "uno"), one, "the same node, new text");
    assert!(!touches(&region, e2), "the other item isn't touched: {region:?}");
    // An equal value reruns nothing.
    list.update(|_| {});
    assert!(damage(&mut d).is_empty());
}

#[test]
fn a_spinners_first_step_is_the_shared_clocks_next() {
    let built = Instant::now();
    let d = driver(true, false);
    let first = d.next_deadline().unwrap();
    let step = Duration::from_nanos(1_000_000_000 / 12);
    // On the shared clock: the next step of it, within one step.
    assert!(first > built && first <= Instant::now() + step, "{:?} after building", first - built);
}

// scroll

/// A 300-tall window: a header, then a scroll area filling the rest, holding 50 rows.
pub(crate) fn scroll_driver() -> Driver {
    let d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let items = cx.signal((0..50u32).map(|i| Row { id: i, text: format!("Row {i}") }).collect::<Vec<_>>());
        column((text("Header"), scroll(for_each(items, |r: &Row| r.id, |r: Signal<Row>| text(move || r.with(|r| r.text.clone())))).grow(1.0)))
    });
    d.ui.borrow_mut().take_damage();
    d
}

#[test]
fn the_wheel_scrolls_the_list_and_leaves_the_header_alone() {
    let mut d = scroll_driver();
    let header = extent(&d, "Header");
    let y0 = d.ui.borrow().bounds(node(&d, "Row 0")).y;
    d.pointer_move(50.0, 150.0);
    assert!(d.scroll(48.0));
    let region = damage(&mut d);
    assert_eq!(d.ui.borrow().bounds(node(&d, "Row 0")).y, y0 - 48.0);
    assert!(!region.is_empty() && !touches(&region, header), "{region:?}");
    // Over the header, the wheel scrolls nothing.
    d.pointer_move(10.0, 5.0);
    assert!(!d.scroll(48.0));
}

#[test]
fn a_row_scrolled_out_of_view_changes_nothing_on_screen() {
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let items = cx.signal((0..50u32).map(|i| Row { id: i, text: format!("Row {i}") }).collect::<Vec<_>>());
        LIST.with(|l| l.set(Some(items)));
        column((text("Header"), scroll(for_each(items, |r: &Row| r.id, |r: Signal<Row>| text(move || r.with(|r| r.text.clone())))).grow(1.0)))
    });
    d.ui.borrow_mut().take_damage();
    let items = LIST.with(|l| l.get()).unwrap();
    items.update(|v| v[40].text = "Row forty".into());
    assert!(damage(&mut d).is_empty(), "row 40 is far below the window");
    items.update(|v| v[1].text = "Row one".into());
    assert!(!damage(&mut d).is_empty(), "row 1 is in view");
}

thread_local! {
    static LIST: std::cell::Cell<Option<Signal<Vec<Row>>>> = const { std::cell::Cell::new(None) };
}

// Scrolling physics, end to end.

pub(crate) fn row0_y(d: &Driver) -> f32 {
    d.ui.borrow().bounds(node(d, "Row 0")).y
}

/// Steps animations every 16 ms from `from` until they stop; returns how many frames it took.
pub(crate) fn settle(d: &mut Driver, from: Instant) -> usize {
    let mut frames = 0;
    while d.animating() && frames < 1000 {
        frames += 1;
        d.animate(from + Duration::from_millis(16 * frames as u64));
        d.update();
    }
    frames
}

#[test]
fn a_touchpad_swipe_flings_on_and_then_goes_quiet() {
    let mut d = scroll_driver();
    d.pointer_move(50.0, 150.0);
    let y0 = row0_y(&d);
    for i in 0..8 {
        d.scroll_finger(12.0, i * 10);
    }
    d.update();
    let swiped = y0 - row0_y(&d);
    let now = Instant::now();
    d.scroll_stop(80, now);
    assert!(d.animating(), "it flings");
    let frames = settle(&mut d, now);
    assert!(frames > 10 && frames < 1000, "{frames} frames");
    assert!(y0 - row0_y(&d) > swiped * 2.0, "it went on well past the swipe");
    // At rest: no frames wanted, no timers, nothing damaged.
    damage(&mut d);
    assert!(!d.animating());
    assert_eq!(d.next_deadline(), None);
    assert!(damage(&mut d).is_empty());
}

#[test]
fn pulling_past_the_top_stretches_and_springs_back() {
    let mut d = scroll_driver();
    d.pointer_move(50.0, 150.0);
    let y0 = row0_y(&d);
    d.scroll_finger(-100.0, 0);
    d.update();
    let stretched = row0_y(&d) - y0;
    assert!(stretched > 20.0 && stretched < 100.0, "the rubber band gives less than the push: {stretched}");
    let header = extent(&d, "Header");
    damage(&mut d);
    let now = Instant::now();
    d.scroll_stop(200, now);
    d.animate(now + Duration::from_millis(16));
    let region = damage(&mut d);
    assert!(!touches(&region, header), "the bounce stays in the scroll area: {region:?}");
    settle(&mut d, now);
    assert_eq!(row0_y(&d), y0, "back at the top");
}

#[test]
fn a_wheel_notch_glides_and_lands() {
    let mut d = scroll_driver();
    d.pointer_move(50.0, 150.0);
    let y0 = row0_y(&d);
    let now = Instant::now();
    assert!(d.scroll_wheel(48.0, now));
    d.animate(now + Duration::from_millis(16));
    d.update();
    let first = y0 - row0_y(&d);
    assert!(first > 5.0 && first < 48.0, "moving at once, not there yet: {first}");
    let frames = settle(&mut d, now);
    assert_eq!(y0 - row0_y(&d), 48.0);
    assert!(frames < 30, "landed in {frames} frames");
}

#[test]
fn a_touch_catches_a_fling() {
    let mut d = scroll_driver();
    d.pointer_move(50.0, 150.0);
    for i in 0..8 {
        d.scroll_finger(12.0, i * 10);
    }
    let now = Instant::now();
    d.scroll_stop(80, now);
    d.animate(now + Duration::from_millis(100));
    d.hold(now + Duration::from_millis(100));
    d.update();
    let caught = row0_y(&d);
    assert!(!d.animating());
    d.hold_end(now + Duration::from_millis(150));
    d.animate(now + Duration::from_millis(300));
    d.update();
    assert_eq!(row0_y(&d), caught);
}

#[test]
fn a_swipe_stays_with_its_list_when_the_pointer_drifts() {
    let mut d = scroll_driver();
    d.pointer_move(50.0, 150.0);
    let y0 = row0_y(&d);
    d.scroll_finger(20.0, 0);
    d.pointer_move(10.0, 5.0);
    d.scroll_finger(20.0, 10);
    d.update();
    assert_eq!(y0 - row0_y(&d), 40.0);
}

// Animation through the public API.

use crate::{Transition, motion::Animatable};

/// A title, then a 100×40 panel shown or not (by opacity, or by offset), then a footer.
pub(crate) fn panel_driver(by_offset: bool) -> (Driver, Signal<bool>) {
    let mut open = None;
    let d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let shown = cx.signal(true);
        open = Some(shown);
        let opacity = cx.animated(move || if shown.get() { 1.0f32 } else { 0.0 }, Transition::spring());
        let offset = cx.animated(move || if shown.get() { (0.0f32, 0.0f32) } else { (150.0, 0.0) }, Transition::spring());
        let panel = text("Panel").width(100.0).height(40.0).background(crate::rgb(0x343844));
        let panel: Box<dyn FnOnce() -> crate::view::AnyView> = if by_offset {
            Box::new(move || crate::view::AnyView::new(panel.offset(offset)))
        } else {
            Box::new(move || crate::view::AnyView::new(panel.opacity(opacity)))
        };
        column((text("Title"), panel(), text("Footer"))).align_start()
    });
    d.ui.borrow_mut().take_damage();
    (d, open.unwrap())
}

pub(crate) fn settle_at(d: &mut Driver, from: Instant) -> usize {
    let mut frames = 0;
    while d.animating() && frames < 1000 {
        frames += 1;
        d.animate(from + Duration::from_millis(16 * frames as u64));
        d.update();
    }
    frames
}

#[test]
fn fading_a_view_out_animates_it_and_then_paints_nothing() {
    let (mut d, open) = panel_driver(false);
    let (title, footer, panel) = (extent(&d, "Title"), extent(&d, "Footer"), extent(&d, "Panel"));
    open.set(false);
    d.update();
    assert!(d.animating());
    let now = Instant::now();
    d.animate(now + Duration::from_millis(60));
    let region = damage(&mut d);
    assert!(touches(&region, panel) && !touches(&region, title) && !touches(&region, footer), "{region:?}");
    let frames = settle_at(&mut d, now);
    assert!(frames > 3 && frames < 100, "{frames}");
    assert!(d.ui.borrow().extent(node(&d, "Panel")).is_empty(), "fully faded, it paints nothing");
    damage(&mut d);
    assert!(!d.animating() && damage(&mut d).is_empty());
}

#[test]
fn sliding_a_view_moves_it_without_touching_its_neighbours() {
    let (mut d, open) = panel_driver(true);
    let (footer, x0) = (extent(&d, "Footer"), d.ui.borrow().bounds(node(&d, "Panel")).x);
    open.set(false);
    d.update();
    let now = Instant::now();
    d.animate(now + Duration::from_millis(60));
    let region = damage(&mut d);
    let x = d.ui.borrow().bounds(node(&d, "Panel")).x;
    assert!(x > x0 && x < x0 + 150.0, "partway: {x}");
    assert!(!touches(&region, footer), "{region:?}");
    settle_at(&mut d, now);
    assert_eq!(d.ui.borrow().bounds(node(&d, "Panel")).x, x0 + 150.0);
    assert_eq!(extent(&d, "Footer"), footer, "the footer never moved: an offset doesn't take layout space");
}

#[test]
fn an_animated_color_fades_through_linear_light() {
    let black: crate::Color = [0.0, 0.0, 0.0, 1.0];
    let mid: Vec<f32> = black.channels().iter().zip([1.0f32, 1.0, 1.0, 1.0].channels()).map(|(a, b)| (a + b) / 2.0).collect();
    assert!(crate::Color::from_channels(&mid)[0] > 0.7);
}

// Lists and rows.

/// `n` rows of text, "row 0" to "row n-1", shown by `for_rows` with a gap of 10 and a padding of
/// 8, in a window 300 wide.
pub(crate) fn rows_driver(n: usize) -> (Driver, Rows<String>) {
    let mut store = None;
    let d = Driver::new(1.0, (300, 600), Theme::default(), |_| {
        let rows = Rows::new((0..n).map(|i| format!("row {i}")));
        store = Some(rows);
        for_rows(rows, |r: Signal<String>| text(move || r.get())).gap(10.0).padding(8.0)
    });
    d.ui.borrow_mut().take_damage();
    d.ui.borrow().take_visits();
    (d, store.unwrap())
}

pub(crate) fn y_of(d: &Driver, text: &str) -> f32 {
    d.ui.borrow().bounds(node(d, text)).y
}

#[test]
fn a_list_stacks_its_rows_inside_its_padding_with_its_gap() {
    let (d, _) = rows_driver(3);
    let ui = d.ui.borrow();
    let b: Vec<_> = (0..3).map(|i| ui.bounds(ui.find_text(&format!("row {i}")).unwrap())).collect();
    assert_eq!((b[0].x, b[0].y), (8.0, 8.0));
    assert_eq!(b[1].y, b[0].y + b[0].h + 10.0);
    assert_eq!(b[2].y, b[1].y + b[1].h + 10.0);
    assert_eq!(b[0].w, 300.0 - 16.0, "a row fills the list's width");
}

#[test]
fn changing_a_row_lays_out_that_row_alone() {
    let (mut d, rows) = rows_driver(100);
    let (e1, y6) = (extent(&d, "row 1"), y_of(&d, "row 6"));
    rows.set(5, "row five".into());
    let region = damage(&mut d);
    let v = d.ui.borrow().take_visits();
    assert_eq!(v.rows, 1, "{v:?}");
    assert!(v.placed <= 3 && v.moved == 0, "{v:?}");
    assert_eq!(y_of(&d, "row 6"), y6, "the same height: nothing moved");
    assert!(touches(&region, extent(&d, "row five")) && !touches(&region, e1), "{region:?}");
}

#[test]
fn a_row_that_grows_moves_the_rows_after_it_whole() {
    let (mut d, rows) = rows_driver(20);
    let (y5, y15) = (y_of(&d, "row 5"), y_of(&d, "row 15"));
    rows.set(10, "a row long enough to wrap onto a second line in a list this narrow".into());
    damage(&mut d);
    let v = d.ui.borrow().take_visits();
    assert_eq!((v.rows, v.moved), (1, 9), "the row laid out, the nine after it moved: {v:?}");
    assert_eq!(y_of(&d, "row 5"), y5);
    assert!(y_of(&d, "row 15") > y15 + 10.0);
}

#[test]
fn inserting_and_removing_rows_builds_and_frees_only_those() {
    let (mut d, rows) = rows_driver(50);
    let (nodes, counts) = (d.ui.borrow().node_count(), reactive::counts());
    let y30 = y_of(&d, "row 30");
    rows.insert(25, "new".into());
    damage(&mut d);
    let v = d.ui.borrow().take_visits();
    assert_eq!((v.rows, v.moved), (1, 25), "{v:?}");
    assert_eq!(d.ui.borrow().node_count(), nodes + 1);
    assert!(y_of(&d, "row 30") > y30);
    assert!(y_of(&d, "row 24") < y_of(&d, "new") && y_of(&d, "new") < y_of(&d, "row 25"), "between row 24 and row 25");
    rows.remove(25);
    damage(&mut d);
    assert!(d.ui.borrow().find_text("new").is_none());
    assert_eq!(y_of(&d, "row 30"), y30, "back where it was");
    assert_eq!(d.ui.borrow().node_count(), nodes);
    assert_eq!(reactive::counts(), counts, "the row's signal and its view's effect are gone");
}

#[test]
fn a_list_in_a_row_of_a_list_grows_that_row() {
    let mut inner_rows = None;
    let mut d = Driver::new(1.0, (300, 600), Theme::default(), |_| {
        let inner = Rows::new(["a".to_owned()]);
        inner_rows = Some(inner);
        let outer = Rows::new([0u32, 1, 2]);
        for_rows(outer, move |r: Signal<u32>| {
            let content = if r.get_untracked() == 1 { crate::AnyView::new(for_rows(inner, |s: Signal<String>| text(move || s.get()))) } else { crate::AnyView::new(text(format!("outer {}", r.get_untracked()))) };
            column((content,))
        })
    });
    damage(&mut d);
    let inner = inner_rows.unwrap();
    let y2 = y_of(&d, "outer 2");
    inner.push("b".into());
    inner.push("c".into());
    damage(&mut d);
    assert!(y_of(&d, "c") > y_of(&d, "b") && y_of(&d, "b") > y_of(&d, "a"));
    assert!(y_of(&d, "outer 2") > y2 + 20.0, "the row holding the inner list grew: {} → {}", y2, y_of(&d, "outer 2"));
}

#[test]
fn a_narrower_window_lays_out_every_row_again() {
    let (mut d, rows) = rows_driver(30);
    rows.set(3, "a row long enough to wrap onto more lines when the window narrows".into());
    damage(&mut d);
    d.ui.borrow().take_visits();
    let h = d.ui.borrow().bounds(node(&d, "a row long enough to wrap onto more lines when the window narrows")).h;
    d.resize(1.0, (150, 600));
    let v = d.ui.borrow().take_visits();
    assert_eq!(v.rows, 30, "{v:?}");
    assert!(d.ui.borrow().bounds(node(&d, "a row long enough to wrap onto more lines when the window narrows")).h > h);
}

#[test]
fn a_spinner_scrolled_out_of_view_runs_no_timer() {
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let rows: Vec<_> = (0..30).map(|i| text(format!("filler {i}"))).collect();
        scroll(column((column(rows), spinner()))).grow(1.0)
    });
    damage(&mut d);
    assert_eq!(d.next_deadline(), None, "below the fold: no timer");
    d.pointer_move(100.0, 100.0);
    d.scroll(10_000.0);
    damage(&mut d);
    assert!(d.next_deadline().is_some(), "scrolled into view, it turns");
    d.scroll(-10_000.0);
    damage(&mut d);
    assert_eq!(d.next_deadline(), None, "and stops again when scrolled away");
}

#[test]
fn a_spinner_pushed_out_of_view_by_layout_runs_no_timer() {
    let mut tall = None;
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |cx: &mut Cx| {
        let grow = cx.signal(false);
        tall = Some(grow);
        let long = "words enough to wrap ".repeat(60);
        scroll(column((text(move || if grow.get() { long.clone() } else { String::new() }), spinner()))).grow(1.0)
    });
    damage(&mut d);
    assert!(d.next_deadline().is_some(), "in view, it turns");
    tall.unwrap().set(true);
    damage(&mut d);
    assert_eq!(d.next_deadline(), None, "pushed below the fold by text that grew above it, it stops");
}

// Lists in scroll areas: only rows near the view are laid out.

/// 500 rows of uneven height (one to four lines: estimates are wrong), shown by `for_rows` in a
/// scroll area 200 tall, in a window 300 wide; `follow`: the area follows its end.
pub(crate) fn long_rows(follow: bool) -> (Driver, Rows<String>) {
    let mut store = None;
    let d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let rows = Rows::new((0..500).map(|i| format!("row {i} {}", "and more words to wrap ".repeat(i % 4 * 2))));
        store = Some(rows);
        let area = scroll(for_rows(rows, |r: Signal<String>| text(move || r.get())).gap(4.0));
        if follow { crate::AnyView::new(area.follow_end().grow(1.0)) } else { crate::AnyView::new(area.grow(1.0)) }
    });
    d.ui.borrow_mut().take_damage();
    (d, store.unwrap())
}

pub(crate) fn row_text(i: usize) -> String {
    format!("row {i} {}", "and more words to wrap ".repeat(i % 4 * 2))
}

pub(crate) fn screen_y(d: &Driver, i: usize) -> f32 {
    y_of(d, &row_text(i))
}

#[test]
fn a_long_list_lays_out_only_the_rows_near_the_view() {
    let d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let rows = Rows::new((0..500).map(row_text));
        scroll(for_rows(rows, |r: Signal<String>| text(move || r.get())).gap(4.0)).grow(1.0)
    });
    let v = d.ui.borrow().take_visits();
    assert!(v.rows < 40, "a few viewports' worth, not 500: {v:?}");
    let ui = d.ui.borrow();
    assert!(ui.find_text(&row_text(0)).is_some_and(|n| ui.is_alive(n)));
    assert_eq!(ui.bounds(ui.find_text(&row_text(0)).unwrap()).y, 0.0);
}

#[test]
fn a_full_glyph_atlas_starts_over_and_no_glyph_is_left_blank() {
    const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let size = crate::reactive::signal(12.0f32);
    let mut d = Driver::new(1.0, (1600, 1200), Theme::default(), move |_| column((crate::switch(move || size.get().to_bits(), |bits| text(LETTERS).size(f32::from_bits(bits))), text("held").size(14.0))));
    d.update();
    d.paint();
    let held = d.ui.borrow().text_glyphs(node(&d, "held")).len();
    // Ever larger: every size is new glyphs, far more than the atlas holds at once (what shows at
    // once always fits: at 110 px these 62 take about half of it).
    for step in 0..40 {
        size.set(12.0 + step as f32 * 2.5);
        d.update();
        d.paint();
        let ui = d.ui.borrow();
        assert_eq!(ui.text_glyphs(node(&d, LETTERS)).len(), LETTERS.len(), "at size {}: a glyph left blank", 12.0 + step as f32 * 2.5);
        assert_eq!(ui.text_glyphs(node(&d, "held")).len(), held, "the text that stayed keeps its glyphs");
    }
    assert!(d.ui.borrow().text.atlas.resets > 0, "the atlas filled and started over");
}

#[test]
fn a_long_list_makes_only_the_rows_near_the_view_and_the_others_as_they_come() {
    let built = std::rc::Rc::new(std::cell::Cell::new(0));
    let b = built.clone();
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), move |_| {
        let rows = Rows::new((0..1000).map(row_text));
        scroll(for_rows(rows, move |r: Signal<String>| {
            b.set(b.get() + 1);
            text(move || r.get())
        }))
        .grow(1.0)
    });
    d.update();
    assert!(built.get() < 40, "a few viewports' worth, not 1,000: {}", built.get());
    assert!(d.ui.borrow().find_text(&row_text(999)).is_none());
    // Far down, rows there are made; those made before stay.
    d.pointer_move(100.0, 100.0);
    d.scroll(1e7);
    d.update();
    assert!(d.ui.borrow().find_text(&row_text(999)).is_some());
    assert!(d.ui.borrow().find_text(&row_text(0)).is_some());
    assert!(built.get() < 80, "{}", built.get());
}

#[test]
fn scrolling_through_a_long_list_keeps_what_shows_still() {
    let (mut d, _) = long_rows(false);
    d.pointer_move(100.0, 100.0);
    // Far down: rows there are laid out, those above stay estimates.
    d.scroll(6000.0);
    damage(&mut d);
    // A row showing now, wherever estimates put it.
    let shown = (0..500).find(|&i| d.ui.borrow().find_text(&row_text(i)).is_some_and(|n| {
        let ui = d.ui.borrow();
        let b = ui.bounds(n);
        ui.is_shown(n) && b.y >= 0.0 && b.y + b.h <= 200.0 && b.h > 0.0
    }));
    let i = shown.expect("a row shows");
    // Upward in steps: rows above come near and are laid out (their estimates made good), and
    // each step moves what shows by the step, no more.
    for _ in 0..20 {
        let before = screen_y(&d, i);
        d.scroll(-37.0);
        damage(&mut d);
        let moved = screen_y(&d, i) - before;
        assert!((moved - 37.0).abs() < 0.01, "row {i} moved {moved} for a scroll of 37");
    }
    // At the top, the first row is at the top.
    d.scroll(-1e7);
    damage(&mut d);
    assert_eq!(screen_y(&d, 0), 0.0);
}

#[test]
fn a_list_following_its_end_opens_on_its_last_rows() {
    let (d, _) = long_rows(true);
    let ui = d.ui.borrow();
    let last = ui.bounds(ui.find_text(&row_text(499)).unwrap());
    assert!((last.y + last.h - 200.0).abs() < 0.01, "the last row ends at the bottom: {last:?}");
    let v = ui.take_visits();
    assert!(v.rows < 40, "{v:?}");
}

#[test]
fn a_following_list_filled_after_it_opened_shows_its_last_rows() {
    // Kapelle's chat: the window opens on an empty list, then a thread's rows arrive at once.
    let mut store = None;
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let rows: Rows<String> = Rows::new([]);
        store = Some(rows);
        scroll(column((for_rows(rows, |r: Signal<String>| text(move || r.get())).gap(4.0),))).follow_end().grow(1.0)
    });
    damage(&mut d);
    store.unwrap().replace((0..500).map(row_text));
    d.update();
    damage(&mut d);
    let ui = d.ui.borrow();
    let last = ui.find_text(&row_text(499)).map(|n| ui.bounds(n));
    assert!(last.is_some_and(|last| (last.y + last.h - 200.0).abs() < 0.01), "the last row ends at the bottom: {last:?}");
}

#[test]
fn a_following_list_of_switched_code_rows_filled_after_it_opened_shows_its_last_rows() {
    let mut store = None;
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let rows: Rows<String> = Rows::new([]);
        store = Some(rows);
        let list = for_rows(rows, |r: Signal<String>| {
            crate::switch(move || r.with(|t| t.len() % 3), move |k| {
                if k == 0 { crate::AnyView::new(crate::code_block(move || r.get())) } else { crate::AnyView::new(text(move || r.get())) }
            })
        });
        scroll(column((list.gap(4.0),))).follow_end().selection_group().grow(1.0)
    });
    damage(&mut d);
    store.unwrap().replace([]);
    d.update();
    store.unwrap().replace((0..60).map(row_text));
    d.update();
    damage(&mut d);
    let ui = d.ui.borrow();
    let i = (0..60).rev().find(|&i| row_text(i).len() % 3 != 0).unwrap();
    let last = ui.find_text(&row_text(i)).map(|n| ui.bounds(n));
    assert!(last.is_some_and(|last| last.y + last.h <= 200.0 + 0.01 && last.y + last.h > 100.0), "row {i}, among the last, ends near the bottom: {last:?}");
}

#[test]
fn a_scroll_control_says_when_it_is_near_the_end_and_takes_it_back_there() {
    let mut control = None;
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let rows = Rows::new((0..500).map(row_text));
        let c = crate::ScrollControl::new();
        control = Some(c.clone());
        scroll(for_rows(rows, |r: Signal<String>| text(move || r.get())).gap(4.0)).follow_end().control(c).grow(1.0)
    });
    damage(&mut d);
    let c = control.unwrap();
    assert!(c.near_end().get_untracked(), "it opens at its end");
    d.pointer_move(100.0, 100.0);
    d.scroll(-90.0);
    damage(&mut d);
    assert!(c.near_end().get_untracked(), "less than half its height up: still near");
    d.scroll(-500.0);
    damage(&mut d);
    assert!(!c.near_end().get_untracked(), "further up: not near");
    assert!(c.to_end());
    damage(&mut d);
    assert!(c.near_end().get_untracked(), "taken back to its end");
    let ui = d.ui.borrow();
    let last = ui.bounds(ui.find_text(&row_text(499)).unwrap());
    assert!((last.y + last.h - 200.0).abs() < 0.01, "the last row ends at the bottom: {last:?}");
}

#[test]
fn a_button_over_a_scroll_area_shows_while_it_is_away_from_its_end() {
    use crate::ViewExt;
    let mut control = None;
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let rows = Rows::new((0..500).map(row_text));
        let c = crate::ScrollControl::new();
        control = Some(c.clone());
        let near = c.near_end();
        let area = scroll(for_rows(rows, |r: Signal<String>| text(move || r.get())).gap(4.0)).follow_end().control(c).grow(1.0);
        let button = crate::switch(move || !near.get(), |away| if away { crate::AnyView::new(text("newest")) } else { crate::AnyView::new(column(())) });
        let overlay = row((button,)).layout(|s| {
            s.position = taffy::Position::Absolute;
            s.inset = taffy::Rect { left: taffy::LengthPercentageAuto::length(0.0), right: taffy::LengthPercentageAuto::length(0.0), top: taffy::LengthPercentageAuto::auto(), bottom: taffy::LengthPercentageAuto::length(16.0) };
        });
        column((area, overlay)).grow(1.0)
    });
    damage(&mut d);
    assert!(d.ui.borrow().find_text("newest").is_none());
    d.pointer_move(100.0, 100.0);
    d.scroll(-600.0);
    damage(&mut d);
    let c = control.unwrap();
    assert!(!c.near_end().get_untracked());
    let ui = d.ui.borrow();
    let shown = ui.find_text("newest").map(|n| (ui.bounds(n), ui.is_shown(n)));
    assert!(shown.is_some_and(|(b, on)| on && b.y > 100.0 && b.y < 200.0), "{shown:?}");
}

#[test]
fn an_overlay_after_a_scroll_area_is_painted() {
    use crate::ViewExt;
    let red = [1.0, 0.0, 0.0, 1.0];
    let d = Driver::new(1.0, (300, 200), Theme::default(), move |_| {
        let rows = Rows::new((0..500).map(row_text));
        let area = scroll(for_rows(rows, |r: Signal<String>| text(move || r.get())).gap(4.0)).follow_end().selection_group().grow(1.0);
        let button = crate::switch(|| true, move |_| {
            let hovered = crate::reactive::signal(false);
            column((crate::icon(crate::Icon::ChevronDown).size(18.0),))
                .size(36.0, 36.0)
                .radius(crate::radius::FULL)
                .align_center()
                .justify_center()
                .background(move || if hovered.get() { red } else { red })
                .border(1.0, [0.5, 0.5, 0.5, 1.0])
                .shadow(Theme::default().shadow_float)
                .hovered(hovered)
                .cursor(crate::CursorShape::Pointer)
                .on_click(|| {})
                .tooltip("Go to the newest message")
        });
        let overlay = row((button,)).justify_center().layout(|s| {
            s.position = taffy::Position::Absolute;
            s.inset = taffy::Rect { left: taffy::LengthPercentageAuto::length(0.0), right: taffy::LengthPercentageAuto::length(0.0), top: taffy::LengthPercentageAuto::auto(), bottom: taffy::LengthPercentageAuto::length(16.0) };
        });
        column((column((area, overlay)).grow(1.0).layout(|s| s.min_size.height = taffy::LengthPercentageAuto::length(0.0)), text("below"))).grow(1.0)
    });
    let mut ui = d.ui.borrow_mut();
    let damage = ui.take_damage();
    let batches = ui.batches(&damage);
    let reds: Vec<_> = batches.iter().flat_map(|b| &b.instances).filter(|i| i.color == red).map(|i| i.rect).collect();
    assert!(!reds.is_empty(), "the overlay is painted");
}

#[test]
fn a_view_placed_absolutely_is_placed_in_its_parent() {
    use crate::ViewExt;
    let d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let corner = text("corner").layout(|s| {
            s.position = taffy::Position::Absolute;
            s.inset = taffy::Rect { left: taffy::LengthPercentageAuto::auto(), right: taffy::LengthPercentageAuto::length(0.0), top: taffy::LengthPercentageAuto::auto(), bottom: taffy::LengthPercentageAuto::length(0.0) };
        });
        column((text("above").height(50.0), column((text("inside"), corner)).height(100.0)))
    });
    let ui = d.ui.borrow();
    let b = ui.bounds(ui.find_text("corner").unwrap());
    assert!((b.y + b.h - 150.0).abs() < 0.5, "at the foot of its parent (50 to 150), not of the window: {b:?}");
}

#[test]
fn a_scroll_control_asked_as_its_area_is_built_scrolls_once_it_is_laid_out() {
    let mut control = None;
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let c = crate::ScrollControl::new();
        control = Some(c.clone());
        let long: String = (0..200).map(|i| format!("line {i}\n")).collect();
        let area = scroll(row((text("1\n2"), text(long)))).both().control(c.clone()).grow(1.0);
        // Asked before it is laid out.
        c.to_y(1000.0);
        area
    });
    damage(&mut d);
    let ui = d.ui.borrow();
    let t = ui.find_text(&(0..200).map(|i| format!("line {i}\n")).collect::<String>()).unwrap();
    assert!((ui.bounds(t).y + 1000.0).abs() < 1.0, "scrolled 1000 down: {:?}", ui.bounds(t));
}

#[test]
fn a_scroll_control_brings_a_far_row_into_view_where_asked() {
    // Rows of four heights, the view at the end: rows far up have only an estimated place.
    let mut control = None;
    let mut d = Driver::new(1.0, (200, 200), Theme::default(), |_| {
        let rows = Rows::new((0..500).map(row_text));
        let c = crate::ScrollControl::new();
        control = Some(c.clone());
        scroll(for_rows(rows, |r: Signal<String>| text(move || r.get())).gap(4.0)).follow_end().control(c).grow(1.0)
    });
    damage(&mut d);
    let c = control.unwrap();
    for (i, align) in [(40usize, 0.5f32), (3, 0.0), (250, 1.0 / 3.0), (497, 0.0)] {
        assert!(c.to_row(i, align));
        damage(&mut d);
        let ui = d.ui.borrow();
        let b = ui.bounds(ui.find_text(&row_text(i)).unwrap());
        // As far as the content goes: the last rows can't come to the top.
        let want = if i == 497 { b.y } else { align * (200.0 - b.h) };
        assert!((b.y - want).abs() < 0.5, "row {i} at {align} of the view: {b:?}, want y {want}");
    }
}

#[test]
fn a_scroll_control_asked_for_a_row_before_its_area_is_built_goes_there() {
    let mut d = Driver::new(1.0, (200, 200), Theme::default(), |_| {
        let rows = Rows::new((0..300).map(row_text));
        let c = crate::ScrollControl::new();
        c.to_row(120, 0.0);
        scroll(for_rows(rows, |r: Signal<String>| text(move || r.get())).gap(4.0)).control(c).grow(1.0)
    });
    damage(&mut d);
    let ui = d.ui.borrow();
    let b = ui.bounds(ui.find_text(&row_text(120)).unwrap());
    assert!(b.y.abs() < 0.5, "row 120 at the top: {b:?}");
}

#[test]
fn an_empty_line_is_as_tall_as_a_line_of_the_span_it_is_in() {
    for scale in [1.0, 1.25] {
        let d = Driver::new(scale, (300, 300), Theme::default(), |_| {
            let size = crate::TypeSize { size: 15.0, line: 24.0 };
            column((
                crate::rich(vec![crate::span("a\nb\nc\nd").mono()]).size(size),
                crate::rich(vec![crate::span("a\n\n\nd").mono()]).size(size),
            ))
            .align_start()
        });
        let ui = d.ui.borrow();
        let full = ui.bounds(ui.find_text("a\nb\nc\nd").unwrap()).h;
        let blank = ui.bounds(ui.find_text("a\n\n\nd").unwrap()).h;
        assert_eq!(full, blank, "at {scale}: four lines, two of them empty, as tall as four full ones");
    }
}

#[test]
fn a_scroll_area_in_a_growing_column_scrolls_and_what_follows_it_stays_in_the_window() {
    // A sidebar: a column (made again by a switch) holding a long list that scrolls, and a footer.
    use crate::ViewExt;
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let side = crate::switch(|| true, |_| {
            let rows = Rows::new((0..100).map(row_text));
            column((text("head"), scroll(for_rows(rows, |r: Signal<String>| text(move || r.get()))).grow(1.0), text("footer"))).grow(1.0)
        });
        row((side.width(150.0), text("chat").grow(1.0))).grow(1.0)
    });
    damage(&mut d);
    let footer = { let ui = d.ui.borrow(); ui.bounds(ui.find_text("footer").unwrap()) };
    assert!(footer.y + footer.h <= 200.0 + 0.01, "the footer is in the window: {footer:?}");
    d.pointer_move(50.0, 100.0);
    assert!(d.scroll(100.0), "the list scrolls");
}

#[test]
fn a_view_growing_in_a_row_keeps_its_height() {
    use crate::ViewExt;
    let d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let rows = Rows::new((0..100).map(row_text));
        column((row((text("tall\nhead").grow(1.0), text("x"))), scroll(for_rows(rows, |r: Signal<String>| text(move || r.get()))).grow(1.0))).grow(1.0)
    });
    let ui = d.ui.borrow();
    let head = ui.bounds(ui.find_text("tall\nhead").unwrap());
    let line = Theme::default().type_scale.body.line;
    assert!(head.h >= 2.0 * line - 0.01, "two lines tall, though the list below wants the room: {head:?}");
}

#[test]
fn a_view_laid_over_a_scroll_area_hides_its_scrollbar() {
    use crate::ViewExt;
    let red = [1.0, 0.0, 0.0, 1.0];
    let d = Driver::new(1.0, (300, 200), Theme::default(), move |_| {
        let rows = Rows::new((0..100).map(row_text));
        let area = scroll(for_rows(rows, |r: Signal<String>| text(move || r.get()))).grow(1.0);
        let cover = column(()).background(red).layout(|s| {
            s.position = taffy::Position::Absolute;
            s.inset = taffy::Rect { left: taffy::LengthPercentageAuto::length(0.0), right: taffy::LengthPercentageAuto::length(0.0), top: taffy::LengthPercentageAuto::length(0.0), bottom: taffy::LengthPercentageAuto::length(0.0) };
        });
        column((area, cover)).grow(1.0)
    });
    let mut ui = d.ui.borrow_mut();
    let damage = ui.take_damage();
    let batches = ui.batches(&damage);
    let all: Vec<_> = batches.iter().flat_map(|b| &b.instances).collect();
    let cover = all.iter().position(|i| i.color == red).expect("the cover is painted");
    assert_eq!(cover, all.len() - 1, "nothing is painted above the cover, the scrollbar neither");
}

#[test]
fn a_new_width_lays_out_again_only_the_rows_near_the_view() {
    let (mut d, _) = long_rows(false);
    d.pointer_move(100.0, 100.0);
    for _ in 0..30 {
        d.scroll(400.0);
        damage(&mut d);
    }
    d.ui.borrow().take_visits();
    d.resize(1.0, (200, 200));
    let v = d.ui.borrow().take_visits();
    assert!(v.rows < 40, "not every row laid out so far: {v:?}");
}

#[test]
fn a_spinner_in_a_row_never_laid_out_runs_no_timer() {
    let d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let rows = Rows::new(0..300u32);
        let list = for_rows(rows, |r: Signal<u32>| {
            let i = r.get_untracked();
            if i == 299 { crate::AnyView::new(spinner()) } else { crate::AnyView::new(text(format!("filler {i}"))) }
        });
        scroll(list).grow(1.0)
    });
    assert_eq!(d.next_deadline(), None);
}

#[test]
fn a_glide_through_rows_coming_near_moves_what_shows_smoothly_and_lands() {
    let (mut d, _) = long_rows(false);
    d.pointer_move(100.0, 100.0);
    d.scroll(6000.0);
    damage(&mut d);
    let i = (0..500)
        .find(|&i| {
            let ui = d.ui.borrow();
            ui.find_text(&row_text(i)).is_some_and(|n| ui.is_shown(n) && ui.bounds(n).h > 0.0 && ui.bounds(n).y >= 0.0 && ui.bounds(n).y < 150.0)
        })
        .expect("a row shows");
    let start = screen_y(&d, i);
    let t0 = Instant::now();
    // Ten notches up: 480 logical.
    assert!(d.scroll_wheel(-480.0, t0));
    let mut last = start;
    for k in 1..=60 {
        d.animate(t0 + Duration::from_millis(10 * k));
        damage(&mut d);
        let y = screen_y(&d, i);
        assert!(y >= last - 0.01, "frame {k}: row {i} went back up, {last} → {y}");
        last = y;
    }
    assert!((last - start - 480.0).abs() < 0.01, "it lands 480 lower on screen: {start} → {last}");
}

#[test]
fn a_row_growing_above_the_view_moves_nothing_on_screen_and_repaints_nothing_there() {
    let (mut d, rows) = long_rows(false);
    d.pointer_move(100.0, 100.0);
    d.scroll(3000.0);
    damage(&mut d);
    let shown: Vec<usize> = (0..500)
        .filter(|&i| {
            let ui = d.ui.borrow();
            ui.find_text(&row_text(i)).is_some_and(|n| ui.bounds(n).h > 0.0 && ui.bounds(n).y >= 0.0 && ui.bounds(n).y + ui.bounds(n).h <= 200.0)
        })
        .collect();
    let ys: Vec<f32> = shown.iter().map(|&i| screen_y(&d, i)).collect();
    // A row above the view, all of it (laid out: it is near), grows by several lines.
    let above = (0..shown[0])
        .rev()
        .find(|&i| {
            let ui = d.ui.borrow();
            ui.find_text(&row_text(i)).is_some_and(|n| ui.bounds(n).h > 0.0 && ui.bounds(n).y + ui.bounds(n).h < -10.0)
        })
        .expect("a row laid out above the view");
    rows.set(above, format!("{} {}", row_text(above), "grown ".repeat(40)));
    let region = damage(&mut d);
    assert_eq!(shown.iter().map(|&i| screen_y(&d, i)).collect::<Vec<_>>(), ys, "what shows stays");
    let view = Rect::new(0, 0, 300 - 12, 200);
    assert!(region.rects().iter().all(|r| r.intersect(&view).is_empty()), "only the scrollbar repaints: {region:?}");
}

#[test]
fn measuring_reports_the_laid_out_size() {
    let mut size = None;
    let d = Driver::new(1.0, (800, 600), Theme::default(), |cx| {
        let s = cx.signal((0.0f32, 0.0f32));
        size = Some(s);
        column((text("Measured").measure(s),)).align_start()
    });
    let size = size.unwrap();
    let b = d.ui.borrow().bounds(node(&d, "Measured"));
    assert!(b.w > 0.0 && b.h > 0.0);
    assert_eq!(size.get(), (b.w, b.h));
}

#[test]
fn measuring_costs_at_most_one_more_pass() {
    let mut handles = None;
    let mut d = Driver::new(1.0, (800, 600), Theme::default(), |cx| {
        let words = cx.signal("short".to_owned());
        let measured = cx.signal((0.0f32, 0.0f32));
        // Bound directly: `cx.animated` would take the new height on the next frame.
        let height = move || measured.get().1;
        handles = Some(words);
        column((
            column((text(move || words.get()).measure(measured),)).height(height).clip(),
        ))
        .width(120.0)
    });
    let words = handles.unwrap();
    d.ui.borrow_mut().take_visits();
    words.set("a much longer text that wraps onto lines".to_owned());
    d.update();
    assert_eq!(d.ui.borrow_mut().take_visits().passes, 2, "the change, then the height it measured");
    let t = node(&d, "a much longer text that wraps onto lines");
    let (text_h, clip_h) = {
        let ui = d.ui.borrow();
        (ui.bounds(t).h, ui.bounds(ui.parent(t).unwrap()).h)
    };
    assert!(text_h > 30.0, "wrapped: {text_h}");
    assert_eq!(clip_h, text_h, "the clip box took the measured height");
    d.update();
    assert_eq!(d.ui.borrow_mut().take_visits().passes, 0);
}

// Styled text and links.

pub(crate) fn rich_driver(spans: Vec<crate::Span>) -> (Driver, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
    let clicked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = clicked.clone();
    let d = Driver::new(1.25, (1000, 800), Theme::default(), move |_| {
        column((crate::rich(spans).on_link(move |t: &str| log.borrow_mut().push(t.to_owned())),)).padding(20.0).align_start()
    });
    d.ui.borrow_mut().take_damage();
    (d, clicked)
}

pub(crate) fn instances(d: &Driver, r: Rect) -> Vec<crate::render::Instance> {
    let mut region = Region::new();
    region.add(r);
    d.ui.borrow().batches(&region).into_iter().flat_map(|b| b.instances).collect()
}

#[test]
fn spans_take_their_own_weight_size_and_colour() {
    let red = crate::rgb(0xff0000);
    let (d, _) = rich_driver(vec![crate::span("a"), crate::span("B").bold().color(red), crate::span("c").size(30.0)]);
    let t = node(&d, "aBc");
    let inst = instances(&d, d.ui.borrow().extent(t));
    let glyphs: Vec<_> = inst.iter().filter(|i| i.params[2] == 1.0).collect();
    assert_eq!(glyphs.len(), 3);
    assert_eq!(glyphs.iter().filter(|g| g.color == red).count(), 1, "the B is red");
    assert!(d.ui.borrow().bounds(t).h >= 30.0, "the 30 px run sets the height");
}

#[test]
fn inline_code_gets_a_background_behind_its_glyphs_and_inside_its_ink() {
    let theme = Theme::default();
    let (d, _) = rich_driver(vec![crate::span("call "), crate::span("f(x)").code(), crate::span(" now")]);
    let t = node(&d, "call f(x) now");
    let e = d.ui.borrow().extent(t);
    let inst = instances(&d, e);
    let bg = inst.iter().position(|i| i.params[2] == 0.0 && i.color == theme.code).expect("a code background");
    let r = inst[bg].bounds();
    assert_eq!(e.union(&r), e, "the extent holds the background");
    let inside: Vec<usize> = inst.iter().enumerate().filter(|(_, i)| i.params[2] == 1.0 && r.union(&i.bounds()) == r).map(|(n, _)| n).collect();
    assert_eq!(inside.len(), 4, "the four glyphs of f(x) sit on it");
    assert!(inside.iter().all(|&n| n > bg), "drawn under them");
}

pub(crate) fn link_driver() -> (Driver, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
    rich_driver(vec![crate::span("see "), crate::span("the docs").link("https://example.com"), crate::span(" for more")])
}

pub(crate) fn underlines(d: &Driver, link: crate::LRect) -> usize {
    let theme = Theme::default();
    let r = crate::LRect::new(link.x, link.y, link.w, link.h + 6.0).cover(1.25);
    instances(d, r).iter().filter(|i| i.params[2] == 0.0 && i.color == theme.link && i.bounds().height() <= 3).count()
}

#[test]
fn hovering_a_link_underlines_it_and_damages_only_the_link() {
    let (mut d, _) = link_driver();
    let t = node(&d, "see the docs for more");
    let links = d.ui.borrow().link_bounds(t);
    assert_eq!(links.len(), 1);
    let l = links[0];
    assert_eq!(underlines(&d, l), 0);
    d.pointer_move(l.x + l.w / 2.0, l.y + l.h / 2.0);
    let region = damage(&mut d);
    let allowed = crate::LRect::new(l.x, l.y, l.w, l.h + 6.0).cover(1.25).outset(2);
    assert!(!region.rects().is_empty());
    for r in region.rects() {
        assert_eq!(allowed.union(r), allowed, "damage {r:?} is within the link {allowed:?}");
    }
    assert_eq!(underlines(&d, l), 1);
    d.pointer_move(5.0, 5.0);
    d.update();
    assert_eq!(underlines(&d, l), 0);
}

#[test]
fn clicking_a_link_calls_on_link_with_its_target() {
    let (mut d, clicked) = link_driver();
    let t = node(&d, "see the docs for more");
    let l = d.ui.borrow().link_bounds(t)[0];
    d.pointer_move(l.x + l.w / 2.0, l.y + l.h / 2.0);
    d.press();
    d.release();
    d.update();
    assert_eq!(*clicked.borrow(), ["https://example.com"]);
    d.press();
    d.pointer_move(5.0, 5.0);
    d.release();
    d.update();
    assert_eq!(clicked.borrow().len(), 1, "released elsewhere: no click");
}

#[test]
fn a_link_in_a_scrolled_list_is_found_under_the_pointer() {
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |_| {
        let rows = Rows::new(0..60);
        column((scroll(for_rows(rows, |r: Signal<u32>| {
            let i = r.get();
            if i == 30 { AnyView::new(crate::rich(vec![crate::span("row 30 "), crate::span("link").link("x")])) } else { AnyView::new(text(format!("row {i}"))) }
        }))
        .grow(1.0),))
        .height(300.0)
    });
    d.pointer_move(100.0, 100.0);
    for _ in 0..40 {
        d.scroll(20.0);
        d.update();
        // Made when it comes near the view.
        let Some(t) = d.ui.borrow().find_text("row 30 link") else { continue };
        let b = d.ui.borrow().bounds(t);
        if b.h > 0.0 && b.y > 50.0 && b.y < 200.0 {
            break;
        }
    }
    let t = node(&d, "row 30 link");
    let l = d.ui.borrow().link_bounds(t)[0];
    assert!(l.y > 0.0 && l.y < 300.0, "in view: {l:?}");
    d.pointer_move(l.x + l.w / 2.0, l.y + l.h / 2.0);
    d.update();
    assert_eq!(d.ui.borrow().hovered_link(), Some((t, 1)));
}

#[test]
fn text_uses_the_theme_font_and_line_height() {
    let theme = Theme::new(crate::rgb(0x3b82f6), true, "DejaVu Sans", "");
    let d = Driver::new(1.0, (400, 300), theme, |_| column((text("one\ntwo"),)).align_start());
    let b = d.ui.borrow().bounds(node(&d, "one\ntwo"));
    assert_eq!(b.h, 48.0, "two lines of 24");
}

// Cursor shapes.

#[test]
fn the_cursor_follows_the_view_under_the_pointer() {
    use crate::CursorShape;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |_| {
        row((text("selectable").cursor(CursorShape::Text), column((text("inside"),)).width(100.0).height(40.0).cursor(CursorShape::Pointer))).align_start()
    });
    point_at(&mut d, "selectable");
    assert_eq!(d.cursor(), CursorShape::Text);
    point_at(&mut d, "inside");
    assert_eq!(d.cursor(), CursorShape::Pointer, "the nearest view that says");
    d.pointer_move(300.0, 250.0);
    assert_eq!(d.cursor(), CursorShape::Default);
}

#[test]
fn a_link_shows_the_pointer() {
    let (mut d, _) = link_driver();
    let t = node(&d, "see the docs for more");
    let l = d.ui.borrow().link_bounds(t)[0];
    d.pointer_move(l.x - 30.0, l.y + l.h / 2.0);
    assert_eq!(d.cursor(), crate::CursorShape::Default);
    d.pointer_move(l.x + l.w / 2.0, l.y + l.h / 2.0);
    assert_eq!(d.cursor(), crate::CursorShape::Pointer);
}

#[test]
fn the_cursor_is_set_only_when_it_changes() {
    use crate::CursorShape::*;
    let mut last = None;
    assert_eq!(crate::app::cursor_change(&mut last, Default), Some(Default), "the first is set");
    assert_eq!(crate::app::cursor_change(&mut last, Default), None);
    assert_eq!(crate::app::cursor_change(&mut last, Text), Some(Text));
    assert_eq!(crate::app::cursor_change(&mut last, Text), None);
}

#[test]
fn a_view_reports_hover_and_press() {
    let mut sigs = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let (h, p) = (cx.signal(false), cx.signal(false));
        sigs = Some((h, p));
        column((column((text("press me"),)).hovered(h).pressed(p),)).align_start()
    });
    let (h, p) = sigs.unwrap();
    point_at(&mut d, "press me");
    assert!(h.get() && !p.get());
    d.press();
    assert!(p.get());
    d.release();
    assert!(!p.get());
    d.pointer_move(390.0, 290.0);
    assert!(!h.get());
}

#[test]
fn a_view_over_a_link_takes_the_pointer_from_it() {
    let box_clicks = std::rc::Rc::new(std::cell::Cell::new(0));
    let links = std::rc::Rc::new(std::cell::Cell::new(0));
    let (bc, lc) = (box_clicks.clone(), links.clone());
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), move |_| {
        let cover = column((text("cover"),))
            .layout(|s| {
                s.position = taffy::Position::Absolute;
                s.inset = taffy::Rect { left: taffy::LengthPercentageAuto::length(0.0), top: taffy::LengthPercentageAuto::length(0.0), right: taffy::LengthPercentageAuto::length(0.0), bottom: taffy::LengthPercentageAuto::length(0.0) };
            })
            .on_click(move || bc.set(bc.get() + 1));
        column((crate::rich(vec![crate::span("a "), crate::span("link").link("x"), crate::span(" under a cover")]).on_link(move |_| lc.set(lc.get() + 1)), cover)).align_start()
    });
    let t = node(&d, "a link under a cover");
    let l = d.ui.borrow().link_bounds(t)[0];
    d.pointer_move(l.x + l.w / 2.0, l.y + l.h / 2.0);
    assert_eq!(d.ui.borrow().hovered_link(), None, "covered");
    assert_eq!(d.cursor(), crate::CursorShape::Default);
    d.press();
    d.release();
    d.update();
    assert_eq!((box_clicks.get(), links.get()), (1, 0), "the cover takes the click");
}

#[test]
fn appending_to_a_paragraph_with_code_damages_only_the_end() {
    let words: String = (0..80).map(|i| format!("word{i} ")).collect();
    let mut handle = None;
    let mut d = Driver::new(1.0, (800, 600), Theme::default(), |cx| {
        let tail = cx.signal(String::new());
        handle = Some(tail);
        let words = words.clone();
        column((crate::rich(move || vec![crate::span("call "), crate::span("f(x)").code(), crate::span(format!(" {words}{}", tail.get())).strike()]).max_width(500.0),)).align_start()
    });
    d.ui.borrow_mut().take_damage();
    let t = node(&d, &format!("call f(x) {words}"));
    handle.unwrap().set("z".to_owned());
    let region = damage(&mut d);
    let b = d.ui.borrow().bounds(t);
    // The new glyph, and the last line's strike, which grew: nothing above the last line.
    let last_line = b.y + b.h - 24.0;
    assert!(!region.rects().is_empty());
    for r in region.rects() {
        assert!(r.y0 as f32 >= last_line - 1.0, "{r:?} reaches above the last line ({last_line}) of {b:?}");
    }
}

#[test]
fn changing_a_text_under_a_hovered_link_takes_its_underline_away() {
    let mut handle = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let prefix = cx.signal(String::new());
        handle = Some(prefix);
        column((crate::rich(move || vec![crate::span(format!("{}see ", prefix.get())), crate::span("the docs").link("x"), crate::span(" more")]),)).align_start()
    });
    let t = node(&d, "see the docs more");
    let l = d.ui.borrow().link_bounds(t)[0];
    d.pointer_move(l.x + l.w / 2.0, l.y + l.h / 2.0);
    d.update();
    assert_eq!(underlines(&d, l), 1);
    d.ui.borrow_mut().take_damage();
    handle.unwrap().set("aaa ".to_owned());
    let region = damage(&mut d);
    let under = crate::LRect::new(l.x, l.y + l.h - 3.0, l.w, 4.0).cover(1.0);
    assert!(region.rects().iter().any(|r| r.union(&under) == *r || r.intersects(&under)), "the old underline is repainted: {:?}", region.rects());
    assert_eq!(d.ui.borrow().hovered_link(), None, "the change drops the hover");
    assert_eq!(underlines(&d, l), 0);
}

#[test]
fn watching_a_buttons_press_keeps_its_own_tint() {
    let mut sig = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let p = cx.signal(false);
        sig = Some(p);
        column((button("Send").pressed(p),)).align_start()
    });
    let p = sig.unwrap();
    let label = node(&d, "Send");
    let b = d.ui.borrow().parent(label).unwrap();
    let rest = d.ui.borrow().background_of(b);
    point_at(&mut d, "Send");
    d.update();
    settle(&mut d, Instant::now());
    let hovered = d.ui.borrow().background_of(b);
    assert_ne!(hovered, rest, "it still tints on hover");
    d.press();
    d.update();
    assert!(p.get(), "the watcher hears the press");
    assert_ne!(d.ui.borrow().background_of(b), hovered, "and the button still darkens");
}

// Keys.

pub(crate) type Log = std::rc::Rc<std::cell::RefCell<Vec<String>>>;

/// A column logging "outer", holding a field logging "inner" (handling the key if `inner_takes`),
/// and a window handler logging "window".
pub(crate) fn key_driver(inner_takes: bool) -> (Driver, Log) {
    let log: Log = Default::default();
    let (l1, l2, l3) = (log.clone(), log.clone(), log.clone());
    let d = Driver::new(1.0, (600, 400), Theme::default(), move |cx| {
        cx.on_key(move |_| {
            l3.borrow_mut().push("window".into());
            true
        });
        column((
            text_input().placeholder("field").on_key(move |_| {
                l1.borrow_mut().push("inner".into());
                inner_takes
            }),
            text("elsewhere"),
        ))
        .on_key(move |_| {
            l2.borrow_mut().push("outer".into());
            false
        })
        .padding(20.0)
        .align_start()
    });
    (d, log)
}

#[test]
fn a_key_goes_to_the_focused_view_then_its_ancestors_then_the_window() {
    let (mut d, log) = key_driver(false);
    click(&mut d, "field");
    assert!(d.key(&KeyEvent::key(Key::Enter)));
    assert_eq!(*log.borrow(), ["inner", "outer", "window"]);
    let (mut d, log) = key_driver(true);
    click(&mut d, "field");
    assert!(d.key(&KeyEvent::key(Key::Enter)));
    assert_eq!(*log.borrow(), ["inner"]);
}

#[test]
fn without_focus_a_key_goes_to_the_window_only() {
    let (mut d, log) = key_driver(false);
    assert!(d.key(&KeyEvent::typed("a")));
    assert_eq!(*log.borrow(), ["window"]);
}

#[test]
fn a_held_key_repeats_after_the_delay_at_the_rate_and_stops_on_release() {
    let (mut d, log) = key_driver(true);
    click(&mut d, "field");
    d.keyboard_focus(false);
    d.keyboard_focus(true);
    // The caret's blink is a timer too: measure the repeat alone, the window unfocused for it.
    d.set_key_repeat(25, Duration::from_millis(600));
    let t0 = Instant::now();
    d.key_down(30, KeyEvent::typed("a"), true, t0);
    assert_eq!(log.borrow().len(), 1, "the press itself");
    let repeat = |d: &Driver| d.next_key_repeat();
    assert_eq!(repeat(&d), Some(t0 + Duration::from_millis(600)));
    d.run_timers(t0 + Duration::from_millis(600));
    assert_eq!(log.borrow().len(), 2, "one repeat");
    assert_eq!(repeat(&d), Some(t0 + Duration::from_millis(640)));
    d.key_up(30);
    assert_eq!(repeat(&d), None);
}

#[test]
fn a_repeat_is_marked_as_one() {
    let seen: std::rc::Rc<std::cell::RefCell<Vec<bool>>> = Default::default();
    let s = seen.clone();
    let mut d = Driver::new(1.0, (300, 200), Theme::default(), move |cx| {
        cx.on_key(move |k| {
            s.borrow_mut().push(k.repeat);
            true
        });
        column((text("x"),))
    });
    d.set_key_repeat(10, Duration::from_millis(100));
    let t0 = Instant::now();
    d.key_down(30, KeyEvent::typed("a"), true, t0);
    d.run_timers(t0 + Duration::from_millis(100));
    assert_eq!(*seen.borrow(), [false, true]);
}

#[test]
fn losing_the_keyboard_stops_a_repeat_and_the_caret() {
    let (mut d, _) = key_driver(true);
    click(&mut d, "field");
    assert!(d.next_deadline().is_some(), "the caret blinks");
    d.set_key_repeat(25, Duration::from_millis(600));
    d.key_down(30, KeyEvent::typed("a"), true, Instant::now());
    d.keyboard_focus(false);
    d.update();
    assert_eq!(d.next_deadline(), None, "no repeat, no blink");
    d.keyboard_focus(true);
    d.update();
    assert!(d.next_deadline().is_some(), "the caret blinks again");
    assert_eq!(d.next_key_repeat(), None, "the key isn't held any more");
}

#[test]
fn a_key_that_doesnt_repeat_sets_no_timer() {
    let (mut d, _) = key_driver(true);
    d.set_key_repeat(25, Duration::from_millis(600));
    d.key_down(42, KeyEvent::key(Key::Other(0xffe1)), false, Instant::now());
    assert_eq!(d.next_key_repeat(), None);
    assert_eq!(d.next_deadline(), None);
}

// Selecting text.

const FOX: &str = "The quick brown fox jumps";

pub(crate) fn select_driver(zoom: f32) -> Driver {
    let d = Driver::new(1.0, (600, 400), Theme::default(), move |_| column((text(FOX).selectable().scale(zoom), text("elsewhere"))).padding(40.0).gap(40.0).align_start());
    d.ui.borrow_mut().take_damage();
    d
}

/// Where the caret would stand before byte `at` of `text`: the middle of its line there.
pub(crate) fn at_byte(d: &Driver, text: &str, at: usize) -> (f32, f32) {
    let r = d.ui.borrow().position_of(node(d, text), at).unwrap();
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

pub(crate) fn press_at(d: &mut Driver, (x, y): (f32, f32)) {
    d.pointer_move(x, y);
    d.press();
    d.release();
    d.update();
}

pub(crate) fn selection(d: &Driver, text: &str) -> Option<std::ops::Range<usize>> {
    d.ui.borrow().selection(node(d, text))
}

/// The quads of the selection colour painted where `text` is.
pub(crate) fn selection_quads(d: &Driver, text: &str) -> Vec<crate::render::Instance> {
    let soft = Theme::default().accent_soft;
    let e = extent(d, text).outset(8);
    instances(d, e).into_iter().filter(|i| i.color == soft).collect()
}

#[test]
fn dragging_across_selectable_text_selects_it() {
    let mut d = select_driver(1.0);
    let (a, b) = (at_byte(&d, FOX, 4), at_byte(&d, FOX, 15));
    d.pointer_move(a.0, a.1);
    d.press();
    d.pointer_move(b.0, b.1);
    d.release();
    d.update();
    assert_eq!(selection(&d, FOX), Some(4..15));
    assert_eq!(d.ui.borrow().selected_text(node(&d, FOX)).as_deref(), Some("quick brown"));
    assert_eq!(selection_quads(&d, FOX).len(), 1, "one line, one rectangle");
}

#[test]
fn a_double_click_selects_a_word_and_a_triple_click_its_line() {
    let mut d = select_driver(1.0);
    let p = at_byte(&d, FOX, 12);
    press_at(&mut d, p);
    press_at(&mut d, p);
    assert_eq!(selection(&d, FOX), Some(10..15));
    press_at(&mut d, p);
    assert_eq!(selection(&d, FOX), Some(0..FOX.len()));
    press_at(&mut d, p);
    assert_eq!(selection(&d, FOX), Some(12..12), "a fourth starts again");
}

#[test]
fn shift_click_extends_the_selection() {
    let mut d = select_driver(1.0);
    let p = at_byte(&d, FOX, 4);
    press_at(&mut d, p);
    // Far enough in time not to be a double click.
    d.press_at(Instant::now() + Duration::from_secs(1));
    d.release();
    d.modifiers(crate::Mods::SHIFT);
    let b = at_byte(&d, FOX, 15);
    d.pointer_move(b.0, b.1);
    d.press_at(Instant::now() + Duration::from_secs(2));
    d.release();
    d.update();
    assert_eq!(selection(&d, FOX), Some(4..15));
}

#[test]
fn ctrl_a_selects_everything() {
    let mut d = select_driver(1.0);
    let p = at_byte(&d, FOX, 4);
    press_at(&mut d, p);
    assert!(d.key(&KeyEvent::typed("a").ctrl()));
    assert_eq!(selection(&d, FOX), Some(0..FOX.len()));
}

#[test]
fn a_selection_damages_only_its_rectangles() {
    let mut d = select_driver(1.0);
    let p = at_byte(&d, FOX, 4);
    press_at(&mut d, p);
    damage(&mut d);
    let b = at_byte(&d, FOX, 9);
    d.press();
    d.pointer_move(b.0, b.1);
    let region = damage(&mut d);
    let word = d.ui.borrow().position_of(node(&d, FOX), 4).unwrap();
    assert!(!region.is_empty());
    assert!(!touches(&region, extent(&d, "elsewhere")));
    let line = extent(&d, FOX);
    assert!(region.area() < (line.width() * line.height()) as i64 / 2, "a word's width, not the line: {region:?} {word:?}");
}

#[test]
fn a_selection_in_a_scaled_view_is_drawn_scaled() {
    let width = |zoom: f32| {
        let mut d = select_driver(zoom);
        let p = at_byte(&d, FOX, 4);
    press_at(&mut d, p);
        d.key(&KeyEvent::typed("a").ctrl());
        d.update();
        d.ui.borrow_mut().damage_all();
        let q = selection_quads(&d, FOX);
        assert_eq!(q.len(), 1);
        q[0].bounds().width()
    };
    let (one, two) = (width(1.0), width(1.5));
    assert!((two as f32 - one as f32 * 1.5).abs() <= 2.0, "{one} at 1, {two} at 1.5");
}

#[test]
fn losing_the_focus_hides_the_selection() {
    let mut d = select_driver(1.0);
    let p = at_byte(&d, FOX, 4);
    press_at(&mut d, p);
    d.key(&KeyEvent::typed("a").ctrl());
    d.update();
    let sel = selection_quads(&d, FOX)[0].bounds();
    damage(&mut d);
    press_at(&mut d, (590.0, 390.0));
    let region = damage(&mut d);
    assert!(touches(&region, sel), "the selection is repainted away");
    assert!(selection_quads(&d, FOX).is_empty());
}

#[test]
fn selectable_text_shows_the_text_cursor() {
    let mut d = select_driver(1.0);
    point_at(&mut d, FOX);
    assert_eq!(d.cursor(), crate::CursorShape::Text);
}

// Editing.

pub(crate) fn edit_driver(initial: &str, multiline: bool) -> (Driver, Signal<String>, Log) {
    let log: Log = Default::default();
    let l = log.clone();
    let mut value = None;
    let initial = initial.to_owned();
    let mut d = Driver::new(1.0, (600, 400), Theme::default(), |cx| {
        let v = cx.signal(initial);
        value = Some(v);
        cx.on_key(move |k| {
            l.borrow_mut().push(format!("{:?}", k.key));
            true
        });
        let e = if multiline { editor(v).multiline() } else { editor(v) };
        column((e.width(300.0), text("elsewhere"))).padding(40.0).gap(40.0).align_start()
    });
    d.update();
    d.ui.borrow_mut().take_damage();
    (d, value.unwrap(), log)
}

/// Focuses the editor showing `text` and puts its selection at `range`.
pub(crate) fn edit_at(d: &mut Driver, text: &str, range: std::ops::Range<usize>) -> NodeId {
    let id = node(d, text);
    click(d, text);
    d.ui.borrow_mut().set_selection(id, range);
    d.update();
    id
}

pub(crate) fn sel(d: &Driver, id: NodeId) -> std::ops::Range<usize> {
    d.ui.borrow().selection(id).unwrap()
}

pub(crate) fn typed(d: &mut Driver, s: &str) {
    for c in s.chars() {
        d.key(&KeyEvent::typed(&c.to_string()));
    }
    d.update();
}

pub(crate) fn press_key(d: &mut Driver, ev: KeyEvent) {
    d.key(&ev);
    d.update();
}

#[test]
fn typing_inserts_at_the_caret_and_sets_the_value() {
    let (mut d, value, _) = edit_driver("hello world", false);
    let id = edit_at(&mut d, "hello world", 5..5);
    typed(&mut d, ",");
    assert_eq!(value.get_untracked(), "hello, world");
    assert_eq!(sel(&d, id), 6..6);
    assert_eq!(d.ui.borrow().find_text("hello, world"), Some(id));
}

#[test]
fn typing_over_a_selection_replaces_it() {
    let (mut d, value, _) = edit_driver("hello world", false);
    let id = edit_at(&mut d, "hello world", 0..5);
    typed(&mut d, "J");
    assert_eq!(value.get_untracked(), "J world");
    assert_eq!(sel(&d, id), 1..1);
}

#[test]
fn backspace_and_delete_remove_one_character_or_the_selection() {
    let start = "hé👍🏽x";
    let (mut d, value, _) = edit_driver(start, false);
    let thumb = start.find('x').unwrap();
    let id = edit_at(&mut d, start, thumb..thumb);
    press_key(&mut d, KeyEvent::key(Key::Backspace));
    assert_eq!(value.get_untracked(), "héx", "the emoji and its modifier as one");
    press_key(&mut d, KeyEvent::key(Key::Backspace));
    assert_eq!(value.get_untracked(), "hx");
    assert_eq!(sel(&d, id), 1..1);
    press_key(&mut d, KeyEvent::key(Key::Delete));
    assert_eq!(value.get_untracked(), "h");
    d.ui.borrow_mut().set_selection(id, 0..1);
    press_key(&mut d, KeyEvent::key(Key::Delete));
    assert_eq!(value.get_untracked(), "");
}

#[test]
fn ctrl_backspace_removes_a_word() {
    let (mut d, value, _) = edit_driver("hello brave world", false);
    edit_at(&mut d, "hello brave world", 17..17);
    press_key(&mut d, KeyEvent::key(Key::Backspace).ctrl());
    assert_eq!(value.get_untracked(), "hello brave ");
}

#[test]
fn arrows_move_by_character_and_ctrl_arrows_by_word() {
    let (mut d, _, _) = edit_driver("hello brave world", false);
    let id = edit_at(&mut d, "hello brave world", 0..0);
    press_key(&mut d, KeyEvent::key(Key::Right));
    assert_eq!(sel(&d, id), 1..1);
    press_key(&mut d, KeyEvent::key(Key::Right).ctrl());
    let word_end = sel(&d, id).start;
    assert!(word_end == 5 || word_end == 6, "past the first word: {word_end}");
    press_key(&mut d, KeyEvent::key(Key::Left).ctrl());
    assert_eq!(sel(&d, id), 0..0);
    press_key(&mut d, KeyEvent::key(Key::Left));
    assert_eq!(sel(&d, id), 0..0, "at the start it stays");
}

#[test]
fn shift_arrows_extend_and_plain_arrows_collapse() {
    let (mut d, _, _) = edit_driver("hello world", false);
    let id = edit_at(&mut d, "hello world", 0..0);
    press_key(&mut d, KeyEvent::key(Key::Right).shift());
    press_key(&mut d, KeyEvent::key(Key::Right).shift());
    assert_eq!(sel(&d, id), 0..2);
    press_key(&mut d, KeyEvent::key(Key::Left));
    assert_eq!(sel(&d, id), 0..0);
    press_key(&mut d, KeyEvent::key(Key::Right).shift());
    press_key(&mut d, KeyEvent::key(Key::Right).shift());
    press_key(&mut d, KeyEvent::key(Key::Right));
    assert_eq!(sel(&d, id), 2..2);
}

#[test]
fn up_and_down_move_between_lines_of_a_multiline_editor() {
    let (mut d, _, log) = edit_driver("ab\ncd", true);
    let id = edit_at(&mut d, "ab\ncd", 1..1);
    press_key(&mut d, KeyEvent::key(Key::Down));
    assert_eq!(sel(&d, id), 4..4);
    press_key(&mut d, KeyEvent::key(Key::Up));
    assert_eq!(sel(&d, id), 1..1);
    assert!(log.borrow().is_empty(), "the editor used them");
}

#[test]
fn enter_breaks_the_line_only_when_multiline() {
    let (mut d, value, log) = edit_driver("ab", false);
    edit_at(&mut d, "ab", 1..1);
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert_eq!(value.get_untracked(), "ab");
    assert_eq!(*log.borrow(), ["Enter"], "the window's handler had it");
    let (mut d, value, log) = edit_driver("ab", true);
    edit_at(&mut d, "ab", 1..1);
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert_eq!(value.get_untracked(), "a\nb");
    assert!(log.borrow().is_empty());
}

#[test]
fn home_and_end_go_to_the_line_ends() {
    let (mut d, _, _) = edit_driver("ab\ncd", true);
    let id = edit_at(&mut d, "ab\ncd", 4..4);
    press_key(&mut d, KeyEvent::key(Key::Home));
    assert_eq!(sel(&d, id), 3..3);
    press_key(&mut d, KeyEvent::key(Key::End));
    assert_eq!(sel(&d, id), 5..5);
    press_key(&mut d, KeyEvent::key(Key::Home).ctrl());
    assert_eq!(sel(&d, id), 0..0);
    press_key(&mut d, KeyEvent::key(Key::End).ctrl().shift());
    assert_eq!(sel(&d, id), 0..5);
}

#[test]
fn setting_the_value_from_outside_replaces_the_text_and_clamps_the_caret() {
    let (mut d, value, _) = edit_driver("hello world", false);
    let id = edit_at(&mut d, "hello world", 11..11);
    value.set("hi".to_owned());
    d.update();
    assert_eq!(d.ui.borrow().find_text("hi"), Some(id));
    assert_eq!(sel(&d, id), 2..2);
    typed(&mut d, "!");
    assert_eq!(value.get_untracked(), "hi!");
}

#[test]
fn a_typed_key_damages_the_changed_glyphs_and_the_caret_not_the_window() {
    let (mut d, _, _) = edit_driver("hello world", false);
    edit_at(&mut d, "hello world", 11..11);
    damage(&mut d);
    let before = extent(&d, "hello world");
    typed(&mut d, "s");
    let region = damage(&mut d);
    assert!(!region.is_empty());
    assert!(!touches(&region, extent(&d, "elsewhere")));
    assert!(region.area() < before.area() / 3, "a letter and the caret: {region:?} of {before:?}");
}

#[test]
fn a_blink_damages_only_the_caret() {
    let (mut d, _, _) = edit_driver("hello world", false);
    edit_at(&mut d, "hello world", 3..3);
    damage(&mut d);
    let at = d.next_deadline().expect("the caret blinks");
    d.run_timers(at);
    let region = damage(&mut d);
    assert!(!region.is_empty(), "the caret went");
    assert!(region.area() <= 3 * 30, "a caret's sliver: {region:?}");
}

#[test]
fn an_unfocused_editor_runs_no_timer() {
    let (d, _, _) = edit_driver("hello world", false);
    assert_eq!(d.next_deadline(), None);
}

#[test]
fn two_keys_in_one_batch_both_land() {
    let (mut d, value, _) = edit_driver("x", false);
    edit_at(&mut d, "x", 1..1);
    d.key(&KeyEvent::typed("a"));
    d.key(&KeyEvent::typed("b"));
    d.key(&KeyEvent::key(Key::Left));
    d.key(&KeyEvent::typed("c"));
    d.update();
    assert_eq!(value.get_untracked(), "xacb");
}

#[test]
fn the_caret_is_drawn_while_focused() {
    let (mut d, _, _) = edit_driver("hello world", false);
    edit_at(&mut d, "hello world", 3..3);
    let accent = Theme::default().accent;
    let e = extent(&d, "hello world").outset(4);
    let carets: Vec<_> = instances(&d, e).into_iter().filter(|i| i.color == accent).collect();
    assert_eq!(carets.len(), 1);
    let r = d.ui.borrow().caret_rect(node(&d, "hello world")).unwrap();
    let at3 = d.ui.borrow().position_of(node(&d, "hello world"), 3).unwrap();
    assert!((r.x - at3.x).abs() < 1.0);
}

// The styling hook.

/// Bold between pairs of `**`, the stars themselves symbols, as Kapelle's runs mark them.
pub(crate) fn bold_runs(text: &str) -> Vec<crate::style::StyleRun> {
    use crate::style::{STRONG, SYMBOL, StyleRun};
    let stars: Vec<usize> = text.match_indices("**").map(|(i, _)| i).collect();
    let mut runs = Vec::new();
    for pair in stars.chunks(2) {
        if let [a, b] = *pair {
            runs.push(StyleRun { range: a..a + 2, flags: STRONG | SYMBOL });
            runs.push(StyleRun { range: a + 2..b, flags: STRONG });
            runs.push(StyleRun { range: b..b + 2, flags: STRONG | SYMBOL });
        } else if let [a] = *pair {
            runs.push(StyleRun { range: a..a + 2, flags: SYMBOL });
        }
    }
    runs
}

pub(crate) fn styled_driver(initial: &str) -> (Driver, Signal<String>, std::rc::Rc<std::cell::Cell<usize>>) {
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let c = calls.clone();
    let mut value = None;
    let initial = initial.to_owned();
    let mut d = Driver::new(1.0, (600, 400), Theme::default(), |cx| {
        let v = cx.signal(initial);
        value = Some(v);
        let e = editor(v).multiline().styling(move |t| {
            c.set(c.get() + 1);
            bold_runs(t)
        });
        column((e.width(300.0),)).padding(40.0).align_start()
    });
    d.update();
    (d, value.unwrap(), calls)
}

pub(crate) fn glyph_colors(d: &Driver, id: NodeId) -> Vec<crate::Color> {
    d.ui.borrow().text_glyphs(id).iter().map(|g| g.color).collect()
}

#[test]
fn symbols_off_the_caret_line_are_hidden_and_shown_dimmed_on_it() {
    let (mut d, _, _) = styled_driver("**a**\nb");
    let id = edit_at(&mut d, "**a**\nb", 7..7);
    assert_eq!(glyph_colors(&d, id).len(), 2, "a and b; the stars hidden");
    press_key(&mut d, KeyEvent::key(Key::Home).ctrl());
    let theme = Theme::default();
    let colors = glyph_colors(&d, id);
    assert_eq!(colors.len(), 6, "the stars show on the caret's line");
    assert_eq!(colors.iter().filter(|c| **c == theme.text_faint).count(), 4, "dimmed");
}

#[test]
fn a_line_of_symbols_alone_shows_them_dimmed() {
    let (mut d, _, _) = styled_driver("**\nb");
    let id = edit_at(&mut d, "**\nb", 4..4);
    assert_eq!(glyph_colors(&d, id).len(), 3, "the stars aren't hidden: their line would vanish");
}

#[test]
fn the_hook_runs_once_per_text_change_not_per_caret_move() {
    let (mut d, _, calls) = styled_driver("**a**\nb");
    let id = edit_at(&mut d, "**a**\nb", 7..7);
    let after_build = calls.get();
    assert_eq!(after_build, 1);
    press_key(&mut d, KeyEvent::key(Key::Home).ctrl());
    press_key(&mut d, KeyEvent::key(Key::End).ctrl());
    assert_eq!(calls.get(), 1, "moving restyles from the runs it has");
    typed(&mut d, "c");
    assert_eq!(calls.get(), 2);
    assert_eq!(sel(&d, id), 8..8);
}

#[test]
fn moving_within_a_line_restyles_nothing() {
    let (mut d, _, _) = styled_driver("**a** x\nb");
    edit_at(&mut d, "**a** x\nb", 1..1);
    d.ui.borrow().take_visits();
    press_key(&mut d, KeyEvent::key(Key::Right));
    assert_eq!(d.ui.borrow().take_visits().passes, 0, "no layout: only the caret moved");
}

// Clipboard.

#[test]
fn ctrl_c_copies_the_selection() {
    let (mut d, value, _) = edit_driver("hello world", false);
    edit_at(&mut d, "hello world", 0..5);
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_eq!(d.take_copy().as_deref(), Some("hello"));
    assert_eq!(d.take_copy(), None, "taken");
    assert_eq!(value.get_untracked(), "hello world");
}

#[test]
fn ctrl_c_without_a_selection_goes_on_to_the_window() {
    let (mut d, _, log) = edit_driver("hello world", false);
    edit_at(&mut d, "hello world", 3..3);
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_eq!(d.take_copy(), None);
    assert_eq!(log.borrow().len(), 1);
}

#[test]
fn ctrl_x_copies_and_removes_it() {
    let (mut d, value, _) = edit_driver("hello world", false);
    let id = edit_at(&mut d, "hello world", 5..11);
    press_key(&mut d, KeyEvent::typed("x").ctrl());
    assert_eq!(d.take_copy().as_deref(), Some(" world"));
    assert_eq!(value.get_untracked(), "hello");
    assert_eq!(sel(&d, id), 5..5);
}

#[test]
fn ctrl_v_asks_for_the_clipboard_and_pasting_inserts_it() {
    let (mut d, value, _) = edit_driver("hello world", false);
    let id = edit_at(&mut d, "hello world", 6..6);
    press_key(&mut d, KeyEvent::typed("v").ctrl());
    assert!(d.wants_paste());
    assert!(!d.wants_paste(), "asked once");
    d.paste("big ");
    d.update();
    assert_eq!(value.get_untracked(), "hello big world");
    assert_eq!(sel(&d, id), 10..10);
}

#[test]
fn an_image_pasted_goes_to_what_takes_images_around_the_focused_field() {
    use crate::ViewExt;
    let got: std::rc::Rc<std::cell::RefCell<Vec<(String, Vec<u8>)>>> = Default::default();
    let g = got.clone();
    let mut d = Driver::new(1.0, (600, 400), Theme::default(), move |cx| {
        let v = cx.signal("hello".to_string());
        let g = g.clone();
        column((editor(v).width(300.0).on_paste_image(move |mime, bytes| g.borrow_mut().push((mime.to_string(), bytes))), text("elsewhere"))).padding(40.0).gap(40.0).align_start()
    });
    d.update();
    assert!(!d.paste_takes_images(), "nothing focused");
    edit_at(&mut d, "hello", 5..5);
    press_key(&mut d, KeyEvent::typed("v").ctrl());
    assert!(d.wants_paste());
    assert!(d.paste_takes_images(), "the field takes images");
    d.paste_image("image/png", vec![1, 2, 3]);
    assert_eq!(*got.borrow(), vec![("image/png".to_string(), vec![1, 2, 3])]);
}

#[test]
fn copying_selectable_text_works_without_editing() {
    let mut d = select_driver(1.0);
    let p = at_byte(&d, FOX, 4);
    press_at(&mut d, p);
    press_key(&mut d, KeyEvent::typed("a").ctrl());
    press_key(&mut d, KeyEvent::typed("c").ctrl());
    assert_eq!(d.take_copy().as_deref(), Some(FOX));
    press_key(&mut d, KeyEvent::typed("v").ctrl());
    assert!(!d.wants_paste(), "nothing to paste into");
}

#[test]
fn pasting_into_a_single_line_editor_keeps_one_line() {
    let (mut d, value, _) = edit_driver("", false);
    let id = node(&d, "");
    d.ui.borrow_mut().set_focus(Some(id));
    d.paste("a\nb");
    d.update();
    assert_eq!(value.get_untracked(), "a b");
}

// Popups.

pub(crate) fn popup_driver(spec: crate::Popup) -> (Driver, Signal<bool>, Log) {
    let log: Log = Default::default();
    let l = log.clone();
    let mut open = None;
    let mut d = Driver::new(1.0, (600, 400), Theme::default(), |cx| {
        let o = cx.signal(false);
        open = Some(o);
        let l2 = l.clone();
        column((
            button("Menu").popup(o, spec, move || {
                let l = l.clone();
                column((button("First").on_click(move || l.borrow_mut().push("First".into())), text("Second")))
            }),
            button("Other").on_click(move || l2.borrow_mut().push("Other".into())),
            text("elsewhere"),
        ))
        .padding(20.0)
        .gap(20.0)
        .align_start()
    });
    d.update();
    d.ui.borrow_mut().take_damage();
    (d, open.unwrap(), log)
}

/// Runs frames and timers from `from` for `ms` milliseconds.
pub(crate) fn run_for(d: &mut Driver, from: Instant, ms: u64) {
    for i in 0..=ms / 8 {
        let at = from + Duration::from_millis(i * 8);
        d.run_timers(at);
        d.animate(at);
        d.update();
    }
}

pub(crate) fn open_popup(d: &mut Driver, open: Signal<bool>) -> NodeId {
    open.set(true);
    d.update();
    let popups = d.ui.borrow().popups();
    assert_eq!(popups.len(), 1);
    popups[0]
}

/// The popup's root: its card's place and size, unscaled by its animation.
pub(crate) fn card_of(d: &Driver, text: &str) -> NodeId {
    let ui = d.ui.borrow();
    let mut at = node(d, text);
    while let Some(p) = ui.parent(at) {
        at = p;
    }
    at
}

pub(crate) fn anchor_box(d: &Driver) -> crate::LRect {
    let ui = d.ui.borrow();
    ui.bounds(ui.parent(node(d, "Menu")).unwrap())
}

#[test]
fn opening_a_popup_builds_its_content_below_its_anchor() {
    let (mut d, open, _) = popup_driver(crate::Popup::below().gap(4.0));
    assert!(d.ui.borrow().popups().is_empty());
    open_popup(&mut d, open);
    let anchor = anchor_box(&d);
    let card = d.ui.borrow().bounds(card_of(&d, "Second"));
    assert_eq!(card.x, anchor.x);
    assert_eq!(card.y, anchor.y + anchor.h + 4.0);
    assert!(d.ui.borrow_mut().take_damage().is_empty(), "the window repaints nothing");
}

#[test]
fn a_popup_paints_into_its_own_surface_only() {
    let (mut d, open, _) = popup_driver(crate::Popup::below());
    let p = open_popup(&mut d, open);
    let damage = d.ui.borrow_mut().take_layer_damage(p);
    assert!(!damage.is_empty());
    let info = d.ui.borrow().layer_info(p).unwrap();
    let whole = crate::damage::Region::from_rect(Rect::new(0, 0, info.buffer.0 as i32, info.buffer.1 as i32));
    let batches = d.ui.borrow().batches_for(Some(p), &whole);
    assert!(batches.iter().any(|b| !b.instances.is_empty()));
}

#[test]
fn a_popup_is_as_large_as_its_content_with_room_for_its_shadow() {
    let (mut d, open, _) = popup_driver(crate::Popup::below());
    let p = open_popup(&mut d, open);
    let info = d.ui.borrow().popup_info(p).unwrap();
    let card = d.ui.borrow().bounds(card_of(&d, "Second"));
    assert_eq!(info.size, (card.w.ceil() as i32, card.h.ceil() as i32));
    let first = d.ui.borrow().bounds(d.ui.borrow().parent(node(&d, "First")).unwrap());
    assert!(card.w >= first.w);
    let float = Theme::default().shadow_float;
    assert!(info.margin as f32 >= 3.0 * float.blur + float.offset.1.abs(), "{info:?}");
}

#[test]
fn the_pointer_in_a_popup_reaches_its_views() {
    let (mut d, open, log) = popup_driver(crate::Popup::below());
    let p = open_popup(&mut d, open);
    d.pointer_surface(Some(p));
    click(&mut d, "First");
    assert_eq!(*log.borrow(), ["First"]);
}

#[test]
fn closing_fades_then_removes_it_and_disposes_its_content() {
    let (mut d, open, _) = popup_driver(crate::Popup::below());
    let before = reactive::counts();
    let t0 = Instant::now();
    let p = open_popup(&mut d, open);
    run_for(&mut d, t0, 600);
    open.set(false);
    d.update();
    assert_eq!(d.ui.borrow().popups(), [p], "fading out");
    run_for(&mut d, Instant::now(), 300);
    assert!(d.ui.borrow().popups().is_empty());
    assert_eq!(d.ui.borrow_mut().take_removed_layers(), [p], "its surface is to go");
    assert_eq!(d.ui.borrow().find_text("Second"), None);
    assert_eq!(reactive::counts(), before, "everything it made is gone");
}

#[test]
fn reopening_while_it_fades_keeps_it() {
    let (mut d, open, _) = popup_driver(crate::Popup::below());
    let p = open_popup(&mut d, open);
    run_for(&mut d, Instant::now(), 600);
    open.set(false);
    d.update();
    open.set(true);
    d.update();
    run_for(&mut d, Instant::now(), 300);
    assert_eq!(d.ui.borrow().popups(), [p]);
}

#[test]
fn a_dismissed_popup_sets_open_false() {
    let (mut d, open, _) = popup_driver(crate::Popup::below().grab());
    let p = open_popup(&mut d, open);
    d.popup_dismissed(p);
    assert!(!open.get_untracked());
}

#[test]
fn escape_dismisses_a_grabbed_popup_only() {
    let (mut d, open, _) = popup_driver(crate::Popup::below().grab());
    open_popup(&mut d, open);
    assert!(d.key(&KeyEvent::key(Key::Escape)));
    assert!(!open.get_untracked());
    let (mut d, open, _) = popup_driver(crate::Popup::below());
    open_popup(&mut d, open);
    assert!(!d.key(&KeyEvent::key(Key::Escape)));
    assert!(open.get_untracked());
}

#[test]
fn removing_the_anchor_closes_the_popup() {
    let (mut d, open, _) = popup_driver(crate::Popup::below());
    open_popup(&mut d, open);
    let anchor = d.ui.borrow().parent(node(&d, "Menu")).unwrap();
    d.ui.borrow_mut().remove(anchor);
    d.update();
    assert!(!open.get_untracked());
}

#[test]
fn a_configured_position_moves_the_card_and_repaints_nothing() {
    let (mut d, open, _) = popup_driver(crate::Popup::below());
    let p = open_popup(&mut d, open);
    run_for(&mut d, Instant::now(), 600);
    d.ui.borrow_mut().take_layer_damage(p);
    d.ui.borrow_mut().take_damage();
    d.ui.borrow_mut().popup_configured(p, 300, 200);
    d.update();
    let card = d.ui.borrow().bounds(card_of(&d, "Second"));
    assert_eq!((card.x, card.y), (300.0, 200.0));
    assert!(d.ui.borrow_mut().take_layer_damage(p).is_empty());
    assert!(d.ui.borrow_mut().take_damage().is_empty());
}

#[test]
fn an_idle_open_popup_wants_no_frames() {
    let (mut d, open, _) = popup_driver(crate::Popup::below());
    open_popup(&mut d, open);
    run_for(&mut d, Instant::now(), 800);
    assert!(!d.animating());
    assert_eq!(d.next_deadline(), None);
}

// The text field.

#[test]
fn the_text_input_types_and_hides_its_placeholder() {
    let mut value = None;
    let mut d = Driver::new(1.0, (600, 400), Theme::default(), |cx| {
        let v = cx.signal(String::new());
        value = Some(v);
        column((text_input().value(v).placeholder("Say something"),)).padding(20.0).align_start()
    });
    d.update();
    let value = value.unwrap();
    // Its padding, left of the text: the click still lands in the field.
    let b = d.ui.borrow().bounds(node(&d, "Say something"));
    d.pointer_move(b.x - 6.0, b.y + b.h / 2.0);
    d.press();
    d.release();
    d.update();
    typed(&mut d, "hi");
    assert_eq!(value.get_untracked(), "hi");
    assert!(!d.ui.borrow().is_shown(node(&d, "Say something")), "the placeholder hides");
    assert_eq!(d.cursor(), crate::CursorShape::Text);
}

/// Whether `rects` cover all of `r`.
fn covered(r: Rect, rects: &[Rect]) -> bool {
    if r.is_empty() {
        return true;
    }
    let Some((c, rest)) = rects.split_first() else { return false };
    let c = c.intersect(&r);
    if c.is_empty() {
        return covered(r, rest);
    }
    [Rect { y1: c.y0, ..r }, Rect { y0: c.y1, ..r }, Rect { x1: c.x0, y0: c.y0, y1: c.y1, ..r }, Rect { x0: c.x1, y0: c.y0, y1: c.y1, ..r }].iter().all(|&r| covered(r, rest))
}

/// Everything a window of 500x400 shows: each quad, with the pixels of it that show.
fn shown(d: &Driver) -> Vec<(crate::render::Instance, Rect)> {
    let window = Rect::new(0, 0, 500, 400);
    let batches = d.ui.borrow().batches(&Region::from_rect(window));
    let clip = |c: [f32; 4]| Rect { x0: c[0].floor() as i32, y0: c[1].floor() as i32, x1: c[2].ceil() as i32, y1: c[3].ceil() as i32 };
    batches.iter().flat_map(|b| &b.instances).map(|q| (*q, q.bounds().intersect(&clip(q.clip)).intersect(&window))).collect()
}

/// Takes the damage, and checks that it holds every pixel of what shows now and didn't `before`,
/// or did and doesn't.
fn check_damage(mut before: Vec<(crate::render::Instance, Rect)>, d: &Driver, what: &str) {
    let damage = d.ui.borrow_mut().take_damage();
    let mut came = Vec::new();
    for q in shown(d) {
        match before.iter().position(|b| *b == q) {
            Some(i) => {
                before.swap_remove(i);
            }
            None => came.push(q),
        }
    }
    for (q, r) in before.iter().chain(&came) {
        assert!(covered(*r, damage.rects()), "{what}: {r:?} changed, outside {:?}: {q:?}", damage.rects());
    }
}

#[test]
fn whatever_an_edit_of_a_long_text_changes_on_screen_is_damaged() {
    let line = "a **bold** line of the text, some of them long enough to be wrapped where the window ends\nshort\n\n";
    for seed in 0..12u64 {
        let mut n = seed + 1;
        let mut below = |k: usize| {
            n = n.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
            (n >> 33) as usize % k
        };
        let initial = line.repeat(60);
        let mut value = None;
        let mut d = Driver::new(1.0, (500, 400), Theme::default(), |cx| {
            let v = cx.signal(initial.clone());
            value = Some(v);
            let e = editor(v).multiline();
            scroll(if seed % 2 == 0 { e } else { e.styling(bold_runs) })
        });
        d.update();
        let id = node(&d, &initial);
        d.pointer_move(100.0, 100.0);
        if seed % 3 == 0 {
            d.ui.borrow_mut().set_focus(Some(id));
            d.update();
        }
        d.ui.borrow_mut().take_damage();
        for step in 0..60 {
            let before = shown(&d);
            // Several changes may come in one go.
            for _ in 0..1 + below(3) / 2 {
                let text = value.unwrap().get_untracked();
                // Near what shows, or anywhere.
                let at = text.floor_char_boundary(if below(4) > 0 { below(900.min(text.len() + 1)) } else { below(text.len() + 1) });
                match below(8) {
                    0 => d.ui.borrow_mut().edit_replace(id, at..at, "\n"),
                    1 => d.ui.borrow_mut().edit_replace(id, at..at + below(120), ""),
                    2 => d.ui.borrow_mut().edit_replace(id, at..at, "two\nmore **lines**\n"),
                    3 => {
                        d.ui.borrow_mut().undo(id, false);
                    }
                    4 => {
                        d.scroll(below(120) as f32 - 60.0);
                    }
                    5 => value.unwrap().update(|v| v.insert_str(at, "set ")),
                    _ => d.ui.borrow_mut().edit_replace(id, at..at, "x"),
                }
            }
            d.update();
            check_damage(before, &d, &format!("seed {seed}, step {step}"));
        }
    }
}

/// A driver showing the start of 400 numbered lines in an editor, nothing damaged.
fn long_editor() -> (Driver, NodeId, String) {
    let initial: String = (0..400).map(|i| format!("line {i}\n")).collect();
    let mut d = Driver::new(1.0, (500, 400), Theme::default(), |cx| scroll(editor(cx.signal(initial.clone())).multiline()));
    d.update();
    let id = node(&d, &initial);
    d.ui.borrow_mut().take_damage();
    (d, id, initial)
}

#[test]
fn lines_brought_into_view_from_far_below_are_damaged() {
    let (mut d, id, text) = long_editor();
    // All but the first line and the last hundred: what shows now was screens away.
    let far = text.find("line 300").unwrap();
    let before = shown(&d);
    d.ui.borrow_mut().edit_replace(id, 7..far, "");
    d.update();
    check_damage(before, &d, "lines 300 on after line 0");
}

#[test]
fn a_text_changed_while_moved_and_put_back_is_damaged_where_it_shows() {
    let (mut d, id, text) = long_editor();
    // Changed while its far lines show, then back at its start.
    let before = shown(&d);
    d.pointer_move(100.0, 100.0);
    assert!(d.scroll(5000.0));
    d.ui.borrow_mut().edit_replace(id, text.len()..text.len(), "end");
    d.ui.borrow_mut().edit_replace(id, 0..0, "x\n");
    assert!(d.scroll(-5000.0));
    d.update();
    check_damage(before, &d, "every line moved down");
}

/// A code editor of `text` in a window of 500x400, its value and its control.
fn code_driver(text: &str, wrap: bool) -> (Driver, Signal<String>, crate::FieldControl, Signal<bool>) {
    let mut out = None;
    let d = Driver::new(1.0, (500, 400), Theme::default(), |cx| {
        let (v, c, w) = (cx.signal(text.to_owned()), crate::FieldControl::new(), cx.signal(wrap));
        out = Some((v, c.clone(), w));
        column((crate::code_editor(v).control(c).wrap(w).grow(1.0),))
    });
    let (v, c, w) = out.unwrap();
    d.ui.borrow_mut().take_damage();
    (d, v, c, w)
}

/// The numbers a window's line numbers show.
fn numbers(d: &Driver) -> Vec<(i32, u32, bool)> {
    let ui = d.ui.borrow();
    ui.ids().map(|id| ui.numbers_shown(id)).find(|n| !n.is_empty()).unwrap_or_default()
}

#[test]
fn a_code_editor_numbers_the_lines_that_show() {
    let text: String = (1..=300).map(|i| format!("line {i}\n")).collect();
    let (mut d, _, c, _) = code_driver(&text, false);
    let n = numbers(&d);
    assert_eq!((n[0].1, n[0].2, n[1].1), (1, true, 2), "from the first, the caret's marked");
    assert!(n.len() < 30, "only those that show: {}", n.len());
    let line = n[1].0 - n[0].0;
    // Scrolled, they go with their lines.
    d.pointer_move(200.0, 200.0);
    assert!(d.scroll(100.0 * line as f32));
    d.update();
    let m = numbers(&d);
    assert!(m.iter().any(|r| r.1 == 101 && r.0 == n[0].0), "{m:?}");
    assert!(!m.iter().any(|r| r.2), "the caret's line is out of view");
    // A line gone to is marked, and shows with what is around it.
    let at = text.find("line 250").unwrap();
    c.select(at..at);
    d.update();
    let m = numbers(&d);
    let here = m.iter().position(|r| r.2).expect("the caret's line shows");
    assert_eq!(m[here].1, 250);
    assert!(here > 3 && here + 4 < m.len(), "around the middle: {here} of {}", m.len());
}

#[test]
fn a_wrapped_line_has_one_number_and_wrapping_goes_on_and_off() {
    let text = format!("one\n{}\nthree", "many words ".repeat(20));
    let (mut d, _, c, wrap) = code_driver(&text, true);
    let n = numbers(&d);
    assert_eq!(n.iter().map(|r| r.1).collect::<Vec<_>>(), [1, 2, 3]);
    let line = n[1].0 - n[0].0;
    assert!(n[2].0 - n[1].0 >= 3 * line, "the second is several lines tall: {n:?}");
    wrap.set(false);
    d.update();
    let m = numbers(&d);
    assert_eq!(m[2].0 - m[1].0, line, "one line, unwrapped: {m:?}");
    // The caret at its end is brought into view sideways, and back.
    let id = node(&d, &text);
    let end = 4 + "many words ".len() * 20;
    c.select(end..end);
    d.update();
    let r = d.ui.borrow().caret_rect(id).unwrap();
    assert!(r.x > 100.0 && r.x < 500.0, "{r:?}");
    c.select(0..0);
    d.update();
    let r = d.ui.borrow().caret_rect(id).unwrap();
    assert!(r.x > 20.0 && r.x < 100.0, "{r:?}");
    c.select(end..end);
    wrap.set(true);
    d.update();
    let r = d.ui.borrow().caret_rect(id).unwrap();
    assert!(r.x > 20.0 && r.x < 500.0, "wrapped, nothing is off to the side: {r:?}");
}

#[test]
fn page_down_moves_the_caret_by_what_shows() {
    let text = "a line\n".repeat(200);
    let (mut d, _, c, _) = code_driver(&text, false);
    c.select(3..3);
    d.update();
    let shows = numbers(&d).len() as i64;
    let line_of = |at: usize| text[..at].matches('\n').count() as i64;
    d.key(&KeyEvent::key(Key::PageDown));
    d.update();
    let at = c.selection().unwrap();
    assert!(at.is_empty() && (line_of(at.end) - shows).abs() <= 3, "line {} of {shows} shown", line_of(at.end));
    assert_eq!(at.end % 7, 3, "in the same column");
    d.key(&KeyEvent::key(Key::PageDown).shift());
    d.update();
    assert!(c.selection().unwrap().len() > 7 * 10, "Shift selects");
    d.key(&KeyEvent::key(Key::PageUp));
    d.key(&KeyEvent::key(Key::PageUp));
    d.key(&KeyEvent::key(Key::PageUp));
    d.update();
    assert_eq!(c.selection().unwrap(), 0..0, "past the first line, its start");
    for _ in 0..40 {
        d.key(&KeyEvent::key(Key::PageDown));
    }
    d.update();
    assert_eq!(c.selection().unwrap(), text.len()..text.len());
}

/// The bounds of what shows in `color`.
fn tinted(d: &Driver, color: [f32; 4]) -> Vec<Rect> {
    shown(d).into_iter().filter(|(q, _)| q.color == color).map(|(_, r)| r).collect()
}

#[test]
fn a_code_editors_tints_follow_what_they_are_given() {
    const TINT: [f32; 4] = [0.25, 0.5, 0.125, 1.0];
    let line = |first| crate::LineTint { first, count: 1, color: TINT };
    let mut tints = None;
    let mut d = Driver::new(1.0, (500, 400), Theme::default(), |cx| {
        let s = cx.signal(vec![line(1)]);
        tints = Some(s);
        column((crate::code_editor(cx.signal("a\nb\nc".to_owned())).tints(s).grow(1.0),))
    });
    let tints = tints.unwrap();
    d.ui.borrow_mut().take_damage();
    let n = numbers(&d);
    assert_eq!(tinted(&d, TINT).iter().map(|r| r.y0).collect::<Vec<_>>(), [n[1].0], "level with line 2");
    for (given, at) in [(vec![line(2)], vec![n[2].0]), (Vec::new(), Vec::new())] {
        let before = shown(&d);
        tints.set(given);
        d.update();
        assert_eq!(tinted(&d, TINT).iter().map(|r| r.y0).collect::<Vec<_>>(), at);
        check_damage(before, &d, "tints changed");
    }
}

#[test]
fn a_code_blocks_tint_goes_across_its_box() {
    const TINT: [f32; 4] = [0.25, 0.5, 0.125, 1.0];
    let d = Driver::new(1.0, (500, 400), Theme::default(), |_| column((crate::code_block("a\nb").bare().tints(vec![crate::LineTint { first: 0, count: 1, color: TINT }]),)));
    let r = tinted(&d, TINT)[0];
    assert_eq!((r.x0, r.x1), (0, 500));
}

#[test]
fn tab_and_enter_indent_and_are_undone_in_a_step() {
    let (mut d, v, c, _) = code_driver("a\nb", false);
    c.select(0..3);
    d.update();
    d.key(&KeyEvent::key(Key::Tab));
    d.update();
    assert_eq!(v.get_untracked(), "    a\n    b");
    d.key(&KeyEvent::key(Key::Tab).shift());
    assert_eq!(v.get_untracked(), "a\nb");
    d.key(&KeyEvent { key: Key::Char('z'), mods: crate::Mods::CTRL, text: None, repeat: false });
    assert_eq!(v.get_untracked(), "    a\n    b");
    c.select(5..5);
    d.key(&KeyEvent::key(Key::Enter));
    typed(&mut d, "x");
    assert_eq!(v.get_untracked(), "    a\n    x\n    b");
}

#[test]
fn a_code_editors_changes_are_damaged_its_numbers_with_them() {
    let text = "fn a() { (one\ntwo) }\n\tthree, a line as long as it takes to go out of the window's side, and then some\n".repeat(40);
    for wrap in [false, true] {
        let (mut d, v, c, w) = code_driver(&text, wrap);
        d.pointer_move(200.0, 200.0);
        let mut n = 7u64;
        for step in 0..150 {
            n = n.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
            let k = (n >> 33) as usize;
            let before = shown(&d);
            let at = v.with_untracked(|t| t.floor_char_boundary(k / 16 % 900));
            match k % 10 {
                0 => c.replace(at..at, "\n"),
                1 => c.replace(at..at + 60, ""),
                2 => c.select(at..at + 90),
                3 => {
                    d.key(&KeyEvent::key(Key::PageDown));
                }
                4 => {
                    d.scroll((k / 16 % 300) as f32 - 150.0);
                }
                5 => {
                    d.key(&KeyEvent::key(Key::Down));
                }
                6 if step % 3 == 0 => w.update(|w| *w = !*w),
                _ => c.replace(at..at, "x"),
            }
            d.update();
            check_damage(before, &d, &format!("wrapped {wrap}, step {step}"));
        }
    }
}

/// The cost of a typed key hardly grows with the text: what isn't near the change or the view
/// isn't gone to.
#[test]
fn a_key_typed_into_a_long_text_looks_only_at_what_shows() {
    let initial = "a line\n".repeat(20_000);
    let mut value = None;
    let mut d = Driver::new(1.0, (500, 400), Theme::default(), |cx| {
        let v = cx.signal(initial.clone());
        value = Some(v);
        scroll(editor(v).multiline())
    });
    d.update();
    let id = node(&d, &initial);
    d.ui.borrow_mut().set_focus(Some(id));
    d.ui.borrow_mut().set_selection(id, 0..0);
    d.update();
    d.paint();
    let shaped = d.ui.borrow().text.shaped;
    typed(&mut d, "x");
    let p = d.paint();
    assert_eq!(d.ui.borrow().text.shaped - shaped, 1);
    assert!(p.instances < 40, "the line typed into, not the others: {p:?}");
    // A line more moves those below, of which only those in view are damaged.
    d.key(&KeyEvent::key(Key::Enter));
    d.update();
    assert!(d.ui.borrow_mut().take_damage().rects().len() < 100);
    assert_eq!(value.unwrap().get_untracked(), format!("x\n{initial}"));
}

/// The CPU cost of a typed key in a Markdown draft: the key, the layout pass and the frame's paint
/// list, at the draft's end and at its start (where every glyph after it moves).
///
///   taskset -c 9 cargo test --release --lib typing_cost -- --ignored --nocapture
#[test]
#[ignore]
fn typing_cost() {
    let para = "The agent **read** the file and found what the test expected; then it ran the **whole** suite again.\n";
    for kb in [2usize, 20] {
        let draft = para.repeat(kb * 1024 / para.len());
        let mut value = None;
        let initial = draft.clone();
        let mut d = Driver::new(1.25, (1250, 1000), Theme::default(), |cx| {
            let v = cx.signal(initial);
            value = Some(v);
            column((editor(v).multiline().styling(bold_runs).width(900.0),)).padding(20.0).align_start()
        });
        d.update();
        d.paint();
        let id = node(&d, &draft);
        d.ui.borrow_mut().set_focus(Some(id));
        for (place, at) in [("end", draft.len()), ("start", 0)] {
            d.ui.borrow_mut().set_selection(id, at..at);
            d.update();
            d.paint();
            let mut times = Vec::new();
            let mut parts = [Duration::ZERO; 3];
            for i in 0..220 {
                let t = Instant::now();
                d.key(&KeyEvent::typed(if i % 2 == 0 { "a" } else { "b" }));
                let t1 = Instant::now();
                d.update();
                let t2 = Instant::now();
                d.paint();
                if i >= 20 {
                    times.push(t.elapsed());
                    parts[0] += t1 - t;
                    parts[1] += t2 - t1;
                    parts[2] += t2.elapsed();
                }
            }
            eprintln!("  key {:.3} ms, update {:.3} ms, paint {:.3} ms (mean)", parts[0].as_secs_f64() * 5.0, parts[1].as_secs_f64() * 5.0, parts[2].as_secs_f64() * 5.0);
            times.sort();
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            eprintln!("typing into {kb} KB at its {place}: median {:.3} ms, p90 {:.3} ms, max {:.3} ms", ms(times[times.len() / 2]), ms(times[times.len() * 9 / 10]), ms(times[times.len() - 1]));
        }
    }
}

/// The same in a plain text of many lines, as a text editor's.
///
///   taskset -c 9 cargo test --release --lib long_text_cost -- --ignored --nocapture
#[test]
#[ignore]
fn long_text_cost() {
    for lines in [1_000usize, 5_000, 20_000, 100_000] {
        let initial = "    let ink = r.union(&shift(p.ink, p.y));\n".repeat(lines);
        let mut d = Driver::new(1.25, (1200, 900), Theme::default(), |cx| scroll(editor(cx.signal(initial.clone())).multiline()));
        d.update();
        d.paint();
        let id = node(&d, &initial);
        d.ui.borrow_mut().set_focus(Some(id));
        d.ui.borrow_mut().set_selection(id, 200..200);
        for (what, key) in [("a character", KeyEvent::typed("x")), ("Enter", KeyEvent::key(Key::Enter))] {
            let mut times: Vec<Duration> = (0..60)
                .map(|_| {
                    let t = Instant::now();
                    d.key(&key);
                    d.update();
                    d.paint();
                    t.elapsed()
                })
                .collect();
            times.sort();
            eprintln!("{lines} lines, {what}: median {:.3} ms, max {:.3} ms", times[30].as_secs_f64() * 1000.0, times[59].as_secs_f64() * 1000.0);
        }
    }
}

#[test]
fn a_typed_key_shapes_the_text_once() {
    let (mut d, _, _) = styled_driver("**a** b\nc");
    edit_at(&mut d, "**a** b\nc", 7..7);
    let before = d.ui.borrow().text.shaped;
    typed(&mut d, "x");
    assert_eq!(d.ui.borrow().text.shaped - before, 1);
}

// Fixes from the final review.

#[test]
fn a_styled_editors_text_set_from_outside_keeps_its_caret_on_a_character() {
    let (mut d, value, _) = styled_driver("hello");
    let id = edit_at(&mut d, "hello", 5..5);
    value.set("你好".to_owned());
    d.update();
    assert_eq!(d.ui.borrow().find_text("你好"), Some(id));
    let s = sel(&d, id);
    assert!("你好".is_char_boundary(s.start) && "你好".is_char_boundary(s.end), "{s:?}");
}

#[test]
fn a_popup_reopened_while_it_fades_after_a_dismissal_can_be_dismissed_again() {
    let (mut d, open, _) = popup_driver(crate::Popup::below().grab());
    open_popup(&mut d, open);
    assert!(d.key(&KeyEvent::key(Key::Escape)));
    d.update();
    open.set(true);
    d.update();
    assert_eq!(d.ui.borrow().popups().len(), 1);
    assert!(d.key(&KeyEvent::key(Key::Escape)), "it closes again");
    assert!(!open.get_untracked());
}

#[test]
fn a_press_in_the_window_closes_a_menu_and_goes_no_further() {
    let (mut d, open, log) = popup_driver(crate::Popup::below().grab());
    open_popup(&mut d, open);
    d.pointer_surface(None);
    click(&mut d, "Other");
    assert!(!open.get_untracked(), "the menu closed");
    assert!(log.borrow().is_empty(), "the press was the menu's");
    let (mut d, open, log) = popup_driver(crate::Popup::below());
    open_popup(&mut d, open);
    click(&mut d, "Other");
    assert!(open.get_untracked(), "a popup without a grab stays");
    assert_eq!(*log.borrow(), ["Other"]);
}

#[test]
fn escape_closes_a_menu_before_any_handler_sees_it() {
    let log: Log = Default::default();
    let l = log.clone();
    let mut open = None;
    let mut d = Driver::new(1.0, (600, 400), Theme::default(), |cx| {
        let o = cx.signal(false);
        open = Some(o);
        cx.on_key(move |k| {
            l.borrow_mut().push(format!("{:?}", k.key));
            true
        });
        column((button("Menu").popup(o, crate::Popup::below().grab(), || text("Item")),)).padding(20.0).align_start()
    });
    d.update();
    let open = open.unwrap();
    open_popup(&mut d, open);
    assert!(d.key(&KeyEvent::key(Key::Escape)));
    assert!(!open.get_untracked());
    assert!(log.borrow().is_empty(), "the window's handler never saw it");
}

#[test]
fn a_popup_whose_anchor_scrolls_out_of_view_closes() {
    let mut open = None;
    let mut d = Driver::new(1.0, (400, 300), Theme::default(), |cx| {
        let o = cx.signal(false);
        open = Some(o);
        column((scroll(column((button("Menu").popup(o, crate::Popup::below(), || text("Item")), column(Vec::<AnyView>::new()).height(3000.0)))).height(300.0),))
    });
    d.update();
    let open = open.unwrap();
    open_popup(&mut d, open);
    d.pointer_move(200.0, 150.0);
    d.scroll(20.0);
    d.update();
    assert!(open.get_untracked(), "still partly in view");
    d.scroll(1000.0);
    d.update();
    assert!(!open.get_untracked(), "its anchor went out of view");
}

#[test]
fn the_widgets_keep_the_design_rules() {
    use crate::{radius, space, span};
    let mut open = None;
    let mut d = Driver::new(1.25, (1000, 800), Theme::default(), |cx| {
        let o = cx.signal(true);
        open = Some(o);
        let draft = cx.signal("# Heading\n## Title\n**bold** and `code`".to_owned());
        let theme = cx.theme().clone();
        column((
            text_input().placeholder("Type"),
            button("Menu").popup(o, crate::Popup::below().grab(), move || {
                column((row((text("Copy"),)).padding_xy(space::M, space::S).radius(radius::inside(radius::LARGE, space::XS)).background(theme.hover),)).padding(space::XS)
            }),
            editor(draft).multiline().styling(|t| {
                use crate::style::*;
                let mut runs = vec![StyleRun { range: 0..2, flags: SYMBOL | 1 << HEADING_SHIFT }, StyleRun { range: 2..9, flags: 1 << HEADING_SHIFT }];
                runs.push(StyleRun { range: 10..13, flags: SYMBOL | 2 << HEADING_SHIFT });
                runs.push(StyleRun { range: 13..18, flags: 2 << HEADING_SHIFT });
                let _ = t;
                runs
            }),
            crate::rich(vec![span("Rich "), span("code").code()]),
            text("Selectable").selectable(),
        ))
        .padding(space::L)
        .gap(space::M)
        .align_start()
    });
    run_for(&mut d, Instant::now(), 800);
    assert_eq!(d.ui.borrow().popups().len(), 1);
    let lint = d.design_lint();
    assert!(lint.is_empty(), "{lint:#?}");
}

// Paragraphs.

#[test]
fn typing_into_one_paragraph_damages_that_paragraph_only() {
    let (mut d, _, _) = edit_driver("first paragraph\nsecond one\nthird paragraph", true);
    let id = edit_at(&mut d, "first paragraph\nsecond one\nthird paragraph", 26..26);
    damage(&mut d);
    let (first, third) = (d.ui.borrow().position_of(id, 0).unwrap(), d.ui.borrow().position_of(id, 30).unwrap());
    typed(&mut d, "s");
    let region = damage(&mut d);
    assert!(!region.is_empty());
    for (name, line) in [("first", first), ("third", third)] {
        let r = crate::LRect::new(line.x, line.y + 2.0, 200.0, line.h - 4.0).cover(1.0);
        assert!(!touches(&region, r), "the {name} paragraph is untouched: {region:?}");
    }
}

#[test]
fn arrows_step_over_a_line_break_between_paragraphs() {
    let (mut d, _, _) = edit_driver("ab\ncd", true);
    let id = edit_at(&mut d, "ab\ncd", 2..2);
    press_key(&mut d, KeyEvent::key(Key::Right));
    assert_eq!(sel(&d, id), 3..3);
    press_key(&mut d, KeyEvent::key(Key::Left));
    assert_eq!(sel(&d, id), 2..2);
    press_key(&mut d, KeyEvent::key(Key::Right).ctrl());
    assert_eq!(sel(&d, id), 3..3, "a word move steps over it too");
    press_key(&mut d, KeyEvent::key(Key::Left).shift());
    assert_eq!(sel(&d, id), 2..3);
}

#[test]
fn backspace_at_a_paragraphs_start_joins_it_to_the_one_before() {
    let (mut d, value, _) = edit_driver("ab\ncd", true);
    let id = edit_at(&mut d, "ab\ncd", 3..3);
    press_key(&mut d, KeyEvent::key(Key::Backspace));
    assert_eq!(value.get_untracked(), "abcd");
    assert_eq!(sel(&d, id), 2..2);
    typed(&mut d, "\n");
    press_key(&mut d, KeyEvent::key(Key::Enter));
    assert_eq!(value.get_untracked(), "ab\n\ncd");
    d.ui.borrow_mut().set_selection(id, 2..2);
    press_key(&mut d, KeyEvent::key(Key::Delete));
    assert_eq!(value.get_untracked(), "ab\ncd");
}

#[test]
fn a_selection_across_paragraphs_covers_each_and_the_break() {
    let (mut d, _, _) = edit_driver("ab\ncd", true);
    let id = edit_at(&mut d, "ab\ncd", 1..4);
    let soft = Theme::default().accent_soft;
    let e = extent(&d, "ab\ncd").outset(8);
    let quads: Vec<_> = instances(&d, e).into_iter().filter(|i| i.color == soft).collect();
    assert_eq!(quads.len(), 3, "b, the break, and c: {quads:?}");
    assert_eq!(d.ui.borrow().selected_text(id).as_deref(), Some("b\nc"));
}

#[test]
fn a_click_shows_the_caret_whatever_the_blinks_phase() {
    let (mut d, _, _) = edit_driver("hello world", false);
    let id = edit_at(&mut d, "hello world", 3..3);
    d.ui.borrow_mut().set_caret_on(id, false);
    damage(&mut d);
    let p = d.ui.borrow().position_of(id, 8).unwrap();
    press_at(&mut d, (p.x, p.y + p.h / 2.0));
    let accent = Theme::default().accent;
    let carets: Vec<_> = instances(&d, extent(&d, "hello world").outset(4)).into_iter().filter(|i| i.color == accent).collect();
    assert_eq!(carets.len(), 1, "the caret shows where clicked");
}

#[test]
fn arrows_through_a_wrapped_paragraph_go_a_character_at_a_time() {
    let text = "x\naaaa bbbb cccc";
    let mut value = None;
    let mut d = Driver::new(1.0, (600, 400), Theme::default(), |cx| {
        let v = cx.signal(text.to_owned());
        value = Some(v);
        column((editor(v).multiline().width(48.0),)).padding(20.0).align_start()
    });
    d.update();
    let id = edit_at(&mut d, text, 16..16);
    let wrapped = d.ui.borrow().position_of(id, 7).unwrap().y > d.ui.borrow().position_of(id, 2).unwrap().y;
    assert!(wrapped, "the second paragraph wraps");
    // A press moves a character, or only to the other side of a wrap (the same byte, the end of
    // the line before): never further, and never out of the paragraph before its start.
    let mut at = 16;
    for _ in 0..30 {
        if at == 2 {
            break;
        }
        press_key(&mut d, KeyEvent::key(Key::Left));
        let now = sel(&d, id).start;
        assert!(now == at || now + 1 == at, "left from {at} went to {now}");
        at = now;
    }
    assert_eq!(at, 2, "the paragraph's start");
    press_key(&mut d, KeyEvent::key(Key::Left));
    assert_eq!(sel(&d, id), 1..1, "then over the break");
    press_key(&mut d, KeyEvent::key(Key::Right));
    assert_eq!(sel(&d, id), 2..2, "and back");
    at = 2;
    for _ in 0..30 {
        if at == 16 {
            break;
        }
        press_key(&mut d, KeyEvent::key(Key::Right));
        let now = sel(&d, id).start;
        assert!(now == at || now == at + 1, "right from {at} went to {now}");
        at = now;
    }
    assert_eq!(at, 16);
}

/// A font family whose figures are proportional unless asked otherwise.
pub(crate) const PROPORTIONAL_FIGURES: &str = "Space Grotesk";

#[test]
fn dragging_after_a_double_click_selects_whole_words() {
    let mut d = select_driver(1.0);
    // "the quick brown fox ...": a double press in "brown" (10..15), then a drag.
    let p = at_byte(&d, FOX, 12);
    press_at(&mut d, p);
    d.pointer_move(p.0, p.1);
    d.press();
    d.update();
    assert_eq!(selection(&d, FOX), Some(10..15));
    let (x, y) = at_byte(&d, FOX, 17);
    d.pointer_move(x, y);
    d.update();
    assert_eq!(selection(&d, FOX), Some(10..19), "forward into \"fox\": all of it");
    let (x, y) = at_byte(&d, FOX, 5);
    d.pointer_move(x, y);
    d.update();
    assert_eq!(selection(&d, FOX), Some(4..15), "back into \"quick\": all of it, and all of \"brown\" still");
    d.release();
    d.update();
    assert_eq!(selection(&d, FOX), Some(4..15));
}

#[test]
fn dragging_after_a_triple_click_selects_whole_lines() {
    let text = "first line\nsecond line\nthird line";
    let mut d = Driver::new(1.0, (600, 400), Theme::default(), move |_| column((crate::text(text).selectable(),)).padding(40.0).align_start());
    d.update();
    let p = at_byte(&d, text, 14);
    press_at(&mut d, p);
    press_at(&mut d, p);
    d.pointer_move(p.0, p.1);
    d.press();
    d.update();
    assert_eq!(selection(&d, text), Some(11..22));
    let (x, y) = at_byte(&d, text, 25);
    d.pointer_move(x, y);
    d.update();
    assert_eq!(selection(&d, text), Some(11..text.len()), "into the third line: all of it");
}

#[test]
fn a_single_press_drag_still_goes_by_character() {
    let mut d = select_driver(1.0);
    let p = at_byte(&d, FOX, 11);
    d.pointer_move(p.0, p.1);
    d.press();
    let (x, y) = at_byte(&d, FOX, 17);
    d.pointer_move(x, y);
    d.update();
    assert_eq!(selection(&d, FOX).map(|r| r.start), Some(11), "from where it was pressed");
    assert!(selection(&d, FOX).is_some_and(|r| r.end < 19), "to the character, not the word's end");
}

#[test]
fn spinners_step_on_one_clock() {
    let d = Driver::new(1.0, (300, 200), Theme::default(), |_| column((crate::spinner(),)));
    let first = d.next_deadline().unwrap();
    let step = Duration::from_nanos(1_000_000_000 / 12);
    let since = first.saturating_duration_since(crate::reactive::clock_epoch()).as_nanos() % step.as_nanos();
    assert!(since < 1_000 || step.as_nanos() - since < 1_000, "on the clock's step: {since} ns past it");
}

#[test]
fn a_tracked_scrollbar_is_wide_over_a_track() {
    use crate::ViewExt;
    let d = Driver::new(1.0, (300, 200), Theme::default(), |_| {
        let long: String = (0..100).map(|i| format!("line {i}\n")).collect();
        scroll(text(long)).tracked().grow(1.0)
    });
    let mut ui = d.ui.borrow_mut();
    let damage = ui.take_damage();
    let batches = ui.batches(&damage);
    let bars: Vec<_> = batches.iter().flat_map(|b| &b.instances).filter(|i| i.rect[2] == 298.0 && i.rect[0] == 290.0).map(|i| i.rect).collect();
    assert_eq!(bars.len(), 2, "a track and a thumb, 8 wide: {bars:?}");
    assert!(bars[0][3] - bars[0][1] > bars[1][3] - bars[1][1], "the track longer than the thumb: {bars:?}");
}
