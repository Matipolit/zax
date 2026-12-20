//! Selecting across texts: a selection group (a view and what it holds) lets one selection run
//! from a text into the next, as a chat's paragraphs, lists and code read as one document. Its
//! members are the read-only selectable texts under it, in the tree's order (a nested group's
//! are its own). A press in a member anchors the selection there; dragging takes its other end
//! to the member under the pointer, or over a gap to the nearest one above; Shift and a press
//! moves that end. Each member shows its part of the selection, whether it has the focus or not.
//!
//! The selection is kept as its ends (a member and a byte in it) and redrawn from them, so rows
//! added or removed in between, or text streaming into a member, take part. A member is selected
//! whole wherever it is, laid out or not: copying takes what is far from the view too. Copying
//! joins the members' parts a blank line apart.

use std::collections::HashMap;
use std::rc::Rc;

use super::caret::{self, Pos, Sel};
use super::editing::EditMode;
use super::{Kind, NodeId, Ui};

/// A selection across a group's texts.
#[derive(Clone, Debug)]
pub(super) struct GroupSel {
    group: NodeId,
    /// The member the selection grows from, and what of it is held there: a place (`lo == hi`),
    /// or the word or line a double or triple press chose (the drag goes on by whole ones of
    /// those: `unit`, true for words).
    anchor: NodeId,
    lo: usize,
    hi: usize,
    unit: Option<bool>,
    /// The member its other end is in, and the byte there.
    focus: NodeId,
    at: usize,
    /// The members it last drew a part in.
    marked: Vec<NodeId>,
    /// Where its ends were among the members when last drawn: an end whose text is built anew
    /// (a paragraph streaming into a list) goes to the member now there.
    anchor_i: usize,
    focus_i: usize,
}

/// A group's members in order, and each one's place among them.
#[derive(Debug, Default)]
pub(super) struct Members {
    list: Vec<NodeId>,
    index: HashMap<NodeId, usize>,
}

/// The members last found: of which group, as the tree was at which change, and them.
pub(super) type MembersCache = Option<(NodeId, u64, Rc<Members>)>;

/// Where a point falls in a group: on a member's text (a point in its layout), or before or
/// after one (over a gap).
enum Place {
    Point(f32, f32),
    Start,
    End,
}

impl Ui {
    /// How many times a group's members were found by walking its tree.
    pub fn group_walks(&self) -> u32 {
        self.group_walks.get()
    }

    /// Makes `id` a selection group: a selection can run across the texts under it.
    pub fn set_selection_group(&mut self, id: NodeId, on: bool) {
        self.node_mut(id).group = on;
    }

    /// The selection group a text takes part in: the nearest group above it, if it is a
    /// read-only selectable text.
    pub(super) fn group_of(&self, id: NodeId) -> Option<NodeId> {
        let Kind::Text(t) = &self.get(id)?.kind else { return None };
        if !t.edit.as_deref().is_some_and(|e| e.mode == EditMode::Select) {
            return None;
        }
        let mut at = self.node(id).parent;
        while let Some(p) = at {
            let n = self.node(p);
            if n.group {
                return Some(p);
            }
            at = n.parent;
        }
        None
    }

    /// A group's members, in order: its read-only selectable texts, not those of a group
    /// inside it. Found again only when nodes were added or removed since they were last found:
    /// a drag's motions reuse them.
    fn members(&self, group: NodeId) -> Rc<Members> {
        if let Some((g, at, m)) = &*self.members_cache.borrow()
            && *g == group
            && *at == self.tree_gen
        {
            return m.clone();
        }
        let list = self.walk_members(group);
        let index = list.iter().enumerate().map(|(i, &m)| (m, i)).collect();
        let m = Rc::new(Members { list, index });
        *self.members_cache.borrow_mut() = Some((group, self.tree_gen, m.clone()));
        m
    }

    fn walk_members(&self, group: NodeId) -> Vec<NodeId> {
        self.group_walks.set(self.group_walks.get() + 1);
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.node(group).children.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let n = self.node(id);
            if n.group {
                continue;
            }
            if let Kind::Text(t) = &n.kind
                && t.edit.as_deref().is_some_and(|e| e.mode == EditMode::Select)
            {
                out.push(id);
            }
            stack.extend(n.children.iter().rev().copied());
        }
        out
    }

    fn text_len(&self, id: NodeId) -> usize {
        match &self.node(id).kind {
            Kind::Text(t) => t.text.len(),
            _ => 0,
        }
    }

    /// The group selection, if its group is still there. An end whose text went (built anew in
    /// its place) goes to the member now where it was, its place in it kept within its text;
    /// with no members left, the selection goes.
    fn live_group(&mut self) -> Option<&GroupSel> {
        let g = self.group.as_deref()?;
        let (group, anchor, focus) = (g.group, g.anchor, g.focus);
        if !self.is_alive(group) {
            self.clear_group(false);
            return None;
        }
        if !self.is_alive(anchor) || !self.is_alive(focus) {
            let members = self.members(group);
            let Some(last) = members.list.len().checked_sub(1) else {
                self.clear_group(false);
                return None;
            };
            let g = self.group.as_deref().unwrap();
            let anchor = if self.is_alive(anchor) { anchor } else { members.list[g.anchor_i.min(last)] };
            let focus = if self.is_alive(focus) { focus } else { members.list[g.focus_i.min(last)] };
            let (la, lf) = (self.text_len(anchor), self.text_len(focus));
            let g = self.group.as_deref_mut().unwrap();
            g.anchor = anchor;
            g.focus = focus;
            g.lo = g.lo.min(la);
            g.hi = g.hi.min(la);
            g.at = g.at.min(lf);
        }
        self.group.as_deref()
    }

    /// Whether the selection runs over more than one text of a group that `id` is in.
    pub(super) fn group_spans(&mut self, id: NodeId) -> bool {
        self.live_group().is_some_and(|g| g.anchor != g.focus) && self.group.as_deref().is_some_and(|g| self.group_of(id) == Some(g.group))
    }

    /// A press in member `id` of `group` chose `selection` there (`held`: a double or triple
    /// press's word or line). With Shift, the selection's other end moves there; else a new one
    /// starts there.
    pub(super) fn group_press(&mut self, group: NodeId, id: NodeId, selection: Sel, held: Option<(Sel, bool)>, shift: bool) {
        if shift
            && let Some(g) = self.live_group()
            && g.group == group
        {
            let g = self.group.as_deref_mut().unwrap();
            g.focus = id;
            g.at = selection.focus.at;
            self.apply_group();
            return;
        }
        let (lo, hi, unit) = match held {
            Some((h, word)) => (h.range().start, h.range().end, Some(word)),
            None => (selection.anchor.at, selection.anchor.at, None),
        };
        let marked = self.group.take().map(|g| g.marked).unwrap_or_default();
        self.group = Some(Box::new(GroupSel { group, anchor: id, lo, hi, unit, focus: id, at: selection.focus.at, marked, anchor_i: 0, focus_i: 0 }));
        self.apply_group();
    }

    /// The pointer moved with a press held in a group: the selection's other end follows it.
    /// Returns whether it was a group's drag.
    pub(super) fn group_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(g) = self.live_group() else { return false };
        let (group, anchor, lo, hi, unit) = (g.group, g.anchor, g.lo, g.hi, g.unit);
        let Some((target, place)) = self.place_in_group(group, x, y) else { return true };
        let members = self.members(group);
        let index = |m: NodeId| members.index.get(&m).copied();
        let (Some(ia), Some(it)) = (index(anchor), index(target)) else { return true };
        let len = self.text_len(target);
        // Where the end goes in the target: by letters, or to the edge of the word or line
        // there that is further from the anchor.
        let point = |ui: &Ui, before: bool| -> usize {
            let Some(b) = ui.block_of(target) else { return if before { 0 } else { len } };
            match place {
                Place::Start => 0,
                Place::End => len,
                Place::Point(lx, ly) => match unit {
                    None => caret::from_point(b, lx, ly).at,
                    Some(word) => {
                        let r = if word { caret::word_at(b, lx, ly) } else { caret::para_at(b, ly) }.range();
                        if before { r.start } else { r.end }
                    }
                },
            }
        };
        let at = if it == ia {
            // In its own text: before the held word or line, to the start of the one there; else
            // to its end.
            let start = point(self, true);
            if start < lo { start } else { point(self, false).max(hi) }
        } else {
            point(self, it < ia)
        };
        let g = self.group.as_deref_mut().unwrap();
        if g.focus != target || g.at != at {
            g.focus = target;
            g.at = at;
            self.apply_group();
        }
        true
    }

    /// The member under a point, or over a gap the nearest one above it (at its end); above them
    /// all, the first (at its start).
    fn place_in_group(&self, group: NodeId, x: f32, y: f32) -> Option<(NodeId, Place)> {
        let hits = self.hits(x, y);
        if let Some(&(id, _)) = hits.iter().find(|&&(id, _)| self.group_of(id) == Some(group)) {
            let (lx, ly) = self.layout_point(id, x, y)?;
            return Some((id, Place::Point(lx, ly)));
        }
        let mut above = None;
        let mut first = None;
        for &m in &self.members(group).list {
            if !self.node(m).placed || !self.node(m).shown {
                continue;
            }
            let Some(p) = self.placed_of(m) else { continue };
            let b = p.bounds;
            first.get_or_insert(m);
            if b.y <= y {
                above = Some((m, b));
            }
        }
        match above {
            Some((m, b)) if y <= b.y + b.h => {
                let (lx, ly) = self.layout_point(m, x, y)?;
                Some((m, Place::Point(lx, ly)))
            }
            Some((m, _)) => Some((m, Place::End)),
            None => first.map(|m| (m, Place::Start)),
        }
    }

    /// Draws the group selection: each member from its anchor to its focus gets its part, the
    /// members it drew in before and no longer reaches get none.
    pub(super) fn apply_group(&mut self) {
        let Some(g) = self.group.as_deref() else { return };
        let (group, anchor, focus) = (g.group, g.anchor, g.focus);
        let members = self.members(group);
        let index = |m: NodeId| members.index.get(&m).copied();
        let (Some(ia), Some(ifo)) = (index(anchor), index(focus)) else {
            self.clear_group(false);
            return;
        };
        let g = self.group.as_deref().unwrap();
        let (la, lf) = (self.text_len(anchor), self.text_len(focus));
        let (lo, hi, at) = (g.lo.min(la), g.hi.min(la), g.at.min(lf));
        let start = |at: usize| Pos { at, aff: parley::Affinity::Downstream };
        let mut parts: Vec<(NodeId, Sel)> = Vec::new();
        if ia == ifo {
            let sel = if at < lo { Sel { anchor: Pos::at(hi), focus: start(at), h: None } } else { Sel { anchor: start(lo), focus: Pos::at(at.max(hi)), h: None } };
            parts.push((anchor, sel));
        } else {
            let forward = ifo > ia;
            let (first, last) = if forward { (ia, ifo) } else { (ifo, ia) };
            for (i, &m) in members.list.iter().enumerate().take(last + 1).skip(first) {
                let len = self.text_len(m);
                let sel = if i == ia {
                    if forward { Sel { anchor: start(lo), focus: Pos::at(la), h: None } } else { Sel { anchor: Pos::at(hi), focus: start(0), h: None } }
                } else if i == ifo {
                    if forward { Sel { anchor: start(0), focus: Pos::at(at), h: None } } else { Sel { anchor: Pos::at(len), focus: start(at), h: None } }
                } else if forward {
                    Sel { anchor: start(0), focus: Pos::at(len), h: None }
                } else {
                    Sel { anchor: Pos::at(len), focus: start(0), h: None }
                };
                parts.push((m, sel));
            }
        }
        let old = std::mem::take(&mut self.group.as_deref_mut().unwrap().marked);
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        for &(m, _) in &parts {
            self.node_mut(m).mark = epoch;
        }
        for m in old {
            if self.get(m).is_some_and(|n| n.mark != epoch) {
                self.unmark(m, true);
            }
        }
        for &(m, sel) in &parts {
            // Only those whose part changed: after Ctrl+A in a long chat, a token streamed in
            // touches one.
            let e = self.edit_state(m).unwrap();
            if e.grouped && e.selection.range() == sel.range() {
                continue;
            }
            let sel = match self.block_of(m) {
                Some(b) => Sel { anchor: caret::snap(b, sel.anchor), focus: caret::snap(b, sel.focus), h: None },
                None => sel,
            };
            let e = self.edit_state_mut(m).unwrap();
            e.selection = sel;
            e.grouped = true;
            self.refresh_marks(m);
        }
        let g = self.group.as_deref_mut().unwrap();
        g.marked = parts.into_iter().map(|(m, _)| m).collect();
        (g.anchor_i, g.focus_i) = (ia, ifo);
    }

    /// A member no longer shows a part of the group selection; `collapse`: nor has one.
    fn unmark(&mut self, id: NodeId, collapse: bool) {
        let Some(e) = self.edit_state_mut(id) else { return };
        e.grouped = false;
        if collapse {
            e.selection = Sel::caret(e.selection.focus);
        }
        self.refresh_marks(id);
    }

    /// Drops the group selection: its members show nothing of it; with `all`, the anchor's own
    /// part goes too (else it stays, as a text's selection does when it loses the focus).
    pub(super) fn clear_group(&mut self, all: bool) {
        let Some(g) = self.group.take() else { return };
        for m in g.marked {
            if self.is_alive(m) {
                self.unmark(m, all || m != g.anchor);
            }
        }
    }

    /// The text the group selection covers: each member's part, a blank line apart, without the
    /// line breaks at either end of a part.
    pub(super) fn group_text(&mut self) -> Option<String> {
        self.live_group()?;
        let marked = self.group.as_deref().unwrap().marked.clone();
        let parts: Vec<String> = marked
            .into_iter()
            .filter_map(|m| {
                let r = self.selection(m)?;
                let Kind::Text(t) = &self.node(m).kind else { return None };
                let part = t.text.get(r)?.trim_matches('\n');
                (!part.is_empty()).then(|| part.to_owned())
            })
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    /// Selects every member of the group `id` is in.
    pub(super) fn group_select_all(&mut self, id: NodeId) -> bool {
        let Some(group) = self.group_of(id) else { return false };
        // Its rows not made yet are made, and it is selected whole again then (`Driver::update`).
        if self.want_rows_under(group) {
            self.select_all_after = Some(id);
        }
        let members = self.members(group);
        let (Some(&first), Some(&last)) = (members.list.first(), members.list.last()) else { return false };
        let marked = self.group.take().map(|g| g.marked).unwrap_or_default();
        let at = self.text_len(last);
        self.group = Some(Box::new(GroupSel { group, anchor: first, lo: 0, hi: 0, unit: None, focus: last, at, marked, anchor_i: 0, focus_i: 0 }));
        self.apply_group();
        true
    }

    /// A group selected whole while rows of it weren't made is selected whole again, now that
    /// they are (what Ctrl+A copies is all of it).
    pub(crate) fn finish_select_all(&mut self) {
        if let Some(id) = self.select_all_after.take()
            && self.is_alive(id)
            && self.group.as_deref().is_some_and(|g| Some(g.group) == self.group_of(id))
        {
            self.group_select_all(id);
        }
    }

    /// Something changed under a group selection (rows added or removed, text set): it is drawn
    /// again from its ends.
    pub(super) fn refresh_group(&mut self) {
        if self.live_group().is_some() {
            self.apply_group();
        }
    }

    /// Whether `id` is the selection's group or under it: a change there may change the selection.
    pub(super) fn in_selection_group(&self, id: NodeId) -> bool {
        let Some(group) = self.group.as_deref().map(|g| g.group) else { return false };
        let mut at = Some(id);
        while let Some(n) = at.filter(|&n| self.is_alive(n)) {
            if n == group {
                return true;
            }
            at = self.node(n).parent;
        }
        false
    }

    /// The focus moves to `to`: a group selection it isn't in goes.
    pub(super) fn group_focus_moved(&mut self, to: Option<NodeId>) {
        let Some(g) = self.group.as_deref() else { return };
        let group = g.group;
        if to.is_none_or(|t| self.group_of(t) != Some(group)) {
            self.clear_group(false);
        }
    }
}

impl Ui {
    /// After a pass: a group selection that rows or texts changed under is drawn again.
    pub(super) fn group_changed(&mut self) {
        if std::mem::take(&mut self.group_dirty) {
            self.refresh_group();
        }
    }
}
