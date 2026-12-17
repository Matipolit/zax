//! A Kapelle-sized thread: about 1,350 rows of messages, paragraphs, the agent's work and code, in
//! one scroll area, kept the way Kapelle's window would keep them: `Rows`, changed one row at a
//! time as Kapelle's service sends them, shown with `for_rows`; the last paragraph streaming. For
//! measuring what a long chat costs.
//!
//!   cargo run --release --example heavy                 # a window
//!   cargo run --release --example heavy -- --stream     # the last row grows by a word every 33 ms
//!   cargo run --release --example heavy -- --bench      # headless: times each stage, prints a table

use std::time::{Duration, Instant};

use zax::{AnyView, Cx, Driver, Options, Rows, Signal, Theme, View, ViewExt, column, for_rows, rgb, row, scroll, spinner, text};

const ROWS: usize = 1350;

const WORDS: [&str; 24] = [
    "the", "layout", "pass", "streams", "into", "a", "row", "while", "scrolling", "keeps", "every", "glyph", "where", "it", "was", "and", "only", "what", "changed", "is", "drawn", "again", "zax", "Kapelle",
];

/// Deterministic words: `n` of them, starting at `seed`.
fn words(seed: usize, n: usize) -> String {
    let mut s = String::new();
    let mut x = seed.wrapping_mul(2654435761) | 1;
    for i in 0..n {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        if i > 0 {
            s.push(' ');
        }
        s.push_str(WORDS[x % WORDS.len()]);
    }
    s
}

/// What a row of the thread is, as Kapelle's core would hand it over.
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    User,
    Agent,
    /// The agent's work: its tool rows (title, detail).
    Work(Vec<(String, String)>),
    Code,
    /// The row being written, with a spinner.
    Streaming,
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    id: u32,
    kind: Kind,
    text: String,
}

fn stripe(color: u32) -> AnyView {
    AnyView::new(column(Vec::<AnyView>::new()).width(3.0).background(rgb(color)).layout(|s| {
        s.align_self = Some(zax::taffy::AlignItems::STRETCH);
        s.flex_shrink = 0.0;
    }))
}

/// A row's view. Its kind is fixed for its life; its text follows the row.
fn row_view(r: Signal<Row>) -> AnyView {
    let kind = r.with_untracked(|r| r.kind.clone());
    let body = move || r.with(|r| r.text.clone());
    let view = match kind {
        Kind::User | Kind::Agent => AnyView::new(row((stripe(if kind == Kind::User { 0x5c6070 } else { 0x6ea8fe }), text(body).grow(1.0))).gap(12.0)),
        Kind::Streaming => AnyView::new(row((stripe(0x6ea8fe), text(body).grow(1.0), spinner().size(16.0, 16.0).layout(|s| s.flex_shrink = 0.0))).gap(12.0)),
        Kind::Code => AnyView::new(row((stripe(0x6ea8fe), text(body).size(13.0).padding(12.0).background(rgb(0x16181d)).radius(8.0).grow(1.0))).gap(12.0)),
        Kind::Work(tools) => {
            let rows: Vec<AnyView> = tools
                .into_iter()
                .map(|(title, detail)| {
                    AnyView::new(
                        row((column(Vec::<AnyView>::new()).size(14.0, 14.0).background(rgb(0x8a8f9c)).radius(3.0), text(title).size(13.0), text(detail).size(12.0).dim()))
                            .gap(8.0)
                            .align_center(),
                    )
                })
                .collect();
            AnyView::new(row((stripe(0x6ea8fe), column(rows).gap(6.0).padding(12.0).background(rgb(0x262931)).radius(8.0).grow(1.0))).gap(12.0))
        }
    };
    AnyView::new(column((view,)).padding_xy(24.0, 4.0))
}

/// The thread's rows, in Kapelle's mix: per turn a user message, a few paragraphs, the agent's
/// work, now and then code; the last one streaming.
fn thread_rows() -> Vec<Row> {
    let mut out = Vec::new();
    let mut turn = 0;
    let push = |out: &mut Vec<Row>, kind: Kind, text: String| {
        let id = out.len() as u32;
        out.push(Row { id, kind, text });
    };
    while out.len() < ROWS - 1 {
        push(&mut out, Kind::User, words(turn * 31, 12 * (1 + turn % 2)));
        for p in 0..1 + turn % 3 {
            push(&mut out, Kind::Agent, words(turn * 31 + p + 1, 12 * (2 + (turn + p) % 4)));
        }
        let tools = (0..1 + turn % 4).map(|i| (format!("cargo test --release {}", words(turn * 17 + i, 2)), words(turn * 119 + i, 4))).collect();
        push(&mut out, Kind::Work(tools), String::new());
        if turn % 7 == 0 {
            let lines: Vec<String> = (0..6).map(|i| format!("    let {} = {}({});", words(turn + i, 1), words(turn * 3 + i, 1), i)).collect();
            push(&mut out, Kind::Code, lines.join("\n"));
        }
        turn += 1;
    }
    out.truncate(ROWS - 2);
    push(&mut out, Kind::Agent, words(1, 20));
    push(&mut out, Kind::Streaming, "Working…".to_owned());
    out
}

fn thread(rows: Rows<Row>) -> impl View + use<> {
    column((text(move || format!("{} rows", rows.len())).dim().padding_xy(24.0, 8.0), scroll(for_rows(rows, row_view).gap(4.0)).follow_end().grow(1.0)))
}

/// Words in a paragraph before the stream starts another, as Kapelle's core starts a new block at
/// a paragraph break: about 360 characters.
const PARAGRAPH: usize = 60;

/// Appends a word to the paragraph being written (the row above the spinner's); past
/// `PARAGRAPH` words a new paragraph starts. `split: false` keeps one paragraph growing.
fn stream_word(rows: Rows<Row>, n: usize, split: bool) {
    let at = rows.len() - 2;
    if split && rows.row(at).with_untracked(|r| r.text.split(' ').count()) >= PARAGRAPH {
        let id = 100_000 + n as u32;
        rows.insert(at + 1, Row { id, kind: Kind::Agent, text: WORDS[n % WORDS.len()].to_owned() });
        return;
    }
    rows.update(at, |row| {
        row.text.push(' ');
        row.text.push_str(WORDS[n % WORDS.len()]);
    });
}

struct Timing {
    name: &'static str,
    samples: Vec<Duration>,
    instances: usize,
    area: i64,
}

impl Timing {
    fn new(name: &'static str) -> Timing {
        Timing { name, samples: Vec::new(), instances: 0, area: 0 }
    }

    /// Times `step` `n` times, each followed by `update` and `paint`.
    fn run(name: &'static str, d: &mut Driver, n: usize, mut step: impl FnMut(&mut Driver, usize)) -> Timing {
        let mut t = Timing::new(name);
        for i in 0..n {
            let start = Instant::now();
            step(d, i);
            d.update();
            let p = d.paint();
            t.samples.push(start.elapsed());
            t.instances = p.instances;
            t.area = p.area;
        }
        t.print();
        t
    }

    fn print(&mut self) {
        self.samples.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let pick = |q: f64| self.samples[((self.samples.len() - 1) as f64 * q) as usize];
        println!("| {} | {:.3} | {:.3} | {:.3} | {} | {} |", self.name, ms(pick(0.5)), ms(pick(0.9)), ms(pick(1.0)), self.instances, self.area);
    }
}

fn bench() {
    let mut rows_signal = None;
    let t0 = Instant::now();
    let mut d = Driver::new(1.25, (1200, 900), Theme::default(), |cx: &mut Cx| {
        let _ = cx;
        let rows = Rows::new(thread_rows());
        rows_signal = Some(rows);
        thread(rows)
    });
    let first = d.paint();
    let mut build = Timing::new("build, lay out, paint");
    build.samples.push(t0.elapsed());
    build.instances = first.instances;
    build.area = first.area;
    let rows = rows_signal.unwrap();
    let nodes = d.ui.borrow().node_count();

    println!("{nodes} nodes, 1200x900 at scale 1.25\n");
    println!("| stage | p50 ms | p90 ms | max ms | instances | damaged px |");
    println!("|---|---|---|---|---|---|");
    build.print();

    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        let rss = status.lines().find(|l| l.starts_with("VmRSS")).unwrap_or("").split_whitespace().nth(1).unwrap_or("?").to_owned();
        println!("\nresident memory after building: {rss} kB\n");
    }
    Timing::run("idle iteration", &mut d, 200, |_, _| {});

    // It opens at its end, following it: the stream shows, and each new line scrolls it.
    Timing::run("stream a word, following the end", &mut d, 200, |_, i| stream_word(rows, i, true));

    d.pointer_move(400.0, 400.0);
    d.update();
    d.paint();
    Timing::run("scroll 3 px", &mut d, 200, |d, i| {
        d.scroll(if i < 100 { -3.0 } else { 3.0 });
    });
    Timing::run("pointer move", &mut d, 500, |d, i| {
        d.pointer_move(100.0 + (i % 50) as f32 * 10.0, 60.0 + (i % 60) as f32 * 10.0);
    });

    // Scrolled to the top: the stream grows out of view.
    d.pointer_move(400.0, 400.0);
    d.scroll(-1e7);
    d.update();
    d.paint();
    Timing::run("stream a word (end out of view)", &mut d, 200, |_, i| stream_word(rows, i + 200, true));
    // A row's text changes in the middle of the thread (a tool's state, say).
    Timing::run("change a row in the middle", &mut d, 100, |_, i| rows.update(ROWS / 2, |r| r.text = words(i, 12)));
    Timing::run("stream into one 3,000-char paragraph", &mut d, 200, |_, i| stream_word(rows, i + 400, false));
    Timing::run("append a row", &mut d, 50, |_, i| {
        let at = rows.len() - 1;
        rows.insert(at, Row { id: 10_000 + i as u32, kind: Kind::Agent, text: words(i, 30) });
    });
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--bench") {
        bench();
        return;
    }
    let streaming = args.iter().any(|a| a == "--stream");
    let options = Options { title: "zax heavy".into(), app_id: "zax.heavy".into(), size: (900, 700), ..Options::default() };
    let result = zax::run(options, move |cx| {
        let rows = Rows::new(thread_rows());
        if streaming {
            let mut n = 0;
            cx.interval(Duration::from_millis(33), move || {
                n += 1;
                stream_word(rows, n, true);
            });
        }
        thread(rows)
    });
    if let Err(e) = result {
        eprintln!("zax heavy: {e}");
        std::process::exit(1);
    }
}
