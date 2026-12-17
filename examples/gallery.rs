//! The design values and the foundations the components stand on, on one page: colours, type,
//! elevation, icons, motion (a turning chevron, a press, a disclosure), styled text and cursors.
//!
//!   cargo run --release --example gallery
//!   GALLERY_LIGHT=1 cargo run --release --example gallery
//!
//! The accent, light or dark, and the fonts come from Plasma's settings.

use zax::taffy::{FlexWrap, Style};
use zax::{AnyView, Color, CursorShape, Cx, Icon, Options, Theme, View, ViewExt, column, icon, radius, rich, row, scroll, space, span, text};

fn section<V: View + 'static>(theme: &Theme, title: &str, body: V) -> impl View + use<V> {
    column((rich(vec![span(title).weight(600)]).size(theme.type_scale.title), body)).gap(space::M).align_start()
}

fn swatch(theme: &Theme, name: &str, color: Color) -> impl View + use<> {
    column((
        column(Vec::<AnyView>::new()).width(88.0).height(48.0).background(color).radius(radius::MEDIUM).border(1.0, theme.border),
        rich(vec![span(name)]).size(theme.type_scale.caption).color(theme.text_dim),
    ))
    .gap(space::XS)
    .align_start()
}

fn colours(theme: &Theme) -> impl View + use<> {
    let t = theme;
    let roles = [
        ("canvas", t.canvas),
        ("sunken", t.sunken),
        ("surface", t.surface),
        ("raised", t.raised),
        ("border", t.border),
        ("border_strong", t.border_strong),
        ("text", t.text),
        ("text_dim", t.text_dim),
        ("text_faint", t.text_faint),
        ("accent", t.accent),
        ("on_accent", t.on_accent),
        ("accent_soft", t.accent_soft),
        ("positive", t.positive),
        ("negative", t.negative),
        ("warning", t.warning),
        ("link", t.link),
    ];
    let swatches: Vec<AnyView> = roles.iter().map(|(n, c)| AnyView::new(swatch(theme, n, *c))).collect();
    wrap(row(swatches).gap(space::M))
}

fn wrap<V: View>(v: V) -> impl View {
    v.layout(|s: &mut Style| s.flex_wrap = FlexWrap::Wrap)
}

fn type_scale(theme: &Theme) -> impl View + use<> {
    let ts = theme.type_scale;
    column((
        rich(vec![span("Heading 22 on 28").weight(600)]).size(ts.heading),
        rich(vec![span("Title 18 on 24").weight(600)]).size(ts.title),
        rich(vec![span("Body 15 on 24: the agent read the file and found what the test expected.")]).size(ts.body),
        rich(vec![span("Small 13 on 20: three files changed")]).size(ts.small).color(theme.text_dim),
        rich(vec![span("Caption 12 on 16: 14 min ago")]).size(ts.caption).color(theme.text_faint),
    ))
    .gap(space::XS)
    .align_start()
}

fn card(theme: &Theme, title: &str, note: &str, background: Color, shadow: Option<zax::Shadow>) -> impl View + use<> {
    column((rich(vec![span(title).weight(600)]), rich(vec![span(note)]).size(theme.type_scale.small).color(theme.text_dim)))
        .gap(space::XS)
        .padding(space::L)
        .width(220.0)
        .background(background)
        .radius(radius::LARGE)
        .border(1.0, theme.border)
        .shadow(shadow)
        .align_start()
}

fn elevation(theme: &Theme) -> impl View + use<> {
    row((
        card(theme, "Surface", "Cards and panels, by tone", theme.surface, None),
        card(theme, "Resting", "Raised, with the rest shadow", theme.raised, Some(theme.shadow_rest)),
        card(theme, "Floating", "Popups: the float shadow", theme.raised, Some(theme.shadow_float)),
    ))
    .gap(space::XL)
    .padding_xy(0.0, space::S)
}

fn icons(theme: &Theme) -> impl View + use<> {
    let cells: Vec<AnyView> = Icon::ALL
        .iter()
        .map(|&i| {
            let name = format!("{i:?}");
            AnyView::new(
                column((icon(i).size(20.0).color(theme.text), rich(vec![span(name)]).size(theme.type_scale.caption).color(theme.text_faint)))
                    .gap(space::S)
                    .width(96.0)
                    .align_center(),
            )
        })
        .collect();
    wrap(row(cells).gap(space::M))
}

fn motion(cx: &mut Cx) -> impl View + use<> {
    let theme = cx.theme().clone();
    // A chevron that turns when clicked.
    // GALLERY_OPEN=1 starts with the chevron turned and the disclosure open, for pictures.
    let start_open = std::env::var_os("GALLERY_OPEN").is_some();
    let open = cx.signal(start_open);
    let turn = cx.animated(move || if open.get() { 90.0f32 } else { 0.0 }, theme.motion.gentle);
    let chevron = row((icon(Icon::ChevronRight).color(theme.text).rotation(turn), text("Click to turn the chevron")))
        .gap(space::S)
        .align_center()
        .cursor(CursorShape::Pointer)
        .on_click(move || open.update(|o| *o = !*o));
    // A box that gives a little while pressed.
    let pressed = cx.signal(false);
    let give = cx.animated(move || if pressed.get() { 0.96f32 } else { 1.0 }, theme.motion.quick);
    let press = column((rich(vec![span("Press and hold").weight(500)]).color(theme.on_accent),))
        .padding_xy(space::L, space::S)
        .background(theme.accent)
        .radius(radius::MEDIUM)
        .pressed(pressed)
        .scale(give)
        .cursor(CursorShape::Pointer)
        .on_click(|| {});
    // A disclosure: the body measured, the box around it growing to that height, clipped.
    let shown = cx.signal(start_open);
    let body = cx.signal((0.0f32, 0.0f32));
    let height = cx.animated(move || if shown.get() { body.get().1 } else { 0.0 }, theme.motion.standard);
    let turn2 = cx.animated(move || if shown.get() { 90.0f32 } else { 0.0 }, theme.motion.standard);
    let disclosure = column((
        row((icon(Icon::ChevronRight).color(theme.text_dim).rotation(turn2), text("What the agent did")))
            .gap(space::S)
            .align_center()
            .cursor(CursorShape::Pointer)
            .on_click(move || shown.update(|s| *s = !*s)),
        column((column((
            rich(vec![span("Read "), span("src/ui.rs").code(), span(", ran "), span("cargo test").code(), span(", and changed two files.")]).size(theme.type_scale.small),
            rich(vec![span("The body is laid out once, measured, and revealed by a clip.")]).size(theme.type_scale.small).color(theme.text_dim),
        ))
        .gap(space::XS)
        .padding_xy(space::XL, space::S)
        .measure(body)
        .layout(|s: &mut Style| s.flex_shrink = 0.0)
        .align_start(),))
        .height(height)
        .clip(),
    ))
    .gap(space::XS)
    .width(420.0)
    .align_start();
    column((chevron, press, disclosure)).gap(space::L).align_start()
}

fn styled_text() -> impl View + use<> {
    rich(vec![
        span("Styled text: "),
        span("bold").bold(),
        span(", "),
        span("italic").italic(),
        span(", "),
        span("struck").strike(),
        span(", "),
        span("inline_code()").code(),
        span(", and "),
        span("a link").link("https://lucide.dev"),
        span(" that underlines while hovered."),
    ])
    .on_link(|target| eprintln!("gallery: link to {target}"))
    .max_width(640.0)
}

fn cursors(theme: &Theme) -> impl View + use<> {
    let zone = |label: &str, shape: CursorShape| {
        column((text(label.to_owned()),)).padding_xy(space::L, space::M).background(theme.surface).radius(radius::MEDIUM).cursor(shape)
    };
    row((zone("Text", CursorShape::Text), zone("Pointer", CursorShape::Pointer), zone("Not allowed", CursorShape::NotAllowed))).gap(space::M)
}

fn gallery(cx: &mut Cx) -> impl View + use<> {
    let theme = cx.theme().clone();
    let mode = if theme.dark { "dark" } else { "light" };
    let fonts = format!("{mode}; fonts {} and {}", or_generic(&theme.ui_font), or_generic(&theme.mono_font));
    let header = column((
        rich(vec![span("zax").weight(600)]).size(theme.type_scale.heading),
        rich(vec![span(format!("Design values from Plasma: the accent, {fonts}."))]).size(theme.type_scale.small).color(theme.text_dim),
    ))
    .gap(space::XS)
    .align_start();
    // GALLERY_PART=2 starts at the motion section: for pictures of the lower half.
    let sections: Vec<AnyView> = if std::env::var("GALLERY_PART").is_ok_and(|p| p == "2") {
        vec![AnyView::new(header), AnyView::new(section(&theme, "Motion", motion(cx))), AnyView::new(section(&theme, "Text", styled_text())), AnyView::new(section(&theme, "Cursors", cursors(&theme)))]
    } else {
        vec![
            AnyView::new(header),
            AnyView::new(section(&theme, "Colour roles", colours(&theme))),
            AnyView::new(section(&theme, "Type", type_scale(&theme))),
            AnyView::new(section(&theme, "Elevation", elevation(&theme))),
            AnyView::new(section(&theme, "Icons", icons(&theme))),
            AnyView::new(section(&theme, "Motion", motion(cx))),
            AnyView::new(section(&theme, "Text", styled_text())),
            AnyView::new(section(&theme, "Cursors", cursors(&theme))),
        ]
    };
    scroll(
        column(sections)
        .gap(space::XXL)
        .padding(space::XXL)
        .align_start(),
    )
}

fn or_generic(f: &str) -> &str {
    if f.is_empty() { "generic" } else { f }
}

fn main() {
    let theme = if std::env::var_os("GALLERY_LIGHT").is_some() { Theme::plasma().light() } else { Theme::plasma() };
    let options = Options { title: "zax gallery".into(), app_id: "zax.gallery".into(), size: (1000, 960), theme };
    if let Err(e) = zax::run(options, gallery) {
        eprintln!("zax gallery: {e}");
        std::process::exit(1);
    }
}
