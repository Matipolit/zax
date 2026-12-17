//! Text: Parley lays it out, swash rasterizes each glyph once into a CPU-side atlas, and the
//! renderer uploads only the atlas rows that changed. Layouts are built at the display scale,
//! so their positions are physical pixels.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use parley::{FontContext, GenericFamily, Layout, LayoutContext, PositionedLayoutItem, StyleProperty};
use swash::FontRef;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::Format;

use crate::geom::Rect;
use crate::icons::Icon;
use crate::render::Instance;

/// The brush Parley carries per span: straight RGBA.
pub type Brush = [f32; 4];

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
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem {
    pub fn new() -> TextSystem {
        TextSystem { font_cx: FontContext::new(), layout_cx: LayoutContext::new(), scale_cx: ScaleContext::new(), atlas: Atlas::new() }
    }

    /// Lays out `text` at `size` logical pixels in `color`, wrapped at `max_width` logical
    /// pixels, for display at `scale`, and rasterizes it.
    pub fn layout(&mut self, text: &str, size: f32, color: Brush, max_width: Option<f32>, scale: f32) -> TextBlock {
        let mut block = self.shape(text, size, color, scale);
        Self::break_lines(&mut block, max_width.map(|w| w * scale));
        self.rasterize(&mut block);
        block
    }

    /// Shapes `text` once; its lines are broken later, as often as the width changes.
    pub fn shape(&mut self, text: &str, size: f32, color: Brush, scale: f32) -> TextBlock {
        let mut builder = self.layout_cx.ranged_builder(&mut self.font_cx, text, scale, true);
        builder.push_default(StyleProperty::FontFamily(GenericFamily::SansSerif.into()));
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(StyleProperty::Brush(color));
        let layout = builder.build(text);
        let mut block = TextBlock { layout, glyphs: Vec::new(), size: (0.0, 0.0), ink: Rect::EMPTY, broken_at: Some(-1.0), rasterized: false, measured: Vec::new() };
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
        let mut ink = Rect::EMPTY;
        for line in block.layout.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(run) = item else { continue };
                let color = run.style().brush;
                let font = run.run().font();
                let font_size = run.run().font_size();
                let Some(font_ref) = FontRef::from_index(font.data.data(), font.index as usize) else { continue };
                let key_of = |g: &parley::Glyph| {
                    let fract = g.x - g.x.floor();
                    let subpixel = ((fract * SUBPIXEL_STEPS).round() as u8) % SUBPIXEL_STEPS as u8;
                    let x = g.x.floor() as i32 + if (fract * SUBPIXEL_STEPS).round() >= SUBPIXEL_STEPS { 1 } else { 0 };
                    (GlyphKey { font: font.data.id(), index: font.index, glyph: g.id, size_bits: font_size.to_bits(), subpixel }, x, g.y.round() as i32)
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
                            let image = scaler.as_mut().and_then(|s| Render::new(&[Source::Outline]).format(Format::Alpha).offset(offset).render(s, g.id as u16));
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
        block.ink = ink;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
