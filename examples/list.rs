//! A scrolling list: 300 rows in a scroll area under a header, and a button that adds 100 more.
//! Inside the list, at its top, a strip of chips that scrolls sideways, and a short inner list
//! that scrolls on its own: swipe inside it, and once it's at its end the next swipe moves the
//! page. The scrollbars can be dragged.
//!
//!   cargo run --release --example list
//!   ZAX_STATS=1 ZAX_DEBUG_DAMAGE=1 cargo run --release --example list

use zax::{Cx, Options, Signal, View, ViewExt, button, column, for_each, rgb, row, scroll, text};

#[derive(Clone, Debug, PartialEq)]
struct Item {
    id: u32,
    text: String,
}

const WORDS: [&str; 6] = [
    "a short one",
    "something a little longer, to vary the widths",
    "zax draws only what changes",
    "scrolling moves the content without laying anything out again",
    "ok",
    "the damage stays inside the scroll area",
];

fn item(id: u32) -> Item {
    Item { id, text: format!("Row {id}: {}", WORDS[id as usize % WORDS.len()]) }
}

fn list(cx: &mut Cx) -> impl View + use<> {
    let items = cx.signal((0..300).map(item).collect::<Vec<_>>());
    column((
        row((
            text(move || format!("{} rows", items.with(Vec::len))),
            button("Add 100").on_click(move || {
                items.update(|v| {
                    let n = v.len() as u32;
                    v.extend((n..n + 100).map(item));
                })
            }),
        ))
        .gap(16.0)
        .align_center(),
        scroll(
            column((
                // Sideways: a strip of chips, wider than the window.
                scroll(row((0..30).map(|i| text(format!("Chip {i}")).padding_xy(14.0, 8.0).background(rgb(0x343844)).radius(14.0)).collect::<Vec<_>>()).gap(8.0))
                    .horizontal()
                    .height(48.0),
                text("An inner list, scrolling on its own:").dim(),
                scroll(column((0..40).map(|i| text(format!("Inner item {i}")).padding_xy(10.0, 4.0)).collect::<Vec<_>>()))
                    .height(140.0)
                    .background(rgb(0x262931))
                    .radius(8.0),
                for_each(items, |i: &Item| i.id, |i: Signal<Item>| text(move || i.with(|i| i.text.clone())).padding_xy(0.0, 3.0)),
            ))
            .gap(10.0),
        )
        .grow(1.0),
    ))
    .padding(16.0)
    .gap(12.0)
}

fn main() {
    let options = Options { title: "zax list".into(), app_id: "zax.list".into(), size: (520, 600), ..Options::default() };
    if let Err(e) = zax::run(options, list) {
        eprintln!("zax list: {e}");
        std::process::exit(1);
    }
}
