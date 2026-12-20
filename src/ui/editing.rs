//! Selecting and editing text: an edit state on a text node, moving through its paragraphs'
//! Parley layouts (`caret.rs`). Its marks (the selection's rectangles under the glyphs, the caret over them)
//! are quads relative to the text's origin, like its glyphs; a change damages the marks it
//! replaces and the ones it draws, nothing else. Marks show only while the text has the focus.

use std::ops::Range;
use std::rc::Rc;

use super::caret::{self, Pos, Sel};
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
    pub(super) selection: Sel,
    caret_color: Color,
    selection_color: Color,
    /// The blink's phase: the caret shows while focused and on.
    pub(super) caret_on: bool,
    /// Drawn under the glyphs (the selection) and over them (the caret): physical pixels relative
    /// to the text's origin, before its zoom.
    pub(super) under: Vec<Instance>,
    pub(super) over: Vec<Instance>,
    /// A press on it is held: moving the pointer extends the selection.
    pub(super) dragging: bool,
    /// What a double or triple press chose (and whether it was a word): a drag goes on from it
    /// by whole words or lines.
    held: Option<(Sel, bool)>,
    /// Told its text after each edit.
    value: Option<Signal<String>>,
    /// Bumped on each edit or caret move: the blink starts again from shown.
    activity: Option<Signal<u32>>,
    /// Gives its spans, from its text and the caret's hard line; and the line it last gave
    /// them for.
    styler: Option<Styler>,
    pub(super) styled_line: Option<Range<usize>>,
    /// It shows a part of a group's selection (`groups.rs`): its marks show without the focus.
    pub(super) grouped: bool,
    /// Told where its caret is (a byte of its text) when that changes.
    caret: Option<Signal<usize>>,
    /// A password's text: the node shows a dot per character (each `DOT.len()` bytes, so a
    /// place in the dots is a character of this), and nothing of it is copied.
    secret: Option<String>,
}

/// What a password shows for each character.
const DOT: &str = "•";

fn dots(secret: &str) -> String {
    DOT.repeat(secret.chars().count())
}

/// The bytes of `secret` that the dots in `range` (bytes of the dots) stand for.
fn secret_range(secret: &str, range: Range<usize>) -> Range<usize> {
    let byte = |dot: usize| secret.char_indices().nth(dot / DOT.len()).map_or(secret.len(), |(i, _)| i);
    byte(range.start)..byte(range.end)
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
        t.edit = Some(Box::new(EditState { mode, selection: Sel::default(), caret_color: caret, selection_color: selection, caret_on: true, under: Vec::new(), over: Vec::new(), dragging: false, held: None, value: None, activity: None, styler: None, styled_line: None, grouped: false, caret: None, secret: None }));
        if n.cursor.is_none() {
            n.cursor = Some(CursorShape::Text);
        }
    }

    /// Makes an editor a password field: its text shows as dots, and isn't copied or cut.
    pub fn set_password(&mut self, id: NodeId) {
        let text = match &self.node(id).kind {
            Kind::Text(t) if t.edit.is_some() => t.text.clone(),
            _ => return,
        };
        self.edit_state_mut(id).unwrap().secret = Some(String::new());
        self.set_edit_text(id, &text);
    }

    /// A password's text, if it is one.
    pub(super) fn secret_of(&self, id: NodeId) -> Option<&str> {
        self.edit_state(id)?.secret.as_deref()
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
        self.edit_state(id).map(|e| e.selection.range())
    }

    /// Selects `range` of its text (bytes, at character boundaries), the caret at its end.
    pub fn set_selection(&mut self, id: NodeId, range: Range<usize>) {
        let Some(b) = self.block_of(id) else { return };
        let anchor = caret::snap(b, Pos { at: range.start, aff: parley::Affinity::Downstream });
        let focus = caret::snap(b, Pos::at(range.end));
        self.select(id, Sel { anchor, focus, h: None });
    }

    /// The text selected, if any (never a password's).
    pub fn selected_text(&self, id: NodeId) -> Option<String> {
        if self.secret_of(id).is_some() {
            return None;
        }
        let r = self.selection(id).filter(|r| !r.is_empty())?;
        match &self.node(id).kind {
            Kind::Text(t) => t.text.get(r).map(str::to_owned),
            _ => None,
        }
    }

    /// Where a caret before byte `at` of its text stands: logical, in the window.
    pub fn position_of(&self, id: NodeId, at: usize) -> Option<LRect> {
        self.place_of(id, Pos { at, aff: parley::Affinity::Downstream })
    }

    /// Where a caret at `pos` stands: logical, in the window.
    fn place_of(&self, id: NodeId, pos: Pos) -> Option<LRect> {
        let b = self.block_of(id)?;
        let p = self.placed_of(id)?;
        let g = caret::geometry(b, pos, 1.0);
        let (ox, oy) = Self::text_origin(self.node(id), &p, self.scale);
        let s = self.scale;
        let x = (ox as f32 + g.x0 as f32 * p.zoom) / s + p.surface_origin.0;
        let y = (oy as f32 + g.y0 as f32 * p.zoom) / s + p.surface_origin.1;
        Some(LRect::new(x, y, (g.x1 - g.x0) as f32 * p.zoom / s, (g.y1 - g.y0) as f32 * p.zoom / s))
    }

    /// Its shape, once shaped.
    pub(super) fn block_of(&self, id: NodeId) -> Option<&crate::text::TextBlock> {
        match &self.get(id)?.kind {
            Kind::Text(t) => t.block.as_ref(),
            _ => None,
        }
    }

    /// A point in the window (logical) in its layout's coordinates.
    pub(super) fn layout_point(&self, id: NodeId, x: f32, y: f32) -> Option<(f32, f32)> {
        let p = self.placed_of(id)?;
        let (ox, oy) = Self::text_origin(self.node(id), &p, self.scale);
        Some((((x - p.surface_origin.0) * self.scale - ox as f32) / p.zoom, ((y - p.surface_origin.1) * self.scale - oy as f32) / p.zoom))
    }

    /// A press on it, the `clicks`th in a row: the caret to the point (Shift: the selection
    /// extended to it), a word, or its line.
    pub(super) fn edit_press(&mut self, id: NodeId, x: f32, y: f32, clicks: u8) {
        let Some((lx, ly)) = self.layout_point(id, x, y) else { return };
        let shift = self.mods.shift;
        let Some(b) = self.block_of(id) else { return };
        let current = self.edit_state(id).map(|e| e.selection).unwrap_or_default();
        let selection = match clicks {
            2 => caret::word_at(b, lx, ly),
            3 => caret::para_at(b, ly),
            _ if shift => current.moved(caret::from_point(b, lx, ly), true),
            _ => Sel::caret(caret::from_point(b, lx, ly)),
        };
        let held = matches!(clicks, 2 | 3).then_some((selection, clicks == 2));
        if let Some(e) = self.edit_state_mut(id) {
            e.dragging = true;
            e.held = held;
        }
        self.select(id, selection);
        if let Some(group) = self.group_of(id) {
            self.group_press(group, id, selection, held, shift);
        }
        // A click shows the caret at once, whatever the blink's phase.
        self.edit_activity(id);
    }

    /// The pointer moved with a press on an editable text held: the selection follows it.
    pub(super) fn edit_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(id) = self.pressed.filter(|&p| self.edit_state(p).is_some_and(|e| e.dragging)) else { return false };
        self.edge_scroll_at(id, x, y);
        if self.group_of(id).is_some() && self.group_drag(x, y) {
            return true;
        }
        let Some((lx, ly)) = self.layout_point(id, x, y) else { return false };
        let Some(b) = self.block_of(id) else { return false };
        let e = self.edit_state(id).unwrap();
        let current = e.selection;
        let selection = match e.held {
            Some((held, true)) => caret::whole(held, caret::word_at(b, lx, ly)),
            Some((held, false)) => caret::whole(held, caret::para_at(b, ly)),
            None => current.moved(caret::from_point(b, lx, ly), true),
        };
        if selection != current {
            self.select(id, selection);
        }
        true
    }

    /// The press on it let go: what it selected goes to the primary selection (as Qt does on
    /// release); a click that selected nothing leaves that as it was.
    pub(super) fn edit_release(&mut self, id: NodeId) {
        if let Some(e) = self.edit_state_mut(id) {
            e.dragging = false;
        }
        self.select_primary(id);
    }

    /// What `id` (or its group) has selected, if anything, to the primary selection.
    fn select_primary(&mut self, id: NodeId) {
        let text = if self.group_spans(id) { self.group_text() } else { self.selected_text(id) };
        if text.is_some() {
            self.primary_request = text;
        }
    }

    /// A middle press at `x`, `y`: on a field that edits, the caret goes there and the primary
    /// selection is asked for, to be pasted there. Returns whether it was on one.
    pub fn middle_press(&mut self, x: f32, y: f32) -> bool {
        let hits = self.hits(x, y);
        let Some(node) = self.takes_pointer(&hits).filter(|&n| self.is_enabled(n)) else { return false };
        let id = self.node(node).focus_to.filter(|&t| self.is_alive(t)).unwrap_or(node);
        if !self.edit_state(id).is_some_and(|e| matches!(e.mode, EditMode::Edit { .. })) {
            return false;
        }
        self.set_focus(Some(id));
        let Some((lx, ly)) = self.layout_point(id, x, y) else { return false };
        let Some(b) = self.block_of(id) else { return false };
        let at = caret::from_point(b, lx, ly);
        self.select(id, Sel::caret(at));
        self.edit_activity(id);
        self.primary_paste_request = true;
        true
    }

    /// A key, for the focused text if it is selectable or editable. Returns whether it used it.
    pub fn edit_key(&mut self, ev: &KeyEvent) -> bool {
        let Some(id) = self.focused.filter(|&f| self.is_editing(f)) else { return false };
        let (mode, len) = match &self.node(id).kind {
            Kind::Text(t) => (t.edit.as_deref().unwrap().mode, t.text.len()),
            _ => return false,
        };
        let sel = self.edit_state(id).unwrap().selection;
        // In a selection group: all of it, its text, or none of it.
        if ev.is(Key::Char('a'), Mods::CTRL) && self.group_select_all(id) {
            self.select_primary(id);
            return true;
        }
        if ev.is(Key::Escape, Mods::NONE) && self.group_of(id).is_some() && (self.group_spans(id) || !sel.is_collapsed()) {
            self.clear_group(true);
            self.select(id, Sel::caret(sel.focus));
            return true;
        }
        if ev.is(Key::Char('c'), Mods::CTRL) && self.group_spans(id) {
            self.copy_request = self.group_text();
            return true;
        }
        let Some(b) = self.block_of(id) else { return false };
        let m = ev.mods;
        let shift = m.shift;
        if ev.is(Key::Char('a'), Mods::CTRL) {
            self.select(id, Sel { anchor: Pos { at: 0, aff: parley::Affinity::Downstream }, focus: Pos::at(len), h: None });
            self.select_primary(id);
            return true;
        }
        let editable = matches!(mode, EditMode::Edit { .. });
        let cut = ev.is(Key::Char('x'), Mods::CTRL) && editable;
        if ev.is(Key::Char('c'), Mods::CTRL) || cut {
            // Nothing selected: the key goes on (a window's own Ctrl+C).
            let Some(text) = self.selected_text(id) else { return false };
            self.copy_request = Some(text);
            if cut {
                self.apply_edit(id, sel.range(), "");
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
        let range = sel.range();
        let focus = sel.focus;
        // A selection that a plain arrow collapses goes to its side.
        let collapse = !sel.is_collapsed() && !shift && !m.ctrl;
        let moved = match ev.key {
            Key::Left if collapse => Some(Sel::caret(Pos { at: range.start, aff: parley::Affinity::Downstream })),
            Key::Right if collapse => Some(Sel::caret(Pos::at(range.end))),
            Key::Left => Some(sel.moved(caret::left(b, focus, m.ctrl), shift)),
            Key::Right => Some(sel.moved(caret::right(b, focus, m.ctrl), shift)),
            Key::Up | Key::Down if multiline && !m.ctrl => {
                let x = sel.h.unwrap_or(caret::geometry(b, focus, 0.0).x0 as f32);
                let to = caret::vertical(b, focus, x, ev.key == Key::Down);
                Some(Sel { h: Some(x), ..sel.moved(to, shift) })
            }
            Key::Home if m.ctrl => Some(sel.moved(Pos { at: 0, aff: parley::Affinity::Downstream }, shift)),
            Key::Home => Some(sel.moved(caret::line_edge(b, focus, false), shift)),
            Key::End if m.ctrl => Some(sel.moved(Pos::at(len), shift)),
            Key::End => Some(sel.moved(caret::line_edge(b, focus, true), shift)),
            _ => None,
        };
        if let Some(s) = moved {
            self.select(id, s);
            self.edit_activity(id);
            if shift {
                self.select_primary(id);
            }
            return true;
        }
        let text = match &self.node(id).kind {
            Kind::Text(t) => t.text.as_str(),
            _ => return false,
        };
        let change: Option<(Range<usize>, String)> = match ev.key {
            Key::Backspace | Key::Delete if !range.is_empty() => Some((range, String::new())),
            Key::Backspace => caret::back_range(b, text, focus, m.ctrl).map(|r| (r, String::new())),
            Key::Delete => caret::forward_range(b, focus, m.ctrl).map(|r| (r, String::new())),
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
        if let Some(secret) = self.secret_of(id) {
            // The edit goes into the password; the node shows its dots, the caret after the
            // characters put in.
            let r = secret_range(secret, range.clone());
            let mut now = secret.to_owned();
            now.replace_range(r, insert);
            let caret = range.start / DOT.len() * DOT.len() + DOT.len() * insert.chars().count();
            self.edit_state_mut(id).unwrap().secret = Some(now.clone());
            self.change_text(id, dots(&now), Vec::new(), Some(caret));
            if let Some(v) = self.edit_state(id).and_then(|e| e.value) {
                v.set(now);
            }
            self.edit_activity(id);
            return;
        }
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
        let Some(b) = self.block_of(id) else { return };
        let len = match &self.node(id).kind {
            Kind::Text(t) => t.text.len(),
            _ => return,
        };
        let sel = self.edit_state(id).unwrap().selection;
        // Kept within the new text, on its characters' edges.
        let keep = |p: Pos| caret::snap(b, Pos { at: p.at.min(len), ..p });
        let selection = match caret {
            Some(at) => Sel::caret(caret::snap(b, Pos { at: at.min(len), aff: parley::Affinity::Downstream })),
            None => Sel { anchor: keep(sel.anchor), focus: keep(sel.focus), h: sel.h },
        };
        if let Some(e) = self.edit_state_mut(id) {
            e.selection = selection;
            if let Some(c) = e.caret {
                c.set(selection.focus.at);
            }
        }
    }

    /// Shapes its text now (it was replaced), broken at `wrap` as before; the layout pass breaks
    /// it again if its width changed.
    fn shape_now(&mut self, id: NodeId, wrap: Option<f32>) {
        let scale = self.scale;
        let Some((_, Some(node))) = self.nodes.get_mut(id.index as usize) else { return };
        let Kind::Text(t) = &mut node.kind else { return };
        if t.block.is_none() {
            super::ensure_block(&mut self.text, t, scale);
            TextSystem::break_lines(t.block.as_mut().unwrap(), wrap);
        }
    }

    /// After a layout: if a focused editing text's caret moved or its text changed, the nearest
    /// scroll area it is in jumps the least that shows the caret's line.
    pub(super) fn reveal_caret(&mut self) {
        let Some(id) = self.reveal.take() else { return };
        if self.focused != Some(id) || !self.is_alive(id) || !self.node(id).placed {
            return;
        }
        let Some(caret) = self.edit_state(id).and_then(|e| self.place_of(id, e.selection.focus)) else { return };
        let mut at = self.node(id).parent;
        while let Some(a) = at {
            if self.node(a).scroll.as_deref().is_some_and(|s| s.axes.has(super::scrolling::Axis::Y)) {
                break;
            }
            at = self.node(a).parent;
        }
        let Some(area) = at else { return };
        let b = self.bounds(area);
        let d = if caret.y < b.y {
            caret.y - b.y
        } else if caret.y + caret.h > b.y + b.h {
            caret.y + caret.h - (b.y + b.h)
        } else {
            return;
        };
        if self.scroll_by(area, d) {
            if self.views_dirty {
                self.update_views();
            }
            if self.raster_pending {
                self.rasterize_visible();
            }
        }
    }

    /// An edit or a caret move: the caret shows, and its blink starts again; after the next
    /// layout, its line is brought into view.
    fn edit_activity(&mut self, id: NodeId) {
        self.reveal = Some(id);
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

    /// Tells `caret` where its caret is (a byte of its text) each time that changes.
    pub fn set_edit_caret(&mut self, id: NodeId, caret: Signal<usize>) {
        if let Some(e) = self.edit_state_mut(id) {
            caret.set(e.selection.focus.at);
            e.caret = Some(caret);
        }
    }

    /// Replaces `range` of an editor's text (bytes, at character boundaries) with `insert`, the
    /// caret after it, as if typed: its value is told.
    pub fn edit_replace(&mut self, id: NodeId, range: Range<usize>, insert: &str) {
        let range = match &self.node(id).kind {
            // Within the text, each end moved down to a character's start: the range comes from
            // outside (a source of suggestions, perhaps reading a text already changed).
            Kind::Text(t) if t.edit.is_some() => t.text.floor_char_boundary(range.start)..t.text.floor_char_boundary(range.end),
            _ => return,
        };
        if range.start <= range.end {
            self.apply_edit(id, range, insert);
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

    /// Text selected since the last call, for the primary selection.
    pub fn take_primary(&mut self) -> Option<String> {
        self.primary_request.take()
    }

    /// Puts `text` in the primary selection, as from a view's handler (a selection of its own).
    pub fn request_primary(&mut self, text: String) {
        self.primary_request = Some(text);
    }

    /// Whether a paste of the primary selection was asked for since the last call.
    pub fn take_primary_paste_request(&mut self) -> bool {
        std::mem::take(&mut self.primary_paste_request)
    }

    /// Asks for the primary selection, to paste into the focused editor at its caret.
    pub fn request_primary_paste(&mut self) {
        self.primary_paste_request = true;
    }

    /// What takes an image pasted now: the nearest handler on the focused view or around it.
    pub(crate) fn image_paste_target(&self) -> Option<(super::ImageHandler, crate::reactive::Scope)> {
        let mut at = self.focused.filter(|&f| self.is_alive(f));
        while let Some(id) = at {
            let n = self.node(id);
            if let Some((h, scope)) = &n.on_paste_image
                && scope.is_alive()
            {
                return Some((h.clone(), *scope));
            }
            at = n.parent;
        }
        None
    }

    pub(crate) fn set_on_paste_image(&mut self, id: NodeId, handler: super::ImageHandler, scope: crate::reactive::Scope) {
        self.node_mut(id).on_paste_image = Some((handler, scope));
    }

    /// Pastes `text` into the focused editor, over its selection, as if typed (one line in a
    /// single-line editor).
    pub fn paste(&mut self, text: &str) {
        let Some(id) = self.focused.filter(|&f| self.edit_state(f).is_some_and(|e| matches!(e.mode, EditMode::Edit { .. }))) else { return };
        let EditMode::Edit { multiline } = self.edit_state(id).unwrap().mode else { return };
        let text = if multiline { text.replace("\r\n", "\n") } else { text.replace("\r\n", " ").replace(['\n', '\r'], " ") };
        let range = self.edit_state(id).unwrap().selection.range();
        self.apply_edit(id, range, &text);
    }

    /// Where its caret is: logical, in the window.
    pub fn caret_rect(&self, id: NodeId) -> Option<LRect> {
        let focus = self.edit_state(id)?.selection.focus;
        self.place_of(id, focus)
    }

    /// Makes `selection` its own, and redraws its marks; with a styler, the caret's new line
    /// restyles the text.
    fn select(&mut self, id: NodeId, selection: Sel) {
        if let Some(e) = self.edit_state_mut(id) {
            e.selection = selection;
            if let Some(c) = e.caret {
                c.set(selection.focus.at);
            }
        }
        let line = match &self.node(id).kind {
            Kind::Text(t) => t.edit.as_deref().filter(|e| e.styler.is_some()).map(|e| (hard_line(&t.text, e.selection.focus.at), e.styled_line.clone())),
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
                Some(e) if e.styler.is_some() => (t.text.clone(), e.selection.focus.at, t.spans.clone()),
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
        if self.secret_of(id).is_some() {
            self.edit_state_mut(id).unwrap().secret = Some(text.to_owned());
            let shown = dots(text);
            let caret = shown.floor_char_boundary(self.edit_state(id).map_or(0, |e| e.selection.focus.at));
            self.change_text(id, shown, Vec::new(), None);
            if let Some(e) = self.edit_state_mut(id) {
                e.selection = Sel::caret(Pos::at(caret));
            }
            self.refresh_marks(id);
            return;
        }
        // The old caret's byte, on a character of the new text.
        let caret = text.floor_char_boundary(self.edit_state(id).map_or(0, |e| e.selection.focus.at));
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
            Kind::Text(t) => t.block.as_ref().map_or(Vec::new(), |b| b.paras.iter().flat_map(|p| p.glyphs.iter().map(|g| g.offset(0, p.y as i32))).collect()),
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
            let mut under = Vec::new();
            let mut over = Vec::new();
            if focused || e.grouped {
                for r in caret::rects(block, &e.selection) {
                    under.push(Instance::quad(r, e.selection_color, 0.0, 0.0));
                }
                if e.caret_on && matches!(e.mode, EditMode::Edit { .. }) {
                    let w = (2.0 * scale).round().max(1.0);
                    let g = caret::geometry(block, e.selection.focus, w);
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
