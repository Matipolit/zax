//! Screenshots (`WindowControl::screenshot`): the window drawn whole into an image of its own,
//! its layers and popups laid over it where the compositor shows them, written as a PNG. The PNG
//! is stored, not compressed (deflate's stored blocks): no encoder to depend on, and a window's
//! picture is a few megabytes.

use std::io::Write;
use std::path::Path;

use crate::damage::Region;
use crate::geom::Rect;
use crate::render::Batch;
use crate::ui::Ui;

/// What the window shows, as batches over its whole buffer: the window's own, then each layer's
/// and popup's moved to where it shows (cut to what of it shows, faded as it is).
pub(crate) fn batches(ui: &Ui) -> Vec<Batch> {
    let (w, h) = ui.physical_size();
    let whole = Rect::new(0, 0, w as i32, h as i32);
    let mut out = ui.batches(&Region::from_rect(whole));
    let scale = ui.scale();
    for id in ui.layers().into_iter().chain(ui.popups()) {
        let Some(info) = ui.layer_info(id) else { continue };
        if info.alpha <= 0.0 {
            continue;
        }
        let (bw, bh) = (info.buffer.0 as f64, info.buffer.1 as f64);
        // What of its buffer shows, and where its buffer's origin is in the window's.
        let (sx, sy, sw, sh) = info.source.unwrap_or((0.0, 0.0, bw, bh));
        let (ox, oy) = (info.position.0 as f64 * scale as f64 - sx, info.position.1 as f64 * scale as f64 - sy);
        let shown = Rect::new(sx.round() as i32, sy.round() as i32, (sx + sw).round() as i32, (sy + sh).round() as i32);
        for b in ui.batches_for(Some(id), &Region::from_rect(shown)) {
            let (dx, dy) = (ox.round() as i32, oy.round() as i32);
            let s = b.scissor;
            let scissor = Rect { x0: s.x0 + dx, y0: s.y0 + dy, x1: s.x1 + dx, y1: s.y1 + dy }.intersect(&whole);
            let instances = b
                .instances
                .into_iter()
                .map(|i| {
                    let mut i = i.offset(dx, dy);
                    i.color[3] *= info.alpha;
                    i
                })
                .collect();
            out.push(Batch { scissor, instances });
        }
    }
    out
}

/// Writes `rgba` (`w`×`h`, rows top down) to `path` as a PNG, without its alpha (the window is
/// opaque).
pub(crate) fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(&png(w, h, rgba))?;
    f.flush()
}

/// A PNG of `rgba` as RGB, its image data stored in deflate blocks of 64 KB.
pub(crate) fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    // Each row: filter type 0 (none), then its pixels.
    let mut raw = Vec::with_capacity((h * (1 + 3 * w)) as usize);
    for row in rgba.chunks_exact(4 * w as usize).take(h as usize) {
        raw.push(0);
        for p in row.chunks_exact(4) {
            raw.extend_from_slice(&p[..3]);
        }
    }
    // zlib: its header (deflate, no dictionary, fastest), stored blocks, the Adler-32 of the data.
    let mut z = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    z.extend_from_slice(&[0x78, 0x01]);
    let mut blocks = raw.chunks(65535).peekable();
    if blocks.peek().is_none() {
        z.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        let len = block.len() as u16;
        z.push(blocks.peek().is_none() as u8);
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    // 8 bits a channel, RGB, deflate, adaptive filtering, not interlaced.
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// CRC-32 as PNG checks its chunks with (the reflected 0xEDB88320).
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, t) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *t = c;
    }
    !data.iter().fold(!0u32, |c, &b| table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8))
}

/// Adler-32, zlib's check of what it holds.
pub(crate) fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 bytes keep the sums from overflowing before they are reduced.
    for block in data.chunks(5552) {
        for &x in block {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}
