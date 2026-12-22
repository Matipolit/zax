//! Selecting and editing text: an edit state on a text node, moving through its paragraphs'
//! Parley layouts (`caret.rs`). Its marks (the selection's rectangles under the glyphs, the caret over them)
//! are quads relative to the text's origin, like its glyphs; a change damages the marks it
//! replaces and the ones it draws, nothing else. Marks show only while the text has the focus.

use std::ops::Range;
use std::rc::Rc;

use super::caret::{self, Pos, Sel};
use super::{Axis, Color, CursorShape, Kind, NodeId, Placed, Ui, INVISIBLE};
use crate::reactive::Signal;
use crate::text::{LineStyler, SpanStyle, TextSystem};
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
    /// Styles it line by line, instead of `styler`.
    pub(super) lines: Option<LineStyler>,
    /// Its selection shows, and is brought into view, without the focus too (`set_keep`).
    keep: bool,
    /// It shows a part of a group's selection (`groups.rs`): its marks show without the focus.
    pub(super) grouped: bool,
    /// Told where its caret is (a byte of its text) when that changes.
    caret: Option<Signal<usize>>,
    /// A password's text: the node shows a dot per character (each `DOT.len()` bytes, so a
    /// place in the dots is a character of this), and nothing of it is copied.
    secret: Option<String>,
    /// What Ctrl+Z takes back, the last last; what Ctrl+Shift+Z (Ctrl+Y) does again.
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The last step may take the next edit of its kind (typing on, deleting on).
    open: bool,
    /// Taking the focus selects all of it.
    pub(super) select_on_focus: bool,
}

/// One edit, to take back or do again: at byte `at`, `removed` became `inserted`; the selection
/// before and after it.
#[derive(Clone, Debug)]
struct Step {
    at: usize,
    removed: String,
    inserted: String,
    before: Sel,
    after: Sel,
    kind: EditKind,
}

/// What made an edit: runs of typing, of Backspace or of Delete are each one step, as Qt's text
/// edits take them back; anything else (a paste, a cut, a suggestion taken) is a step alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    Typing,
    Back,
    Forward,
    Other,
}

/// The most steps kept: older ones are dropped.
const HISTORY: usize = 1000;

/// How much of what is beside a caret shows with it, logical pixels, in a text scrolled sideways.
const ASIDE: f32 = 24.0;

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
        let Kind::Text(t) = &mut self.node_mut(id).kind else { return };
        t.edit = Some(Box::new(EditState { mode, selection: Sel::default(), caret_color: caret, selection_color: selection, caret_on: true, under: Vec::new(), over: Vec::new(), dragging: false, held: None, value: None, activity: None, styler: None, styled_line: None, lines: None, keep: false, grouped: false, caret: None, secret: None, undo: Vec::new(), redo: Vec::new(), open: false, select_on_focus: false }));
        if matches!(mode, EditMode::Edit { .. }) {
            self.default_tab_stop(id, true);
        }
        let n = self.node_mut(id);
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
        let copy = ev.is(Key::Char('c'), Mods::CTRL) || ev.is(Key::Insert, Mods::CTRL);
        if copy && self.group_spans(id) {
            self.copy_request = self.group_text();
            return true;
        }
        if self.block_of(id).is_none() {
            return false;
        }
        let m = ev.mods;
        let shift = m.shift;
        if ev.is(Key::Char('a'), Mods::CTRL) {
            self.select(id, Sel { anchor: Pos { at: 0, aff: parley::Affinity::Downstream }, focus: Pos::at(len), h: None });
            self.select_primary(id);
            return true;
        }
        let editable = matches!(mode, EditMode::Edit { .. });
        let cut = (ev.is(Key::Char('x'), Mods::CTRL) || ev.is(Key::Delete, Mods::SHIFT)) && editable;
        if copy || cut {
            // Nothing selected: the key goes on (a window's own Ctrl+C).
            let Some(text) = self.selected_text(id) else { return false };
            self.copy_request = Some(text);
            if cut {
                self.apply_edit(id, sel.range(), "", EditKind::Other);
            }
            return true;
        }
        if (ev.is(Key::Char('v'), Mods::CTRL) || ev.is(Key::Insert, Mods::SHIFT)) && editable {
            self.paste_request = true;
            return true;
        }
        let z = matches!(ev.key, Key::Char('z' | 'Z'));
        if editable && ((z && m == Mods::CTRL_SHIFT) || ev.is(Key::Char('y'), Mods::CTRL)) {
            self.undo(id, true);
            return true;
        }
        if editable && z && m == Mods::CTRL {
            self.undo(id, false);
            return true;
        }
        let EditMode::Edit { multiline } = mode else { return false };
        if m.alt || m.logo {
            return false;
        }
        if let Key::PageUp | Key::PageDown = ev.key
            && multiline
            && !m.ctrl
            && let Some((area, view)) = self.paged_in(id)
        {
            return self.edit_page(id, area, view, ev.key == Key::PageDown, shift);
        }
        let Some(b) = self.block_of(id) else { return false };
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
        let change: Option<(Range<usize>, String, EditKind)> = match ev.key {
            Key::Backspace | Key::Delete if !range.is_empty() => Some((range, String::new(), EditKind::Other)),
            Key::Backspace => caret::back_range(b, text, focus, m.ctrl).map(|r| (r, String::new(), EditKind::Back)),
            Key::Delete => caret::forward_range(b, focus, m.ctrl).map(|r| (r, String::new(), EditKind::Forward)),
            Key::Enter if multiline && !m.ctrl => Some((range, "\n".to_owned(), EditKind::Typing)),
            // One line: Tab moves the focus on.
            Key::Tab if !multiline => None,
            _ if !m.ctrl => ev.text.as_ref().map(|t| (range, if multiline { t.clone() } else { t.replace(['\n', '\r'], " ") }, EditKind::Typing)),
            _ => None,
        };
        match change {
            Some((r, insert, kind)) => {
                self.apply_edit(id, r, &insert, kind);
                true
            }
            // Backspace at the start, Delete at the end: used, though nothing changes.
            None => matches!(ev.key, Key::Backspace | Key::Delete),
        }
    }

    /// Page Up or Down: the caret goes as far as `area` shows at a time (`view`, logical) less a
    /// line, and what shows with it.
    fn edit_page(&mut self, id: NodeId, area: NodeId, view: f32, down: bool, shift: bool) -> bool {
        let (Some(b), Some(p)) = (self.block_of(id), self.placed_of(id)) else { return false };
        let sel = self.edit_state(id).unwrap().selection;
        let g = caret::geometry(b, sel.focus, 0.0);
        let to_physical = self.scale * p.zoom;
        let line = (g.y1 - g.y0) as f32 / to_physical;
        let page = (view - line).max(line) * if down { 1.0 } else { -1.0 };
        let x = sel.h.unwrap_or(g.x0 as f32);
        let y = (g.y0 + g.y1) as f32 / 2.0 + page * to_physical;
        let to = if y < 0.0 {
            Pos { at: 0, aff: parley::Affinity::Downstream }
        } else if y >= b.size.1 {
            Pos::at(b.text_len())
        } else {
            caret::from_point(b, x, y)
        };
        self.select(id, Sel { h: Some(x), ..sel.moved(to, shift) });
        self.scroll_by(area, page);
        self.edit_activity(id);
        if shift {
            self.select_primary(id);
        }
        true
    }

    /// Replaces `range` of its text with `insert`, the caret after it: the text is shaped at once
    /// (so a next key in the same batch moves through it), laid out at the next pass, and told to
    /// its value. Ctrl+Z takes it back (with the run of its `kind` it ends).
    fn apply_edit(&mut self, id: NodeId, range: Range<usize>, insert: &str, kind: EditKind) {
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
        let (removed, before) = match &self.node(id).kind {
            Kind::Text(t) => (t.text[range.clone()].to_owned(), t.edit.as_deref().unwrap().selection),
            _ => return,
        };
        let caret = range.start + insert.len();
        self.replace(id, range.clone(), insert, Sel::caret(Pos::at(caret)));
        let after = self.edit_state(id).unwrap().selection;
        self.record(id, Step { at: range.start, removed, inserted: insert.to_owned(), before, after, kind });
    }

    /// Replaces `range` of its text with `insert` and selects `selection` (on the new text):
    /// shaped at once, its value told, its caret shown.
    fn replace(&mut self, id: NodeId, range: Range<usize>, insert: &str, selection: Sel) {
        // Changed where it is: copying it, or looking for what changed, would go through all of it.
        let wrap = self.block_of(id).and_then(|b| b.broken_at);
        let mut text = match &mut self.node_mut(id).kind {
            Kind::Text(t) => std::mem::take(&mut t.text),
            _ => return,
        };
        text.replace_range(range.clone(), insert);
        let spans = self.spans_for(id, &text, selection.focus.at);
        if let Kind::Text(t) = &mut self.node_mut(id).kind {
            t.text = text;
        }
        self.text_replaced(id, Some((range, insert.len())), spans);
        self.reshape_edited(id, wrap, Some(selection.focus.at));
        if !selection.is_collapsed()
            && let Some(b) = self.block_of(id)
        {
            let anchor = caret::snap(b, Pos { at: selection.anchor.at.min(b.text_len()), ..selection.anchor });
            let e = self.edit_state_mut(id).unwrap();
            e.selection.anchor = anchor;
        }
        if let Kind::Text(t) = &self.node(id).kind
            && let Some(v) = t.edit.as_deref().and_then(|e| e.value)
            && v.with_untracked(|v| *v != t.text)
        {
            // Into the string it has: a new one as long would cost its pages.
            v.update(|v| v.clone_from(&t.text));
        }
        self.edit_activity(id);
    }

    /// Keeps `step` for Ctrl+Z: with the last one, if it goes on that one's run (more typing
    /// where the typing stopped, more Backspace where it stopped), else on its own. Typing after
    /// a space starts a new step: a word at a time.
    fn record(&mut self, id: NodeId, step: Step) {
        let Some(e) = self.edit_state_mut(id) else { return };
        e.redo.clear();
        let kind = step.kind;
        let open = e.open && kind != EditKind::Other && step.before.is_collapsed();
        let merged = match e.undo.last_mut().filter(|l| open && l.kind == kind && l.after.focus.at == step.before.focus.at) {
            Some(last) if kind == EditKind::Typing && step.removed.is_empty() && last.at + last.inserted.len() == step.at => {
                let word = last.inserted.ends_with(char::is_whitespace) && !step.inserted.starts_with(char::is_whitespace);
                if !word {
                    last.inserted.push_str(&step.inserted);
                    last.after = step.after;
                }
                !word
            }
            Some(last) if kind == EditKind::Back && step.inserted.is_empty() && last.inserted.is_empty() && step.at + step.removed.len() == last.at => {
                last.removed.insert_str(0, &step.removed);
                last.at = step.at;
                last.after = step.after;
                true
            }
            Some(last) if kind == EditKind::Forward && step.inserted.is_empty() && last.inserted.is_empty() && step.at == last.at => {
                last.removed.push_str(&step.removed);
                last.after = step.after;
                true
            }
            _ => false,
        };
        if !merged {
            e.undo.push(step);
            if e.undo.len() > HISTORY {
                e.undo.remove(0);
            }
        }
        e.open = kind != EditKind::Other;
    }

    /// Takes the last step back (or, `redo`, does again the last taken back), its selection as it
    /// was then. Returns whether there was one.
    pub fn undo(&mut self, id: NodeId, redo: bool) -> bool {
        let Some(e) = self.edit_state_mut(id) else { return false };
        e.open = false;
        let Some(step) = (if redo { e.redo.pop() } else { e.undo.pop() }) else { return false };
        let (range, insert, selection) = if redo { (step.at..step.at + step.removed.len(), &step.inserted, step.after) } else { (step.at..step.at + step.inserted.len(), &step.removed, step.before) };
        let fits = match &self.node(id).kind {
            Kind::Text(t) => t.text.get(range.clone()).is_some(),
            _ => false,
        };
        if !fits {
            // Out of step with its text (never, while every change is recorded): forgotten.
            let e = self.edit_state_mut(id).unwrap();
            e.undo.clear();
            e.redo.clear();
            return false;
        }
        self.replace(id, range, insert, selection);
        let e = self.edit_state_mut(id).unwrap();
        if redo { e.undo.push(step) } else { e.redo.push(step) }
        true
    }

    /// Whether Ctrl+Z (or, `redo`, Ctrl+Shift+Z) would do anything.
    pub fn can_undo(&self, id: NodeId, redo: bool) -> bool {
        self.edit_state(id).is_some_and(|e| if redo { !e.redo.is_empty() } else { !e.undo.is_empty() })
    }

    /// Taking the focus selects all of its text (a rename field).
    pub fn set_select_on_focus(&mut self, id: NodeId, on: bool) {
        if let Some(e) = self.edit_state_mut(id) {
            e.select_on_focus = on;
        }
    }

    /// Selects `range` of its text (bytes, kept within it and on characters), the caret at its
    /// end, shown and brought into view: an app moving the caret.
    pub fn edit_select(&mut self, id: NodeId, range: Range<usize>) {
        let (start, end) = match &self.node(id).kind {
            Kind::Text(t) if t.edit.is_some() => (t.text.floor_char_boundary(range.start), t.text.floor_char_boundary(range.end)),
            _ => return,
        };
        self.set_selection(id, start..end);
        if let Some(e) = self.edit_state_mut(id) {
            e.open = false;
        }
        self.edit_activity(id);
    }

    /// A field's menu asks to cut what is selected: it goes to the clipboard, and out of the text.
    pub fn edit_cut(&mut self, id: NodeId) {
        let Some(text) = self.selected_text(id) else { return };
        self.copy_request = Some(text);
        self.edit_insert(id, "");
    }

    /// A field's menu asks to copy what is selected.
    pub fn edit_copy(&mut self, id: NodeId) {
        if let Some(text) = self.selected_text(id) {
            self.copy_request = Some(text);
        }
    }

    /// A field's menu asks to paste: the clipboard's text, into it, once read.
    pub fn edit_paste(&mut self, id: NodeId) {
        self.set_focus(Some(id));
        self.paste_request = true;
    }

    /// Its text is to lose its first `k` bytes: its selection moves back with the characters it
    /// is on (and goes if they go), and the nearest scroll area scrolled away from its end moves
    /// up by the lines gone, so what shows stays.
    pub(super) fn keep_after_drop(&mut self, id: NodeId, k: usize) {
        let gone = self.position_of(id, k).zip(self.position_of(id, 0)).map(|(at, top)| at.y - top.y).unwrap_or(0.0);
        if let Some(e) = self.edit_state_mut(id) {
            let (a, f) = (e.selection.anchor.at, e.selection.focus.at);
            if a.min(f) >= k {
                e.selection.anchor.at = a - k;
                e.selection.focus.at = f - k;
            } else {
                e.selection.anchor.at = 0;
                e.selection.focus.at = 0;
            }
        }
        if gone <= 0.0 {
            return;
        }
        let mut at = self.node(id).parent;
        while let Some(a) = at {
            if self.node(a).scroll.as_deref().is_some_and(|s| s.axes.has(super::scrolling::Axis::Y)) {
                if let Some(state) = self.node_mut(a).scroll.as_deref_mut()
                    && !state.following()
                {
                    state.shift(-gone);
                    self.mark_dirty(a);
                }
                return;
            }
            at = self.node(a).parent;
        }
    }

    /// Selects all of its text.
    pub fn edit_select_all(&mut self, id: NodeId) {
        let len = match &self.node(id).kind {
            Kind::Text(t) => t.text.len(),
            _ => return,
        };
        self.edit_select(id, 0..len);
    }

    /// Puts `text` in place of its selection, as a paste (one line in a single-line editor), the
    /// caret after it.
    pub fn edit_insert(&mut self, id: NodeId, text: &str) {
        let Some(EditMode::Edit { multiline }) = self.edit_state(id).map(|e| e.mode) else { return };
        let text = if multiline { text.replace("\r\n", "\n") } else { text.replace("\r\n", " ").replace(['\n', '\r'], " ") };
        let range = self.edit_state(id).unwrap().selection.range();
        self.apply_edit(id, range, &text, EditKind::Other);
    }

    /// Its text replaced: shaped at once at the width it was broken at, its selection kept
    /// within it, or put at `caret`.
    pub(super) fn change_text(&mut self, id: NodeId, text: String, spans: Vec<(Range<usize>, crate::text::SpanStyle)>, caret: Option<usize>) {
        let wrap = match &self.node(id).kind {
            Kind::Text(t) => t.block.as_ref().and_then(|b| b.broken_at),
            _ => return,
        };
        self.replace_text(id, text, spans);
        self.reshape_edited(id, wrap, caret);
    }

    /// Its text was replaced: shaped now, broken at `wrap` as before, its selection kept within
    /// it, or put at `caret`.
    fn reshape_edited(&mut self, id: NodeId, wrap: Option<f32>, caret: Option<usize>) {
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

    /// After a layout: if a focused editing text's caret moved or its text changed (or the focus
    /// came to a view by Tab), the nearest scroll area it is in jumps the least that shows the
    /// caret's line (the view).
    pub(super) fn reveal_caret(&mut self) {
        let Some(id) = self.reveal.take() else { return };
        let keep = self.is_alive(id) && self.edit_state(id).is_some_and(|e| e.keep);
        if (self.focused != Some(id) && !keep) || !self.is_alive(id) || !self.node(id).placed {
            return;
        }
        // A text's caret; a view Tab came to, whole.
        let caret = match self.edit_state(id) {
            Some(e) => self.place_of(id, e.selection.focus),
            None => Some(self.bounds(id)),
        };
        let Some(caret) = caret else { return };
        // How far to move for `at`, `size` long, to be within `from`, `view` long.
        let least = |at: f32, size: f32, from: f32, view: f32| if at < from { at - from } else { (at + size - from - view).max(0.0) };
        let mut moved = false;
        if let Some(area) = self.area_of(id, Axis::Y) {
            let b = self.bounds(area);
            let mut d = least(caret.y, caret.h, b.y, b.h);
            if keep && d.abs() > 2.0 * caret.h {
                // Gone to from afar (a match, a line): with what is around it.
                d = caret.y + caret.h / 2.0 - b.y - b.h / 2.0;
            }
            moved |= d != 0.0 && self.scroll_by(area, d);
        }
        // Sideways with a little of what is beyond it, to see what is typed towards.
        if self.is_editing(id)
            && let Some(area) = self.area_of(id, Axis::X)
        {
            let b = self.bounds(area);
            let d = least(caret.x - ASIDE, caret.w + 2.0 * ASIDE, b.x, b.w);
            moved |= d != 0.0 && self.scroll_axis_by(area, Axis::X, d);
        }
        if moved {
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
            self.apply_edit(id, range, insert, EditKind::Other);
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
        if let Some(id) = self.focused {
            self.edit_insert(id, text);
        }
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
            // The caret went elsewhere: what is typed next is a step of its own.
            e.open = false;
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

    /// Its text replaced from outside: styled, shaped once, its selection kept within it; its
    /// history starts again (as Qt's `setPlainText`).
    pub(super) fn set_edit_text(&mut self, id: NodeId, text: &str) {
        if let Some(e) = self.edit_state_mut(id) {
            e.undo.clear();
            e.redo.clear();
            e.open = false;
        }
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

    /// Styles its text line by line with `styler` (or not), now and as it changes.
    pub fn set_line_styler(&mut self, id: NodeId, styler: Option<LineStyler>) {
        let wrap = self.block_of(id).and_then(|b| b.broken_at);
        let Some(e) = self.edit_state_mut(id) else { return };
        if e.lines.is_none() && styler.is_none() {
            return;
        }
        e.lines = styler;
        // Every line may look otherwise: shaped from nothing, and drawn again.
        if let Kind::Text(t) = &mut self.node_mut(id).kind {
            (t.block, t.stale, t.change) = (None, None, None);
        }
        self.shape_now(id, wrap);
        self.layout_changed(id);
        self.damage_all();
    }

    /// Its selection shows without the focus too, and is brought into view when it is changed from
    /// outside: a text searched from a field of its own.
    pub fn set_keep_selection(&mut self, id: NodeId, on: bool) {
        if let Some(e) = self.edit_state_mut(id) {
            e.keep = on;
        }
    }

    /// Its glyph quads as made (relative to its text's origin), for tests and tools.
    pub fn text_glyphs(&self, id: NodeId) -> Vec<Instance> {
        match &self.node(id).kind {
            Kind::Text(t) => t.block.as_ref().map_or(Vec::new(), |b| b.paras.iter().enumerate().flat_map(|(i, p)| p.glyphs.iter().map(move |g| g.offset(0, b.y(i) as i32))).collect()),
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
            if focused || e.grouped || e.keep {
                for r in caret::rects(block, &e.selection) {
                    under.push(Instance::quad(r, e.selection_color, 0.0, 0.0));
                }
                if (focused || e.grouped) && e.caret_on && matches!(e.mode, EditMode::Edit { .. }) {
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
