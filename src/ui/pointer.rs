//! The pointer beyond the primary button's press and click: the secondary and middle buttons,
//! drags that keep the pointer while the button is held (outside the view and the window too),
//! and the wheel, offered to the views under it before their scroll areas.
//!
//! Handlers aren't run here, with the tree borrowed: they are queued (`take_calls`), and the
//! driver runs them, each in the scope that made it, once the input has been taken in.

use std::cell::RefCell;
use std::rc::Rc;

use super::{CursorShape, NodeId, Ui};
use crate::keys::Mods;
use crate::reactive::Scope;

/// A pointer button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// The left button of a right-handed mouse.
    Primary,
    /// The right: a context menu.
    Secondary,
    /// The wheel's press: pasting the primary selection.
    Middle,
}

impl MouseButton {
    /// The button an evdev code names (`BTN_LEFT`, `BTN_RIGHT`, `BTN_MIDDLE`), if one of those.
    pub fn from_code(code: u32) -> Option<MouseButton> {
        match code {
            0x110 => Some(MouseButton::Primary),
            0x111 => Some(MouseButton::Secondary),
            0x112 => Some(MouseButton::Middle),
            _ => None,
        }
    }
}

/// A button pressed and released over a view: where it was released, logical pixels from the
/// view's top-left, and the modifiers held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    pub button: MouseButton,
    pub x: f32,
    pub y: f32,
    pub mods: Mods,
}

/// Where a drag is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragPhase {
    /// The button went down on the view.
    Start,
    /// The pointer moved while it is held, anywhere.
    Move,
    /// The button came up.
    End,
}

/// A drag of a view: the primary button pressed on it and held. Positions are logical pixels
/// from the view's top-left as it was at the press (the view may move as it is dragged: a
/// splitter), and go on past its edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub phase: DragPhase,
    /// Where the press went down.
    pub start: (f32, f32),
    /// Where the pointer is now.
    pub x: f32,
    pub y: f32,
    /// How far it moved since the drag's last event (zero at its start).
    pub delta: (f32, f32),
    pub mods: Mods,
}

impl Drag {
    /// How far it moved since the press.
    pub fn total(&self) -> (f32, f32) {
        (self.x - self.start.0, self.y - self.start.1)
    }
}

/// The wheel turned, or touchpad fingers scrolled, over a view: offered to it before any scroll
/// area moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wheel {
    /// How far it would scroll, logical pixels, right and down when positive: a notch is the
    /// theme's `wheel_step`.
    pub dx: f32,
    pub dy: f32,
    /// The wheel's notches (fractions from a high-resolution wheel); zero from a touchpad.
    pub notches: (f32, f32),
    /// From touchpad fingers, following them, rather than a wheel's notches.
    pub touchpad: bool,
    /// Where the pointer is, logical pixels from the view's top-left.
    pub x: f32,
    pub y: f32,
    pub mods: Mods,
}

pub(crate) type ClickHandler = Rc<RefCell<dyn FnMut(Click)>>;
pub(crate) type DragHandler = Rc<RefCell<dyn FnMut(Drag)>>;
pub(crate) type WheelHandler = Rc<RefCell<dyn FnMut(Wheel) -> bool>>;
/// A handler's run, queued for the driver: the scope it runs in, and the run.
pub(crate) type Call = (Scope, Box<dyn FnOnce()>);

/// When a button's handler runs: at its press, or at its click (released over the view).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum On {
    Press,
    Click,
}

/// A view's pointer handlers beyond the primary click; few views have any, so boxed.
#[derive(Default)]
pub(super) struct Hooks {
    buttons: Vec<(MouseButton, On, ClickHandler, Scope)>,
    drag: Option<(DragHandler, Scope)>,
    wheel: Option<(WheelHandler, Scope)>,
}

/// A drag under way: the view, its corner at the press (logical, in the window), where the
/// pointer was last, and the pointer's look while it lasts.
#[derive(Clone, Copy, Debug)]
pub(super) struct DragState {
    id: NodeId,
    origin: (f32, f32),
    start: (f32, f32),
    last: (f32, f32),
    cursor: CursorShape,
}

impl Ui {
    fn hooks_mut(&mut self, id: NodeId) -> &mut Hooks {
        self.node_mut(id).hooks.get_or_insert_with(Default::default)
    }

    fn hooks(&self, id: NodeId) -> Option<&Hooks> {
        self.get(id)?.hooks.as_deref()
    }

    /// Runs `handler` when `button` (not the primary: that's `on_click`) is pressed over it, or
    /// clicked, as `on` says; and over what it holds, unless that has one of its own.
    pub(crate) fn add_button_handler(&mut self, id: NodeId, button: MouseButton, on: On, handler: ClickHandler, scope: Scope) {
        self.hooks_mut(id).buttons.push((button, on, handler, scope));
    }

    /// Makes it draggable: a press on it goes to `handler`, and so does the pointer until the
    /// release.
    pub(crate) fn set_on_drag(&mut self, id: NodeId, handler: DragHandler, scope: Scope) {
        self.hooks_mut(id).drag = Some((handler, scope));
    }

    /// Offers `handler` the wheel over it, before the scroll areas under it.
    pub(crate) fn set_on_wheel(&mut self, id: NodeId, handler: WheelHandler, scope: Scope) {
        self.hooks_mut(id).wheel = Some((handler, scope));
    }

    /// Whether it can be dragged (and so takes the pointer).
    pub(super) fn drags(&self, id: NodeId) -> bool {
        self.hooks(id).is_some_and(|h| h.drag.is_some())
    }

    /// Whether a drag is under way.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The handlers queued since the last call, to be run in their scopes.
    pub(crate) fn take_calls(&mut self) -> Vec<Call> {
        std::mem::take(&mut self.calls)
    }

    fn queue_drag(&mut self, d: &DragState, phase: DragPhase, at: (f32, f32), delta: (f32, f32)) {
        let Some((handler, scope)) = self.hooks(d.id).and_then(|h| h.drag.clone()) else { return };
        let drag = Drag { phase, start: d.start, x: at.0 - d.origin.0, y: at.1 - d.origin.1, delta, mods: self.mods };
        self.calls.push((scope, Box::new(move || (handler.borrow_mut())(drag))));
    }

    /// The primary button went down on `id`, which drags: the drag starts.
    pub(super) fn start_drag(&mut self, id: NodeId, x: f32, y: f32) {
        let b = self.bounds(id);
        // The look it had under the pointer stays while it is held; a hand grabs.
        let cursor = if self.cursor == CursorShape::Grab { CursorShape::Grabbing } else { self.cursor };
        self.cursor = cursor;
        let d = DragState { id, origin: (b.x, b.y), start: (x - b.x, y - b.y), last: (x, y), cursor };
        self.queue_drag(&d, DragPhase::Start, (x, y), (0.0, 0.0));
        self.drag = Some(d);
    }

    /// The pointer moved: a drag under way takes it, wherever it is. Returns whether one did.
    pub(super) fn drag_move(&mut self, x: f32, y: f32) -> bool {
        let Some(mut d) = self.drag else { return false };
        if !self.is_alive(d.id) {
            self.drag = None;
            return false;
        }
        self.cursor = d.cursor;
        let delta = (x - d.last.0, y - d.last.1);
        if delta != (0.0, 0.0) {
            self.queue_drag(&d, DragPhase::Move, (x, y), delta);
            d.last = (x, y);
            self.drag = Some(d);
        }
        true
    }

    /// The primary button came up: a drag under way ends (where it was released, if it moved
    /// there first). Returns whether one did.
    pub(super) fn end_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(d) = self.drag.take() else { return false };
        if self.is_alive(d.id) {
            let delta = (x - d.last.0, y - d.last.1);
            self.queue_drag(&d, DragPhase::End, (x, y), delta);
        }
        true
    }

    /// The nearest view under a point (itself or around it) with a handler for `button`, and
    /// enabled.
    fn button_target(&self, x: f32, y: f32, button: MouseButton) -> Option<NodeId> {
        let hits = self.hits(x, y);
        let id = hits.iter().map(|&(id, _)| id).find(|&id| self.hooks(id).is_some_and(|h| h.buttons.iter().any(|b| b.0 == button)))?;
        self.is_enabled(id).then_some(id)
    }

    fn queue_button(&mut self, id: NodeId, button: MouseButton, on: On, x: f32, y: f32) {
        let b = self.bounds(id);
        let click = Click { button, x: x - b.x, y: y - b.y, mods: self.mods };
        let handlers: Vec<(ClickHandler, Scope)> = self.hooks(id).map_or(Vec::new(), |h| h.buttons.iter().filter(|b| b.0 == button && b.1 == on).map(|b| (b.2.clone(), b.3)).collect());
        for (handler, scope) in handlers {
            self.calls.push((scope, Box::new(move || (handler.borrow_mut())(click))));
        }
    }

    /// A press of a button other than the primary. It closes the menus open outside it (and
    /// goes on: a right-click elsewhere opens a context menu there), and goes to the nearest view
    /// under it that has a handler for that button. It moves no focus and leaves selections be.
    pub fn press_other(&mut self, x: f32, y: f32, button: MouseButton) {
        self.press_outside_menus();
        self.button_press = None;
        let Some(id) = self.button_target(x, y, button) else { return };
        self.queue_button(id, button, On::Press, x, y);
        self.button_press = Some((button, id));
    }

    /// Its release: a click if over the view it was pressed on.
    pub fn release_other(&mut self, x: f32, y: f32, button: MouseButton) {
        let Some((b, id)) = self.button_press.take() else { return };
        if b != button || !self.is_alive(id) {
            return;
        }
        if self.hits(x, y).iter().any(|&(h, _)| h == id) {
            self.queue_button(id, button, On::Click, x, y);
        }
    }

    /// Who is offered the wheel at a point, nearest first: each handler, its scope, and its
    /// view's corner (logical, in the window).
    pub(crate) fn wheel_hooks(&self, x: f32, y: f32) -> Vec<(WheelHandler, Scope, (f32, f32))> {
        self.hits(x, y)
            .iter()
            .filter_map(|&(id, b)| self.hooks(id).and_then(|h| h.wheel.clone()).filter(|(_, s)| s.is_alive()).map(|(h, s)| (h, s, (b.x, b.y))))
            .collect()
    }

    /// What is selected now: the text Ctrl+C would copy, and, for a selection within the one text
    /// that has the focus, where it is in that text (bytes) and the text whole.
    pub fn selection_now(&mut self) -> Option<crate::view::Selected> {
        let id = self.focused.filter(|&f| self.is_alive(f) && self.is_editing(f))?;
        if self.group_spans(id) {
            return Some(crate::view::Selected { text: self.group_text()?, range: None, whole: None });
        }
        let text = self.selected_text(id)?;
        let whole = self.text_of(id).map(str::to_owned);
        Some(crate::view::Selected { text, range: self.selection(id), whole })
    }

    /// Clears the selection (Escape's), wherever it is.
    pub fn clear_selection(&mut self) {
        let Some(id) = self.focused.filter(|&f| self.is_alive(f) && self.is_editing(f)) else { return };
        self.clear_group(true);
        if let Some(r) = self.selection(id) {
            self.set_selection(id, r.end..r.end);
        }
    }

    /// Asks for what Ctrl+C would copy now (a selection group's selection, or the focused
    /// text's) to be put on the clipboard. Returns whether anything was selected.
    pub fn copy_selection(&mut self) -> bool {
        let Some(id) = self.focused.filter(|&f| self.is_alive(f) && self.is_editing(f)) else { return false };
        let text = if self.group_spans(id) { self.group_text() } else { self.selected_text(id) };
        let Some(text) = text else { return false };
        self.copy_request = Some(text);
        true
    }
}
