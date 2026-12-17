//! Selecting and editing text: an edit state on a text node, moving through the node's own
//! Parley layout. Its marks (the selection's rectangles under the glyphs, the caret over them)
//! are quads relative to the text's origin, like its glyphs; a change damages the marks it
//! replaces and the ones it draws, nothing else. Marks show only while the text has the focus.

use std::ops::Range;

use parley::{Affinity, Cursor, Selection};

use super::{Color, Kind, NodeId, Placed, Ui, CursorShape, INVISIBLE};
use crate::geom::{LRect, Rect};
use crate::keys::{Key, KeyEvent, Mods};
use crate::render::Instance;

/// What a text lets the user do: select it, or edit it too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditMode {
    Select,
    Edit { multiline: bool },
}

pub(super) struct EditState {
    pub(super) mode: EditMode,
    pub(super) selection: Selection,
    caret_color: Color,
    selection_color: Color,
    /// The blink's phase: the caret shows while focused and on.
    pub(super) caret_on: bool,
    /// Drawn under the glyphs (the selection) and over them (the caret): physical pixels relative
    /// to the text's origin, before its zoom.
    pub(super) under: Vec<Instance>,
    pub(super) over: Vec<Instance>,
    /// A press on it is held: moving the pointer extends the selection.
    dragging: bool,
}

impl EditState {
    /// What its marks cover, relative to the text's origin.
    pub(super) fn marks_bounds(&self) -> Rect {
        self.under.iter().chain(&self.over).fold(Rect::EMPTY, |r, q| r.union(&q.bounds()))
    }
}

impl Ui {
    /// Lets the user select a text node's text (and edit it, in `Edit` mode): it takes the pointer
    /// and the focus, and shows the text cursor.
    pub fn set_editing(&mut self, id: NodeId, mode: EditMode, caret: Color, selection: Color) {
        let n = self.node_mut(id);
        let Kind::Text(t) = &mut n.kind else { return };
        t.edit = Some(Box::new(EditState { mode, selection: Selection::default(), caret_color: caret, selection_color: selection, caret_on: true, under: Vec::new(), over: Vec::new(), dragging: false }));
        if n.cursor.is_none() {
            n.cursor = Some(CursorShape::Text);
        }
    }

    pub(super) fn edit_state(&self, id: NodeId) -> Option<&EditState> {
        match &self.get(id)?.kind {
            Kind::Text(t) => t.edit.as_deref(),
            _ => None,
        }
    }

    fn edit_state_mut(&mut self, id: NodeId) -> Option<&mut EditState> {
        match &mut self.node_mut(id).kind {
            Kind::Text(t) => t.edit.as_deref_mut(),
            _ => None,
        }
    }

    pub(super) fn is_editing(&self, id: NodeId) -> bool {
        self.edit_state(id).is_some()
    }

    /// Its selection, in bytes of its text (empty: the caret).
    pub fn selection(&self, id: NodeId) -> Option<Range<usize>> {
        self.edit_state(id).map(|e| e.selection.text_range())
    }

    /// Selects `range` of its text (bytes, at character boundaries), the caret at its end.
    pub fn set_selection(&mut self, id: NodeId, range: Range<usize>) {
        let Some(layout) = self.layout_of(id) else { return };
        let anchor = Cursor::from_byte_index(layout, range.start, Affinity::Downstream);
        let focus = Cursor::from_byte_index(layout, range.end, Affinity::Upstream);
        self.select(id, Selection::new(anchor, focus));
    }

    /// The text selected, if any.
    pub fn selected_text(&self, id: NodeId) -> Option<String> {
        let r = self.selection(id).filter(|r| !r.is_empty())?;
        match &self.node(id).kind {
            Kind::Text(t) => t.text.get(r).map(str::to_owned),
            _ => None,
        }
    }

    /// Where a caret before byte `at` of its text stands: logical, in the window.
    pub fn position_of(&self, id: NodeId, at: usize) -> Option<LRect> {
        let layout = self.layout_of(id)?;
        let p = self.placed_of(id)?;
        let g = Cursor::from_byte_index(layout, at, Affinity::Downstream).geometry(layout, 1.0);
        let (ox, oy) = Self::text_origin(self.node(id), &p, self.scale);
        let s = self.scale;
        let x = (ox as f32 + g.x0 as f32 * p.zoom) / s + p.surface_origin.0;
        let y = (oy as f32 + g.y0 as f32 * p.zoom) / s + p.surface_origin.1;
        Some(LRect::new(x, y, (g.x1 - g.x0) as f32 * p.zoom / s, (g.y1 - g.y0) as f32 * p.zoom / s))
    }

    /// Its Parley layout, once shaped.
    pub(super) fn layout_of(&self, id: NodeId) -> Option<&parley::Layout<crate::text::Brush>> {
        match &self.get(id)?.kind {
            Kind::Text(t) => t.block.as_ref().map(|b| &b.layout),
            _ => None,
        }
    }

    /// A point in the window (logical) in its layout's coordinates.
    fn layout_point(&self, id: NodeId, x: f32, y: f32) -> Option<(f32, f32)> {
        let p = self.placed_of(id)?;
        let (ox, oy) = Self::text_origin(self.node(id), &p, self.scale);
        Some((((x - p.surface_origin.0) * self.scale - ox as f32) / p.zoom, ((y - p.surface_origin.1) * self.scale - oy as f32) / p.zoom))
    }

    /// A press on it, the `clicks`th in a row: the caret to the point (Shift: the selection
    /// extended to it), a word, or its line.
    pub(super) fn edit_press(&mut self, id: NodeId, x: f32, y: f32, clicks: u8) {
        let Some((lx, ly)) = self.layout_point(id, x, y) else { return };
        let shift = self.mods.shift;
        let Some(layout) = self.layout_of(id) else { return };
        let current = self.edit_state(id).map(|e| e.selection).unwrap_or_default();
        let selection = match clicks {
            2 => Selection::word_from_point(layout, lx, ly),
            3 => Selection::hard_line_from_point(layout, lx, ly),
            _ if shift => current.shift_click_extension(layout, lx, ly),
            _ => Selection::from_point(layout, lx, ly),
        };
        if let Some(e) = self.edit_state_mut(id) {
            e.dragging = true;
        }
        self.select(id, selection);
    }

    /// The pointer moved with a press on an editable text held: the selection follows it.
    pub(super) fn edit_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(id) = self.pressed.filter(|&p| self.edit_state(p).is_some_and(|e| e.dragging)) else { return false };
        let Some((lx, ly)) = self.layout_point(id, x, y) else { return false };
        let Some(layout) = self.layout_of(id) else { return false };
        let current = self.edit_state(id).unwrap().selection;
        let selection = current.extend_to_point(layout, lx, ly);
        self.select(id, selection);
        true
    }

    pub(super) fn edit_release(&mut self, id: NodeId) {
        if let Some(e) = self.edit_state_mut(id) {
            e.dragging = false;
        }
    }

    /// A key, for the focused text if it is selectable or editable. Returns whether it used it.
    pub fn edit_key(&mut self, ev: &KeyEvent) -> bool {
        let Some(id) = self.focused.filter(|&f| self.is_editing(f)) else { return false };
        let len = match &self.node(id).kind {
            Kind::Text(t) => t.text.len(),
            _ => return false,
        };
        let Some(layout) = self.layout_of(id) else { return false };
        if ev.is(Key::Char('a'), Mods::CTRL) {
            let all = Selection::new(Cursor::from_byte_index(layout, 0, Affinity::Downstream), Cursor::from_byte_index(layout, len, Affinity::Upstream));
            self.select(id, all);
            return true;
        }
        false
    }

    /// Makes `selection` its own, and redraws its marks.
    fn select(&mut self, id: NodeId, selection: Selection) {
        if let Some(e) = self.edit_state_mut(id) {
            e.selection = selection;
        }
        self.refresh_marks(id);
    }

    /// Works its marks out again from its selection and layout, damaging the old and the new.
    pub(super) fn refresh_marks(&mut self, id: NodeId) {
        let scale = self.scale;
        let focused = self.focused == Some(id);
        let (under, over) = {
            let Some(n) = self.get(id) else { return };
            let Kind::Text(t) = &n.kind else { return };
            let (Some(e), Some(block)) = (t.edit.as_deref(), t.block.as_ref()) else { return };
            let layout = &block.layout;
            let mut under = Vec::new();
            let mut over = Vec::new();
            if focused {
                for (b, _) in e.selection.geometry(layout) {
                    let r = Rect { x0: b.x0.floor() as i32, y0: b.y0.floor() as i32, x1: b.x1.ceil() as i32, y1: b.y1.ceil() as i32 };
                    under.push(Instance::quad(r, e.selection_color, 0.0, 0.0));
                }
                if e.caret_on && matches!(e.mode, EditMode::Edit { .. }) {
                    let w = (2.0 * scale).round().max(1.0);
                    let g = e.selection.focus().geometry(layout, w);
                    let x0 = g.x0.round() as i32;
                    let r = Rect { x0, y0: g.y0.floor() as i32, x1: x0 + w as i32, y1: g.y1.ceil() as i32 };
                    over.push(Instance::quad(r, e.caret_color, w / 2.0, 0.0));
                }
            }
            (under, over)
        };
        let e = self.edit_state_mut(id).unwrap();
        if e.under == under && e.over == over {
            return;
        }
        let before = e.marks_bounds();
        let old: Vec<Instance> = std::mem::replace(&mut e.under, under).into_iter().chain(std::mem::replace(&mut e.over, over)).collect();
        let e = self.edit_state(id).unwrap();
        let new: Vec<Instance> = e.under.iter().chain(&e.over).copied().collect();
        let after = e.marks_bounds();
        if let Some(p) = self.placed_of(id).filter(|_| self.node(id).shown) {
            for q in old.iter().chain(&new) {
                let r = self.mark_damage(id, q, &p);
                self.damage_in(p.surface, r);
            }
        }
        // Marks past its ink (a caret after the last glyph) count in its bounds.
        if before != after {
            self.refresh_sub_up(id);
        }
    }

    /// The pixels a mark covers, placed as `p` says, in its surface.
    fn mark_damage(&self, id: NodeId, q: &Instance, p: &Placed) -> Rect {
        if p.alpha <= INVISIBLE {
            return Rect::EMPTY;
        }
        let (ox, oy) = Self::text_origin(self.node(id), p, self.scale);
        let r = if p.zoom == 1.0 { q.offset(ox, oy) } else { q.scaled(p.zoom).offset_f(ox as f32, oy as f32) }.bounds();
        p.clip.map_or(r, |c| r.intersect(&c))
    }
}
