//! The keyboard through xkb: the compositor's keymap turns a key's code into a keysym and the
//! text it types, given the modifiers held; dead keys and compose sequences go through the
//! locale's compose table.

use std::os::fd::OwnedFd;

use xkbcommon::xkb;

use crate::keys::{Key, KeyEvent, Mods};

pub(crate) struct Keyboard {
    state: xkb::State,
    keymap: xkb::Keymap,
    compose: Option<xkb::compose::State>,
    mods: Mods,
}

impl Keyboard {
    fn new(keymap: xkb::Keymap) -> Keyboard {
        Keyboard { state: xkb::State::new(&keymap), keymap, compose: None, mods: Mods::NONE }
    }

    /// A keyboard of a named layout (for tests).
    #[cfg(test)]
    pub(crate) fn from_names(layout: &str, variant: &str) -> Keyboard {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(&ctx, "evdev", "pc105", layout, variant, None, xkb::KEYMAP_COMPILE_NO_FLAGS).expect("the layout is installed");
        Keyboard::new(keymap)
    }

    /// A keyboard from the keymap the compositor sent, with the locale's compose table.
    pub(crate) fn from_fd(fd: OwnedFd, size: u32) -> Option<Keyboard> {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        // The compositor's fd holds a keymap of `size` bytes (its last a NUL), mapped privately.
        let keymap = unsafe { xkb::Keymap::new_from_fd(&ctx, fd, size as usize, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS) }.ok()??;
        let mut k = Keyboard::new(keymap);
        k.set_compose(locale_compose(&ctx));
        Some(k)
    }

    /// Dead keys and compose sequences through `table`.
    pub(crate) fn set_compose(&mut self, table: Option<xkb::compose::Table>) {
        self.compose = table.map(|t| xkb::compose::State::new(&t, xkb::compose::STATE_NO_FLAGS));
    }

    /// The modifiers the compositor says are held.
    pub(crate) fn modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) -> Mods {
        self.state.update_mask(depressed, latched, locked, 0, 0, group);
        let on = |name: &str| self.state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        self.mods = Mods { shift: on(xkb::MOD_NAME_SHIFT), ctrl: on(xkb::MOD_NAME_CTRL), alt: on(xkb::MOD_NAME_ALT), logo: on(xkb::MOD_NAME_LOGO) };
        self.mods
    }

    /// A key pressed (`code`: the evdev code): what it is, and whether it repeats while held;
    /// `None` for a bare modifier or a key that is part of an unfinished compose sequence.
    pub(crate) fn press(&mut self, code: u32) -> Option<(KeyEvent, bool)> {
        let keycode = xkb::Keycode::new(code + 8);
        let mut sym = self.state.key_get_one_sym(keycode);
        if sym.is_modifier_key() || sym.raw() == 0 {
            return None;
        }
        let mut composed = None;
        if let Some(c) = self.compose.as_mut()
            && c.feed(sym) == xkb::compose::FeedResult::Accepted
        {
            match c.status() {
                xkb::compose::Status::Composing => return None,
                xkb::compose::Status::Composed => {
                    composed = c.utf8();
                    sym = c.keysym().unwrap_or(sym);
                    c.reset();
                }
                xkb::compose::Status::Cancelled => {
                    c.reset();
                    return None;
                }
                xkb::compose::Status::Nothing => {}
            }
        }
        let mods = self.mods;
        let key = key_of(sym);
        // Only a plain (or shifted, or AltGr) key types; with Ctrl, Alt or Logo it's a shortcut.
        let text = if mods.ctrl || mods.alt || mods.logo {
            None
        } else {
            let t = composed.unwrap_or_else(|| self.state.key_get_utf8(keycode));
            (!t.is_empty() && !t.chars().all(char::is_control)).then_some(t)
        };
        Some((KeyEvent { key, mods, text, repeat: false }, self.keymap.key_repeats(keycode)))
    }
}

/// The key a keysym is: named, or the character it stands for.
fn key_of(sym: xkb::Keysym) -> Key {
    use xkb::Keysym as K;
    match sym {
        K::Return | K::KP_Enter => Key::Enter,
        K::Tab | K::ISO_Left_Tab => Key::Tab,
        K::BackSpace => Key::Backspace,
        K::Delete | K::KP_Delete => Key::Delete,
        K::Escape => Key::Escape,
        K::Left | K::KP_Left => Key::Left,
        K::Right | K::KP_Right => Key::Right,
        K::Up | K::KP_Up => Key::Up,
        K::Down | K::KP_Down => Key::Down,
        K::Home | K::KP_Home => Key::Home,
        K::End | K::KP_End => Key::End,
        K::Page_Up | K::KP_Page_Up => Key::PageUp,
        K::Page_Down | K::KP_Page_Down => Key::PageDown,
        K::Insert | K::KP_Insert => Key::Insert,
        _ => match char::from_u32(xkb::keysym_to_utf32(sym)) {
            Some(c) if c != '\0' && !c.is_control() => Key::Char(c),
            _ => Key::Other(sym.raw()),
        },
    }
}

/// The compose table of the user's locale (`LC_ALL`, `LC_CTYPE`, `LANG`, else "C").
pub(crate) fn locale_compose(ctx: &xkb::Context) -> Option<xkb::compose::Table> {
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(|v| std::env::var_os(v).filter(|l| !l.is_empty())).unwrap_or_else(|| "C".into());
    xkb::compose::Table::new_from_locale(ctx, &locale, xkb::compose::COMPILE_NO_FLAGS).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // evdev codes
    const A: u32 = 30;
    const E: u32 = 18;
    const APOSTROPHE: u32 = 40;
    const SHIFT: u32 = 42;
    const BACKSPACE: u32 = 14;
    const ENTER: u32 = 28;
    const LEFT: u32 = 105;
    const DELETE: u32 = 111;
    const INSERT: u32 = 110;

    /// The modifier masks of the us layout: shift 1, control 4.
    const SHIFT_MASK: u32 = 1;
    const CTRL_MASK: u32 = 4;

    #[test]
    fn a_letter_types_itself() {
        let mut k = Keyboard::from_names("us", "");
        let (ev, repeats) = k.press(A).unwrap();
        assert_eq!(ev, KeyEvent::typed("a"));
        assert!(repeats);
    }

    #[test]
    fn shift_types_the_capital() {
        let mut k = Keyboard::from_names("us", "");
        assert_eq!(k.modifiers(SHIFT_MASK, 0, 0, 0), Mods::SHIFT);
        let (ev, _) = k.press(A).unwrap();
        assert_eq!(ev, KeyEvent::typed("A").shift());
    }

    #[test]
    fn ctrl_gives_the_letter_and_no_text() {
        let mut k = Keyboard::from_names("us", "");
        k.modifiers(CTRL_MASK, 0, 0, 0);
        let (ev, _) = k.press(A).unwrap();
        assert!(ev.is(Key::Char('a'), Mods::CTRL), "{ev:?}");
        assert_eq!(ev.text, None);
    }

    #[test]
    fn named_keys_have_names() {
        let mut k = Keyboard::from_names("us", "");
        for (code, key) in [(BACKSPACE, Key::Backspace), (ENTER, Key::Enter), (LEFT, Key::Left), (DELETE, Key::Delete), (INSERT, Key::Insert)] {
            let (ev, _) = k.press(code).unwrap();
            assert_eq!(ev.key, key);
            assert_eq!(ev.text, None, "{key:?} types nothing");
        }
    }

    #[test]
    fn a_dead_key_composes_with_the_next() {
        let mut k = Keyboard::from_names("us", "intl");
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let table = xkb::compose::Table::new_from_buffer(&ctx, "<dead_acute> <e> : \"é\"\n", "C", xkb::compose::FORMAT_TEXT_V1, xkb::compose::COMPILE_NO_FLAGS).unwrap();
        k.set_compose(Some(table));
        assert_eq!(k.press(APOSTROPHE), None, "the dead key waits");
        let (ev, _) = k.press(E).unwrap();
        assert_eq!(ev.text.as_deref(), Some("é"));
    }

    #[test]
    fn modifiers_dont_type() {
        let mut k = Keyboard::from_names("us", "");
        assert_eq!(k.press(SHIFT), None);
    }
}
