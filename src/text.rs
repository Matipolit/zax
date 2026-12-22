//! Text: Parley lays it out, swash rasterizes each glyph once into a CPU-side atlas, and the
//! renderer uploads only the atlas rows that changed. Layouts are built at the display scale,
//! so their positions are physical pixels.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use std::borrow::Cow;
use std::ops::Range;

use parley::{FontContext, FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily, Layout, LayoutContext, LineHeight, PositionedLayoutItem, StyleProperty};
use swash::FontRef;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::Format;

use crate::geom::Rect;
use crate::icons::Glyph;
use crate::render::Instance;

/// The brush Parley carries per span: its straight RGBA, and which span of the text it is
/// (`NO_SPAN` for none), so that a run knows its span's background and link.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Brush {
    pub color: [f32; 4],
    pub span: u16,
    /// Shaped at no size and drawn not at all (a Markdown symbol off the caret's line).
    pub hidden: bool,
}

pub const NO_SPAN: u16 = u16::MAX;

/// How a whole text is set: its families (empty: the generic sans-serif and monospace), size
/// and line height (`None`: the font's own), logical pixels, and colour.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub family: String,
    pub mono_family: String,
    pub size: f32,
    pub line: Option<f32>,
    pub color: [f32; 4],
    /// Code: monospace all through, with a tab stop every so many characters.
    pub code: Option<u8>,
}

impl TextStyle {
    pub fn plain(size: f32, color: [f32; 4]) -> TextStyle {
        TextStyle { family: String::new(), mono_family: String::new(), size, line: None, color, code: None }
    }
}

/// How one span differs from its text's style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpanStyle {
    pub weight: Option<u16>,
    pub italic: bool,
    pub size: Option<f32>,
    /// Its line height, logical, with its size (else the text's, in proportion).
    pub line: Option<f32>,
    pub color: Option<[f32; 4]>,
    pub mono: bool,
    /// Inline code: monospace, a size smaller, on the theme's code colour.
    pub code: bool,
    /// A rounded rectangle behind its glyphs, line by line.
    pub background: Option<[f32; 4]>,
    pub underline: bool,
    pub strike: bool,
    /// Where it leads: hovering underlines it, clicking hands this to the text's link handler.
    pub link: Option<String>,
    /// Takes no width and draws nothing; its line keeps its height.
    pub hidden: bool,
    /// Figures all of one width (`tnum`), for numbers that change in place.
    pub tabular: bool,
    /// May break between any two characters where a line has nowhere else to (a long hash, a
    /// wrapped diff).
    pub break_anywhere: bool,
}

/// A piece of styled text.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: SpanStyle,
}

/// A span of `text`, styled as its text is until told otherwise.
pub fn span(text: impl Into<String>) -> Span {
    Span { text: text.into(), style: SpanStyle::default() }
}

impl Span {
    /// May break anywhere where its line has nowhere else to.
    pub fn break_anywhere(mut self) -> Span {
        self.style.break_anywhere = true;
        self
    }

    /// Figures all of one width: a clock, a count that changes in place.
    pub fn tabular(mut self) -> Span {
        self.style.tabular = true;
        self
    }

    /// Weight 600.
    pub fn bold(self) -> Span {
        self.weight(600)
    }

    pub fn weight(mut self, weight: u16) -> Span {
        self.style.weight = Some(weight);
        self
    }

    pub fn italic(mut self) -> Span {
        self.style.italic = true;
        self
    }

    /// Its size, logical pixels.
    pub fn size(mut self, size: f32) -> Span {
        self.style.size = Some(size);
        self
    }

    pub fn color(mut self, color: [f32; 4]) -> Span {
        self.style.color = Some(color);
        self
    }

    pub fn mono(mut self) -> Span {
        self.style.mono = true;
        self
    }

    /// Inline code: monospace at 0.9 of the size beside it, on a small rounded background.
    pub fn code(mut self) -> Span {
        self.style.code = true;
        self.style.mono = true;
        self
    }

    pub fn background(mut self, color: [f32; 4]) -> Span {
        self.style.background = Some(color);
        self
    }

    pub fn underline(mut self) -> Span {
        self.style.underline = true;
        self
    }

    pub fn strike(mut self) -> Span {
        self.style.strike = true;
        self
    }

    /// A link to `target`, in the theme's link colour.
    pub fn link(mut self, target: impl Into<String>) -> Span {
        self.style.link = Some(target.into());
        self
    }
}

/// Styles a text line by line: given a line (without its break) and the state the line before it
/// ended in (0 for the first), the line's spans (bytes of it) and the state it ends in: inside a
/// block comment, say. A change styles its lines again, and those below only as long as the state
/// they start in is another. Its spans keep the text's size, and hold no links.
pub type LineStyler = std::rc::Rc<dyn Fn(&str, u32) -> (Vec<(Range<usize>, SpanStyle)>, u32)>;

/// Spans laid end to end: their text, and each style with the bytes it covers.
pub fn join_spans(spans: &[Span]) -> (String, Vec<(Range<usize>, SpanStyle)>) {
    let mut text = String::new();
    let mut ranges = Vec::with_capacity(spans.len());
    for s in spans {
        let start = text.len();
        text.push_str(&s.text);
        ranges.push((start..text.len(), s.style.clone()));
    }
    (text, ranges)
}

/// A link's place in a laid-out text: its run on one line, and where its underline goes
/// (physical pixels, relative to the text's origin), and which span it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkRect {
    pub rect: Rect,
    pub underline: Rect,
    pub span: u16,
}

pub const ATLAS_SIZE: u32 = 1024;

/// Glyphs are placed at whole pixels vertically and at quarter pixels horizontally.
const SUBPIXEL_STEPS: f32 = 4.0;

/// A fast hash for small keys of integers (rustc's FxHash): the glyph cache is looked up once per
/// glyph of every text laid out, and SipHash's resistance to flooding buys nothing here.
#[derive(Default, Clone, Copy)]
pub(crate) struct FxHasher {
    hash: u64,
}

impl FxHasher {
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn write_u8(&mut self, i: u8) {
        self.add(i as u64);
    }

    fn write_u32(&mut self, i: u32) {
        self.add(i as u64);
    }

    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    fn finish(&self) -> u64 {
        self.hash
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GlyphKey {
    font: u64,
    index: u32,
    /// Its variation coordinates, hashed (a variable font's weight is one), and whether it is
    /// emboldened or slanted to stand in for a face the font lacks.
    coords: u64,
    synthesis: u8,
    glyph: u32,
    size_bits: u32,
    subpixel: u8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct GlyphSlot {
    /// Where it is in the atlas; empty for glyphs with no ink (spaces).
    pub uv: Rect,
    left: i32,
    top: i32,
}

/// Places glyph images on shelves: rows as tall as their tallest glyph.
#[derive(Debug)]
pub struct ShelfPacker {
    size: u32,
    shelves: Vec<(u32, u32, u32)>, // y, height, next x
    next_y: u32,
}

impl ShelfPacker {
    pub fn new(size: u32) -> ShelfPacker {
        ShelfPacker { size, shelves: Vec::new(), next_y: 0 }
    }

    /// The top-left corner for a `w`×`h` image, with a pixel of gap so sampling never bleeds.
    pub fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let (w, h) = (w + 1, h + 1);
        if w > self.size {
            return None;
        }
        // The lowest shelf it fits on, without wasting more than half of the shelf's height.
        let mut best: Option<usize> = None;
        for (i, &(_, sh, x)) in self.shelves.iter().enumerate() {
            if sh >= h && sh <= h * 2 && x + w <= self.size && best.is_none_or(|b| sh < self.shelves[b].1) {
                best = Some(i);
            }
        }
        if let Some(i) = best {
            let shelf = &mut self.shelves[i];
            let at = (shelf.2, shelf.0);
            shelf.2 += w;
            return Some(at);
        }
        if self.next_y + h > self.size {
            return None;
        }
        let y = self.next_y;
        self.shelves.push((y, h, w));
        self.next_y += h;
        Some((0, y))
    }
}

/// The CPU copy of the glyph atlas (one byte of coverage per pixel), and the part of it the GPU
/// hasn't received yet.
pub struct Atlas {
    pub pixels: Vec<u8>,
    pub dirty: Rect,
    packer: ShelfPacker,
    glyphs: HashMap<GlyphKey, GlyphSlot, BuildHasherDefault<FxHasher>>,
    /// Icon images, by icon and size in physical pixels.
    pub(crate) icons: HashMap<(Glyph, u32), GlyphSlot, BuildHasherDefault<FxHasher>>,
    /// An image found no room since it last started over: what shows is to be drawn again in an
    /// atlas started over (`Ui::start_atlas_over`).
    pub full: bool,
    /// How many times it started over.
    pub resets: u32,
}

impl Atlas {
    fn new() -> Atlas {
        Atlas {
            pixels: vec![0; (ATLAS_SIZE * ATLAS_SIZE) as usize],
            dirty: Rect::EMPTY,
            packer: ShelfPacker::new(ATLAS_SIZE),
            glyphs: HashMap::default(),
            icons: HashMap::default(),
            full: false,
            resets: 0,
        }
    }

    /// Empties it: every glyph and icon is placed anew as it is next drawn.
    pub(crate) fn start_over(&mut self) {
        self.pixels.fill(0);
        self.dirty = Rect::new(0, 0, ATLAS_SIZE as i32, ATLAS_SIZE as i32);
        self.packer = ShelfPacker::new(ATLAS_SIZE);
        self.glyphs.clear();
        self.icons.clear();
        self.full = false;
        self.resets += 1;
    }

    /// Copies a `w`×`h` coverage image in; where it went. `None` if there is no room: the atlas
    /// is marked full, and nothing is kept of the image (it is placed once the atlas starts over).
    fn place(&mut self, w: u32, h: u32, data: &[u8]) -> Option<Rect> {
        let Some((ax, ay)) = self.packer.alloc(w, h) else {
            self.full = true;
            return None;
        };
        for row in 0..h {
            let src = &data[(row * w) as usize..((row + 1) * w) as usize];
            let at = ((ay + row) * ATLAS_SIZE + ax) as usize;
            self.pixels[at..at + w as usize].copy_from_slice(src);
        }
        let uv = Rect::new(ax as i32, ay as i32, w as i32, h as i32);
        self.dirty = self.dirty.union(&uv);
        Some(uv)
    }

    /// Where `icon` at `px` physical pixels is, rasterizing it the first time.
    pub(crate) fn icon(&mut self, icon: Glyph, px: u32) -> Rect {
        if let Some(slot) = self.icons.get(&(icon, px)) {
            return slot.uv;
        }
        let Some(uv) = self.place(px, px, &crate::icons::rasterize(icon, px)) else { return Rect::EMPTY };
        self.icons.insert((icon, px), GlyphSlot { uv, left: 0, top: 0 });
        uv
    }

    pub fn take_dirty(&mut self) -> Rect {
        std::mem::replace(&mut self.dirty, Rect::EMPTY)
    }
}

/// A paragraph: the text between two line breaks, shaped and broken on its own, so that a change
/// to one paragraph shapes that one alone, and painting and damage go paragraph by paragraph.
/// Where it is in its text is the text's to know (`TextBlock::range`, `TextBlock::y`): a change
/// above it moves it without touching it.
pub struct Para {
    pub layout: Layout<Brush>,
    /// What it was shaped from: its text, and its spans (ranges within it).
    text: String,
    spans: Vec<(Range<usize>, SpanStyle)>,
    /// With a link in it, which of the whole text's spans each of its own is (links name the
    /// text's); else empty.
    span_ids: Vec<u16>,
    /// By its own span: a background, and whether it is a link.
    marks: Vec<(Option<[f32; 4]>, bool)>,
    /// Its size as broken now, physical pixels.
    pub size: (f32, f32),
    /// An empty line's height: a line's of the span it is in.
    empty_height: Option<f32>,
    broken_at: Option<f32>,
    /// Glyph quads, decorations, links and what they cover, relative to its own origin.
    pub glyphs: Vec<Instance>,
    pub decor: Vec<Instance>,
    links: Vec<LinkRect>,
    pub ink: Rect,
    pub rasterized: bool,
    /// New whenever its glyphs may change: damage matches paragraphs by it. Its low `SERIAL` bits
    /// count the paragraphs shaped before it, the others how often it was broken anew.
    pub id: u64,
}

/// The part of a paragraph's id that stays when it is broken anew.
const SERIAL: u64 = (1 << 40) - 1;

impl Para {
    /// What it may paint, relative to its own origin: its ink once its quads are made, before that
    /// its box with `em` around it.
    pub fn reach(&self, em: i32) -> Rect {
        if self.rasterized { self.ink } else { Rect::new(-em, -em, self.size.0.ceil() as i32 + 2 * em, self.size.1.ceil() as i32 + 2 * em) }
    }

    /// Breaks its lines at `max_width`, unless they already are: broken anew, it is another to
    /// damage, and needs its quads made again. Returns whether it was.
    fn break_at(&mut self, max_width: Option<f32>) -> bool {
        if self.broken_at == max_width {
            return false;
        }
        self.layout.break_all_lines(max_width);
        self.size = (self.layout.width(), self.empty_height.unwrap_or_else(|| self.layout.height()));
        self.broken_at = max_width;
        self.rasterized = false;
        self.id = self.id.wrapping_add(SERIAL + 1);
        true
    }

    /// Its spans are the text's `ids` now.
    fn number_spans(&mut self, ids: Vec<u16>) {
        for l in &mut self.links {
            if let Some(k) = self.span_ids.iter().position(|&g| g == l.span) {
                l.span = ids[k];
            }
        }
        self.span_ids = ids;
    }
}

/// A band of a text: from `y0` down to `y1`, physical pixels below its origin, before its zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub y0: f32,
    pub y1: f32,
}

impl Band {
    pub const ALL: Band = Band { y0: f32::NEG_INFINITY, y1: f32::INFINITY };

    pub fn holds(&self, other: &Band) -> bool {
        self.y0 <= other.y0 && other.y1 <= self.y1
    }

    /// With as much again above and below.
    pub fn with_margin(self) -> Band {
        let m = (self.y1 - self.y0).max(0.0) + 64.0;
        Band { y0: self.y0 - m, y1: self.y1 + m }
    }
}

/// A text as it was on screen before it changed: for damage.
pub struct Painted {
    /// Its paragraphs within `band`.
    pub ghosts: Vec<Ghost>,
    pub band: Band,
    /// What all of it covered, relative to its origin.
    pub bounds: Rect,
    /// How many paragraphs were shaped before it changed.
    serial: u64,
}

impl Painted {
    /// Whether `p` was shaped since.
    pub fn is_new(&self, p: &Para) -> bool {
        p.id & SERIAL > self.serial
    }
}

/// A paragraph as it was before its text changed.
pub struct Ghost {
    pub id: u64,
    pub y: f32,
    /// What it painted, relative to its own origin.
    pub reach: Rect,
    /// It is in the changed text too, there or elsewhere.
    pub kept: bool,
    /// Its quads, if it isn't.
    pub glyphs: Vec<Instance>,
    pub decor: Vec<Instance>,
    /// Whether its quads were made (else `reach` is an estimate).
    pub rasterized: bool,
}

/// Where a text differs from its last: outside of it, both have the same characters and spans.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// These bytes of the old text became `new_len` others.
    old: Range<usize>,
    new_len: usize,
    /// The old text's spans from the `spans_from`th on are numbered `spans_by` more.
    spans_from: usize,
    spans_by: isize,
}

/// How many bytes `a` and `b` start with in common.
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    const STEP: usize = 256;
    let n = a.len().min(b.len());
    let mut i = 0;
    while i + STEP <= n && a[i..i + STEP] == b[i..i + STEP] {
        i += STEP;
    }
    i + a[i..n].iter().zip(&b[i..n]).take_while(|(x, y)| x == y).count()
}

/// How many bytes `a` and `b` end with in common.
fn common_suffix(a: &[u8], b: &[u8]) -> usize {
    const STEP: usize = 256;
    let n = a.len().min(b.len());
    let (a, b) = (&a[a.len() - n..], &b[b.len() - n..]);
    let mut i = n;
    while i >= STEP && a[i - STEP..i] == b[i - STEP..i] {
        i -= STEP;
    }
    n - i + a[..i].iter().rev().zip(b[..i].iter().rev()).take_while(|(x, y)| x == y).count()
}

/// The bytes of `old` that `new` has others in place of, and how many: what is left between what
/// they start with and end with in common.
pub fn text_change(old: &str, new: &str) -> (Range<usize>, usize) {
    let (old, new) = (old.as_bytes(), new.as_bytes());
    let start = common_prefix(old, new);
    let end = common_suffix(&old[start..], &new[start..]);
    (start..old.len() - end, new.len() - end - start)
}

impl Change {
    /// `range` of a text became `new_len` other bytes, and its spans `old_spans` became
    /// `new_spans`: the least that holds both changes.
    pub fn new(range: Range<usize>, new_len: usize, old_spans: &[(Range<usize>, SpanStyle)], new_spans: &[(Range<usize>, SpanStyle)]) -> Change {
        let (a, b, c) = (range.start, range.end, range.start + new_len);
        let moved = |at: usize| at + c - b;
        let before = old_spans.iter().zip(new_spans).take_while(|((r, s), (q, t))| r == q && (b == c || r.end <= a) && s == t).count();
        let after = old_spans[before..].iter().rev().zip(new_spans[before..].iter().rev()).take_while(|((r, s), (q, t))| ((r.start >= b && moved(r.start) == q.start && moved(r.end) == q.end) || (b == c && r == q)) && s == t).count();
        // The others were, or are, on what they cover.
        let (mut start, mut past) = (a, 0);
        for (r, _) in &old_spans[before..old_spans.len() - after] {
            start = start.min(r.start);
            past = past.max(r.end.saturating_sub(b));
        }
        for (q, _) in &new_spans[before..new_spans.len() - after] {
            start = start.min(q.start);
            past = past.max(q.end.saturating_sub(c));
        }
        Change { old: start..b + past, new_len: c + past - start, spans_from: old_spans.len() - after, spans_by: new_spans.len() as isize - old_spans.len() as isize }
    }
}

/// A run of paragraphs something is to be worked out again for, if any: the least that holds each.
#[derive(Clone, Debug, Default, PartialEq)]
struct Stale(Option<Range<usize>>);

impl Stale {
    fn add(&mut self, r: Range<usize>) {
        self.0 = Some(match self.0.take() {
            Some(s) => s.start.min(r.start)..s.end.max(r.end),
            None => r,
        });
    }

    /// The paragraphs `at` became `n` others, which are stale.
    fn splice(&mut self, at: &Range<usize>, n: usize) {
        let end = at.start + n;
        if let Some(s) = &mut self.0 {
            let moved = |i: usize| if i <= at.start { i } else if i >= at.end { i - at.end + end } else { end };
            *s = moved(s.start)..moved(s.end);
        }
        self.add(at.start..end);
    }

    fn take(&mut self) -> Range<usize> {
        self.0.take().unwrap_or(0..0)
    }
}

/// The size of each paragraph of a text broken at a width, and of them all: Taffy asks for the
/// same few widths several times a pass.
struct Column {
    width: Option<f32>,
    sizes: Vec<(f32, f32)>,
    /// Those not measured yet, among them: their sizes are NaN.
    stale: Stale,
    total: Option<(f32, f32)>,
    /// When it was last asked for.
    used: u64,
}

/// The widths a text keeps its paragraphs' sizes at.
const COLUMNS: usize = 6;

/// A laid-out piece of text, ready to paint: its paragraphs, each laid out on its own and stacked.
///
/// A text may have a hundred thousand of them and change with every key, so a change is made in
/// place (`TextSystem::reshape`). What says where each paragraph is, is in arrays of their own:
/// going through one of those takes microseconds, where going to each paragraph takes
/// milliseconds. The paragraphs are gone to only where they changed, or show.
pub struct TextBlock {
    /// Boxed: a line added moves a pointer for each one after it, not all of them.
    #[allow(clippy::vec_box)]
    pub paras: Vec<Box<Para>>,
    /// Where each paragraph starts in the text, and the text's length.
    starts: Vec<usize>,
    len: usize,
    /// The state each one ends in, for a text styled line by line (`LineStyler`).
    ends: Vec<u32>,
    /// Each one's top, physical pixels below the text's origin, before rounding: right for the
    /// width `tops_at`, but for the stale ones and what they move below them.
    tops: Vec<f32>,
    tops_at: Option<f32>,
    tops_stale: Stale,
    /// What each one's quads cover, relative to its own origin, once made.
    inks: Vec<Rect>,
    columns: Vec<Column>,
    asked: u64,
    /// The width every paragraph is broken at, but for the loose ones.
    common: Option<f32>,
    loose: Stale,
    /// Those that may lack their quads.
    raw: Stale,
    /// How many have links.
    linked: usize,
    /// The most a paragraph's quads pass its top or bottom by.
    overhang: i32,
    style: TextStyle,
    /// Physical pixels per logical one, as shaped.
    scale: f32,
    /// Its largest size, physical: what a paragraph's ink may pass its box by.
    pub em: i32,
    /// Width and height of the layout box, physical pixels.
    pub size: (f32, f32),
    /// What its glyphs cover, relative to the origin (once rasterized).
    pub ink: Rect,
    /// Where its links are, line by line, relative to the origin.
    pub links: Vec<LinkRect>,
    /// The width its lines were last broken at, physical pixels; `None`: unbounded.
    pub broken_at: Option<f32>,
    /// Whether every paragraph's quads match its line breaks.
    pub rasterized: bool,
}

/// `y` (not negative) to the nearest whole number, as `f32::round`: a few instructions, where
/// that is a call.
fn whole(y: f32) -> i32 {
    let down = y as i32;
    down + (y - down as f32 >= 0.5) as i32
}

/// How many of the first of `0..n` `f` holds for (those before the first it doesn't).
fn count_while(n: usize, f: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if f(mid) { lo = mid + 1 } else { hi = mid }
    }
    lo
}

impl TextBlock {
    /// One of no paragraphs yet.
    fn new(style: &TextStyle, scale: f32) -> TextBlock {
        TextBlock {
            paras: Vec::new(),
            starts: Vec::new(),
            len: 0,
            ends: Vec::new(),
            tops: Vec::new(),
            tops_at: None,
            tops_stale: Stale::default(),
            inks: Vec::new(),
            columns: Vec::new(),
            asked: 0,
            common: Some(-1.0),
            loose: Stale::default(),
            raw: Stale::default(),
            linked: 0,
            overhang: 0,
            style: style.clone(),
            scale,
            em: 0,
            size: (0.0, 0.0),
            ink: Rect::EMPTY,
            links: Vec::new(),
            broken_at: Some(-1.0),
            rasterized: false,
        }
    }

    /// Paragraph `i`'s bytes in the text (its line break not included).
    pub fn range(&self, i: usize) -> Range<usize> {
        self.starts[i]..self.starts.get(i + 1).map_or(self.len, |s| s - 1)
    }

    /// Paragraph `i`'s top, physical pixels below the text's origin, whole.
    pub fn y(&self, i: usize) -> f32 {
        whole(self.tops[i]) as f32
    }

    /// The bytes of its text.
    pub fn text_len(&self) -> usize {
        self.len
    }

    /// Its quads are to be made again (the atlas started over): they point into it.
    pub(crate) fn unrasterize(&mut self) {
        self.rasterized = false;
        for p in &mut self.paras {
            p.rasterized = false;
        }
        self.raw.add(0..self.paras.len());
    }

    /// Takes `color` for what has no colour of its own: its glyphs are made again, its shaping
    /// and line breaks kept.
    pub fn recolor(&mut self, color: [f32; 4]) {
        if self.style.color != color {
            self.style.color = color;
            self.unrasterize();
        }
    }

    /// The paragraph holding byte `at` (a line break belongs to the paragraph it ends).
    pub fn para_at(&self, at: usize) -> usize {
        self.starts.partition_point(|&s| s <= at).saturating_sub(1)
    }

    /// The paragraph at `y` (physical, from the origin), the nearest if none is.
    pub fn para_at_y(&self, y: f32) -> usize {
        let n = self.paras.len();
        count_while(n, |i| self.y(i) + self.paras[i].size.1 <= y).min(n.saturating_sub(1))
    }

    /// The paragraphs that may paint within `band`: every one that does, and a few around.
    pub fn paras_in(&self, band: Band) -> Range<usize> {
        let n = self.paras.len();
        let m = self.em.max(self.overhang) as f32 + 2.0;
        let first = count_while(n, |i| self.tops.get(i + 1).is_some_and(|below| below + m < band.y0));
        first..count_while(n, |i| self.tops[i] - m <= band.y1).max(first)
    }

    /// Puts `paras`, starting at `starts` and ending in the states `ends`, in place of its
    /// paragraphs `at`, in a text of `len` bytes now. What follows from its paragraphs is stale until its lines are broken.
    #[allow(clippy::vec_box)]
    fn splice(&mut self, at: Range<usize>, paras: Vec<Box<Para>>, starts: Vec<usize>, ends: Vec<u32>, len: usize) {
        let n = paras.len();
        let linked = |paras: &[Box<Para>]| paras.iter().filter(|p| !p.span_ids.is_empty()).count();
        self.linked = self.linked + linked(&paras) - linked(&self.paras[at.clone()]);
        self.paras.splice(at.clone(), paras);
        self.starts.splice(at.clone(), starts);
        self.ends.splice(at.clone(), ends);
        let by = len.wrapping_sub(self.len);
        for s in &mut self.starts[at.start + n..] {
            *s = s.wrapping_add(by);
        }
        self.len = len;
        self.tops.splice(at.clone(), std::iter::repeat_n(f32::NAN, n));
        self.inks.splice(at.clone(), std::iter::repeat_n(Rect::EMPTY, n));
        for c in &mut self.columns {
            c.sizes.splice(at.clone(), std::iter::repeat_n((f32::NAN, f32::NAN), n));
            c.stale.splice(&at, n);
            c.total = None;
        }
        for s in [&mut self.tops_stale, &mut self.loose, &mut self.raw] {
            s.splice(&at, n);
        }
        self.broken_at = Some(-1.0);
        self.size = (0.0, 0.0);
        self.rasterized = false;
    }

    /// What it painted within `band`, before its paragraphs `replaced` go: those give up their
    /// quads, for a diff.
    fn painted(&mut self, band: Band, replaced: &Range<usize>, serial: u64) -> Painted {
        let em = self.em;
        let ghosts = self
            .paras_in(band)
            .map(|i| {
                let y = self.y(i);
                let p = &mut self.paras[i];
                let kept = !replaced.contains(&i);
                let (glyphs, decor) = if kept { (Vec::new(), Vec::new()) } else { (std::mem::take(&mut p.glyphs), std::mem::take(&mut p.decor)) };
                Ghost { id: p.id, y, reach: p.reach(em), kept, glyphs, decor, rasterized: p.rasterized }
            })
            .collect();
        let estimate = Rect::new(-em, -em, self.size.0.ceil() as i32 + 2 * em, self.size.1.ceil() as i32 + 2 * em);
        Painted { ghosts, band, bounds: if self.rasterized { self.ink } else { self.ink.union(&estimate) }, serial }
    }

    /// Its paragraphs' sizes broken at `width`, all of them known: which of its columns. Those
    /// not measured at it yet are broken at it for that.
    fn column(&mut self, width: Option<f32>) -> usize {
        let n = self.paras.len();
        self.asked += 1;
        let at = self.columns.iter().position(|c| c.width == width).unwrap_or_else(|| {
            if self.columns.len() == COLUMNS {
                let oldest = (0..COLUMNS).min_by_key(|&i| self.columns[i].used).unwrap();
                self.columns.swap_remove(oldest);
            }
            self.columns.push(Column { width, sizes: vec![(f32::NAN, f32::NAN); n], stale: Stale(Some(0..n)), total: None, used: 0 });
            self.columns.len() - 1
        });
        let c = &mut self.columns[at];
        c.used = self.asked;
        for i in c.stale.take() {
            if c.sizes[i].0.is_nan() {
                if self.paras[i].break_at(width) {
                    self.loose.add(i..i + 1);
                    self.raw.add(i..i + 1);
                }
                c.sizes[i] = self.paras[i].size;
            }
        }
        if c.total.is_none() {
            c.total = Some(c.sizes.iter().fold((0.0f32, 0.0f32), |(w, h), s| (w.max(s.0), h + s.1)));
        }
        at
    }

    /// Stacks its paragraphs again, as tall as `heights` says, from the first stale one down to
    /// where they are as they were.
    fn stack(&mut self, column: usize) {
        let sizes = &self.columns[column].sizes;
        let stale = self.tops_stale.take();
        let first = stale.start;
        let mut y = if first == 0 { 0.0 } else { self.tops[first - 1] + sizes[first - 1].1 };
        for (i, (top, size)) in self.tops[first..].iter_mut().zip(&sizes[first..]).enumerate() {
            if first + i >= stale.end && *top == y {
                break;
            }
            *top = y;
            y += size.1;
        }
    }
}

pub struct TextSystem {
    font_cx: FontContext,
    layout_cx: LayoutContext<Brush>,
    scale_cx: ScaleContext,
    pub atlas: Atlas,
    /// Paragraphs shaped so far: for measuring and tests.
    pub shaped: usize,
    next_para: u64,
    /// For the code style last measured (its family, size and scale): how wide a character and a
    /// tab are, physical pixels.
    cell: Option<((String, f32, f32), (f32, f32))>,
}

/// What a text is shaped anew from (`TextSystem::reshape`).
#[derive(Default)]
pub struct Last<'a> {
    /// The same text's last shape: its paragraphs that are the same in the new text, those before
    /// and after what changed, stay where they are in it.
    pub block: Option<TextBlock>,
    /// Where to look for what changed; without it, everywhere.
    pub change: Option<Change>,
    /// Where to say what the old text painted, for damage.
    pub band: Option<Band>,
    /// Styles it line by line, instead of by its spans.
    pub lines: Option<&'a LineStyler>,
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

/// A paragraph a text wants: its byte range, its spans (ranges within it) and which of the text's
/// spans they are.
type Wanted = (Range<usize>, Vec<(Range<usize>, SpanStyle)>, Vec<u16>);

/// A text's paragraphs in `part` of it (from a paragraph's start to one's end).
fn split_paras(text: &str, part: Range<usize>, spans: &[(Range<usize>, SpanStyle)]) -> Vec<Wanted> {
    let mut paras: Vec<Wanted> = Vec::new();
    let mut start = part.start;
    for (i, _) in text[part.clone()].match_indices('\n') {
        paras.push((start..part.start + i, Vec::new(), Vec::new()));
        start = part.start + i + 1;
    }
    paras.push((start..part.end, Vec::new(), Vec::new()));
    for (g, (r, s)) in spans.iter().enumerate() {
        if r.start > part.end || r.end < part.start || r.is_empty() || *s == SpanStyle::default() {
            continue;
        }
        let first = paras.partition_point(|p| p.0.end < r.start);
        for p in &mut paras[first..] {
            if p.0.start >= r.end {
                break;
            }
            let (a, b) = (r.start.max(p.0.start), r.end.min(p.0.end));
            if a < b {
                p.1.push((a - p.0.start..b - p.0.start, s.clone()));
                p.2.push(g as u16);
            } else if p.0.is_empty() && r.start <= p.0.start && p.0.start < r.end && p.1.is_empty() {
                // An empty line inside a span takes its style (its height is its font's).
                p.1.push((0..0, s.clone()));
                p.2.push(g as u16);
            }
        }
    }
    paras
}

/// The system's fonts loaded ahead on a thread of their own (`preload_fonts`): what the next
/// `TextSystem::new` takes instead of loading them itself.
static PRELOADED: std::sync::Mutex<Option<std::sync::mpsc::Receiver<FontContext>>> = std::sync::Mutex::new(None);

/// What fontconfig is asked for the first time a text needs a font its families don't have
/// (tens of milliseconds each): the symbols and emoji a chat often shows, and Markdown's end mark.
const FALLBACK_SAMPLE: &str = "▍ ✓ ✗ → ← ↑ ↓ … • ● ○ ■ □ ▶ ★ ⚠ ✔ ❌ 😀 👍 🎉";

/// Shapes `text` in each of `families` (the system's sans and monospace after them), as a text
/// would be: whatever fonts that finds are found once, and kept by the collection.
fn shape_sample(font_cx: &mut FontContext, families: &[String], text: &str) {
    let mut layout_cx = LayoutContext::<Brush>::new();
    for (name, generic) in families.iter().map(|f| (f.as_str(), GenericFamily::SansSerif)).chain([("", GenericFamily::SansSerif), ("", GenericFamily::Monospace)]) {
        let family = if name.is_empty() { generic.into() } else { FontFamily::List(Cow::Owned(vec![FontFamilyName::named(name), generic.into()])) };
        let mut builder = layout_cx.ranged_builder(font_cx, text, 1.0, true);
        builder.push_default(StyleProperty::FontFamily(family));
        builder.push_default(StyleProperty::FontSize(14.0));
        let _: Layout<Brush> = builder.build(text);
    }
}

/// Loads the system's fonts, and finds those of `families`, on a thread of their own while the
/// caller goes on (the window connects, the GPU starts): fontconfig takes tens of milliseconds
/// for it. The next `TextSystem::new` waits for them.
pub(crate) fn preload_fonts(families: Vec<String>) {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new().name("zax fonts".into()).spawn(move || {
        let mut font_cx = FontContext::new();
        shape_sample(&mut font_cx, &families, "Ag");
        let _ = sender.send(font_cx);
    });
    if spawned.is_ok() {
        *PRELOADED.lock().unwrap() = Some(receiver);
    }
}

impl TextSystem {
    pub fn new() -> TextSystem {
        let preloaded = PRELOADED.lock().unwrap().take().and_then(|receiver| receiver.recv().ok());
        TextSystem { font_cx: preloaded.unwrap_or_default(), layout_cx: LayoutContext::new(), scale_cx: ScaleContext::new(), atlas: Atlas::new(), shaped: 0, next_para: 0, cell: None }
    }

    /// Finds, on a thread of its own, the fonts that the symbols and emoji a chat often shows
    /// fall back to (`FALLBACK_SAMPLE`), so that the first text needing one doesn't wait for
    /// fontconfig. The collection's system fonts are shared with the clone it works on.
    pub(crate) fn warm_fallbacks(&self, families: Vec<String>) {
        let collection = self.font_cx.collection.clone();
        let _ = std::thread::Builder::new().name("zax fallback fonts".into()).spawn(move || {
            let mut font_cx = FontContext { collection, source_cache: Default::default() };
            shape_sample(&mut font_cx, &families, FALLBACK_SAMPLE);
        });
    }

    /// Shapes `text` once, set as `style` says with `spans` (byte ranges of it) styled their own
    /// way, a paragraph at a time; its lines are broken later, as often as the width changes.
    pub fn shape(&mut self, text: &str, style: &TextStyle, spans: &[(Range<usize>, SpanStyle)], scale: f32) -> TextBlock {
        let mut block = self.reshape(text, style, spans, scale, Last::default()).0;
        Self::break_lines(&mut block, None);
        block
    }

    /// As `shape`, from what `last` says of the text before it changed. Also returns what that
    /// painted in the band asked for.
    pub fn reshape(&mut self, text: &str, style: &TextStyle, spans: &[(Range<usize>, SpanStyle)], scale: f32, last: Last) -> (TextBlock, Option<Painted>) {
        let Last { block: old, change, band, lines } = last;
        let serial = self.next_para;
        let mut painted = band.map(|band| Painted { ghosts: Vec::new(), band, bounds: Rect::EMPTY, serial });
        let mut block = match old {
            Some(b) if b.style == *style && b.scale == scale => b,
            // Set otherwise (another colour, size or scale), nothing is kept; what it painted
            // still is told, all of it gone.
            Some(mut b) => {
                painted = band.map(|band| b.painted(band, &(0..b.paras.len()), serial));
                TextBlock::new(style, scale)
            }
            None => TextBlock::new(style, scale),
        };
        let n = block.paras.len();
        // The paragraphs to look at, and where they are in the new text.
        let change = change.filter(|c| n > 0 && c.old.end <= block.len && block.len - c.old.len() + c.new_len == text.len());
        let (looked, part) = match &change {
            Some(c) => {
                let (first, last) = (block.para_at(c.old.start), block.para_at(c.old.end));
                (first..last + 1, block.starts[first]..block.range(last).end - c.old.len() + c.new_len)
            }
            None => (0..n, 0..text.len()),
        };
        let mut wanted = split_paras(text, part, spans);
        let same = |p: &Para, w: &Wanted| p.text == text[w.0.clone()] && (lines.is_some() || p.spans == w.1);
        let most = wanted.len().min(looked.len());
        let prefix = (0..most).take_while(|&i| same(&block.paras[looked.start + i], &wanted[i])).count();
        let suffix = (0..most - prefix).take_while(|&i| same(&block.paras[looked.end - 1 - i], &wanted[wanted.len() - 1 - i])).count();
        // Those kept may have their spans numbered anew: only links tell.
        if block.linked > 0 {
            if let Some(c) = change.filter(|c| c.spans_by != 0) {
                for (_, p) in block.paras.iter_mut().enumerate().filter(|(i, p)| !looked.contains(i) && !p.span_ids.is_empty()) {
                    let ids = p.span_ids.iter().map(|&g| if g as usize >= c.spans_from { (g as isize + c.spans_by) as u16 } else { g }).collect();
                    p.number_spans(ids);
                }
            }
            let last = wanted.len();
            let kept = (0..prefix).map(|i| (looked.start + i, i)).chain((0..suffix).map(|i| (looked.end - 1 - i, last - 1 - i)));
            for (i, w) in kept {
                if !block.paras[i].span_ids.is_empty() {
                    block.paras[i].number_spans(std::mem::take(&mut wanted[w].2));
                }
            }
        }
        wanted.truncate(wanted.len() - suffix);
        let mut replaced = looked.start + prefix..looked.end - suffix;
        let mut ends = vec![0; wanted.len() - prefix];
        if let Some(style_line) = lines {
            let into = |ends: &[u32], i: usize| if i == 0 { 0 } else { ends[i - 1] };
            let mut state = into(&block.ends, replaced.start);
            for (w, end) in wanted[prefix..].iter_mut().zip(&mut ends) {
                (w.1, state) = style_line(&text[w.0.clone()], state);
                *end = state;
            }
            // Those below start in another state than they did, until one ends as it did.
            let mut was = into(&block.ends, replaced.end);
            while replaced.end < n && state != was {
                let i = replaced.end;
                was = block.ends[i];
                let r = block.range(i);
                let moved = |at: usize| at + text.len() - block.len;
                let r = moved(r.start)..moved(r.end);
                let (spans, end) = style_line(&text[r.clone()], state);
                state = end;
                wanted.push((r, spans, Vec::new()));
                ends.push(end);
                replaced.end += 1;
            }
        }
        if let Some(band) = band.filter(|_| n > 0) {
            painted = Some(block.painted(band, &replaced, serial));
        }
        let mut starts = Vec::with_capacity(wanted.len() - prefix);
        let mut paras = Vec::with_capacity(wanted.len() - prefix);
        for w in wanted.into_iter().skip(prefix) {
            starts.push(w.0.start);
            paras.push(Box::new(self.shape_para(text, w, style, scale)));
        }
        // Not broken yet: kept paragraphs stay as they are broken until the layout pass says.
        block.splice(replaced, paras, starts, ends, text.len());
        let em = spans.iter().filter_map(|(_, s)| s.size).fold(style.size, f32::max);
        block.em = (em * scale).ceil() as i32;
        (block, painted)
    }

    /// How wide a character of a code text is, and a tab as its font has it, physical pixels.
    fn code_cell(&mut self, style: &TextStyle, scale: f32) -> (f32, f32) {
        let key = (style.mono_family.clone(), style.size, scale);
        if let Some((_, cell)) = self.cell.as_ref().filter(|(k, _)| *k == key) {
            return *cell;
        }
        let mut width = |s: &str| {
            let family = if style.mono_family.is_empty() { GenericFamily::Monospace.into() } else { FontFamily::List(Cow::Owned(vec![FontFamilyName::named(&style.mono_family), GenericFamily::Monospace.into()])) };
            let mut builder = self.layout_cx.ranged_builder(&mut self.font_cx, s, scale, true);
            builder.push_default(StyleProperty::FontFamily(family));
            builder.push_default(StyleProperty::FontSize(style.size));
            let mut layout: Layout<Brush> = builder.build(s);
            layout.break_all_lines(None);
            layout.full_width()
        };
        let cell = (width("0"), width("\t"));
        self.cell = Some((key, cell));
        cell
    }

    /// Shapes one paragraph.
    fn shape_para(&mut self, text: &str, (range, spans, span_ids): Wanted, style: &TextStyle, scale: f32) -> Para {
        fn family(name: &str, generic: GenericFamily) -> FontFamily<'_> {
            if name.is_empty() { generic.into() } else { FontFamily::List(Cow::Owned(vec![FontFamilyName::named(name), generic.into()])) }
        }
        let para_text = &text[range.clone()];
        let cell = style.code.filter(|_| para_text.contains('\t')).map(|tab| (tab.max(1) as usize, self.code_cell(style, scale)));
        let base = if style.code.is_some() { family(&style.mono_family, GenericFamily::Monospace) } else { family(&style.family, GenericFamily::SansSerif) };
        let mut builder = self.layout_cx.ranged_builder(&mut self.font_cx, para_text, scale, true);
        builder.push_default(StyleProperty::FontFamily(base));
        builder.push_default(StyleProperty::FontSize(style.size));
        builder.push_default(StyleProperty::Brush(Brush { color: style.color, span: NO_SPAN, hidden: false }));
        if let Some(line) = style.line {
            builder.push_default(StyleProperty::LineHeight(LineHeight::Absolute(line)));
        }
        let mut marks = Vec::new();
        for (i, (range, s)) in spans.iter().enumerate() {
            if range.is_empty() {
                continue;
            }
            let r = range.clone();
            builder.push(StyleProperty::Brush(Brush { color: s.color.unwrap_or(style.color), span: i as u16, hidden: s.hidden }), r.clone());
            if s.hidden {
                // No size and no advance, and no height in its line (an absolute line height
                // would centre a zero-size run on the baseline and grow the line): a line of
                // hidden runs alone takes no height, so a caller hides symbols only beside text.
                builder.push(StyleProperty::FontSize(0.0), r.clone());
                builder.push(StyleProperty::LineHeight(LineHeight::FontSizeRelative(0.0)), r.clone());
                continue;
            }
            if let Some(w) = s.weight {
                builder.push(StyleProperty::FontWeight(FontWeight::new(w as f32)), r.clone());
            }
            if s.italic {
                builder.push(StyleProperty::FontStyle(FontStyle::Italic), r.clone());
            }
            let size = s.size.unwrap_or(style.size) * if s.code { 0.9 } else { 1.0 };
            if size != style.size {
                builder.push(StyleProperty::FontSize(size), r.clone());
                // Its own line height, or the text's grown in proportion.
                match (s.line, style.line) {
                    (Some(line), _) => builder.push(StyleProperty::LineHeight(LineHeight::Absolute(line)), r.clone()),
                    (None, Some(line)) => builder.push(StyleProperty::LineHeight(LineHeight::FontSizeRelative(line / style.size)), r.clone()),
                    (None, None) => {}
                }
            }
            if s.mono {
                builder.push(StyleProperty::FontFamily(family(&style.mono_family, GenericFamily::Monospace)), r.clone());
            }
            if s.underline {
                builder.push(StyleProperty::Underline(true), r.clone());
            }
            if s.strike {
                builder.push(StyleProperty::Strikethrough(true), r.clone());
            }
            if s.break_anywhere {
                builder.push(StyleProperty::OverflowWrap(parley::OverflowWrap::Anywhere), r.clone());
            }
            if s.tabular {
                builder.push(StyleProperty::FontFeatures("\"tnum\" on".into()), r.clone());
            }
            if s.background.is_some() || s.link.is_some() {
                marks.resize(i + 1, (None, false));
                marks[i] = (s.background, s.link.is_some());
            }
        }
        if let Some((tab, (cell, own))) = cell {
            // Each tab as wide as it takes to come to its stop, and drawing nothing (fonts have a
            // box for it, if anything).
            let mut column = 0;
            for (i, c) in para_text.char_indices() {
                let wide = if c == '\t' { tab - column % tab } else { 1 };
                if c == '\t' {
                    builder.push(StyleProperty::LetterSpacing((wide as f32 * cell - own) / scale), i..i + 1);
                    builder.push(StyleProperty::Brush(Brush { color: style.color, span: NO_SPAN, hidden: true }), i..i + 1);
                }
                column += wide;
            }
        }
        let layout = builder.build(para_text);
        // An empty line is as tall as a line of the span it is in (Parley gives an empty text the
        // default font's height): measured as a space in that span's style.
        let empty_height = match spans.first() {
            Some((_, s)) if para_text.is_empty() => {
                let mut space = self.shape_para(" ", (0..1, vec![(0..1, SpanStyle { hidden: false, ..s.clone() })], vec![0]), style, scale);
                space.layout.break_all_lines(None);
                Some(space.layout.height())
            }
            _ => None,
        };
        self.shaped += 1;
        self.next_para += 1;
        Para {
            layout,
            text: para_text.to_owned(),
            spans,
            span_ids: if marks.iter().any(|(_, link)| *link) { span_ids } else { Vec::new() },
            marks,
            size: (0.0, 0.0),
            empty_height,
            broken_at: Some(-1.0),
            glyphs: Vec::new(),
            decor: Vec::new(),
            links: Vec::new(),
            ink: Rect::EMPTY,
            rasterized: false,
            id: self.next_para,
        }
    }

    /// Breaks its lines at `max_width` physical pixels (`None`: never), unless they already are;
    /// no reshaping. Paragraphs already broken so keep their quads.
    pub fn break_lines(block: &mut TextBlock, max_width: Option<f32>) {
        let n = block.paras.len();
        let column = block.column(max_width);
        let loose = block.loose.take();
        let elsewhere = if block.common == max_width { loose } else { 0..n };
        let mut changed = block.broken_at != max_width;
        for i in elsewhere {
            if block.paras[i].break_at(max_width) {
                block.raw.add(i..i + 1);
                changed = true;
            }
        }
        block.common = max_width;
        if block.tops_at != max_width {
            block.tops_at = max_width;
            block.tops_stale = Stale(Some(0..n));
        }
        block.stack(column);
        block.size = block.columns[column].total.unwrap();
        block.broken_at = max_width;
        if changed {
            block.rasterized = false;
        }
    }

    /// Its size broken at `max_width` (physical pixels; `None`: never), remembered per width:
    /// asking again breaks nothing.
    pub fn size_at(block: &mut TextBlock, max_width: Option<f32>) -> (f32, f32) {
        let column = block.column(max_width);
        // Measuring may have broken paragraphs elsewhere: they are broken back when laid out.
        if block.loose.0.is_some() || block.common != block.broken_at {
            block.rasterized = false;
        }
        block.columns[column].total.unwrap()
    }

    /// Makes the glyph quads of the paragraphs of `block` that lack them for their line breaks,
    /// rasterizing any glyph the atlas lacks; then its ink and links.
    pub fn rasterize(&mut self, block: &mut TextBlock) {
        if block.rasterized {
            return;
        }
        if block.loose.0.is_some() || block.common != block.broken_at {
            Self::break_lines(block, block.broken_at);
        }
        block.rasterized = true;
        let (scale, color) = (block.scale, block.style.color);
        for i in block.raw.take() {
            let p = &mut block.paras[i];
            if !p.rasterized {
                self.rasterize_para(p, scale, color);
            }
            block.inks[i] = p.ink;
        }
        let column = block.column(block.broken_at);
        let mut ink = Rect::EMPTY;
        let mut overhang = 0;
        for ((r, &top), size) in block.inks.iter().zip(&block.tops).zip(&block.columns[column].sizes) {
            if !r.is_empty() {
                let dy = whole(top);
                ink = ink.union(&Rect { y0: r.y0 + dy, y1: r.y1 + dy, ..*r });
                overhang = overhang.max(-r.y0).max(r.y1 - size.1 as i32);
            }
        }
        block.ink = ink;
        block.overhang = overhang;
        block.links.clear();
        if block.linked > 0 {
            for (p, &top) in block.paras.iter().zip(&block.tops) {
                let dy = whole(top);
                let shift = |r: Rect| if r.is_empty() { r } else { Rect { y0: r.y0 + dy, y1: r.y1 + dy, ..r } };
                block.links.extend(p.links.iter().map(|l| LinkRect { rect: shift(l.rect), underline: shift(l.underline), span: l.span }));
            }
        }
    }

    /// Makes one paragraph's quads, relative to its own origin; what has no colour of its own is
    /// `color`, the text's (so a new colour rasterizes again, without shaping again).
    fn rasterize_para(&mut self, para: &mut Para, scale: f32, color: [f32; 4]) {
        let text_color = color;
        para.rasterized = true;
        let mut glyphs = Vec::new();
        let mut decor = Vec::new();
        let mut links = Vec::new();
        let mut ink = Rect::EMPTY;
        for line in para.layout.lines() {
            let lm = line.metrics();
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(run) = item else { continue };
                let brush = run.style().brush;
                // Shaped at size 0, which swash would render unscaled: nothing of it is drawn.
                if brush.hidden {
                    continue;
                }
                let color = para.spans.get(brush.span as usize).and_then(|(_, s)| s.color).unwrap_or(text_color);
                // What its span draws besides glyphs: a background, a link's place, decorations.
                let (x0, x1) = (run.offset(), run.offset() + run.advance());
                let row = |y0: f32, y1: f32| Rect { x0: x0.floor() as i32, y0: y0.floor() as i32, x1: x1.ceil() as i32, y1: y1.ceil() as i32 };
                let line_box = row(lm.block_min_coord, lm.block_max_coord);
                let rm = run.run().font_metrics();
                let bar = |offset: f32, size: f32| {
                    let y = run.baseline() - offset;
                    row(y, y + size.max(1.0))
                };
                let (background, link) = para.marks.get(brush.span as usize).copied().unwrap_or((None, false));
                if let Some(bg) = background {
                    let pad = (2.0 * scale).round() as i32;
                    let r = Rect { x0: line_box.x0 - pad, x1: line_box.x1 + pad, ..line_box };
                    decor.push(Instance::quad(r, bg, crate::theme::radius::SMALL * scale, 0.0));
                    ink = ink.union(&r);
                }
                if link {
                    // Its underline shows while hovered: its pixels count as the text's own.
                    let underline = bar(rm.underline_offset, rm.underline_size);
                    links.push(LinkRect { rect: line_box, underline, span: para.span_ids[brush.span as usize] });
                    ink = ink.union(&underline);
                }
                for (d, m) in [(&run.style().underline, (rm.underline_offset, rm.underline_size)), (&run.style().strikethrough, (rm.strikethrough_offset, rm.strikethrough_size))] {
                    if let Some(d) = d {
                        let r = bar(d.offset.unwrap_or(m.0), d.size.unwrap_or(m.1));
                        decor.push(Instance::quad(r, color, 0.0, 0.0));
                        ink = ink.union(&r);
                    }
                }
                let font = run.run().font();
                let font_size = run.run().font_size();
                let Some(font_ref) = FontRef::from_index(font.data.data(), font.index as usize) else { continue };
                let coords = {
                    let mut h = FxHasher::default();
                    for c in run.run().normalized_coords() {
                        h.write_u32(c.to_bits() as u32);
                    }
                    h.finish()
                };
                let synthesis = run.run().synthesis();
                let skew = synthesis.skew().filter(|a| *a != 0.0);
                let synth = synthesis.embolden() as u8 | (skew.is_some() as u8) << 1;
                let key_of = |g: &parley::Glyph| {
                    let fract = g.x - g.x.floor();
                    let subpixel = ((fract * SUBPIXEL_STEPS).round() as u8) % SUBPIXEL_STEPS as u8;
                    let x = g.x.floor() as i32 + if (fract * SUBPIXEL_STEPS).round() >= SUBPIXEL_STEPS { 1 } else { 0 };
                    (GlyphKey { font: font.data.id(), index: font.index, coords, synthesis: synth, glyph: g.id, size_bits: font_size.to_bits(), subpixel }, x, g.y.round() as i32)
                };
                // Built only if a glyph of the run is missing from the atlas: with hinting on,
                // building one runs the font's own setup, which costs more than placing every
                // cached glyph of a run.
                let missing = run.positioned_glyphs().any(|g| !self.atlas.glyphs.contains_key(&key_of(&g).0));
                let mut scaler = missing.then(|| {
                    let coords = run.run().normalized_coords().iter().map(|c| c.to_bits());
                    self.scale_cx.builder(font_ref).size(font_size).hint(true).normalized_coords(coords).build()
                });
                for g in run.positioned_glyphs() {
                    let (key, x, y) = key_of(&g);
                    let subpixel = key.subpixel;
                    let slot = match self.atlas.glyphs.get(&key) {
                        Some(slot) => *slot,
                        None => {
                            let offset = swash::zeno::Vector::new(subpixel as f32 / SUBPIXEL_STEPS, 0.0);
                            let image = scaler.as_mut().and_then(|s| {
                                let mut render = Render::new(&[Source::Outline]);
                                render.format(Format::Alpha).offset(offset);
                                if synthesis.embolden() {
                                    render.embolden(font_size / 32.0);
                                }
                                if let Some(angle) = skew {
                                    render.transform(Some(swash::zeno::Transform::skew(swash::zeno::Angle::from_degrees(angle), swash::zeno::Angle::ZERO)));
                                }
                                render.render(s, g.id as u16)
                            });
                            let slot = match image {
                                Some(img) if img.placement.width > 0 && img.placement.height > 0 => {
                                    // A full atlas keeps nothing of it: once what shows is done,
                                    // the atlas starts over and it is drawn again.
                                    let Some(uv) = self.atlas.place(img.placement.width, img.placement.height, &img.data) else { continue };
                                    GlyphSlot { uv, left: img.placement.left, top: img.placement.top }
                                }
                                _ => GlyphSlot { uv: Rect::EMPTY, left: 0, top: 0 },
                            };
                            self.atlas.glyphs.insert(key, slot);
                            slot
                        }
                    };
                    if slot.uv.is_empty() {
                        continue;
                    }
                    let gx = x + slot.left;
                    let gy = y - slot.top;
                    let quad = Rect::new(gx, gy, slot.uv.width(), slot.uv.height());
                    ink = ink.union(&quad);
                    glyphs.push(Instance::glyph(quad, slot.uv, color));
                }
            }
        }
        para.glyphs = glyphs;
        para.decor = decor;
        para.links = links;
        para.ink = ink;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The atlas slot of the first glyph of `text` set at `weight` in Ubuntu Sans (a variable
    /// font: one file, its weight an axis).
    fn first_glyph_uv(ts: &mut TextSystem, text: &str, weight: u16) -> [f32; 4] {
        let style = TextStyle { family: "Ubuntu Sans".into(), ..TextStyle::plain(20.0, [1.0; 4]) };
        let spans = vec![(0..text.len(), SpanStyle { weight: Some(weight), ..SpanStyle::default() })];
        let mut block = ts.shape(text, &style, &spans, 1.0);
        ts.rasterize(&mut block);
        block.paras[0].glyphs[0].uv
    }

    #[test]
    fn a_glyph_at_another_weight_of_a_variable_font_is_its_own_image() {
        let mut ts = TextSystem::new();
        let regular = first_glyph_uv(&mut ts, "o", 400);
        let bold = first_glyph_uv(&mut ts, "o", 700);
        assert_ne!(regular, bold, "the bold o isn't the regular one's image");
        assert_eq!(first_glyph_uv(&mut ts, "o", 700), bold, "and is made once");
    }

    #[test]
    fn a_hidden_span_takes_no_width_and_draws_nothing() {
        let mut ts = TextSystem::new();
        let style = TextStyle { line: Some(20.0), ..TextStyle::plain(15.0, [1.0; 4]) };
        let hidden = SpanStyle { hidden: true, ..SpanStyle::default() };
        let mut shown = ts.shape("ab", &style, &[], 1.0);
        let mut with = ts.shape("**ab**", &style, &[(0..2, hidden.clone()), (4..6, hidden)], 1.0);
        ts.rasterize(&mut shown);
        ts.rasterize(&mut with);
        assert!((with.size.0 - shown.size.0).abs() < 0.01, "{:?} and {:?}", with.size, shown.size);
        assert_eq!(with.size.1, shown.size.1, "the line keeps its height");
        assert_eq!(with.paras[0].glyphs.len(), 2, "only a and b are drawn");
        assert_eq!(with.ink, shown.ink);
    }

    #[test]
    fn a_change_in_one_paragraph_shapes_that_paragraph_alone() {
        let mut ts = TextSystem::new();
        let style = TextStyle { line: Some(20.0), ..TextStyle::plain(15.0, [1.0; 4]) };
        let mut old = ts.shape("one\ntwo\nthree", &style, &[], 1.0);
        TextSystem::break_lines(&mut old, Some(200.0));
        ts.rasterize(&mut old);
        let ids: Vec<u64> = old.paras.iter().map(|p| p.id).collect();
        let before = ts.shaped;
        let (mut new, painted) = ts.reshape("one\ntwo!\nthree", &style, &[], 1.0, Last { block: Some(old), band: Some(Band::ALL), ..Last::default() });
        assert_eq!(ts.shaped - before, 1, "the middle paragraph only");
        assert_eq!((new.paras[0].id, new.paras[2].id), (ids[0], ids[2]), "the others are kept");
        assert_ne!(new.paras[1].id, ids[1]);
        let ghosts = painted.unwrap().ghosts;
        assert_eq!(ghosts.len(), 3);
        assert!(ghosts[1].rasterized && !ghosts[1].glyphs.is_empty(), "the replaced one gives its quads for a diff");
        TextSystem::break_lines(&mut new, Some(200.0));
        assert!(new.paras[0].rasterized && new.paras[2].rasterized, "kept paragraphs keep their quads");
        assert_eq!(new.range(2), 9..14);
        assert_eq!(new.y(2), 40.0);
    }

    #[test]
    fn a_line_inserted_shapes_only_it_and_moves_what_follows() {
        let mut ts = TextSystem::new();
        let style = TextStyle { line: Some(20.0), ..TextStyle::plain(15.0, [1.0; 4]) };
        let mut old = ts.shape("a\nb", &style, &[], 1.0);
        TextSystem::break_lines(&mut old, None);
        let ids: Vec<u64> = old.paras.iter().map(|p| p.id).collect();
        let before = ts.shaped;
        let (mut new, _) = ts.reshape("a\nnew\nb", &style, &[], 1.0, Last { block: Some(old), ..Last::default() });
        TextSystem::break_lines(&mut new, None);
        assert_eq!(ts.shaped - before, 1);
        assert_eq!((new.paras[0].id, new.paras[2].id), (ids[0], ids[1]));
        assert_eq!(new.y(2), 40.0);
    }

    /// Numbers for a test, the same every run.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
            (self.0 >> 33) as usize % n
        }

        /// A character's edge in `text`.
        fn place(&mut self, text: &str) -> usize {
            text.floor_char_boundary(self.below(text.len() + 1))
        }
    }

    #[test]
    fn a_text_changed_in_place_is_as_one_shaped_anew() {
        const PIECES: [&str; 9] = ["a", "word ", "\n", "\n\n", "é", "one two three four", "x\ny", "", "\nend"];
        const WIDTHS: [Option<f32>; 4] = [None, Some(60.0), Some(140.0), Some(0.0)];
        let mut ts = TextSystem::new();
        let style = TextStyle { line: Some(20.0), ..TextStyle::plain(15.0, [1.0; 4]) };
        for seed in 0..40 {
            let mut dice = Dice(seed);
            let styles = [
                SpanStyle { link: Some("x".into()), ..SpanStyle::default() },
                SpanStyle { size: Some(24.0), ..SpanStyle::default() },
                SpanStyle { background: Some([0.5; 4]), weight: Some(700), ..SpanStyle::default() },
                SpanStyle { color: Some([0.2; 4]), ..SpanStyle::default() },
            ];
            let mut text = "first line\nsecond\n\nfourth, a longer one".to_owned();
            let mut spans: Vec<(Range<usize>, SpanStyle)> = Vec::new();
            let mut block = ts.shape(&text, &style, &spans, 1.0);
            for step in 0..60 {
                let mut now = text.clone();
                let (a, b) = (dice.place(&text), dice.place(&text));
                // Mostly small changes, as typing is.
                let old = a.min(b)..if dice.below(4) == 0 { a.max(b) } else { a.min(b) };
                let piece = PIECES[dice.below(PIECES.len())];
                now.replace_range(old.clone(), piece);
                // Spans move with the text; now and then some come, go or change.
                let moved = |at: usize| if at <= old.start { at } else if at >= old.end { at - old.len() + piece.len() } else { old.start };
                let mut then: Vec<_> = spans.iter().map(|(r, s)| (moved(r.start)..moved(r.end), s.clone())).collect();
                match dice.below(5) {
                    0 => {
                        let (a, b) = (dice.place(&now), dice.place(&now));
                        let at = dice.below(then.len() + 1);
                        then.insert(at, (a.min(b)..a.max(b), styles[dice.below(4)].clone()));
                    }
                    1 if !then.is_empty() => {
                        then.remove(dice.below(then.len()));
                    }
                    _ => {}
                }
                let (range, len) = if dice.below(2) == 0 { text_change(&text, &now) } else { (old.clone(), piece.len()) };
                let change = (dice.below(8) > 0).then(|| Change::new(range, len, &spans, &then));
                block = ts.reshape(&now, &style, &then, 1.0, Last { block: Some(block), change, ..Last::default() }).0;
                (text, spans) = (now, then);
                // Several changes may come before it is laid out.
                if dice.below(4) == 0 {
                    continue;
                }
                let asked = WIDTHS[dice.below(4)];
                let width = WIDTHS[dice.below(3)];
                let mut anew = ts.shape(&text, &style, &spans, 1.0);
                let what = format!("seed {seed}, step {step}: {text:?} {spans:?}");
                assert_eq!(TextSystem::size_at(&mut block, asked), TextSystem::size_at(&mut anew, asked), "{what}");
                for b in [&mut block, &mut anew] {
                    TextSystem::break_lines(b, width);
                    ts.rasterize(b);
                }
                assert_eq!((block.size, block.ink, block.em, block.text_len()), (anew.size, anew.ink, anew.em, text.len()), "{what}");
                assert_eq!(block.links, anew.links, "{what}");
                assert_eq!(block.paras.len(), anew.paras.len(), "{what}");
                for i in 0..anew.paras.len() {
                    let (p, q) = (&block.paras[i], &anew.paras[i]);
                    assert_eq!((block.range(i), block.y(i), p.size), (anew.range(i), anew.y(i), q.size), "paragraph {i}, {what}");
                    assert!(p.glyphs == q.glyphs && p.decor == q.decor, "paragraph {i}'s quads, {what}");
                }
                // Every paragraph that paints in a band is among those looked at for it.
                let y0 = dice.below(200) as f32 - 20.0;
                let band = Band { y0, y1: y0 + dice.below(60) as f32 };
                let within = block.paras_in(band);
                for i in (0..block.paras.len()).filter(|i| !within.contains(i)) {
                    let (r, y) = (block.paras[i].reach(block.em), block.y(i));
                    assert!(r.is_empty() || y + r.y1 as f32 <= band.y0 || y + r.y0 as f32 >= band.y1, "paragraph {i} paints in {band:?}, {what}");
                }
            }
        }
    }

    /// A line's `"…"` in one colour, what is between `(` and `)`, over lines, in another.
    fn paint_line(line: &str, state: u32) -> (Vec<(Range<usize>, SpanStyle)>, u32) {
        let colored = |c: f32| SpanStyle { color: Some([c; 4]), ..SpanStyle::default() };
        let (mut spans, mut state, mut from) = (Vec::new(), state, 0);
        for (i, c) in line.char_indices() {
            match c {
                '(' if state == 0 => (state, from) = (1, i),
                ')' if state == 1 => {
                    spans.push((from..i + 1, colored(0.5)));
                    state = 0;
                }
                _ => {}
            }
        }
        if state == 1 && from < line.len() {
            spans.push((from..line.len(), colored(0.5)));
        }
        (spans, state)
    }

    #[test]
    fn a_text_styled_by_line_and_changed_in_place_is_as_one_styled_anew() {
        const PIECES: [&str; 8] = ["(", ")", "\n", "a(b\nc)d", "word ", "\t", "", ")\n("];
        let mut ts = TextSystem::new();
        let style = TextStyle { line: Some(20.0), code: Some(4), ..TextStyle::plain(15.0, [1.0; 4]) };
        let lines: LineStyler = std::rc::Rc::new(paint_line);
        for seed in 0..40 {
            let mut dice = Dice(seed);
            let mut text = "one (two\nthree\nfour) five\nsix\n\nseven".to_owned();
            let mut block = ts.reshape(&text, &style, &[], 1.0, Last { lines: Some(&lines), ..Last::default() }).0;
            for step in 0..60 {
                let mut now = text.clone();
                let (a, b) = (dice.place(&text), dice.place(&text));
                let old = a.min(b)..if dice.below(4) == 0 { a.max(b) } else { a.min(b) };
                let piece = PIECES[dice.below(PIECES.len())];
                now.replace_range(old.clone(), piece);
                let change = (dice.below(6) > 0).then(|| Change::new(old, piece.len(), &[], &[]));
                block = ts.reshape(&now, &style, &[], 1.0, Last { block: Some(block), change, lines: Some(&lines), ..Last::default() }).0;
                text = now;
                let mut anew = ts.reshape(&text, &style, &[], 1.0, Last { lines: Some(&lines), ..Last::default() }).0;
                for b in [&mut block, &mut anew] {
                    TextSystem::break_lines(b, Some(120.0));
                    ts.rasterize(b);
                }
                assert_eq!((&block.ends, block.size, block.paras.len()), (&anew.ends, anew.size, anew.paras.len()), "seed {seed}, step {step}: {text:?}");
                for (i, (p, q)) in block.paras.iter().zip(&anew.paras).enumerate() {
                    assert!(block.range(i) == anew.range(i) && p.spans == q.spans && p.glyphs == q.glyphs, "paragraph {i}, seed {seed}, step {step}: {text:?}");
                }
            }
        }
    }

    #[test]
    fn a_line_changed_styles_those_below_only_while_they_start_otherwise() {
        let mut ts = TextSystem::new();
        let style = TextStyle::plain(15.0, [1.0; 4]);
        let lines: LineStyler = std::rc::Rc::new(paint_line);
        let old = ts.reshape("a\nb\nc)\nd\ne", &style, &[], 1.0, Last { lines: Some(&lines), ..Last::default() }).0;
        let before = ts.shaped;
        let change = Some(Change::new(0..0, 1, &[], &[]));
        let new = ts.reshape("(a\nb\nc)\nd\ne", &style, &[], 1.0, Last { block: Some(old), change, lines: Some(&lines), ..Last::default() }).0;
        assert_eq!(ts.shaped - before, 3, "down to the line that closes it");
        assert_eq!(new.ends, [1, 1, 0, 0, 0]);
    }

    #[test]
    fn tabs_in_code_come_to_their_stops_and_draw_nothing() {
        let mut ts = TextSystem::new();
        let style = TextStyle { code: Some(4), ..TextStyle::plain(15.0, [1.0; 4]) };
        let mut x_of_last = |text: &str| {
            let mut b = ts.shape(text, &style, &[], 1.25);
            ts.rasterize(&mut b);
            let glyphs = &b.paras[0].glyphs;
            (glyphs.last().unwrap().rect[0], glyphs.len())
        };
        assert_eq!(x_of_last("\tb"), (x_of_last("    b").0, 1));
        assert_eq!(x_of_last("abc\tb"), (x_of_last("abc b").0, 4));
        assert_eq!(x_of_last("a\t\tb"), (x_of_last("a       b").0, 2));
    }

    #[test]
    fn a_change_is_found_from_both_ends() {
        assert_eq!(text_change("one two", "one, two"), (3..3, 1));
        assert_eq!(text_change("aaa", "aa"), (2..3, 0));
        assert_eq!(text_change("same", "same"), (4..4, 0));
        assert_eq!(text_change("", "new"), (0..0, 3));
        let long = "x".repeat(1000);
        assert_eq!(text_change(&format!("{long}a{long}"), &format!("{long}bc{long}")), (1000..1001, 2));
    }

    #[test]
    fn spans_across_paragraphs_are_split_and_keep_their_numbers() {
        let mut ts = TextSystem::new();
        let style = TextStyle::plain(15.0, [1.0; 4]);
        let link = SpanStyle { link: Some("x".into()), ..SpanStyle::default() };
        let mut b = ts.shape("ab\ncd", &style, &[(0..1, SpanStyle::default()), (1..5, link)], 1.0);
        ts.rasterize(&mut b);
        assert!(b.links.len() >= 2, "a link on each paragraph: {:?}", b.links);
        assert!(b.links.iter().all(|l| l.span == 1));
        assert!(b.links.iter().any(|l| l.rect.y0 >= b.y(1) as i32), "the second is on the second paragraph");
    }

    #[test]
    fn shelves_pack_without_overlap() {
        let mut packer = ShelfPacker::new(64);
        let mut placed: Vec<Rect> = Vec::new();
        for (w, h) in [(10, 12), (8, 12), (20, 6), (10, 12), (30, 30), (5, 5)] {
            let (x, y) = packer.alloc(w, h).unwrap();
            let r = Rect::new(x as i32, y as i32, w as i32, h as i32);
            assert!(r.x1 <= 64 && r.y1 <= 64);
            assert!(placed.iter().all(|p| !p.intersects(&r)), "{r:?} overlaps");
            placed.push(r);
        }
    }

    #[test]
    fn a_full_packer_says_so() {
        let mut packer = ShelfPacker::new(16);
        assert!(packer.alloc(15, 15).is_some());
        assert!(packer.alloc(15, 15).is_none());
        assert!(packer.alloc(20, 1).is_none());
    }
}
