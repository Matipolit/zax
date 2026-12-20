//! The keyboard's focus beyond text. Tab and Shift+Tab move it through the views Tab stops at
//! (text fields, buttons, clickable views, `.focusable()` ones), in the tree's order, round from
//! either end, within the window or the popup that has it. A view the focus came to by Tab shows
//! a ring (the theme's `focus_ring`, a border inside its box) until a press, and Space or Enter
//! click it. A one-line field Tab comes to selects its text.

use super::{EditMode, Handler, NodeId, Ui};
use crate::keys::{Key, KeyEvent, Mods};
use crate::reactive::{Scope, Signal};

/// The ring's width, logical pixels.
pub(super) const RING: f32 = 2.0;

impl Ui {
    /// Whether Tab stops on it, as the app says: this wins over any default.
    pub fn set_tab_stop(&mut self, id: NodeId, on: bool) {
        self.node_mut(id).tab = Some(on);
    }

    /// Whether Tab stops on it, unless the app said otherwise (a button's, a clickable view's).
    pub fn default_tab_stop(&mut self, id: NodeId, on: bool) {
        let n = self.node_mut(id);
        if n.tab.is_none() {
            n.tab = Some(on);
        }
    }

    /// Whether Tab stops on it now.
    pub fn is_tab_stop(&self, id: NodeId) -> bool {
        self.get(id).is_some_and(|n| n.tab == Some(true))
    }

    /// Whether it shows the focus ring: it has the focus, from Tab, and isn't a text (a field
    /// shows its focus itself).
    pub(super) fn shows_ring(&self, id: NodeId) -> bool {
        self.focus_visible && self.focused == Some(id) && !self.is_editing(id)
    }

    /// Whether a ring shows, and where: for tests and tools.
    pub fn ring(&self) -> Option<NodeId> {
        self.focused.filter(|&f| self.is_alive(f) && self.shows_ring(f))
    }

    /// The ring goes (a press): its pixels are repainted.
    pub(super) fn hide_ring(&mut self) {
        if !std::mem::take(&mut self.focus_visible) {
            return;
        }
        if let Some(f) = self.focused.filter(|&f| self.is_alive(f)) {
            let d = self.own_damage(f);
            self.damage_own(d);
        }
    }

    /// The focus moved from `old` to `new`: a ring goes with it (only Tab gives one), whether a
    /// field has the keyboard is told, and a field that selects all on focus does.
    pub(super) fn focus_moved(&mut self, old: Option<NodeId>, new: Option<NodeId>) {
        if std::mem::take(&mut self.focus_visible)
            && let Some(old) = old.filter(|&o| self.is_alive(o))
        {
            let d = self.own_damage(old);
            self.damage_own(d);
        }
        self.sync_text_focus();
        if let Some(n) = new.filter(|&n| self.edit_state(n).is_some_and(|e| e.select_on_focus)) {
            self.edit_select_all(n);
        }
    }

    /// Tells the text focus signal whether a text the user edits has the focus.
    pub(super) fn sync_text_focus(&mut self) {
        let on = self.focused.filter(|&f| self.is_alive(f)).is_some_and(|f| self.edit_state(f).is_some_and(|e| matches!(e.mode, EditMode::Edit { .. })));
        if let Some(s) = self.text_focus
            && s.is_alive()
            && s.get_untracked() != on
        {
            s.set(on);
        }
    }

    /// Whether a text the user edits has the focus, as a signal (none outside a driver).
    pub fn text_focus(&self) -> Option<Signal<bool>> {
        self.text_focus
    }

    pub(crate) fn set_text_focus_signal(&mut self, s: Signal<bool>) {
        self.text_focus = Some(s);
    }

    /// The views Tab stops at under `root`, in the tree's order (shown, laid out, enabled); and
    /// how many of them come before `mark`.
    fn tab_order(&self, root: NodeId, mark: Option<NodeId>) -> (Vec<NodeId>, usize) {
        let (mut out, mut before) = (Vec::new(), 0);
        // A stack, not recursion: a tree can be deep (nested quotes in a reply).
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if Some(id) == mark {
                before = out.len();
            }
            let n = self.node(id);
            if !n.shown || n.disabled || n.inert {
                continue;
            }
            if n.tab == Some(true) && n.placed {
                out.push(id);
            }
            stack.extend(n.children.iter().rev().copied());
        }
        (out, before)
    }

    /// Tab, or Shift+Tab: the focus goes to the next (or the one before) view Tab stops at, and
    /// it shows its ring. Returns whether it moved.
    pub fn tab_key(&mut self, ev: &KeyEvent) -> bool {
        if ev.key != Key::Tab || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
            return false;
        }
        let focused = self.focused.filter(|&f| self.is_alive(f));
        let top = |ui: &Ui, mut id: NodeId| {
            while let Some(p) = ui.node(id).parent {
                id = p;
            }
            id
        };
        let Some(root) = focused.map(|f| top(self, f)).or(self.root) else { return false };
        let (order, before) = self.tab_order(root, focused);
        let n = order.len();
        if n == 0 {
            return false;
        }
        let next = match (focused.and_then(|f| order.iter().position(|&o| o == f)), ev.mods.shift) {
            (Some(i), false) => order[(i + 1) % n],
            (Some(i), true) => order[(i + n - 1) % n],
            // From what Tab doesn't stop at (or nothing), the next one after it in the tree.
            (None, false) => order[before % n],
            (None, true) => order[(before + n - 1) % n],
        };
        self.set_focus(Some(next));
        self.focus_visible = true;
        let d = self.own_damage(next);
        self.damage_own(d);
        if self.edit_state(next).is_some_and(|e| e.mode == (EditMode::Edit { multiline: false })) {
            self.edit_select_all(next);
        }
        self.reveal = Some(next);
        true
    }

    /// Space or Enter on a view Tab stops at that isn't a text: its click, to run.
    pub(crate) fn focus_activation(&self, ev: &KeyEvent) -> Option<(Handler, Scope)> {
        if !ev.is(Key::Enter, Mods::NONE) && !ev.is(Key::Char(' '), Mods::NONE) {
            return None;
        }
        let f = self.focused.filter(|&f| self.is_alive(f))?;
        if self.is_editing(f) || !self.is_tab_stop(f) || !self.is_enabled(f) {
            return None;
        }
        self.node(f).on_click.clone().filter(|(_, s)| s.is_alive())
    }
}
