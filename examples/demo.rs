//! The zax demo: a counter, a spinner, and a text field's blinking caret, the three cases
//! Kapelle's perf ledger measured under Qt. Each change damages only its own pixels.
//!
//!   cargo run --release --example demo [-- --spin] [-- --focus] [-- --size WxH]
//!   ZAX_STATS=1 ZAX_DEBUG_DAMAGE=1 cargo run --release --example demo

use zax::{Cx, Options, View, ViewExt, button, column, row, spinner, text, text_field};

fn demo(cx: &mut Cx, spin: bool, focus: bool) -> impl View + use<> {
    let count = cx.signal(0);
    let spinning = cx.signal(spin);
    column((
        text("zax").size(24.0),
        text("Only what changes is drawn, and only when it changes.").dim(),
        row((
            button("Click me").on_click(move || count.update(|c| *c += 1)),
            text(move || match count.get() {
                1 => "Clicked once".to_owned(),
                n => format!("Clicked {n} times"),
            }),
        ))
        .gap(16.0)
        .align_center(),
        row((
            button(move || if spinning.get() { "Stop" } else { "Spin" }).on_click(move || spinning.update(|s| *s = !*s)),
            spinner().visible(spinning),
        ))
        .gap(16.0)
        .align_center(),
        text_field().placeholder("Click to focus; the caret blinks").autofocus(focus),
    ))
    .padding(24.0)
    .gap(12.0)
    .align_start()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let (spin, focus) = (flag("--spin"), flag("--focus"));
    // --size WxH, logical pixels: a larger window, for measuring.
    let size = args
        .iter()
        .position(|a| a == "--size")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.split_once('x'))
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .unwrap_or((440, 256));
    let options = Options { title: "zax demo".into(), app_id: "zax.demo".into(), size, ..Options::default() };
    if let Err(e) = zax::run(options, move |cx| demo(cx, spin, focus)) {
        eprintln!("zax demo: {e}");
        std::process::exit(1);
    }
}
