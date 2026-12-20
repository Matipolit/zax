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
}

impl TextStyle {
    pub fn plain(size: f32, color: [f32; 4]) -> TextStyle {
        TextStyle { family: String::new(), mono_family: String::new(), size, line: None, color }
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
pub struct Para {
    /// Its bytes in the text (its line break not included).
    pub range: Range<usize>,
    pub layout: Layout<Brush>,
    /// What it was shaped from: its text, and its spans (ranges within it).
    text: String,
    spans: Vec<(Range<usize>, SpanStyle)>,
    /// Which of the whole text's spans each of its own is (links name the text's).
    span_ids: Vec<u16>,
    /// By its own span: a background, and whether it is a link.
    marks: Vec<(Option<[f32; 4]>, bool)>,
    /// Its top, physical pixels below the text's origin, whole.
    pub y: f32,
    /// Its size as broken now, physical pixels.
    pub size: (f32, f32),
    /// An empty line's height: a line's of the span it is in.
    empty_height: Option<f32>,
    broken_at: Option<f32>,
    /// Its size at each width it was measured at.
    measured: Vec<(Option<f32>, (f32, f32))>,
    /// Glyph quads, decorations, links and what they cover, relative to its own origin.
    pub glyphs: Vec<Instance>,
    pub decor: Vec<Instance>,
    links: Vec<LinkRect>,
    pub ink: Rect,
    pub rasterized: bool,
    /// New whenever its glyphs may change (shaped, or broken anew): damage matches paragraphs by it.
    pub id: u64,
}

impl Para {
    /// What it may paint, relative to its own origin: its ink once its quads are made, before that
    /// its box with `em` around it.
    pub fn reach(&self, em: i32) -> Rect {
        if self.rasterized { self.ink } else { Rect::new(-em, -em, self.size.0.ceil() as i32 + 2 * em, self.size.1.ceil() as i32 + 2 * em) }
    }
}

/// A paragraph as it was before a text changed: for damage.
pub struct Ghost {
    pub id: u64,
    pub y: f32,
    /// What it painted, relative to its own origin.
    pub reach: Rect,
    /// Its quads, if it is gone (not kept for the new text).
    pub glyphs: Vec<Instance>,
    pub decor: Vec<Instance>,
    /// Whether its quads were made (else `reach` is an estimate).
    pub rasterized: bool,
}

/// A laid-out piece of text, ready to paint: its paragraphs, each laid out on its own and stacked.
pub struct TextBlock {
    pub paras: Vec<Para>,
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
    /// Its size at each width it was measured at: Taffy asks the same few several times a pass.
    measured: Vec<(Option<f32>, (f32, f32))>,
}

impl TextBlock {
    /// Its quads are to be made again (the atlas started over): they point into it.
    pub(crate) fn unrasterize(&mut self) {
        self.rasterized = false;
        for p in &mut self.paras {
            p.rasterized = false;
        }
    }

    /// Takes `color` for what has no colour of its own: its glyphs are made again, its shaping
    /// and line breaks kept.
    pub fn recolor(&mut self, color: [f32; 4]) {
        if self.style.color != color {
            self.style.color = color;
            self.rasterized = false;
            for p in &mut self.paras {
                p.rasterized = false;
            }
        }
    }

    /// The paragraph holding byte `at` (a line break belongs to the paragraph it ends).
    pub fn para_at(&self, at: usize) -> usize {
        self.paras.partition_point(|p| p.range.end < at).min(self.paras.len().saturating_sub(1))
    }

    /// The paragraph at `y` (physical, from the origin), the nearest if none is.
    pub fn para_at_y(&self, y: f32) -> usize {
        self.paras.partition_point(|p| p.y + p.size.1 <= y).min(self.paras.len().saturating_sub(1))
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
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

/// A paragraph a text wants: its byte range, its spans (ranges within it) and which of the text's
/// spans they are.
type Wanted = (Range<usize>, Vec<(Range<usize>, SpanStyle)>, Vec<u16>);

/// A text's paragraphs.
fn split_paras(text: &str, spans: &[(Range<usize>, SpanStyle)]) -> Vec<Wanted> {
    let mut paras: Vec<Wanted> = Vec::new();
    let mut start = 0;
    for (i, _) in text.match_indices('\n') {
        paras.push((start..i, Vec::new(), Vec::new()));
        start = i + 1;
    }
    paras.push((start..text.len(), Vec::new(), Vec::new()));
    for (g, (r, s)) in spans.iter().enumerate() {
        if r.is_empty() || *s == SpanStyle::default() {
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
        TextSystem { font_cx: preloaded.unwrap_or_default(), layout_cx: LayoutContext::new(), scale_cx: ScaleContext::new(), atlas: Atlas::new(), shaped: 0, next_para: 0 }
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
        let mut block = self.reshape(text, style, spans, scale, None).0;
        Self::break_lines(&mut block, None);
        block
    }

    /// As `shape`, keeping the paragraphs of `old` (the same text's last shape) that are the same
    /// in the new text: those before and after what changed. Also returns what each of the old
    /// paragraphs was, for damage.
    pub fn reshape(&mut self, text: &str, style: &TextStyle, spans: &[(Range<usize>, SpanStyle)], scale: f32, old: Option<TextBlock>) -> (TextBlock, Vec<Ghost>) {
        let wanted = split_paras(text, spans);
        // Set otherwise (another colour, size or scale), nothing is kept; what it painted still is
        // told, all of it gone.
        let reusable = old.as_ref().is_some_and(|b| b.style == *style && b.scale == scale);
        let old_em = old.as_ref().map_or(0, |b| b.em);
        let mut old_paras: Vec<Option<Para>> = old.map_or(Vec::new(), |b| b.paras.into_iter().map(Some).collect());
        let same = |p: &Para, w: &Wanted| p.text == text[w.0.clone()] && p.spans == w.1;
        let n = if reusable { wanted.len().min(old_paras.len()) } else { 0 };
        let prefix = (0..n).take_while(|&i| same(old_paras[i].as_ref().unwrap(), &wanted[i])).count();
        let suffix = (0..n - prefix).take_while(|&i| same(old_paras[old_paras.len() - 1 - i].as_ref().unwrap(), &wanted[wanted.len() - 1 - i])).count();
        let em = spans.iter().filter_map(|(_, s)| s.size).fold(style.size, f32::max);
        let em = (em * scale).ceil() as i32;
        // What the old paragraphs were: those not kept give their quads up, for a diff.
        let old_count = old_paras.len();
        let kept = |i: usize| i < prefix || i >= old_count - suffix;
        let ghosts: Vec<Ghost> = old_paras
            .iter_mut()
            .enumerate()
            .map(|(i, p)| {
                let p = p.as_mut().unwrap();
                let (glyphs, decor) = if kept(i) { (Vec::new(), Vec::new()) } else { (std::mem::take(&mut p.glyphs), std::mem::take(&mut p.decor)) };
                Ghost { id: p.id, y: p.y, reach: p.reach(old_em), glyphs, decor, rasterized: p.rasterized }
            })
            .collect();
        let (old_len, total) = (old_paras.len(), wanted.len());
        let mut paras = Vec::with_capacity(total);
        for (i, w) in wanted.into_iter().enumerate() {
            let from_old = if i < prefix {
                Some(i)
            } else if i >= total - suffix {
                Some(old_len - (total - i))
            } else {
                None
            };
            match from_old.and_then(|j| old_paras[j].take()) {
                Some(mut p) => {
                    // The same paragraph, maybe elsewhere in the text, its spans maybe numbered anew.
                    p.range = w.0;
                    if p.span_ids != w.2 {
                        for l in &mut p.links {
                            if let Some(k) = p.span_ids.iter().position(|&g| g == l.span) {
                                l.span = w.2[k];
                            }
                        }
                        p.span_ids = w.2;
                    }
                    paras.push(p);
                }
                None => {
                    let p = self.shape_para(text, w, style, scale);
                    paras.push(p);
                }
            }
        }
        // Not broken yet: kept paragraphs stay as they are broken until the layout pass says.
        let block = TextBlock { paras, style: style.clone(), scale, em, size: (0.0, 0.0), ink: Rect::EMPTY, links: Vec::new(), broken_at: Some(-1.0), rasterized: false, measured: Vec::new() };
        (block, ghosts)
    }

    /// Shapes one paragraph.
    fn shape_para(&mut self, text: &str, (range, spans, span_ids): Wanted, style: &TextStyle, scale: f32) -> Para {
        fn family(name: &str, generic: GenericFamily) -> FontFamily<'_> {
            if name.is_empty() { generic.into() } else { FontFamily::List(Cow::Owned(vec![FontFamilyName::named(name), generic.into()])) }
        }
        let para_text = &text[range.clone()];
        let mut builder = self.layout_cx.ranged_builder(&mut self.font_cx, para_text, scale, true);
        builder.push_default(StyleProperty::FontFamily(family(&style.family, GenericFamily::SansSerif)));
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
            range,
            layout,
            text: para_text.to_owned(),
            spans,
            span_ids,
            marks,
            y: 0.0,
            size: (0.0, 0.0),
            empty_height,
            broken_at: Some(-1.0),
            measured: Vec::new(),
            glyphs: Vec::new(),
            decor: Vec::new(),
            links: Vec::new(),
            ink: Rect::EMPTY,
            rasterized: false,
            id: self.next_para,
        }
    }

    /// Breaks a paragraph's lines at `max_width`, unless they already are: a paragraph broken anew
    /// is another to damage, and needs its quads made again.
    fn break_para(p: &mut Para, max_width: Option<f32>) {
        if p.broken_at == max_width {
            return;
        }
        p.layout.break_all_lines(max_width);
        p.size = (p.layout.width(), p.empty_height.unwrap_or_else(|| p.layout.height()));
        p.broken_at = max_width;
        p.rasterized = false;
        // Ids only grow: one past any, without the system at hand.
        p.id = p.id.wrapping_add(1 << 40);
        if !p.measured.iter().any(|(w, _)| *w == max_width) {
            p.measured.push((max_width, p.size));
        }
    }

    /// A paragraph's size broken at `max_width`, remembered per width.
    fn para_size_at(p: &mut Para, max_width: Option<f32>) -> (f32, f32) {
        if let Some(&(_, size)) = p.measured.iter().find(|(w, _)| *w == max_width) {
            return size;
        }
        Self::break_para(p, max_width);
        p.size
    }

    /// Breaks its lines at `max_width` physical pixels (`None`: never), unless they already are;
    /// no reshaping. Paragraphs already broken so keep their quads.
    pub fn break_lines(block: &mut TextBlock, max_width: Option<f32>) {
        let mut y = 0.0f32;
        let mut width = 0.0f32;
        let mut changed = block.broken_at != max_width;
        for p in &mut block.paras {
            if p.broken_at != max_width {
                Self::break_para(p, max_width);
                changed = true;
            }
            p.y = y.round();
            y += p.size.1;
            width = width.max(p.size.0);
        }
        block.size = (width, y);
        block.broken_at = max_width;
        if changed {
            block.rasterized = false;
        }
    }

    /// Its size broken at `max_width` (physical pixels; `None`: never), remembered per width:
    /// asking again breaks nothing.
    pub fn size_at(block: &mut TextBlock, max_width: Option<f32>) -> (f32, f32) {
        if let Some(&(_, size)) = block.measured.iter().find(|(w, _)| *w == max_width) {
            return size;
        }
        let (mut w, mut h) = (0.0f32, 0.0f32);
        for p in &mut block.paras {
            let s = Self::para_size_at(p, max_width);
            w = w.max(s.0);
            h += s.1;
        }
        // Measuring may have broken paragraphs elsewhere: they are broken back when laid out.
        if block.paras.iter().any(|p| p.broken_at != block.broken_at) {
            block.rasterized = false;
        }
        block.measured.push((max_width, (w, h)));
        (w, h)
    }

    /// Makes the glyph quads of the paragraphs of `block` that lack them for their line breaks,
    /// rasterizing any glyph the atlas lacks; then its ink and links.
    pub fn rasterize(&mut self, block: &mut TextBlock) {
        if block.rasterized {
            return;
        }
        let broken_at = block.broken_at;
        if block.paras.iter().any(|p| p.broken_at != broken_at) {
            Self::break_lines(block, broken_at);
        }
        block.rasterized = true;
        let (scale, color) = (block.scale, block.style.color);
        for p in &mut block.paras {
            if !p.rasterized {
                self.rasterize_para(p, scale, color);
            }
        }
        let mut ink = Rect::EMPTY;
        let mut links = Vec::new();
        for p in &block.paras {
            let dy = p.y as i32;
            let shift = |r: Rect| if r.is_empty() { r } else { Rect { y0: r.y0 + dy, y1: r.y1 + dy, ..r } };
            ink = ink.union(&shift(p.ink));
            links.extend(p.links.iter().map(|l| LinkRect { rect: shift(l.rect), underline: shift(l.underline), span: l.span }));
        }
        block.ink = ink;
        block.links = links;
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
        let (mut new, ghosts) = ts.reshape("one\ntwo!\nthree", &style, &[], 1.0, Some(old));
        assert_eq!(ts.shaped - before, 1, "the middle paragraph only");
        assert_eq!((new.paras[0].id, new.paras[2].id), (ids[0], ids[2]), "the others are kept");
        assert_ne!(new.paras[1].id, ids[1]);
        assert_eq!(ghosts.len(), 3);
        assert!(ghosts[1].rasterized && !ghosts[1].glyphs.is_empty(), "the replaced one gives its quads for a diff");
        TextSystem::break_lines(&mut new, Some(200.0));
        assert!(new.paras[0].rasterized && new.paras[2].rasterized, "kept paragraphs keep their quads");
        assert_eq!(new.paras[2].range, 9..14);
        assert_eq!(new.paras[2].y, 40.0);
    }

    #[test]
    fn a_line_inserted_shapes_only_it_and_moves_what_follows() {
        let mut ts = TextSystem::new();
        let style = TextStyle { line: Some(20.0), ..TextStyle::plain(15.0, [1.0; 4]) };
        let mut old = ts.shape("a\nb", &style, &[], 1.0);
        TextSystem::break_lines(&mut old, None);
        let ids: Vec<u64> = old.paras.iter().map(|p| p.id).collect();
        let before = ts.shaped;
        let (mut new, _) = ts.reshape("a\nnew\nb", &style, &[], 1.0, Some(old));
        TextSystem::break_lines(&mut new, None);
        assert_eq!(ts.shaped - before, 1);
        assert_eq!((new.paras[0].id, new.paras[2].id), (ids[0], ids[1]));
        assert_eq!(new.paras[2].y, 40.0);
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
        assert!(b.links.iter().any(|l| l.rect.y0 >= b.paras[1].y as i32), "the second is on the second paragraph");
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
