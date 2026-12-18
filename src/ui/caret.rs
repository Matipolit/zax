//! Places in a text of paragraphs, and moving between them. A place is a byte of the whole text
//! and which side of a soft line break it holds to; within a paragraph, Parley's cursor in that
//! paragraph's layout does the work, and moving past a paragraph's edge steps over its line break
//! into the next or the one before. Coordinates are physical pixels from the text's origin.

use std::ops::Range;

use parley::{Affinity, BoundingBox, Cursor, Selection};

use crate::geom::Rect;
use crate::text::TextBlock;

/// A place in a text: before byte `at`, held to the line before a soft break (`Upstream`) or after.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pos {
    pub at: usize,
    pub aff: Affinity,
}

impl Pos {
    /// A place at `at`: at the text's start held downstream, elsewhere upstream (the end of a line).
    pub fn at(at: usize) -> Pos {
        Pos { at, aff: if at == 0 { Affinity::Downstream } else { Affinity::Upstream } }
    }
}

impl Default for Pos {
    fn default() -> Pos {
        Pos { at: 0, aff: Affinity::Downstream }
    }
}

/// A selection: where it started, where the caret is, and the x a run of moves up and down keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Sel {
    pub anchor: Pos,
    pub focus: Pos,
    pub h: Option<f32>,
}

impl Sel {
    pub fn caret(p: Pos) -> Sel {
        Sel { anchor: p, focus: p, h: None }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.at.min(self.focus.at)..self.anchor.at.max(self.focus.at)
    }

    pub fn is_collapsed(&self) -> bool {
        self.anchor.at == self.focus.at
    }

    /// The caret moved to `to`: the selection extended there, or collapsed there.
    pub fn moved(self, to: Pos, extend: bool) -> Sel {
        if extend { Sel { focus: to, h: None, ..self } } else { Sel::caret(to) }
    }
}

/// Its paragraph, and the cursor there.
fn local(b: &TextBlock, p: Pos) -> (usize, Cursor) {
    let i = b.para_at(p.at);
    let para = &b.paras[i];
    let at = p.at.clamp(para.range.start, para.range.end) - para.range.start;
    (i, Cursor::from_byte_index(&para.layout, at, p.aff))
}

fn global(b: &TextBlock, i: usize, c: Cursor) -> Pos {
    Pos { at: b.paras[i].range.start + c.index(), aff: c.affinity() }
}

fn para_start(b: &TextBlock, i: usize) -> Pos {
    Pos { at: b.paras[i].range.start, aff: Affinity::Downstream }
}

fn para_end(b: &TextBlock, i: usize) -> Pos {
    Pos { at: b.paras[i].range.end, aff: Affinity::Upstream }
}

/// The same place on a cluster's edge of the text as it is now (after a change).
pub(crate) fn snap(b: &TextBlock, p: Pos) -> Pos {
    let (i, c) = local(b, p);
    global(b, i, c)
}

/// The place nearest a point.
pub(crate) fn from_point(b: &TextBlock, x: f32, y: f32) -> Pos {
    let i = b.para_at_y(y);
    let para = &b.paras[i];
    global(b, i, Cursor::from_point(&para.layout, x, y - para.y))
}

/// A caret `w` wide at a place.
pub(crate) fn geometry(b: &TextBlock, p: Pos, w: f32) -> BoundingBox {
    let (i, c) = local(b, p);
    let para = &b.paras[i];
    let g = c.geometry(&para.layout, w);
    BoundingBox::new(g.x0, g.y0 + para.y as f64, g.x1, g.y1 + para.y as f64)
}

/// A character (or word) to the left; at a paragraph's start, the end of the one before. (Within
/// a paragraph a move can keep its byte: from a wrapped line's start to the end of the line
/// before. Only the start of the paragraph is its edge.)
pub(crate) fn left(b: &TextBlock, p: Pos, word: bool) -> Pos {
    let (i, c) = local(b, p);
    if c.index() == 0 && i > 0 {
        return para_end(b, i - 1);
    }
    let layout = &b.paras[i].layout;
    global(b, i, if word { c.previous_visual_word(layout) } else { c.previous_visual(layout) })
}

/// A character (or word) to the right; at a paragraph's end, the start of the next.
pub(crate) fn right(b: &TextBlock, p: Pos, word: bool) -> Pos {
    let (i, c) = local(b, p);
    if c.index() >= b.paras[i].range.len() && i + 1 < b.paras.len() {
        return para_start(b, i + 1);
    }
    let layout = &b.paras[i].layout;
    global(b, i, if word { c.next_visual_word(layout) } else { c.next_visual(layout) })
}

/// A line up or down, at `x`, in whichever paragraph is there; past the first line the text's
/// start, past the last its end.
pub(crate) fn vertical(b: &TextBlock, p: Pos, x: f32, down: bool) -> Pos {
    let g = geometry(b, p, 0.0);
    let y = if down { g.y1 as f32 + 1.0 } else { g.y0 as f32 - 1.0 };
    if y < 0.0 {
        Pos::at(0)
    } else if y >= b.size.1 {
        Pos::at(b.paras.last().map_or(0, |p| p.range.end))
    } else {
        from_point(b, x, y)
    }
}

/// The start or end of its line (as broken).
pub(crate) fn line_edge(b: &TextBlock, p: Pos, end: bool) -> Pos {
    let (i, c) = local(b, p);
    let layout = &b.paras[i].layout;
    let s = Selection::from(c);
    let s = if end { s.line_end(layout, false) } else { s.line_start(layout, false) };
    global(b, i, s.focus())
}

/// The word at a point.
pub(crate) fn word_at(b: &TextBlock, x: f32, y: f32) -> Sel {
    let i = b.para_at_y(y);
    let para = &b.paras[i];
    let s = Selection::word_from_point(&para.layout, x, y - para.y);
    Sel { anchor: global(b, i, s.anchor()), focus: global(b, i, s.focus()), h: None }
}

/// A drag after a double or triple press: from `held` (the word or line it chose) to `to` (the
/// word or line under the pointer now), both whole. Before `held`, it is anchored at `held`'s
/// end; else at its start.
pub(crate) fn whole(held: Sel, to: Sel) -> Sel {
    let ends = |s: Sel| if s.anchor.at <= s.focus.at { (s.anchor, s.focus) } else { (s.focus, s.anchor) };
    let ((hs, he), (ts, te)) = (ends(held), ends(to));
    if ts.at < hs.at {
        Sel { anchor: he, focus: ts, h: None }
    } else {
        Sel { anchor: hs, focus: if te.at > he.at { te } else { he }, h: None }
    }
}

/// The paragraph at a point, whole.
pub(crate) fn para_at(b: &TextBlock, y: f32) -> Sel {
    let i = b.para_at_y(y);
    Sel { anchor: para_start(b, i), focus: para_end(b, i), h: None }
}

/// The rectangles a selection covers, paragraph by paragraph; a selected line break is a sliver
/// at the end of its paragraph's last line.
pub(crate) fn rects(b: &TextBlock, sel: &Sel) -> Vec<Rect> {
    let r = sel.range();
    let mut out = Vec::new();
    if r.is_empty() {
        return out;
    }
    let first = b.para_at(r.start);
    for para in &b.paras[first..] {
        if para.range.start > r.end {
            break;
        }
        let layout = &para.layout;
        let (ls, le) = (r.start.max(para.range.start) - para.range.start, r.end.min(para.range.end) - para.range.start);
        let dy = para.y;
        let push = |out: &mut Vec<Rect>, g: BoundingBox| out.push(Rect { x0: g.x0.floor() as i32, y0: (g.y0 + dy as f64).floor() as i32, x1: g.x1.ceil() as i32, y1: (g.y1 + dy as f64).ceil() as i32 });
        if ls < le {
            let s = Selection::new(Cursor::from_byte_index(layout, ls, Affinity::Downstream), Cursor::from_byte_index(layout, le, Affinity::Upstream));
            for (g, _) in s.geometry(layout) {
                push(&mut out, g);
            }
        }
        if r.start <= para.range.end && r.end > para.range.end {
            let g = Cursor::from_byte_index(layout, para.range.len(), Affinity::Upstream).geometry(layout, 0.0);
            let w = ((g.y1 - g.y0) * 0.25).max(1.0);
            push(&mut out, BoundingBox::new(g.x0, g.y0, g.x0 + w, g.y1));
        }
    }
    out
}

/// What Backspace removes at a caret: the character before it (an emoji or a word, whole), or
/// at a paragraph's start the line break before it; `None` at the text's start.
pub(crate) fn back_range(b: &TextBlock, text: &str, p: Pos, word: bool) -> Option<Range<usize>> {
    let (i, c) = local(b, p);
    let para = &b.paras[i];
    let start = para.range.start;
    if c.index() == 0 {
        return (i > 0).then(|| start - 1..start);
    }
    let layout = &para.layout;
    if word {
        return Some(start + c.previous_logical_word(layout).index()..p.at);
    }
    let cluster = c.logical_clusters(layout)[0]?;
    let r = cluster.text_range();
    let (r0, r1) = (start + r.start, start + r.end);
    // An emoji goes whole; anything else a character at a time, so an accent typed after its
    // letter goes alone.
    let from = if cluster.is_emoji() { r0 } else { text[..r1].char_indices().next_back().map_or(r0, |(k, _)| k) };
    Some(from..r1)
}

/// What Delete removes at a caret: the cluster (or word) after it, or at a paragraph's end the
/// line break after it; `None` at the text's end.
pub(crate) fn forward_range(b: &TextBlock, p: Pos, word: bool) -> Option<Range<usize>> {
    let (i, c) = local(b, p);
    let para = &b.paras[i];
    let start = para.range.start;
    if c.index() >= para.range.len() {
        return (i + 1 < b.paras.len()).then(|| para.range.end..para.range.end + 1);
    }
    let layout = &para.layout;
    if word {
        return Some(p.at..start + c.next_logical_word(layout).index());
    }
    let r = c.logical_clusters(layout)[1]?.text_range();
    Some(start + r.start..start + r.end)
}
