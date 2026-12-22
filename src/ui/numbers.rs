//! Line numbers beside a text: a node that draws, level with each line of another text that
//! shows, its number. It draws from that text's own paragraphs, so a wrapped line has one number,
//! and only for the lines in view: nothing is shaped for them but the ten digits, once. After each
//! pass (and each scroll) the rows it shows are worked out again, and those that changed damaged.

use super::{Kind, NodeId, Placed, Ui};
use crate::geom::Rect;
use crate::render::Instance;
use crate::text::{TextBlock, TextStyle};

/// A number drawn: its line's top (physical pixels in its surface), the number, and whether the
/// caret is on that line.
type Row = (i32, u32, bool);

pub(super) struct Numbers {
    of: NodeId,
    /// As the text it numbers is set, in the numbers' colour; and the colour of the caret's line.
    style: TextStyle,
    current: [f32; 4],
    /// Room kept left and right of the numbers, logical pixels.
    pad: (f32, f32),
    /// The ten digits, shaped at `scale`.
    digits: Vec<TextBlock>,
    scale: f32,
    /// How many digits it has room for.
    columns: usize,
    rows: Vec<Row>,
}

/// Room for this many digits at least: the text beside it doesn't move as a short one grows.
const COLUMNS: usize = 3;

impl Numbers {
    /// The digits are to be drawn again (the atlas started over).
    pub(super) fn unrasterize(&mut self) {
        self.digits.iter_mut().for_each(TextBlock::unrasterize);
    }

    /// A digit's width and a line's height, physical pixels.
    fn cell(&self) -> (f32, f32) {
        self.digits.first().map_or((0.0, 0.0), |d| d.size)
    }

    /// Its quads, in a box `r` (physical, in its surface).
    pub(super) fn quads(&self, r: Rect) -> impl Iterator<Item = Instance> + '_ {
        let (width, _) = self.cell();
        let right = r.x1 as f32 - self.pad.1 * self.scale;
        self.rows.iter().flat_map(move |&(y, number, current)| {
            let mut left = number;
            (1..=number.max(1).ilog10() + 1).flat_map(move |k| {
                let digit = &self.digits[(left % 10) as usize];
                left /= 10;
                let x = (right - k as f32 * width).round() as i32;
                digit.paras[0].glyphs.iter().map(move |g| {
                    let mut g = g.offset(x, y);
                    if current {
                        g.color = self.current;
                    }
                    g
                })
            })
        })
    }
}

impl Ui {
    /// The line numbers of text `of`, to be put beside what scrolls it: `style` as that text's, in
    /// the numbers' colour, `current` for the caret's line, with `pad` left and right of them.
    pub fn new_numbers(&mut self, of: NodeId, style: TextStyle, current: [f32; 4], pad: (f32, f32)) -> NodeId {
        let numbers = Numbers { of, style, current, pad, digits: Vec::new(), scale: 0.0, columns: 0, rows: Vec::new() };
        let id = self.insert(Kind::Numbers(Box::new(numbers)), taffy::Style { flex_shrink: 0.0, ..taffy::Style::default() });
        self.numbers.push(id);
        id
    }

    fn numbers_of(&mut self, id: NodeId) -> Option<&mut Numbers> {
        match &mut self.node_mut(id).kind {
            Kind::Numbers(n) => Some(n),
            _ => None,
        }
    }

    /// Before a pass: each is as wide as its text's last number needs.
    pub(super) fn fit_numbers(&mut self) {
        self.numbers = self.numbers.iter().copied().filter(|&id| self.is_alive(id)).collect();
        let scale = self.scale;
        for id in self.numbers.clone() {
            let Kind::Numbers(n) = &self.node(id).kind else { continue };
            let lines = match self.get(n.of).map(|t| &t.kind) {
                Some(Kind::Text(t)) => t.block.as_ref().map_or_else(|| t.text.matches('\n').count() + 1, |b| b.paras.len()),
                _ => continue,
            };
            let columns = (lines.max(1).ilog10() as usize + 1).max(COLUMNS);
            if n.columns == columns && n.scale == scale {
                continue;
            }
            let style = n.style.clone();
            let digits: Vec<TextBlock> = (0..10).map(|d| self.text.shape(&d.to_string(), &style, &[], scale)).collect();
            let Some(n) = self.numbers_of(id) else { continue };
            (n.digits, n.scale, n.columns) = (digits, scale, columns);
            // On the design's grid of 4.
            let width = ((columns as f32 * n.cell().0 / scale + n.pad.0 + n.pad.1) / 4.0).ceil() * 4.0;
            self.update_style(id, |s| s.size.width = taffy::Dimension::length(width));
        }
    }

    /// After a pass or a scroll: which numbers show, and where; those that changed are damaged.
    pub(super) fn update_numbers(&mut self) {
        for id in self.numbers.clone() {
            // The atlas may start over for them: then all of it is drawn again, and they are too.
            for _ in 0..2 {
                let Some((_, Some(node))) = self.nodes.get_mut(id.index as usize) else { break };
                if let Kind::Numbers(n) = &mut node.kind {
                    n.digits.iter_mut().for_each(|d| self.text.rasterize(d));
                }
                if !self.text.atlas.full {
                    break;
                }
                self.rasterize_visible();
            }
            let Some(p) = self.placed_of(id) else { continue };
            let rows = self.number_rows(id, &p);
            let Some(n) = self.numbers_of(id) else { continue };
            let height = n.cell().1.ceil() as i32;
            let was = std::mem::replace(&mut n.rows, rows.clone());
            if was == rows || !self.node(id).shown {
                continue;
            }
            let r = p.local.snap(self.scale);
            for (y, ..) in was.iter().filter(|w| !rows.contains(w)).chain(rows.iter().filter(|w| !was.contains(w))) {
                let row = Rect { y0: *y, y1: y + height, ..r }.intersect(&r);
                self.damage_in(p.surface, p.clip.map_or(row, |c| row.intersect(&c)));
            }
        }
    }

    /// The numbers that show in `id`'s box, placed as `p` says.
    fn number_rows(&self, id: NodeId, p: &Placed) -> Vec<Row> {
        let Kind::Numbers(n) = &self.node(id).kind else { return Vec::new() };
        let (Some(text), Some(at)) = (self.get(n.of), self.placed_of(n.of)) else { return Vec::new() };
        let Kind::Text(t) = &text.kind else { return Vec::new() };
        let Some(block) = &t.block else { return Vec::new() };
        let r = p.local.snap(self.scale);
        let (_, oy) = Self::text_origin(text, &at, self.scale);
        let height = n.cell().1.ceil() as i32;
        let current = t.edit.as_deref().map(|e| block.para_at(e.selection.focus.at));
        block
            .paras_in(Self::band_of(text, &at, self.scale, &r))
            .map(|i| (oy + (block.y(i) * at.zoom) as i32, i as u32 + 1, current == Some(i)))
            .filter(|(y, ..)| y + height > r.y0 && *y < r.y1)
            .collect()
    }

    /// The numbers it shows, for tests: each with its line's top (physical pixels).
    pub fn numbers_shown(&self, id: NodeId) -> Vec<(i32, u32, bool)> {
        match self.get(id).map(|n| &n.kind) {
            Some(Kind::Numbers(n)) => n.rows.clone(),
            _ => Vec::new(),
        }
    }
}
