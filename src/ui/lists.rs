//! Lists: nodes that stack their children top to bottom at their own width, each child laid out
//! by Taffy on its own (as the root of a one-child block wrapper), not as a flex item among all
//! the others. A change in one row then lays out that row, and moves the rows after it; Taffy
//! never walks the whole list. The list itself is a leaf to Taffy, measured as its stack.
//!
//! A list's padding goes around its stack; its row gap goes between its children. A child fills
//! the list's width.
//!
//! In a scroll area, a list lays out only the rows near the view: those within a viewport above
//! or below what shows. The others are stacked at an estimate (the average height of the rows laid
//! out so far) and have no layout, no glyphs, no place and no pixels until they come near. When
//! rows above the view change height (an estimate made good as they come near, a row growing),
//! the scroll area's offset moves by as much: what shows stays where it is on screen. A list
//! following its area's end lays out its last rows.

use taffy::{AvailableSpace, CompactLength, Display, Style};

use super::{NodeId, Ui};

/// A list's state, logical pixels.
#[derive(Clone, Debug)]
pub(super) struct ListState {
    /// The content width its children were laid out at; `None` until it is first given one.
    pub(super) width: Option<f32>,
    /// Its stack's height, without its padding.
    pub(super) height: f32,
    /// All of its children are to be laid out again (a new width).
    relayout_all: bool,
    /// Children marked dirty since its last layout: those to lay out again.
    pub(super) dirty_rows: Vec<NodeId>,
    /// The first child whose place may have changed (children inserted or removed there);
    /// `usize::MAX`: none.
    pub(super) restack_from: usize,
    /// Children laid out again or moved since it was last placed: the placement looks at these.
    pub(super) touched: Vec<NodeId>,
    /// How far, at most, a child paints above or below its own box: what is under a strip of the
    /// list is found by its children's boxes, widened by this.
    pub(super) overflow: f32,
    /// How many rows are laid out, and their heights' sum: the estimate for the others.
    laid: usize,
    laid_height: f32,
}

/// A row's height before any row of its list is laid out, logical pixels.
const FIRST_ESTIMATE: f32 = 40.0;

impl ListState {
    /// The height a row not laid out is stacked at.
    pub(super) fn estimate(&self) -> f32 {
        if self.laid == 0 { FIRST_ESTIMATE } else { self.laid_height / self.laid as f32 }
    }
}

impl Default for ListState {
    fn default() -> ListState {
        ListState { width: None, height: 0.0, relayout_all: false, dirty_rows: Vec::new(), restack_from: usize::MAX, touched: Vec::new(), overflow: 0.0, laid: 0, laid_height: 0.0 }
    }
}

impl Ui {
    /// A list: its children stack top to bottom at its width, each laid out on its own.
    pub fn new_list(&mut self, layout: Style) -> NodeId {
        let id = self.insert(super::Kind::Box, layout);
        let t = self.node(id).taffy;
        self.taffy.set_node_context(t, Some(id)).unwrap();
        self.node_mut(id).list = Some(Box::default());
        self.lists.push(id);
        id
    }

    /// The children of list `id` that may paint or take the pointer between `y0` and `y1`
    /// (logical, from the list's top): its children are stacked, so they are found by bisection.
    pub(super) fn list_range(&self, id: NodeId, y0: f32, y1: f32) -> std::ops::Range<usize> {
        let n = self.node(id);
        let over = n.list.as_deref().map_or(0.0, |s| s.overflow);
        let top = n.inset[1];
        self.stack_range(id, y0 - top - over, y1 - top + over)
    }

    /// The children of list `id` whose place in its stack meets `y0..=y1` (logical, in the
    /// stack: from its content's top). Every row has a place, laid out or not.
    fn stack_range(&self, id: NodeId, y0: f32, y1: f32) -> std::ops::Range<usize> {
        let children = &self.node(id).children;
        let start = children.partition_point(|&c| {
            let c = self.node(c);
            c.stack.1 + c.row_h < y0
        });
        let end = start + children[start..].partition_point(|&c| self.node(c).stack.1 <= y1);
        start..end
    }

    /// The vertical scroll area list `l` shows through, and where the list's stack starts within
    /// that area's content (logical), from the last Taffy pass.
    fn list_view(&self, l: NodeId) -> Option<(NodeId, f32)> {
        let mut y = self.node(l).inset[1];
        let mut cur = l;
        loop {
            let n = self.node(cur);
            let parent = n.parent?;
            y += self.taffy_loc(cur, self.taffy.layout(n.taffy).unwrap()).1;
            if self.node(parent).scroll.as_deref().is_some_and(|s| s.axes.y) {
                return Some((parent, y));
            }
            cur = parent;
        }
    }

    /// What of list `l`'s stack shows (`top..bottom`, logical, in the stack), and its area; `None`
    /// for a list in no scroll area (all of it counts as near).
    fn list_shown(&self, l: NodeId) -> Option<(NodeId, f32, f32)> {
        let (area, top) = self.list_view(l)?;
        let a = self.node(area);
        let state = a.scroll.as_deref().unwrap();
        let mut height = self.taffy.layout(a.taffy).unwrap().size.height;
        if height <= 0.0 {
            height = self.logical_size().1;
        }
        let offset = if state.following() {
            // At its end, wherever that turns out to be: its content's height (as Taffy last had
            // it, or as far as this list's stack now reaches), less its own.
            let content = a.children.iter().map(|&c| {
                let l = self.taffy.layout(self.node(c).taffy).unwrap();
                l.location.y + l.size.height
            });
            let list_end = top + children_height(self, l);
            (content.fold(list_end, f32::max) - height).max(0.0)
        } else {
            state.scroller(super::Axis::Y).position()
        };
        Some((area, offset - top, offset - top + height))
    }

    /// The rows of list `l` near the view: within a viewport above or below what shows.
    fn near_rows(&self, l: NodeId) -> std::ops::Range<usize> {
        match self.list_shown(l) {
            Some((_, top, bottom)) => {
                let margin = bottom - top;
                self.stack_range(l, top - margin, bottom + margin)
            }
            None => 0..self.node(l).children.len(),
        }
    }

    /// Whether list `l` has rows near the view not laid out yet (and, of those not made yet,
    /// not already asked for).
    pub(super) fn band_needs_rows(&self, l: NodeId) -> bool {
        let Some(n) = self.get(l) else { return false };
        if n.list.as_deref().is_none_or(|s| s.width.is_none()) {
            return false;
        }
        let range = self.near_rows(l);
        self.node(l).children[range].iter().any(|&c| !self.node(c).row_laid && self.deferred.get(&c).is_none_or(|d| !d.1))
    }

    /// Row `holder` of a list is made when it first comes near the view, by `build` (run with
    /// nothing borrowed, by `take_wanted_rows`'s caller). Until then it is stacked at its
    /// list's estimate, as a row not laid out is.
    pub(crate) fn defer_row(&mut self, holder: NodeId, build: Box<dyn FnOnce()>) {
        self.deferred.insert(holder, (build, false));
    }

    /// Whether rows put into list `l` before its child `at` (its end, at its length) would be near
    /// the view: it was laid out, and a row next to that place is near.
    pub(crate) fn near_insert(&self, l: NodeId, at: usize) -> bool {
        if self.get(l).is_none_or(|n| n.list.as_deref().is_none_or(|s| s.width.is_none())) {
            return false;
        }
        let near = self.near_rows(l);
        near.contains(&at) || (at > 0 && near.contains(&(at - 1))) || self.node(l).children.is_empty()
    }

    /// A deferred row made: `node` takes `placeholder`'s place in its list, and the placeholder
    /// goes. Not laid out yet, it is stacked at the estimate until the next pass lays it out.
    pub(crate) fn put_made_row(&mut self, placeholder: NodeId, node: NodeId) {
        let Some(l) = self.get(placeholder).and_then(|n| n.parent) else {
            self.remove(node);
            return;
        };
        let i = self.index_in_list(l, placeholder).expect("a deferred row is in its list");
        self.splice_children(l, i..i + 1, &[node]);
        // A scroll area aiming at the row aims at what it now is.
        for area in self.aiming.clone() {
            if let Some(state) = self.node_mut(area).scroll.as_deref_mut()
                && let Some((target, _)) = &mut state.aim
                && *target == placeholder
            {
                *target = node;
            }
        }
        self.remove(placeholder);
    }

    /// Every row not made yet under `root` is asked for (Ctrl+A in a selection group: what it
    /// copies is all of it). Returns whether there was any.
    pub(crate) fn want_rows_under(&mut self, root: NodeId) -> bool {
        let under: Vec<NodeId> = self
            .deferred
            .iter()
            .filter(|(_, d)| !d.1)
            .map(|(&row, _)| row)
            .filter(|&row| {
                let mut at = Some(row);
                while let Some(n) = at.filter(|&n| self.is_alive(n)) {
                    if n == root {
                        return true;
                    }
                    at = self.node(n).parent;
                }
                false
            })
            .collect();
        for &row in &under {
            self.deferred.get_mut(&row).unwrap().1 = true;
        }
        self.wanted.extend_from_slice(&under);
        !under.is_empty()
    }

    /// What makes the deferred rows the last layout found near the view: to run, then lay out
    /// again.
    pub(crate) fn take_wanted_rows(&mut self) -> Vec<Box<dyn FnOnce()>> {
        let wanted = std::mem::take(&mut self.wanted);
        wanted.into_iter().filter_map(|holder| self.deferred.remove(&holder).map(|d| d.0)).collect()
    }

    /// Every child of list `l` is to be laid out again, once its new width is known (a new
    /// window size or scale): not before, at the old one.
    pub(super) fn relayout_list(&mut self, l: NodeId) {
        if let Some(state) = self.node_mut(l).list.as_deref_mut() {
            state.width = None;
        }
    }

    /// Where child `c` is among list `l`'s children: found by its place in the stack, so in
    /// O(log n) (children of no height share a place: the few of those are walked).
    fn index_in_list(&self, l: NodeId, c: NodeId) -> Option<usize> {
        let children = &self.node(l).children;
        let y = self.node(c).stack.1;
        let start = children.partition_point(|&x| self.node(x).stack.1 < y);
        children[start..].iter().take_while(|&&x| self.node(x).stack.1 <= y).position(|&x| x == c).map(|i| start + i).or_else(|| children.iter().position(|&x| x == c))
    }

    /// Gives a list's child its wrapper, the root it is laid out under.
    pub(super) fn wrap_list_child(&mut self, child: NodeId) {
        if self.node(child).wrapper.is_none() {
            let t = self.node(child).taffy;
            let wrapper = self.taffy.new_with_children(Style { display: Display::Block, ..Style::default() }, &[t]).unwrap();
            self.node_mut(child).wrapper = Some(wrapper);
        }
    }

    /// Takes a child's wrapper away, when it leaves its list.
    pub(super) fn unwrap_list_child(&mut self, child: NodeId) {
        if let Some(w) = self.node_mut(child).wrapper.take() {
            self.taffy.remove(w).unwrap();
            self.node_mut(child).stack = (0.0, 0.0);
        }
    }

    /// The lists in the window's tree, the deepest first: an inner list's height is known before
    /// the row of the outer list holding it is laid out.
    fn lists_deepest_first(&self) -> Vec<NodeId> {
        let mut by_depth: Vec<(usize, NodeId)> = self
            .lists
            .iter()
            .filter_map(|&l| {
                let mut depth = 0;
                let mut cur = l;
                while let Some(p) = self.node(cur).parent {
                    depth += 1;
                    cur = p;
                }
                (Some(cur) == self.root).then_some((depth, l))
            })
            .collect();
        by_depth.sort_by_key(|&(depth, _)| std::cmp::Reverse(depth));
        by_depth.into_iter().map(|(_, l)| l).collect()
    }

    /// Lays out what changed in every list, deepest first, then the rest of the tree; again
    /// while a list is given a new width or has rows come near the view. Returns after the tree's
    /// last pass.
    pub(super) fn compute_layout(&mut self) {
        let lists = self.lists_deepest_first();
        for _ in 0..8 {
            for &l in &lists {
                let n = self.node(l);
                let state = n.list.as_deref().unwrap();
                if state.width.is_some() && (n.dirty || state.relayout_all || self.band_needs_rows(l)) {
                    self.lay_out_list(l);
                }
            }
            let window = self.window;
            self.compute_from(window, taffy::Size { width: AvailableSpace::MaxContent, height: AvailableSpace::MaxContent });
            let mut again = false;
            for &l in &lists {
                let layout = *self.taffy.layout(self.node(l).taffy).unwrap();
                let (p, b) = (layout.padding, layout.border);
                let width = (layout.size.width - p.left - p.right - b.left - b.right).max(0.0);
                let state = self.node_mut(l).list.as_deref_mut().unwrap();
                if state.width != Some(width) {
                    state.width = Some(width);
                    state.relayout_all = true;
                    again = true;
                } else if self.band_needs_rows(l) {
                    // Laid out where it now is, more rows are near the view.
                    again = true;
                }
            }
            if !again {
                return;
            }
        }
    }

    /// Lays out what list `l` needs: at a new width, its rows near the view again (the others
    /// keep their height as an estimate); rows that changed; rows come near the view. Then
    /// restacks from the first whose height or place changed, holding what shows still, and tells
    /// Taffy if its height changed.
    fn lay_out_list(&mut self, l: NodeId) {
        // Placement goes down to it, whatever made it lay out (a scroll brings rows near the view
        // without anything marked).
        let mut cur = Some(l);
        while let Some(c) = cur {
            let n = self.node_mut(c);
            n.dirty = true;
            cur = n.parent;
        }
        let t = self.node(l).taffy;
        // A length; a percentage of an unknown height is none.
        let raw = self.taffy.style(t).unwrap().gap.height.into_raw();
        let gap = if raw.tag() == CompactLength::LENGTH_TAG { raw.value() } else { 0.0 };
        let state = self.node_mut(l).list.as_deref_mut().unwrap();
        let width = state.width.unwrap_or(0.0);
        let all = std::mem::take(&mut state.relayout_all);
        let dirty = std::mem::take(&mut state.dirty_rows);
        let mut from = std::mem::replace(&mut state.restack_from, usize::MAX);
        let mut touched = std::mem::take(&mut state.touched);
        // What shows, before anything moves: the first row reaching into it, and where it is.
        let shown = self.list_shown(l);
        let anchor = shown.filter(|&(area, _, _)| !self.node(area).scroll.as_deref().unwrap().following()).and_then(|(_, top, _)| {
            let i = self.stack_range(l, top, f32::INFINITY).start;
            self.node(l).children.get(i).map(|&c| (c, self.node(c).stack.1))
        });
        // Places for new rows (estimates), so that what is near the view can be told.
        if from != usize::MAX {
            self.restack(l, from, gap, &mut touched);
            from = usize::MAX;
        }
        let children = self.node(l).children.clone();
        let near = self.near_rows(l);
        // A new width: rows near the view are laid out at it; the rest go back to estimates.
        if all {
            for (i, &c) in children.iter().enumerate() {
                if !self.node(c).row_laid {
                    continue;
                }
                if near.contains(&i) {
                    self.lay_out_row(l, c, width, &mut touched);
                } else {
                    self.unlay_row(l, c);
                }
            }
            from = 0;
        }
        // Rows that changed, wherever they are, if laid out: their height counts for the rest.
        for c in dirty {
            let Some(n) = self.get(c) else { continue };
            if n.parent != Some(l) {
                continue;
            }
            touched.push(c);
            let w = n.wrapper.expect("a list's child has its wrapper");
            if n.row_laid && self.taffy.dirty(w).unwrap() {
                let before = self.node(c).row_h;
                self.lay_out_row(l, c, width, &mut touched);
                if self.node(c).row_h != before {
                    from = from.min(self.index_in_list(l, c).unwrap_or(0));
                }
            }
        }
        let estimate = self.node(l).list.as_deref().unwrap().estimate();
        // Rows near the view, not laid out yet; those not made yet are asked for, and wait at
        // the estimate.
        for i in near.clone() {
            let c = children[i];
            if let Some(deferred) = self.deferred.get_mut(&c) {
                if !deferred.1 {
                    deferred.1 = true;
                    self.wanted.push(c);
                }
                continue;
            }
            if !self.node(c).row_laid {
                let before = self.node(c).row_h;
                self.lay_out_row(l, c, width, &mut touched);
                if self.node(c).row_h != before {
                    from = from.min(i);
                }
            }
        }
        // A new estimate moves every row never laid out (what shows is held still below).
        if (self.node(l).list.as_deref().unwrap().estimate() - estimate).abs() > 0.5 {
            from = 0;
        }
        if from != usize::MAX {
            self.restack(l, from, gap, &mut touched);
        }
        // Rows above what shows changed height: the view moves with them.
        if let (Some((row, was)), Some((area, _, _))) = (anchor, shown)
            && self.get(row).is_some_and(|n| n.parent == Some(l))
        {
            let moved = self.node(row).stack.1 - was;
            if moved != 0.0 {
                // Its scrollbars move: their old pixels go.
                let bars = self.own_damage(area);
                self.damage_own(bars);
                if let Some(state) = self.node_mut(area).scroll.as_deref_mut() {
                    state.shift(moved);
                }
            }
        }
        let height = children_height(self, l);
        let state = self.node_mut(l).list.as_deref_mut().unwrap();
        state.touched = touched;
        if state.height != height {
            state.height = height;
            self.taffy.mark_dirty(t).unwrap();
        }
    }

    /// Lays out row `c` of list `l` at `width`, and counts its height toward the estimate.
    fn lay_out_row(&mut self, l: NodeId, c: NodeId, width: f32, touched: &mut Vec<NodeId>) {
        let w = self.node(c).wrapper.expect("a list's child has its wrapper");
        self.count(|v| v.rows += 1);
        self.compute_from(w, taffy::Size { width: AvailableSpace::Definite(width), height: AvailableSpace::MaxContent });
        let h = self.taffy.layout(w).unwrap().size.height;
        let n = self.node_mut(c);
        let (was_laid, before) = (n.row_laid, n.row_h);
        n.row_laid = true;
        n.row_known = true;
        n.row_h = h;
        let state = self.node_mut(l).list.as_deref_mut().unwrap();
        if was_laid {
            state.laid_height += h - before;
        } else {
            state.laid += 1;
            state.laid_height += h;
        }
        touched.push(c);
    }

    /// Row `c` of list `l` is far from the view at a new width: its height stays as an estimate,
    /// and it is laid out again when it comes near.
    fn unlay_row(&mut self, l: NodeId, c: NodeId) {
        self.damage_sub_now(c);
        let n = self.node_mut(c);
        n.row_laid = false;
        n.placed = false;
        let h = n.row_h;
        let state = self.node_mut(l).list.as_deref_mut().unwrap();
        state.laid = state.laid.saturating_sub(1);
        state.laid_height -= h;
    }

    /// Stacks list `l`'s children from index `from` on: each where the one above it ends, at its
    /// height (or the estimate, for one never laid out).
    fn restack(&mut self, l: NodeId, from: usize, gap: f32, touched: &mut Vec<NodeId>) {
        let children = self.node(l).children.clone();
        if from >= children.len() {
            return;
        }
        let estimate = self.node(l).list.as_deref().unwrap().estimate();
        let mut y = match from {
            0 => 0.0,
            i => {
                let above = self.node(children[i - 1]);
                above.stack.1 + above.row_h + gap
            }
        };
        for &c in &children[from..] {
            let laid = self.node(c).row_laid;
            let n = self.node(c);
            let h = if laid {
                self.taffy.layout(n.wrapper.unwrap()).unwrap().size.height
            } else if n.row_known {
                n.row_h
            } else {
                estimate
            };
            let n = self.node_mut(c);
            if n.stack != (0.0, y) || n.row_h != h {
                n.stack = (0.0, y);
                n.row_h = h;
                if laid {
                    touched.push(c);
                }
            }
            y += h + gap;
        }
    }
}

/// Where list `l`'s stack ends.
fn children_height(ui: &Ui, l: NodeId) -> f32 {
    ui.node(l).children.last().map_or(0.0, |&c| {
        let n = ui.node(c);
        n.stack.1 + n.row_h
    })
}
