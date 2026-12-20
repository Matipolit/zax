//! Pictures: pixels the app decoded, how they are fitted in their box, and which of them have a
//! texture on the GPU.
//!
//! The app decodes (Kapelle with Qt) and hands over RGBA pixels: `ImageData`, premultiplied once
//! when made (on the app's worker thread if it makes it there), and cheap to clone. One image
//! pixel is one device pixel: that is its natural size, and "never enlarged" means no larger than
//! that. A screenshot of this screen shows as it was.
//!
//! `ImageCache` keeps the CPU side of the textures, so it can be tested without a GPU: which
//! images have a texture (a slot), which wait to be uploaded, and which go. An image gets its
//! texture when it is first painted, and is uploaded in that same frame (nothing flashes); it
//! loses it when no node holds it any more, or, while textures take more than the budget, when it
//! was painted least recently.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Decoded pixels, premultiplied RGBA8, row after row. Cloning shares them.
#[derive(Clone)]
pub struct ImageData(Arc<Pixels>);

struct Pixels {
    /// Unique to these pixels: the texture's key.
    id: u64,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl ImageData {
    /// From straight-alpha RGBA8 bytes, `width`×`height`, row after row without padding (as
    /// decoders give them). They are premultiplied here: make it on a worker thread for a large
    /// picture, and send it over (`ImageData` is `Send`).
    ///
    /// Panics if `rgba` isn't `width * height * 4` bytes.
    pub fn from_rgba(width: u32, height: u32, mut rgba: Vec<u8>) -> ImageData {
        assert_eq!(rgba.len(), width as usize * height as usize * 4, "{width}×{height} RGBA is {} bytes", width as usize * height as usize * 4);
        premultiply(&mut rgba);
        ImageData::from_premultiplied(width, height, rgba)
    }

    /// From RGBA8 bytes already premultiplied (Qt's `Format_RGBA8888_Premultiplied`), taken as
    /// they are.
    ///
    /// Panics if `rgba` isn't `width * height * 4` bytes.
    pub fn from_premultiplied(width: u32, height: u32, rgba: Vec<u8>) -> ImageData {
        assert_eq!(rgba.len(), width as usize * height as usize * 4, "{width}×{height} RGBA is {} bytes", width as usize * height as usize * 4);
        ImageData(Arc::new(Pixels { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), width, height, rgba }))
    }

    pub fn width(&self) -> u32 {
        self.0.width
    }

    pub fn height(&self) -> u32 {
        self.0.height
    }

    /// Its size in pixels: its natural size, in device pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.0.width, self.0.height)
    }

    /// The premultiplied bytes.
    pub fn pixels(&self) -> &[u8] {
        &self.0.rgba
    }

    pub(crate) fn id(&self) -> u64 {
        self.0.id
    }

    /// What its texture takes on the GPU, with its smaller copies (a third more).
    pub(crate) fn texture_bytes(&self) -> u64 {
        self.0.width as u64 * self.0.height as u64 * 4 * 4 / 3
    }
}

impl PartialEq for ImageData {
    /// The same pixels (not equal pixels: a picture decoded again is another).
    fn eq(&self, other: &ImageData) -> bool {
        self.0.id == other.0.id
    }
}

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "ImageData({}×{}, #{})", self.0.width, self.0.height, self.0.id)
    }
}

fn premultiply(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a == 255 {
            continue;
        }
        for c in &mut px[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
}

/// Half as wide and high (rounded up), each pixel the mean of the two by two under it: for a
/// picture larger than the GPU's largest texture.
pub(crate) fn halve(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let (w, h) = (width.div_ceil(2), height.div_ceil(2));
    let mut out = vec![0u8; w as usize * h as usize * 4];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            let mut n = 0;
            for (sx, sy) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                if sx < width && sy < height {
                    let at = (sy as usize * width as usize + sx as usize) * 4;
                    for c in 0..4 {
                        sum[c] += rgba[at + c] as u32;
                    }
                    n += 1;
                }
            }
            let at = (y as usize * w as usize + x as usize) * 4;
            for c in 0..4 {
                out[at + c] = ((sum[c] + n / 2) / n) as u8;
            }
        }
    }
    (w, h, out)
}

/// How a picture fills its box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    /// Whole, as large as the box allows but never larger than its pixels, centred in the box.
    Contain,
    /// The box filled, the picture centred and cut to it (a thumbnail): it may be enlarged.
    Cover,
    /// Stretched to the box.
    Fill,
    /// `zoom` device pixels per image pixel, its point `center` (image pixels) at the box's
    /// centre, cut to the box: a viewer. Where the picture is larger than the box, the centre is
    /// kept from showing past its edges; where smaller, it is centred. `ImageViewer` drives it.
    Zoom { zoom: f32, center: (f32, f32) },
}

/// Where a picture of `natural` pixels is drawn as `fit` says in the box `b` (device pixels:
/// x0, y0, x1, y1) scaled by its ancestors' `zoom`: its rectangle and the part of the picture
/// shown in it (0 to 1: x0, y0, x1, y1). The rectangle can reach past the box: cut it to the box.
pub(crate) fn place(fit: Fit, natural: (u32, u32), b: [f32; 4], zoom: f32) -> ([f32; 4], [f32; 4]) {
    let whole = [0.0, 0.0, 1.0, 1.0];
    let (w, h) = (natural.0.max(1) as f32, natural.1.max(1) as f32);
    let (bw, bh) = ((b[2] - b[0]).max(0.0), (b[3] - b[1]).max(0.0));
    match fit {
        Fit::Contain => {
            let k = zoom.min(bw / w).min(bh / h);
            let (dw, dh) = ((w * k).round(), (h * k).round());
            let x0 = (b[0] + (bw - dw) / 2.0).round();
            let y0 = (b[1] + (bh - dh) / 2.0).round();
            ([x0, y0, x0 + dw, y0 + dh], whole)
        }
        Fit::Cover => {
            let k = (bw / w).max(bh / h);
            let (uw, uh) = (bw / (w * k), bh / (h * k));
            (b, [(1.0 - uw) / 2.0, (1.0 - uh) / 2.0, (1.0 + uw) / 2.0, (1.0 + uh) / 2.0])
        }
        Fit::Fill => (b, whole),
        Fit::Zoom { zoom: z, center } => {
            let k = z * zoom;
            let (cx, cy) = clamp_center(natural, (bw, bh), k, center);
            let x0 = ((b[0] + b[2]) / 2.0 - cx * k).round();
            let y0 = ((b[1] + b[3]) / 2.0 - cy * k).round();
            ([x0, y0, x0 + w * k, y0 + h * k], whole)
        }
    }
}

/// The point of a picture of `natural` pixels that can be at the centre of a box `size` (device
/// pixels) at `k` device pixels per image pixel, nearest `center`: along an axis where the
/// picture is larger than the box, it shows nothing past its edges; where smaller, it is centred.
pub(crate) fn clamp_center(natural: (u32, u32), size: (f32, f32), k: f32, center: (f32, f32)) -> (f32, f32) {
    let axis = |n: u32, b: f32, c: f32| {
        let n = n as f32;
        let half = b / (2.0 * k);
        if n * k <= b { n / 2.0 } else { c.clamp(half, n - half) }
    };
    (axis(natural.0, size.0, center.0), axis(natural.1, size.1, center.1))
}

/// The zoom (device pixels per image pixel) that shows a picture of `natural` pixels whole in a
/// box `size` (device pixels), never above 1.
pub(crate) fn fit_zoom(natural: (u32, u32), size: (f32, f32)) -> f32 {
    1.0f32.min(size.0 / natural.0.max(1) as f32).min(size.1 / natural.1.max(1) as f32)
}

/// The box (logical) a picture of `natural` pixels takes at `scale` when nothing else sizes it:
/// its natural size, shrunk (keeping its shape) to `max` (logical, either or both).
pub(crate) fn natural_box(natural: (u32, u32), scale: f32, max: (Option<f32>, Option<f32>)) -> (f32, f32) {
    let (w, h) = (natural.0 as f32 / scale, natural.1 as f32 / scale);
    if w <= 0.0 || h <= 0.0 {
        return (0.0, 0.0);
    }
    let k = 1.0f32.min(max.0.map_or(1.0, |m| m.max(0.0) / w)).min(max.1.map_or(1.0, |m| m.max(0.0) / h));
    (w * k, h * k)
}

/// How many textures an image's smaller copies make, itself included: down to a pixel.
pub(crate) fn mip_levels(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

/// What the textures may take before the least recently painted go (they come back when
/// painted again).
pub(crate) const TEXTURE_BUDGET: u64 = 256 << 20;

/// The textures, CPU side: which image has which slot, what waits to go to the GPU, and what to
/// free there.
pub(crate) struct ImageCache {
    entries: HashMap<u64, Entry>,
    /// How many nodes hold each image: one no node holds loses its texture.
    holders: HashMap<u64, u32>,
    free_slots: Vec<u32>,
    next_slot: u32,
    uploads: Vec<(u32, ImageData)>,
    /// Counts the frames' work taken: an image painted in this one has `last_used == tick`.
    tick: u64,
    /// What the textures take, together.
    bytes: u64,
    pub budget: u64,
}

struct Entry {
    slot: u32,
    bytes: u64,
    last_used: u64,
}

/// What the GPU is to do before drawing a frame: free the textures of `released`, then make
/// those of `uploads`.
#[derive(Default)]
pub(crate) struct TextureWork {
    pub released: Vec<u32>,
    pub uploads: Vec<(u32, ImageData)>,
}

impl ImageCache {
    pub fn new() -> ImageCache {
        ImageCache { entries: HashMap::new(), holders: HashMap::new(), free_slots: Vec::new(), next_slot: 0, uploads: Vec::new(), tick: 0, bytes: 0, budget: TEXTURE_BUDGET }
    }

    /// A node holds `data`.
    pub fn hold(&mut self, data: &ImageData) {
        *self.holders.entry(data.id()).or_insert(0) += 1;
    }

    /// A node no longer holds `data`.
    pub fn unhold(&mut self, data: &ImageData) {
        if let Some(n) = self.holders.get_mut(&data.id()) {
            *n -= 1;
            if *n == 0 {
                self.holders.remove(&data.id());
            }
        }
    }

    /// The slot of `data`'s texture, for painting it in this frame: given one, and queued for
    /// upload, if it has none.
    pub fn slot_for(&mut self, data: &ImageData) -> u32 {
        let tick = self.tick;
        if let Some(e) = self.entries.get_mut(&data.id()) {
            e.last_used = tick;
            return e.slot;
        }
        let slot = self.free_slots.pop().unwrap_or_else(|| {
            self.next_slot += 1;
            self.next_slot - 1
        });
        let bytes = data.texture_bytes();
        self.entries.insert(data.id(), Entry { slot, bytes, last_used: tick });
        self.bytes += bytes;
        self.uploads.push((slot, data.clone()));
        slot
    }

    /// What the GPU must do before drawing what was painted since the last call: the textures
    /// of images no node holds go, then (over the budget) those painted longest ago, never one
    /// painted for this frame; the new ones are made. Starts the next frame's count.
    pub fn take_work(&mut self) -> TextureWork {
        let mut released = Vec::new();
        let holders = &self.holders;
        let mut gone: Vec<u64> = self.entries.keys().filter(|id| !holders.contains_key(id)).copied().collect();
        if self.bytes > self.budget {
            let mut by_age: Vec<(u64, u64, u64)> = self.entries.iter().filter(|(id, e)| e.last_used < self.tick && holders.contains_key(id)).map(|(id, e)| (e.last_used, *id, e.bytes)).collect();
            by_age.sort_unstable();
            let mut bytes = self.bytes - gone.iter().map(|id| self.entries[id].bytes).sum::<u64>();
            for (_, id, b) in by_age {
                if bytes <= self.budget {
                    break;
                }
                bytes -= b;
                gone.push(id);
            }
        }
        for id in gone {
            let e = self.entries.remove(&id).unwrap();
            self.bytes -= e.bytes;
            self.free_slots.push(e.slot);
            released.push(e.slot);
        }
        let mut uploads = std::mem::take(&mut self.uploads);
        // One released before it went up (its node gone in the same frame) isn't made.
        uploads.retain(|(slot, data)| self.entries.get(&data.id()).is_some_and(|e| e.slot == *slot));
        self.tick += 1;
        TextureWork { released, uploads }
    }

    /// How many images have a texture, and what they take.
    #[cfg(test)]
    pub fn resident(&self) -> (usize, u64) {
        (self.entries.len(), self.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32) -> ImageData {
        ImageData::from_rgba(w, h, vec![255; (w * h * 4) as usize])
    }

    #[test]
    fn straight_alpha_is_premultiplied() {
        let d = ImageData::from_rgba(2, 1, vec![200, 100, 50, 255, 200, 100, 50, 128]);
        assert_eq!(d.pixels(), &[200, 100, 50, 255, 100, 50, 25, 128]);
    }

    #[test]
    fn contain_shrinks_to_the_box_and_never_enlarges() {
        // 2000×1000 in a 400×400 box: 400×200, centred.
        let (r, uv) = place(Fit::Contain, (2000, 1000), [10.0, 20.0, 410.0, 420.0], 1.0);
        assert_eq!(r, [10.0, 120.0, 410.0, 320.0]);
        assert_eq!(uv, [0.0, 0.0, 1.0, 1.0]);
        // 100×50 in the same box: its own size, centred.
        let (r, _) = place(Fit::Contain, (100, 50), [0.0, 0.0, 400.0, 400.0], 1.0);
        assert_eq!(r, [150.0, 175.0, 250.0, 225.0]);
        // A parent scaled up scales it with it.
        let (r, _) = place(Fit::Contain, (100, 50), [0.0, 0.0, 400.0, 400.0], 2.0);
        assert_eq!(r, [100.0, 150.0, 300.0, 250.0]);
    }

    #[test]
    fn cover_fills_the_box_and_shows_the_middle() {
        // 200×100 in a 64×64 box: scaled to 128×64, its middle half shown.
        let (r, uv) = place(Fit::Cover, (200, 100), [0.0, 0.0, 64.0, 64.0], 1.0);
        assert_eq!(r, [0.0, 0.0, 64.0, 64.0]);
        assert_eq!(uv, [0.25, 0.0, 0.75, 1.0]);
    }

    #[test]
    fn zoom_puts_its_centre_point_at_the_box_centre_within_its_edges() {
        // 1000×1000 at 2×, its point (300, 400) at the centre of a 200×100 box.
        let (r, _) = place(Fit::Zoom { zoom: 2.0, center: (300.0, 400.0) }, (1000, 1000), [0.0, 0.0, 200.0, 100.0], 1.0);
        assert_eq!(r, [100.0 - 600.0, 50.0 - 800.0, 100.0 - 600.0 + 2000.0, 50.0 - 800.0 + 2000.0]);
        // A centre past the edge shows the edge at the box's edge.
        let (r, _) = place(Fit::Zoom { zoom: 2.0, center: (0.0, 1000.0) }, (1000, 1000), [0.0, 0.0, 200.0, 100.0], 1.0);
        assert_eq!((r[0], r[3]), (0.0, 100.0));
        // Smaller than the box: centred, whatever the centre asked.
        let (r, _) = place(Fit::Zoom { zoom: 1.0, center: (0.0, 0.0) }, (50, 50), [0.0, 0.0, 200.0, 100.0], 1.0);
        assert_eq!(r, [75.0, 25.0, 125.0, 75.0]);
    }

    #[test]
    fn a_natural_box_shrinks_to_its_limits_keeping_its_shape() {
        // 2000×1000 device pixels at 1.25: 1600×800 logical; at most 384 high: 768×384.
        assert_eq!(natural_box((2000, 1000), 1.25, (None, Some(384.0))), (768.0, 384.0));
        // And at most 500 wide: 500×250.
        assert_eq!(natural_box((2000, 1000), 1.25, (Some(500.0), Some(384.0))), (500.0, 250.0));
        // Small: its own size.
        assert_eq!(natural_box((100, 50), 1.25, (Some(500.0), Some(384.0))), (80.0, 40.0));
    }

    #[test]
    fn levels_go_down_to_a_pixel() {
        assert_eq!(mip_levels(1, 1), 1);
        assert_eq!(mip_levels(2000, 1000), 11);
        assert_eq!(mip_levels(1024, 3), 11);
    }

    #[test]
    fn halving_averages_two_by_two() {
        let px = [0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255, 10, 20, 30, 40, 10, 20, 30, 40];
        let (w, h, out) = halve(2, 3, &px);
        assert_eq!((w, h), (1, 2));
        assert_eq!(&out[..4], &[128, 128, 128, 255]);
        assert_eq!(&out[4..], &[10, 20, 30, 40]);
    }

    #[test]
    fn a_texture_is_made_once_and_goes_when_no_node_holds_its_image() {
        let mut c = ImageCache::new();
        let a = img(10, 10);
        c.hold(&a);
        let slot = c.slot_for(&a);
        assert_eq!(c.slot_for(&a), slot, "painted twice, one texture");
        let w = c.take_work();
        assert_eq!(w.uploads.iter().map(|(s, d)| (*s, d.clone())).collect::<Vec<_>>(), vec![(slot, a.clone())]);
        assert!(w.released.is_empty());
        assert!(c.take_work().uploads.is_empty(), "uploaded once");
        c.unhold(&a);
        assert_eq!(c.take_work().released, vec![slot]);
        assert_eq!(c.resident(), (0, 0));
    }

    #[test]
    fn an_image_dropped_before_its_upload_is_never_uploaded() {
        let mut c = ImageCache::new();
        let a = img(10, 10);
        c.hold(&a);
        c.slot_for(&a);
        c.unhold(&a);
        let w = c.take_work();
        assert!(w.uploads.is_empty());
    }

    #[test]
    fn over_the_budget_the_least_recently_painted_go_but_not_this_frames() {
        let mut c = ImageCache::new();
        let (a, b, d) = (img(100, 100), img(100, 100), img(100, 100));
        c.budget = 2 * a.texture_bytes();
        for x in [&a, &b, &d] {
            c.hold(x);
        }
        let sa = c.slot_for(&a);
        c.take_work();
        let sb = c.slot_for(&b);
        c.take_work();
        // Three over a budget of two: `a`, painted longest ago, goes.
        c.slot_for(&d);
        let w = c.take_work();
        assert_eq!(w.released, vec![sa]);
        // `a` back, painted with `d`: `b`, painted in a frame before, goes.
        c.slot_for(&b);
        c.take_work();
        let again = c.slot_for(&a);
        c.slot_for(&d);
        let w = c.take_work();
        assert_eq!(w.uploads.iter().map(|(s, _)| *s).collect::<Vec<_>>(), vec![again], "a comes back");
        assert_eq!(w.released, vec![sb]);
        // All three painted for one frame: none goes, over the budget or not.
        for x in [&a, &b, &d] {
            c.slot_for(x);
        }
        let w = c.take_work();
        assert!(w.released.is_empty());
        assert_eq!(c.resident().0, 3);
    }
}
