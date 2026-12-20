//! Keys as views see them: which key, the modifiers held, and the text it types. A key goes to
//! the focused view, then to the views around it from the nearest out, then to the window's own
//! handlers (shortcuts); the first that handles it ends its way.

use std::cell::RefCell;
use std::rc::Rc;

/// A key: named, or the character the layout gives it (`'a'`, with Shift `'A'`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Delete,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    /// Any other, by its keysym.
    Other(u32),
}

/// The modifiers held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, logo: false };
    pub const SHIFT: Mods = Mods { shift: true, ..Mods::NONE };
    pub const CTRL: Mods = Mods { ctrl: true, ..Mods::NONE };
    pub const CTRL_SHIFT: Mods = Mods { ctrl: true, shift: true, ..Mods::NONE };
}

/// A key pressed (or repeating while held).
#[derive(Clone, Debug, PartialEq)]
pub struct KeyEvent {
    pub key: Key,
    pub mods: Mods,
    /// What it types, if anything: none while Ctrl, Alt or Logo is held.
    pub text: Option<String>,
    /// Sent again because the key is held.
    pub repeat: bool,
}

impl KeyEvent {
    /// A key that types `text` (the key is its first character).
    pub fn typed(text: &str) -> KeyEvent {
        KeyEvent { key: Key::Char(text.chars().next().unwrap_or('\0')), mods: Mods::NONE, text: Some(text.to_owned()), repeat: false }
    }

    /// A key that types nothing.
    pub fn key(key: Key) -> KeyEvent {
        KeyEvent { key, mods: Mods::NONE, text: None, repeat: false }
    }

    pub fn shift(mut self) -> KeyEvent {
        self.mods.shift = true;
        self
    }

    /// With Ctrl held: it types nothing.
    pub fn ctrl(mut self) -> KeyEvent {
        self.mods.ctrl = true;
        self.text = None;
        self
    }

    /// With Alt held: it types nothing.
    pub fn alt(mut self) -> KeyEvent {
        self.mods.alt = true;
        self.text = None;
        self
    }

    /// Whether it is `key` with exactly `mods` held.
    pub fn is(&self, key: Key, mods: Mods) -> bool {
        self.key == key && self.mods == mods
    }
}

pub(crate) type KeyHandler = Rc<RefCell<dyn FnMut(&KeyEvent) -> bool>>;
