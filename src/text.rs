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
use crate::icons::Icon;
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
    pub(crate) icons: HashMap<(Icon, u32), GlyphSlot, BuildHasherDefault<FxHasher>>,
}

impl Atlas {
    fn new() -> Atlas {
        Atlas {
            pixels: vec![0; (ATLAS_SIZE * ATLAS_SIZE) as usize],
            dirty: Rect::EMPTY,
            packer: ShelfPacker::new(ATLAS_SIZE),
            glyphs: HashMap::default(),
            icons: HashMap::default(),
        }
    }

    /// Copies a `w`×`h` coverage image in; where it went (empty if the atlas is full).
    fn place(&mut self, w: u32, h: u32, data: &[u8]) -> Rect {
        let Some((ax, ay)) = self.packer.alloc(w, h) else { return Rect::EMPTY };
        for row in 0..h {
            let src = &data[(row * w) as usize..((row + 1) * w) as usize];
            let at = ((ay + row) * ATLAS_SIZE + ax) as usize;
            self.pixels[at..at + w as usize].copy_from_slice(src);
        }
        let uv = Rect::new(ax as i32, ay as i32, w as i32, h as i32);
        self.dirty = self.dirty.union(&uv);
        uv
    }

    /// Where `icon` at `px` physical pixels is, rasterizing it the first time.
    pub(crate) fn icon(&mut self, icon: Icon, px: u32) -> Rect {
        if let Some(slot) = self.icons.get(&(icon, px)) {
            return slot.uv;
        }
        let uv = self.place(px, px, &crate::icons::rasterize(icon, px));
        self.icons.insert((icon, px), GlyphSlot { uv, left: 0, top: 0 });
        uv
    }

    pub fn take_dirty(&mut self) -> Rect {
        std::mem::replace(&mut self.dirty, Rect::EMPTY)
    }
}

/// A laid-out piece of text, ready to paint: its glyphs as positioned quads relative to its
/// origin, and the pixels they cover (ink included, which can pass the layout box).
pub struct TextBlock {
    pub layout: Layout<Brush>,
    pub glyphs: Vec<Instance>,
    /// Drawn under the glyphs: code backgrounds, underlines and strikes (relative to the origin).
    pub decor: Vec<Instance>,
    /// Where its links are, line by line.
    pub links: Vec<LinkRect>,
    /// By span: its background, and whether it is a link.
    marks: Vec<(Option<[f32; 4]>, bool)>,
    /// Physical pixels per logical one, as shaped.
    scale: f32,
    /// Width and height of the layout box, physical pixels.
    pub size: (f32, f32),
    /// What the glyphs cover, relative to the origin.
    pub ink: Rect,
    /// The width its lines were last broken at, physical pixels; `None`: unbounded.
    pub broken_at: Option<f32>,
    /// Whether `glyphs` match the current line breaks.
    pub rasterized: bool,
    /// Its size at each width it was measured at: Taffy asks the same few several times a pass.
    measured: Vec<(Option<f32>, (f32, f32))>,
}

pub struct TextSystem {
    font_cx: FontContext,
    layout_cx: LayoutContext<Brush>,
    scale_cx: ScaleContext,
    pub atlas: Atlas,
    /// Texts shaped so far: for measuring and tests.
    pub shaped: usize,
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem {
    pub fn new() -> TextSystem {
        TextSystem { font_cx: FontContext::new(), layout_cx: LayoutContext::new(), scale_cx: ScaleContext::new(), atlas: Atlas::new(), shaped: 0 }
    }

    /// Shapes `text` once, set as `style` says with `spans` (byte ranges of it) styled their own
    /// way; its lines are broken later, as often as the width changes.
    pub fn shape(&mut self, text: &str, style: &TextStyle, spans: &[(Range<usize>, SpanStyle)], scale: f32) -> TextBlock {
        fn family(name: &str, generic: GenericFamily) -> FontFamily<'_> {
            if name.is_empty() { generic.into() } else { FontFamily::List(Cow::Owned(vec![FontFamilyName::named(name), generic.into()])) }
        }
        let mut builder = self.layout_cx.ranged_builder(&mut self.font_cx, text, scale, true);
        builder.push_default(StyleProperty::FontFamily(family(&style.family, GenericFamily::SansSerif)));
        builder.push_default(StyleProperty::FontSize(style.size));
        builder.push_default(StyleProperty::Brush(Brush { color: style.color, span: NO_SPAN, hidden: false }));
        if let Some(line) = style.line {
            builder.push_default(StyleProperty::LineHeight(LineHeight::Absolute(line)));
        }
        let mut marks = Vec::new();
        for (i, (range, s)) in spans.iter().enumerate() {
            let r = range.clone();
            if *s == SpanStyle::default() || r.is_empty() {
                continue;
            }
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
            if s.background.is_some() || s.link.is_some() {
                marks.resize(i + 1, (None, false));
                marks[i] = (s.background, s.link.is_some());
            }
        }
        let layout = builder.build(text);
        self.shaped += 1;
        let mut block = TextBlock { layout, glyphs: Vec::new(), decor: Vec::new(), links: Vec::new(), marks, scale, size: (0.0, 0.0), ink: Rect::EMPTY, broken_at: Some(-1.0), rasterized: false, measured: Vec::new() };
        Self::break_lines(&mut block, None);
        block
    }

    /// Breaks its lines at `max_width` physical pixels (`None`: never), unless they already are;
    /// no reshaping.
    pub fn break_lines(block: &mut TextBlock, max_width: Option<f32>) {
        if block.broken_at == max_width {
            return;
        }
        block.layout.break_all_lines(max_width);
        block.size = (block.layout.width(), block.layout.height());
        block.broken_at = max_width;
        block.rasterized = false;
    }

    /// Its size broken at `max_width` (physical pixels; `None`: never), remembered per width:
    /// asking again breaks nothing.
    pub fn size_at(block: &mut TextBlock, max_width: Option<f32>) -> (f32, f32) {
        if let Some(&(_, size)) = block.measured.iter().find(|(w, _)| *w == max_width) {
            return size;
        }
        Self::break_lines(block, max_width);
        block.measured.push((max_width, block.size));
        block.size
    }

    /// Makes the glyph quads of `block` for its current line breaks, rasterizing any glyph the
    /// atlas lacks.
    pub fn rasterize(&mut self, block: &mut TextBlock) {
        if block.rasterized {
            return;
        }
        block.rasterized = true;
        let mut glyphs = Vec::new();
        let mut decor = Vec::new();
        let mut links = Vec::new();
        let mut ink = Rect::EMPTY;
        let scale = block.scale;
        for line in block.layout.lines() {
            let lm = line.metrics();
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(run) = item else { continue };
                let brush = run.style().brush;
                // Shaped at size 0, which swash would render unscaled: nothing of it is drawn.
                if brush.hidden {
                    continue;
                }
                let color = brush.color;
                // What its span draws besides glyphs: a background, a link's place, decorations.
                let (x0, x1) = (run.offset(), run.offset() + run.advance());
                let row = |y0: f32, y1: f32| Rect { x0: x0.floor() as i32, y0: y0.floor() as i32, x1: x1.ceil() as i32, y1: y1.ceil() as i32 };
                let line_box = row(lm.block_min_coord, lm.block_max_coord);
                let rm = run.run().font_metrics();
                let bar = |offset: f32, size: f32| {
                    let y = run.baseline() - offset;
                    row(y, y + size.max(1.0))
                };
                let (background, link) = block.marks.get(brush.span as usize).copied().unwrap_or((None, false));
                if let Some(bg) = background {
                    let pad = (2.0 * scale).round() as i32;
                    let r = Rect { x0: line_box.x0 - pad, x1: line_box.x1 + pad, ..line_box };
                    decor.push(Instance::quad(r, bg, crate::theme::radius::SMALL * scale, 0.0));
                    ink = ink.union(&r);
                }
                if link {
                    // Its underline shows while hovered: its pixels count as the text's own.
                    let underline = bar(rm.underline_offset, rm.underline_size);
                    links.push(LinkRect { rect: line_box, underline, span: brush.span });
                    ink = ink.union(&underline);
                }
                for (d, m) in [(&run.style().underline, (rm.underline_offset, rm.underline_size)), (&run.style().strikethrough, (rm.strikethrough_offset, rm.strikethrough_size))] {
                    if let Some(d) = d {
                        let r = bar(d.offset.unwrap_or(m.0), d.size.unwrap_or(m.1));
                        decor.push(Instance::quad(r, d.brush.color, 0.0, 0.0));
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
                                    // A full atlas drops the glyph (an empty place); a real
                                    // eviction comes later.
                                    let uv = self.atlas.place(img.placement.width, img.placement.height, &img.data);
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
        block.glyphs = glyphs;
        block.decor = decor;
        block.links = links;
        block.ink = ink;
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
        block.glyphs[0].uv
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
        assert_eq!(with.glyphs.len(), 2, "only a and b are drawn");
        assert_eq!(with.ink, shown.ink);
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
