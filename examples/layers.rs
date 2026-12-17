//! A drawer that slides in on a spring, and a badge that fades: animated with `.offset()` and
//! `.opacity()`. By default the drawer is a `.layer()`, so the compositor moves it and zax redraws
//! nothing while it slides; `--no-layer` draws it in the window instead, for comparing.
//!
//!   cargo run --release --example layers [-- --no-layer] [-- --cycle]
//!   ZAX_STATS=1 cargo run --release --example layers
//!
//! `--cycle` opens and closes the drawer every second on its own, for measuring.

use std::time::Duration;

use zax::{AnyView, Cx, Options, Transition, View, ViewExt, button, column, rgb, row, text};

fn layers(cx: &mut Cx, layered: bool, cycle: bool) -> impl View + use<> {
    let open = cx.signal(false);
    let faded = cx.signal(false);
    if cycle {
        cx.interval(Duration::from_secs(1), move || open.update(|o| *o = !*o));
    }
    let slide = cx.animated(move || if open.get() { 0.0f32 } else { -280.0 }, Transition::spring());
    let fade = cx.animated(move || if faded.get() { 0.0f32 } else { 1.0 }, Transition::tween(300, zax::Ease::InOut));

    let items: Vec<_> = (1..=12).map(|i| text(format!("Drawer item {i}")).padding_xy(16.0, 8.0)).collect();
    let drawer = column(items)
        .padding_xy(0.0, 16.0)
        .width(260.0)
        .height(400.0)
        .background(rgb(0x2a2d36))
        .radius(10.0)
        .offset(move || (slide.get(), 0.0))
        .layout(|s| {
            s.position = zax::taffy::Position::Absolute;
            s.inset.left = zax::taffy::LengthPercentageAuto::length(10.0);
            s.inset.top = zax::taffy::LengthPercentageAuto::length(10.0);
        });
    let drawer = if layered { AnyView::new(drawer.layer()) } else { AnyView::new(drawer) };

    column((
        row((
            button(move || if open.get() { "Close drawer" } else { "Open drawer" }).on_click(move || open.update(|o| *o = !*o)),
            button(move || if faded.get() { "Show badge" } else { "Hide badge" }).on_click(move || faded.update(|f| *f = !*f)),
            text("New").padding_xy(12.0, 6.0).background(rgb(0x6ea8fe)).radius(12.0).opacity(fade),
        ))
        .gap(16.0)
        .align_center(),
        text(if layered { "The drawer is a layer: the compositor moves it." } else { "The drawer is drawn in the window." }).dim(),
        drawer,
    ))
    .padding(24.0)
    .gap(16.0)
    .align_start()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (layered, cycle) = (!args.iter().any(|a| a == "--no-layer"), args.iter().any(|a| a == "--cycle"));
    let options = Options { title: "zax layers".into(), app_id: "zax.layers".into(), size: (700, 440), ..Options::default() };
    if let Err(e) = zax::run(options, move |cx| layers(cx, layered, cycle)) {
        eprintln!("zax layers: {e}");
        std::process::exit(1);
    }
}
