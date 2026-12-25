//! The design values and the foundations the components stand on, on one page: colours, type,
//! elevation, icons, motion (a turning chevron, a press, a disclosure), styled text, cursors, and
//! the keyboard: a field, an editor styling its Markdown as it is typed, selectable text, a menu
//! and a tooltip.
//!
//!   cargo run --release --example gallery
//!   GALLERY_LIGHT=1 cargo run --release --example gallery
//!   GALLERY_PART=3 cargo run --release --example gallery    # the keyboard section alone
//!   GALLERY_PART=4 cargo run --release --example gallery    # the components' first half (5: second)
//!   GALLERY_PART=6 cargo run --release --example gallery    # Markdown (7: code, panels, disclosures)
//!   GALLERY_PART=8 cargo run --release --example gallery    # chat parts: a pick list, a selection
//!                                                            # across messages, suggestions
//!   GALLERY_POPUP=1 ...                                      # with part 3 or 4: its menu open at start
//!   GALLERY_FOCUS=1 ...                                      # the field focused at start
//!
//! The accent, light or dark, and the fonts come from Plasma's settings.


use zax::style::{BLOCK_SYMBOL, CODE, EMPHASIS, HEADING_SHIFT, STRONG, SYMBOL, StyleRun};
use zax::taffy::{FlexWrap, Style};
use zax::{AnyView, Color, Rows, Signal, Suggestions, for_rows, pick_list, suggestion, CursorShape, Cx, Icon, LineTint, MenuItem, Options, PanelPart, Status, Theme, Tone, View, ViewExt, badge, banner, button, chip, code_block, column, disclosure, markdown, panel, editor, elapsed, icon, icon_button, item, radius, rich, row, scroll, segmented, select, selectable, separator, space, span, state_mark, text, text_area, text_input, toggle};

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

fn wrap<V: View + 'static>(v: V) -> impl View {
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
    // A disclosure: its body built on first open, growing to its height, clipped.
    let shown = cx.signal(start_open);
    let small = theme.type_scale.small;
    let dim = theme.text_dim;
    let disclosure = disclosure(text("What the agent did"), move || {
        column((
            rich(vec![span("Read "), span("src/ui.rs").code(), span(", ran "), span("cargo test").code(), span(", and changed two files.")]).size(small),
            rich(vec![span("The body is built when first opened, and revealed by a clip.")]).size(small).color(dim),
        ))
        .gap(space::XS)
        .padding_xy(space::XL, space::S)
        .align_start()
    })
    .open(shown)
    .width(420.0);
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

/// A little Markdown, enough to show the editor's styling hook: `#` headings, `**bold**`,
/// `*italic*`, `` `code` ``, and `- ` list markers. Kapelle's core gives the real runs.
fn markdownish(text: &str) -> Vec<StyleRun> {
    let mut runs = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let hashes = line.bytes().take_while(|&b| b == b'#').count();
        let heading = hashes > 0 && hashes <= 3 && line[hashes..].starts_with(' ');
        let level = if heading { (hashes as u16) << HEADING_SHIFT } else { 0 };
        let mut i = 0;
        if heading {
            runs.push(StyleRun { range: start..start + hashes + 1, flags: SYMBOL | level });
            i = hashes + 1;
        } else if line.starts_with("- ") {
            runs.push(StyleRun { range: start..start + 2, flags: BLOCK_SYMBOL });
            i = 2;
        }
        let mut plain = i;
        let flush = |runs: &mut Vec<StyleRun>, from: usize, to: usize| {
            if heading && to > from {
                runs.push(StyleRun { range: start + from..start + to, flags: level });
            }
        };
        while i < line.len() {
            let rest = &line[i..];
            let (open, flag) = if rest.starts_with("**") { ("**", STRONG) } else if rest.starts_with('`') { ("`", CODE) } else if rest.starts_with('*') { ("*", EMPHASIS) } else { ("", 0) };
            let close = (!open.is_empty()).then(|| rest[open.len()..].find(open)).flatten().filter(|&c| c > 0);
            match close {
                Some(c) => {
                    flush(&mut runs, plain, i);
                    let (a, b) = (start + i, start + i + open.len() + c);
                    let style = if flag == CODE { 0 } else { flag };
                    runs.push(StyleRun { range: a..a + open.len(), flags: SYMBOL | style | level });
                    runs.push(StyleRun { range: a + open.len()..b, flags: flag | level });
                    runs.push(StyleRun { range: b..b + open.len(), flags: SYMBOL | style | level });
                    i += open.len() * 2 + c;
                    plain = i;
                }
                None => i += rest.chars().next().map_or(1, char::len_utf8),
            }
        }
        flush(&mut runs, plain, line.len());
        start += line.len() + 1;
    }
    runs
}

fn keyboard(cx: &mut Cx) -> impl View + use<> {
    let theme = cx.theme().clone();
    let name = cx.signal(String::new());
    let draft = cx.signal("# A heading\nType **bold**, *italic* and `code`: the symbols hide when the caret leaves their line.\n- a list item".to_owned());
    let field = text_input().value(name).placeholder("A one-line field: type, select, copy, paste").autofocus(std::env::var_os("GALLERY_FOCUS").is_some());
    let area = column((editor(draft).multiline().styling(markdownish).placeholder("Write some Markdown"),))
        .padding(space::M)
        .width(560.0)
        .background(theme.sunken)
        .radius(radius::MEDIUM)
        .border(1.0, theme.border);
    let selectable = text("Selectable text: drag across it, double-click a word, triple-click the line, then Ctrl+C.").selectable().max_width(560.0);
    // A menu: it takes the keyboard; a click outside it, Escape or a choice closes it.
    let open = cx.signal(std::env::var_os("GALLERY_POPUP").is_some() && std::env::var("GALLERY_PART").as_deref() == Ok("3"));
    let said = |what: &'static str| move || eprintln!("gallery: {what}");
    let menu = button("Open a menu").on_click(move || open.update(|o| *o = !*o)).menu(open, move || {
        vec![item("Copy").icon(Icon::Copy).on_select(said("Copy")), item("Rename").icon(Icon::FilePen).on_select(said("Rename")), MenuItem::separator(), item("Settings").icon(Icon::Settings).on_select(said("Settings"))]
    });
    // A tooltip: after the pointer rests 600 ms; it takes no input.
    let tooltip = column((text("Rest the pointer here"),)).padding_xy(space::M, space::S).background(theme.surface).radius(radius::MEDIUM).tooltip("A tooltip: no input, no grab");
    column((field, area, selectable, row((menu, tooltip)).gap(space::L).align_center())).gap(space::L).align_start()
}


/// A label in the section's small dim text, above what it names.
fn labelled<V: View + 'static>(theme: &Theme, label: &str, body: V) -> impl View + use<V> {
    column((rich(vec![span(label)]).size(theme.type_scale.small).color(theme.text_dim), body)).gap(space::S).align_start()
}

/// The components: `half` 1 the first half, 2 the second, 0 all.
fn components(cx: &mut Cx, half: u8) -> impl View + use<> {
    let theme = cx.theme().clone();
    let t = &theme;
    let buttons = wrap(row((
        button("Neutral"),
        button("Primary").primary(),
        button("Ghost").ghost(),
        button("Delete").danger(),
        button("Small").small(),
        button("Attach").icon(Icon::Paperclip),
        button("Disabled").enabled(false),
    )).gap(space::S).align_center());
    let icon_buttons = row((
        icon_button(Icon::Copy).tooltip("Copy"),
        icon_button(Icon::Settings).tooltip("Settings"),
        icon_button(Icon::Search).tooltip("Search"),
        icon_button(Icon::X).small().tooltip("Close"),
    ))
    .gap(space::XS)
    .align_center();
    let kept = cx.signal(true);
    let chips = row((
        chip("notes.md").icon(Icon::File),
        chip("screenshot.png").icon(Icon::Paperclip),
        chip("draft.txt").on_remove(move || kept.set(false)).visible(kept),
        button("Bring it back").small().ghost().visible(move || !kept.get()).on_click(move || kept.set(true)),
    ))
    .gap(space::S)
    .align_center();
    let badges = row((
        badge("3 new"),
        badge("beta").tone(Tone::Accent),
        badge("passed").tone(Tone::Positive),
        badge("failed").tone(Tone::Negative),
        badge("slow").tone(Tone::Warning),
        badge("").tone(Tone::Positive).dot(),
        badge("").tone(Tone::Warning).dot(),
        badge("").tone(Tone::Negative).dot(),
    ))
    .gap(space::S)
    .align_center();
    let separators = column((
        text("Above a separator"),
        separator(),
        row((text("Left"), separator().vertical(), text("Middle"), separator().vertical(), text("Right"))).gap(space::M).height(24.0),
    ))
    .gap(space::S)
    .width(320.0)
    .align_start();
    let (follow, wifi) = (cx.signal(true), cx.signal(false));
    let toggles = row((
        row((toggle(follow), text("Follow the end"))).gap(space::S).align_center(),
        row((toggle(wifi).enabled(false), text("Disabled").dim())).gap(space::S).align_center(),
    ))
    .gap(space::XL)
    .align_center();
    let mode = cx.signal(0usize);
    let model = cx.signal(0usize);
    let open = cx.signal(std::env::var_os("GALLERY_POPUP").is_some() && std::env::var("GALLERY_PART").as_deref() == Ok("4"));
    let said = |what: &'static str| move || eprintln!("gallery: {what}");
    let choices = row((
        segmented(["Ask", "Edit", "Auto"], mode),
        select(["Opus 5.5", "Sonnet 5.5", "Haiku 5.5"], model),
        button("More").icon(Icon::Ellipsis).on_click(move || open.update(|o| *o = !*o)).menu(open, move || {
            vec![
                item("Copy link").icon(Icon::Copy).on_select(said("Copy link")),
                item("Rename").icon(Icon::FilePen).on_select(said("Rename")),
                item("Archived").checked(true).on_select(said("Archived")),
                MenuItem::separator(),
                item("Delete").icon(Icon::CircleX).enabled(false),
            ]
        }),
    ))
    .gap(space::M)
    .align_center();
    let statuses = [(Status::Running, "Running"), (Status::NeedsYou, "Needs you"), (Status::Done, "Done"), (Status::Failed, "Failed"), (Status::Stopped, "Stopped")];
    let marks: Vec<AnyView> = statuses.iter().map(|&(s, l)| AnyView::new(row((state_mark(s), text(l).size(t.type_scale.small.size))).gap(space::S).align_center())).collect();
    let cycling = cx.signal(Status::Done);
    let next = move || {
        cycling.update(|s| {
            *s = match *s {
                Status::Running => Status::NeedsYou,
                Status::NeedsYou => Status::Done,
                Status::Done => Status::Failed,
                Status::Failed => Status::Stopped,
                Status::Stopped => Status::Running,
            }
        })
    };
    let marks = column((wrap(row(marks).gap(space::L).align_center()), row((state_mark(cycling), button("Next state").small().on_click(next))).gap(space::S).align_center())).gap(space::M).align_start();
    let now = std::time::SystemTime::now();
    let ago = |s: u64| now - std::time::Duration::from_secs(s);
    let times = row((
        labelled(t, "running for", elapsed(ago(42), true)),
        labelled(t, "running for", elapsed(ago(3 * 3600 + 12 * 60), true)),
        labelled(t, "changed", elapsed(ago(14 * 60), true).ago()),
        labelled(t, "changed", elapsed(ago(5), true).ago()),
    ))
    .gap(space::XL);
    let shown = cx.signal(true);
    let banners = column((
        banner("Connection lost. Retrying in 5 s.").tone(Tone::Negative).action("Retry", said("Retry")).shown(shown).width(520.0),
        banner("The model is slower than usual today.").width(520.0),
        button(move || if shown.get() { "Hide the banner" } else { "Show the banner" }).small().on_click(move || shown.update(|s| *s = !*s)),
    ))
    .gap(space::S)
    .align_start();
    let fields = column((
        text_input().placeholder("A text input"),
        text_area().placeholder("A text area: it grows with its lines, up to five, then scrolls").max_lines(5).width(520.0),
        selectable("Selectable text: drag across it, then Ctrl+C.").max_width(520.0),
    ))
    .gap(space::M)
    .align_start();
    let first: Vec<AnyView> = vec![
        AnyView::new(labelled(t, "Buttons", buttons)),
        AnyView::new(labelled(t, "Icon buttons, with tooltips", icon_buttons)),
        AnyView::new(labelled(t, "Chips", chips)),
        AnyView::new(labelled(t, "Badges", badges)),
        AnyView::new(labelled(t, "Separators", separators)),
        AnyView::new(labelled(t, "Toggles", toggles)),
        AnyView::new(labelled(t, "Segmented, select, menu", choices)),
    ];
    let second: Vec<AnyView> = vec![
        AnyView::new(labelled(t, "State marks", marks)),
        AnyView::new(labelled(t, "Elapsed", times)),
        AnyView::new(labelled(t, "Banners", banners)),
        AnyView::new(labelled(t, "Fields", fields)),
    ];
    let shown = match half {
        1 => first,
        2 => second,
        _ => first.into_iter().chain(second).collect(),
    };
    column(shown).gap(space::XL).align_start()
}

const SAMPLE: &str = "## Markdown\n\nA paragraph with **bold**, *italic*, ~~struck~~, `inline_code()` and [a link](https://commonmark.org), wrapping at the block's width like any text.\n\n- A list item\n- Another, with a list in it:\n  1. first\n  2. second\n- [x] a task done\n- [ ] a task to do\n\n> A quote, with a stripe down its side.\n>\n> Its second paragraph.\n\n---\n\n```rust\nfn main() {\n    println!(\"a fenced code block\");\n}\n```\n";

const DIFF: &str = "@@ -1,3 +1,3 @@\n fn greet(name: &str) {\n-    println!(\"Hello {}\", name);\n+    println!(\"Hello, {name}!\");\n }\n";

/// The universal blocks: `half` 1 Markdown, 2 code, panels and disclosures, 0 all.
fn blocks(cx: &mut Cx, half: u8) -> impl View + use<> {
    let theme = cx.theme().clone();
    let t = &theme;
    let md = markdown(SAMPLE).on_link(|t| eprintln!("gallery: link to {t}")).width(640.0);
    let [r, g, b, _] = t.negative;
    let [r2, g2, b2, _] = t.positive;
    let diff_spans = DIFF.split_inclusive('\n').map(|l| match l.as_bytes().first() {
        Some(b'-') => zax::span(l).color(t.negative),
        Some(b'+') => zax::span(l).color(t.positive),
        Some(b'@') => zax::span(l).color(t.text_dim),
        _ => zax::span(l),
    }).collect::<Vec<_>>();
    let code = column((
        code_block("cargo run --release --example gallery\n").lang("sh").width(640.0),
        code_block(DIFF).lang("diff").spans(diff_spans).tints(vec![LineTint { first: 2, count: 1, color: [r, g, b, 0.12] }, LineTint { first: 3, count: 1, color: [r2, g2, b2, 0.12] }]).wrap().width(640.0),
    ))
    .gap(space::M)
    .align_start();
    let small = t.type_scale.small;
    let panels = row((
        panel((rich(vec![span("A panel").weight(600)]).size(small), rich(vec![span("Its children on the sunken tone.")]).size(small).color(t.text_dim))).width(280.0),
        column((
            column((text("First row of a panel spread over rows"),)).padding_xy(space::M, space::S).panel_part(PanelPart::First),
            column((text("A middle row"),)).padding_xy(space::M, space::S).panel_part(PanelPart::Middle),
            column((text("The last row"),)).padding_xy(space::M, space::S).panel_part(PanelPart::Last),
        ))
        .width(340.0),
    ))
    .gap(space::XL)
    .align_start();
    let open = cx.signal(std::env::var_os("GALLERY_OPEN").is_some());
    let disclosures = column((
        disclosure(text("Thought for 12 s"), move || markdown("The user wants **word-by-word** dragging after a double-click. That lives in `edit_drag`.").size(small).padding_xy(space::XL, space::S)).open(open),
        disclosure(text("Ran cargo test"), || code_block("test result: ok. 404 passed; 0 failed\n").lang("text").padding_xy(space::XL, space::S)),
    ))
    .gap(space::S)
    .width(640.0)
    .align_start();
    let first: Vec<AnyView> = vec![AnyView::new(md)];
    let second: Vec<AnyView> = vec![
        AnyView::new(labelled(t, "Code blocks", code)),
        AnyView::new(labelled(t, "Panels", panels)),
        AnyView::new(labelled(t, "Disclosures", disclosures)),
    ];
    let shown = match half {
        1 => first,
        2 => second,
        _ => first.into_iter().chain(second).collect(),
    };
    column(shown).gap(space::XL).align_start()
}

const MESSAGES: [&str; 4] = [
    "Can you make dragging after a **double-click** go word by word?",
    "Yes. A drag after a double press now goes by whole words, and after a triple press by whole lines. The change is in `edit_drag`:\n\n```rust\nSome((held, true)) => caret::whole(held, caret::word_at(b, lx, ly)),\n```",
    "Does it work across paragraphs too?",
    "It does, inside a selection group. Drag from here into the message above, or press Ctrl+A in any of them:\n\n- the parts are copied a blank line apart\n- rows far from the view are copied too",
];

const COMMANDS: [(&str, &str); 5] = [("clear", "start a new thread"), ("compact", "summarize the thread so far"), ("config", "open the settings"), ("help", "what the commands do"), ("model", "pick another model")];

/// Kapelle's `/` commands: while the caret is in a first word that starts with a slash, those
/// that begin with what follows it.
fn slash_commands(text: &str, caret: usize) -> Option<Suggestions> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    if !text.starts_with('/') || caret < 1 || caret > end {
        return None;
    }
    let query = &text[1..end];
    let items = COMMANDS.iter().filter(|(c, _)| c.starts_with(query)).map(|(c, d)| suggestion(format!("/{c}")).detail(*d).insert(format!("/{c} "))).collect();
    Some(Suggestions { range: 0..end, items })
}

/// What a chat is made of, from the general parts: threads to pick from, messages one selection
/// runs across (a drag held past the top or bottom scrolls), a list that grows an item at a time,
/// and a field that suggests `/` commands.
fn chat_parts(cx: &mut Cx) -> impl View + use<> {
    let theme = cx.theme().clone();
    let threads = Rows::new(["Word-by-word selection", "Universal blocks", "Compile times", "Scrolling physics", "Subsurfaces", "Power budget"].map(String::from));
    let selected: Signal<Option<String>> = cx.signal(Some("Word-by-word selection".into()));
    let sidebar = pick_list(threads, selected, |t: &String| t.clone(), |t: Signal<String>| text(move || t.get())).width(240.0);
    let messages = Rows::new(MESSAGES.map(String::from));
    let chat = scroll(for_rows(messages, |m: Signal<String>| markdown(move || m.get()).on_link(|t| eprintln!("gallery: link to {t}"))).gap(space::L).padding(space::M))
        .selection_group()
        .width(560.0)
        .height(360.0)
        .background(theme.sunken)
        .radius(radius::LARGE);
    let added = cx.signal(0u32);
    let grow = button("Add a list item").small().on_click(move || {
        let n = added.get_untracked() + 1;
        added.set(n);
        let last = messages.len() - 1;
        messages.update(last, |m| m.push_str(&format!("\n- item {n}, built alone")));
    });
    let draft = cx.signal(String::new());
    let composer = text_area().value(draft).placeholder("Write a message; / for commands").suggest(slash_commands).width(560.0);
    row((sidebar, column((chat, row((grow,)), composer)).gap(space::M).align_start())).gap(space::XL).align_start()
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
    // GALLERY_PART=2 starts at the motion section, 3 shows the keyboard alone: for pictures.
    let part = std::env::var("GALLERY_PART").unwrap_or_default();
    let sections: Vec<AnyView> = if part == "2" {
        vec![AnyView::new(header), AnyView::new(section(&theme, "Motion", motion(cx))), AnyView::new(section(&theme, "Text", styled_text())), AnyView::new(section(&theme, "Cursors", cursors(&theme)))]
    } else if part == "3" {
        vec![AnyView::new(header), AnyView::new(section(&theme, "Keyboard and popups", keyboard(cx)))]
    } else if part == "6" || part == "7" {
        let half = if part == "6" { 1 } else { 2 };
        vec![AnyView::new(header), AnyView::new(section(&theme, "Blocks", blocks(cx, half)))]
    } else if part == "8" {
        vec![AnyView::new(header), AnyView::new(section(&theme, "Chat parts", chat_parts(cx)))]
    } else if part == "4" || part == "5" {
        let half = if part == "4" { 1 } else { 2 };
        vec![AnyView::new(header), AnyView::new(section(&theme, "Components", components(cx, half)))]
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
            AnyView::new(section(&theme, "Keyboard and popups", keyboard(cx))),
            AnyView::new(section(&theme, "Components", components(cx, 0))),
            AnyView::new(section(&theme, "Blocks", blocks(cx, 0))),
            AnyView::new(section(&theme, "Chat parts", chat_parts(cx))),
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
