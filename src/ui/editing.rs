//! Selecting and editing text: an edit state on a text node, moving through the node's own
//! Parley layout. Its marks (the selection's rectangles under the glyphs, the caret over them)
//! are quads relative to the text's origin, like its glyphs; a change damages the marks it
//! replaces and the ones it draws, nothing else. Marks show only while the text has the focus.

use std::ops::Range;
use std::rc::Rc;

use parley::{Affinity, Cursor, Selection};

use super::{Color, CursorShape, Kind, NodeId, Placed, Ui, INVISIBLE};
use crate::reactive::Signal;
use crate::text::{SpanStyle, TextSystem};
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
    /// Told its text after each edit.
    value: Option<Signal<String>>,
    /// Bumped on each edit or caret move: the blink starts again from shown.
    activity: Option<Signal<u32>>,
    /// Gives its spans, from its text and the caret's hard line; and the line it last gave
    /// them for.
    styler: Option<Styler>,
    pub(super) styled_line: Option<Range<usize>>,
}

/// An editor's styling: its text and the caret's hard line (bytes) in, styled spans out.
pub(crate) type Styler = Rc<dyn Fn(&str, Range<usize>) -> Vec<(Range<usize>, SpanStyle)>>;

/// The hard line (between line breaks) holding byte `at` of `text`.
fn hard_line(text: &str, at: usize) -> Range<usize> {
    let at = text.floor_char_boundary(at);
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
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
        t.edit = Some(Box::new(EditState { mode, selection: Selection::default(), caret_color: caret, selection_color: selection, caret_on: true, under: Vec::new(), over: Vec::new(), dragging: false, value: None, activity: None, styler: None, styled_line: None }));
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

    pub(super) fn edit_state_mut(&mut self, id: NodeId) -> Option<&mut EditState> {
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
        let (mode, len) = match &self.node(id).kind {
            Kind::Text(t) => (t.edit.as_deref().unwrap().mode, t.text.len()),
            _ => return false,
        };
        let Some(layout) = self.layout_of(id) else { return false };
        let sel = self.edit_state(id).unwrap().selection;
        let m = ev.mods;
        let shift = m.shift;
        let to = |i: usize| {
            let c = Cursor::from_byte_index(layout, i, if i == 0 { Affinity::Downstream } else { Affinity::Upstream });
            if shift { sel.extend(c) } else { Selection::from(c) }
        };
        if ev.is(Key::Char('a'), Mods::CTRL) {
            let all = Selection::new(Cursor::from_byte_index(layout, 0, Affinity::Downstream), Cursor::from_byte_index(layout, len, Affinity::Upstream));
            self.select(id, all);
            return true;
        }
        let editable = matches!(mode, EditMode::Edit { .. });
        let cut = ev.is(Key::Char('x'), Mods::CTRL) && editable;
        if ev.is(Key::Char('c'), Mods::CTRL) || cut {
            // Nothing selected: the key goes on (a window's own Ctrl+C).
            let Some(text) = self.selected_text(id) else { return false };
            self.copy_request = Some(text);
            if cut {
                self.apply_edit(id, sel.text_range(), "");
            }
            return true;
        }
        if ev.is(Key::Char('v'), Mods::CTRL) && editable {
            self.paste_request = true;
            return true;
        }
        let EditMode::Edit { multiline } = mode else { return false };
        if m.alt || m.logo {
            return false;
        }
        let moved = match ev.key {
            Key::Left if m.ctrl => Some(sel.previous_visual_word(layout, shift)),
            Key::Left => Some(sel.previous_visual(layout, shift)),
            Key::Right if m.ctrl => Some(sel.next_visual_word(layout, shift)),
            Key::Right => Some(sel.next_visual(layout, shift)),
            Key::Up if multiline && !m.ctrl => Some(sel.previous_line(layout, shift)),
            Key::Down if multiline && !m.ctrl => Some(sel.next_line(layout, shift)),
            Key::Home if m.ctrl => Some(to(0)),
            Key::Home => Some(sel.line_start(layout, shift)),
            Key::End if m.ctrl => Some(to(len)),
            Key::End => Some(sel.line_end(layout, shift)),
            _ => None,
        };
        if let Some(s) = moved {
            self.select(id, s);
            self.edit_activity(id);
            return true;
        }
        let range = sel.text_range();
        let focus = sel.focus();
        let text = match &self.node(id).kind {
            Kind::Text(t) => t.text.as_str(),
            _ => return false,
        };
        let change: Option<(Range<usize>, String)> = match ev.key {
            Key::Backspace | Key::Delete if !range.is_empty() => Some((range, String::new())),
            Key::Backspace if m.ctrl => Some((focus.previous_logical_word(layout).index().min(range.start)..range.start, String::new())),
            Key::Delete if m.ctrl => Some((range.end..focus.next_logical_word(layout).index().max(range.end), String::new())),
            Key::Backspace => focus.logical_clusters(layout)[0].map(|c| {
                let r = c.text_range();
                // A line break or an emoji goes whole; anything else a character at a time, so
                // an accent typed after its letter goes alone.
                let start = if c.is_hard_line_break() || c.is_emoji() { r.start } else { text[..r.end].char_indices().next_back().map_or(r.start, |(i, _)| i) };
                (start..r.end, String::new())
            }),
            Key::Delete => focus.logical_clusters(layout)[1].map(|c| (c.text_range(), String::new())),
            Key::Enter if multiline && !m.ctrl => Some((range, "\n".to_owned())),
            _ if !m.ctrl => ev.text.as_ref().map(|t| (range, if multiline { t.clone() } else { t.replace(['\n', '\r'], " ") })),
            _ => None,
        };
        match change {
            Some((r, insert)) => {
                self.apply_edit(id, r, &insert);
                true
            }
            // Backspace at the start, Delete at the end: used, though nothing changes.
            None => matches!(ev.key, Key::Backspace | Key::Delete),
        }
    }

    /// Replaces `range` of its text with `insert`, the caret after it: the text is shaped at once
    /// (so a next key in the same batch moves through it), laid out at the next pass, and told to
    /// its value.
    fn apply_edit(&mut self, id: NodeId, range: Range<usize>, insert: &str) {
        let text = match &self.node(id).kind {
            Kind::Text(t) => {
                let mut s = String::with_capacity(t.text.len() + insert.len());
                s.push_str(&t.text[..range.start]);
                s.push_str(insert);
                s.push_str(&t.text[range.end..]);
                s
            }
            _ => return,
        };
        let caret = range.start + insert.len();
        let spans = self.spans_for(id, &text, caret);
        self.change_text(id, text, spans, Some(caret));
        let value = self.edit_state(id).and_then(|e| e.value);
        let now = match &self.node(id).kind {
            Kind::Text(t) => t.text.clone(),
            _ => return,
        };
        if let Some(v) = value {
            v.set(now);
        }
        self.edit_activity(id);
    }

    /// Its text replaced: shaped at once at the width it was broken at, its selection kept
    /// within it, or put at `caret`.
    pub(super) fn change_text(&mut self, id: NodeId, text: String, spans: Vec<(Range<usize>, crate::text::SpanStyle)>, caret: Option<usize>) {
        let wrap = match &self.node(id).kind {
            Kind::Text(t) => t.block.as_ref().and_then(|b| b.broken_at),
            _ => return,
        };
        self.replace_text(id, text, spans);
        self.shape_now(id, wrap);
        let Some(layout) = self.layout_of(id) else { return };
        let len = match &self.node(id).kind {
            Kind::Text(t) => t.text.len(),
            _ => return,
        };
        let sel = self.edit_state(id).unwrap().selection;
        let selection = match caret {
            Some(at) => Selection::from_byte_index(layout, at.min(len), Affinity::Downstream),
            None => {
                let r = sel.text_range();
                let clamp = |i: usize| i.min(len);
                if r.end <= len {
                    sel.refresh(layout)
                } else {
                    Selection::new(Cursor::from_byte_index(layout, clamp(r.start), Affinity::Downstream), Cursor::from_byte_index(layout, len, Affinity::Upstream))
                }
            }
        };
        if let Some(e) = self.edit_state_mut(id) {
            e.selection = selection;
        }
    }

    /// Shapes its text now (it was replaced), broken at `wrap` as before; the layout pass breaks
    /// it again if its width changed.
    fn shape_now(&mut self, id: NodeId, wrap: Option<f32>) {
        let scale = self.scale;
        let Some((_, Some(node))) = self.nodes.get_mut(id.index as usize) else { return };
        let Kind::Text(t) = &mut node.kind else { return };
        if t.block.is_none() {
            let mut block = self.text.shape(&t.text, &t.style, &t.spans, scale);
            t.natural = block.size.0;
            TextSystem::break_lines(&mut block, wrap);
            t.block = Some(block);
        }
    }

    /// An edit or a caret move: the caret shows, and its blink starts again.
    fn edit_activity(&mut self, id: NodeId) {
        if let Some(e) = self.edit_state_mut(id) {
            e.caret_on = true;
            if let Some(a) = e.activity {
                a.update(|n| *n = n.wrapping_add(1));
            }
        }
        self.refresh_marks(id);
    }

    /// Tells `value` its text after each edit (and the edit state is told nothing back: setting
    /// its text from outside goes through `set_text`).
    pub fn set_edit_value(&mut self, id: NodeId, value: Signal<String>) {
        if let Some(e) = self.edit_state_mut(id) {
            e.value = Some(value);
        }
    }

    /// Bumps `activity` on each edit or caret move (the caret's blink starts again).
    pub fn set_edit_activity(&mut self, id: NodeId, activity: Signal<u32>) {
        if let Some(e) = self.edit_state_mut(id) {
            e.activity = Some(activity);
        }
    }

    /// The caret's blink: shown or not (while focused).
    pub fn set_caret_on(&mut self, id: NodeId, on: bool) {
        if let Some(e) = self.edit_state_mut(id)
            && e.caret_on != on
        {
            e.caret_on = on;
            self.refresh_marks(id);
        }
    }

    /// Text copied since the last call, for the clipboard.
    pub fn take_copy(&mut self) -> Option<String> {
        self.copy_request.take()
    }

    /// Whether a paste was asked for since the last call.
    pub fn take_paste_request(&mut self) -> bool {
        std::mem::take(&mut self.paste_request)
    }

    /// Pastes `text` into the focused editor, over its selection, as if typed (one line in a
    /// single-line editor).
    pub fn paste(&mut self, text: &str) {
        let Some(id) = self.focused.filter(|&f| self.edit_state(f).is_some_and(|e| matches!(e.mode, EditMode::Edit { .. }))) else { return };
        let EditMode::Edit { multiline } = self.edit_state(id).unwrap().mode else { return };
        let text = if multiline { text.replace("\r\n", "\n") } else { text.replace("\r\n", " ").replace(['\n', '\r'], " ") };
        let range = self.edit_state(id).unwrap().selection.text_range();
        self.apply_edit(id, range, &text);
    }

    /// Where its caret is: logical, in the window.
    pub fn caret_rect(&self, id: NodeId) -> Option<LRect> {
        let at = self.edit_state(id)?.selection.focus().index();
        self.position_of(id, at)
    }

    /// Makes `selection` its own, and redraws its marks; with a styler, the caret's new line
    /// restyles the text.
    fn select(&mut self, id: NodeId, selection: Selection) {
        if let Some(e) = self.edit_state_mut(id) {
            e.selection = selection;
        }
        let line = match &self.node(id).kind {
            Kind::Text(t) => t.edit.as_deref().filter(|e| e.styler.is_some()).map(|e| (hard_line(&t.text, e.selection.focus().index()), e.styled_line.clone())),
            _ => None,
        };
        if let Some((now, before)) = line
            && Some(&now) != before.as_ref()
        {
            self.restyle(id);
        }
        self.refresh_marks(id);
    }

    /// Its spans for `text` with the caret at `caret`: the styler's, or none.
    fn spans_for(&mut self, id: NodeId, text: &str, caret: usize) -> Vec<(Range<usize>, SpanStyle)> {
        let Some(styler) = self.edit_state(id).and_then(|e| e.styler.clone()) else { return Vec::new() };
        let line = hard_line(text, caret);
        let spans = styler(text, line.clone());
        if let Some(e) = self.edit_state_mut(id) {
            e.styled_line = Some(line);
        }
        spans
    }

    /// Styles its text again for where the caret is (its selection kept).
    pub(super) fn restyle(&mut self, id: NodeId) {
        let (text, caret, old) = match &self.node(id).kind {
            Kind::Text(t) => match t.edit.as_deref() {
                Some(e) if e.styler.is_some() => (t.text.clone(), e.selection.focus().index(), t.spans.clone()),
                _ => return,
            },
            _ => return,
        };
        let spans = self.spans_for(id, &text, caret);
        if spans != old {
            self.change_text(id, text, spans, None);
        }
    }

    /// Its text replaced from outside: styled, shaped once, its selection kept within it.
    pub(super) fn set_edit_text(&mut self, id: NodeId, text: &str) {
        // The old caret's byte, on a character of the new text.
        let caret = text.floor_char_boundary(self.edit_state(id).map_or(0, |e| e.selection.focus().index()));
        let spans = self.spans_for(id, text, caret);
        self.change_text(id, text.to_owned(), spans, None);
        self.refresh_marks(id);
    }

    /// Styles its text with `styler`, now and after each change.
    pub fn set_styler(&mut self, id: NodeId, styler: Styler) {
        if let Some(e) = self.edit_state_mut(id) {
            e.styler = Some(styler);
            e.styled_line = None;
        }
        self.restyle(id);
    }

    /// Its glyph quads as made (relative to its text's origin), for tests and tools.
    pub fn text_glyphs(&self, id: NodeId) -> Vec<Instance> {
        match &self.node(id).kind {
            Kind::Text(t) => t.block.as_ref().map_or(Vec::new(), |b| b.glyphs.clone()),
            _ => Vec::new(),
        }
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
