//! What the run loop (`app`) and the window system agree on. The loop names nothing of Wayland's:
//! it works with the types here and with a `Window`, its `LayerSurface`s and `PopupSurface`s,
//! which the window system's module provides. Which module that is, is settled when zax is
//! compiled: there is one, called directly.

use crate::keys::{KeyEvent, Mods};
use crate::ui::{DropKind, Dropped, NodeId};

pub(crate) use crate::wayland::{LayerSurface, PopupSurface, Window};

/// One of our surfaces, as input names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceId {
    Window,
    Popup(NodeId),
    /// A layer's: it takes no input.
    Layer,
}

/// What happened to the window, positions in logical pixels.
#[derive(Clone, Debug)]
pub enum Input {
    /// The pointer came into one of our surfaces, at a position in it.
    Enter { surface: SurfaceId, x: f32, y: f32 },
    /// A position in the surface the pointer is in.
    Motion(f32, f32),
    Leave,
    Press(u32),
    Release(u32),
    /// Touchpad fingers moved the content by `dx`, `dy` logical pixels (right and down when
    /// positive) at the compositor's `time` (ms).
    ScrollFinger { dx: f32, dy: f32, time: u32 },
    /// The fingers lifted (`axis_stop`).
    ScrollStop { time: u32 },
    /// A wheel turned (or tilted, sideways): by how many notches (fractions from a
    /// high-resolution wheel), right and down when positive.
    ScrollWheel { nx: f32, ny: f32 },
    /// Scrolling with no gesture to it (a trackpoint, or a source not said): moved at once.
    ScrollJump { dx: f32, dy: f32 },
    /// Fingers touched the touchpad, or lifted from it (`cancelled`: they went on to scroll).
    HoldBegin,
    HoldEnd { cancelled: bool },
    /// A key pressed (`code`: the keyboard's), as the keymap reads it, and whether it repeats.
    Key { code: u32, event: KeyEvent, repeats: bool },
    KeyRelease(u32),
    Modifiers(Mods),
    /// The window gained or lost the keyboard.
    KeyboardFocus(bool),
    /// How held keys repeat: per second (0: never), after how many ms.
    RepeatInfo { rate: u32, delay: u32 },
    /// The clipboard's text, asked for by `request_paste`.
    Paste(String),
    /// An image off the clipboard, asked for by `request_paste`: its type and bytes.
    PasteImage(String, Vec<u8>),
    /// A drag came over one of our surfaces, at a position in it: what it holds that views
    /// take (`None`: nothing they take).
    DragEnter { surface: SurfaceId, x: f32, y: f32, kind: Option<DropKind> },
    /// Where in the surface the drag is now.
    DragMotion(f32, f32),
    DragLeave,
    /// The drag was let go where it last was.
    Drop,
    /// What a drop held, read once `take_drop` took it.
    Dropped(Dropped),
}

/// What the compositor says of a popup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PopupEvent {
    /// Its card is at `x`, `y` (the window's logical pixels).
    Configure(i32, i32),
    /// Configured and acknowledged: it may be drawn.
    Ready,
    /// Dismissed: a click outside it, while it held the grab.
    Done,
}

/// Where a layer is, what of its buffer shows, and how opaque it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerPlacement {
    pub position: (i32, i32),
    pub size: (i32, i32),
    pub source: Option<(f64, f64, f64, f64)>,
    pub alpha: f32,
}
