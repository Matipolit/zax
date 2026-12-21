//! The Wayland side, spoken directly: one xdg-toplevel surface with server-side decorations,
//! fractional scaling through a viewport, the pointer, and frame callbacks that pace drawing.
//! The run loop sleeps in `poll` on the connection until an event or its next deadline.

use std::io::Write;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_callback, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_keyboard, wl_pointer, wl_region, wl_registry, wl_seat, wl_subcompositor, wl_subsurface, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::alpha_modifier::v1::client::{wp_alpha_modifier_surface_v1, wp_alpha_modifier_v1};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1};
use wayland_protocols::wp::pointer_gestures::zv1::client::{zwp_pointer_gesture_hold_v1, zwp_pointer_gestures_v1};
use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};
use wayland_protocols::wp::primary_selection::zv1::client::{zwp_primary_selection_device_manager_v1, zwp_primary_selection_device_v1, zwp_primary_selection_offer_v1, zwp_primary_selection_source_v1};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1;
use wayland_protocols::xdg::decoration::zv1::client::{zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1};
use wayland_protocols::xdg::shell::client::{xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base};

use crate::keys::{KeyEvent, Mods};
use crate::ui::{Align, DropKind, Dropped, NodeId, PopupInfo, Side};
use crate::xkb::Keyboard;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Pointer input, logical pixels.
#[derive(Clone, Debug)]
pub enum Input {
    /// The pointer came into one of our surfaces, at a position in it.
    Enter { surface: wayland_client::backend::ObjectId, x: f32, y: f32 },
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
    DragEnter { surface: wayland_client::backend::ObjectId, x: f32, y: f32, kind: Option<DropKind> },
    /// Where in the surface the drag is now.
    DragMotion(f32, f32),
    DragLeave,
    /// The drag was let go where it last was.
    Drop,
    /// What a drop held, read once `take_drop` took it.
    Dropped(Dropped),
}

/// A wheel's `axis` value per notch on KWin (libinput's click angle), for wheels that send no
/// `axis_value120`.
const KWIN_NOTCH: f32 = 15.0;

pub struct State {
    /// The size the compositor asked for, logical pixels; 0 lets us choose.
    pub configured_size: Option<(u32, u32)>,
    pub configured: bool,
    /// A configure arrived since the loop last looked.
    pub reconfigured: bool,
    /// The preferred scale, in 120ths.
    pub scale120: u32,
    pub rescaled: bool,
    pub close: bool,
    pub frame_pending: bool,
    pub input: Vec<Input>,
    /// Frames shown since the loop last looked: when each was committed, when it was shown,
    /// and the output's refresh period.
    pub presented: Vec<(Instant, Instant, Option<Duration>)>,
    /// The clock presentation times are on (`CLOCK_MONOTONIC` is 1).
    presentation_clock: Option<u32>,
    /// Vertical scrolling of the pointer frame being received: pixels, and wheel notches in
    /// 120ths (which, when present, win).
    /// Per axis: horizontal, vertical.
    axis: [f32; 2],
    axis120: [i32; 2],
    axis_time: u32,
    axis_stop: Option<u32>,
    /// The scroll source last said: it is sent with a frame's first scroll event, if at all.
    axis_source: Option<wl_pointer::AxisSource>,
    gestures: Option<zwp_pointer_gestures_v1::ZwpPointerGesturesV1>,
    cursor_shape: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    cursor_device: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    /// The serial of the pointer's last enter: setting its shape needs it.
    enter_serial: u32,
    /// The pointer entered, and its shape was set to the default.
    pub cursor_reset: bool,
    /// The serial of the latest key or button press: what the clipboard and a popup's grab ask.
    pub serial: u32,
    /// When the latest key or button event happened, the compositor's milliseconds.
    pub input_time: u32,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard_device: Option<wl_keyboard::WlKeyboard>,
    /// The keymap, once the compositor sent it.
    keyboard: Option<Keyboard>,
    /// What the clipboard holds now (another client's, or ours), with its types.
    selection_offer: Option<wl_data_offer::WlDataOffer>,
    /// What we put on the clipboard, until another client replaces it.
    copy_source: Option<wl_data_source::WlDataSource>,
    /// The primary selection (what was selected last, pasted with the middle button): what it
    /// holds now, and what we put there.
    primary_offer: Option<zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1>,
    primary_source: Option<zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1>,
    /// A drag over the window; and one let go, until the loop takes or refuses it.
    drag: Option<Drag>,
    dropped: Option<Drag>,
    /// The window's state, as the compositor's last configure said.
    pub fullscreen: bool,
    pub maximized: bool,
    /// What the compositor said of popups since the loop last looked.
    pub popup_events: Vec<(NodeId, PopupEvent)>,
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

/// A drag's offer, the serial of its entering, what of it views would take (its type, and what
/// that is), and whether we last said we'd take it.
struct Drag {
    offer: wl_data_offer::WlDataOffer,
    serial: u32,
    kind: Option<(&'static str, DropKind)>,
    accepted: Option<bool>,
}

/// A transfer from another client being read: the pipe's read end, what came so far, and what it
/// is for.
struct Reading {
    fd: OwnedFd,
    buf: Vec<u8>,
    what: ReadFor,
}

enum ReadFor {
    /// Text to paste (from the clipboard or the primary selection).
    Text,
    /// An image to paste, of this type.
    Image(String),
    /// A drop: its offer, finished once read.
    Drop(wl_data_offer::WlDataOffer, DropKind),
}

/// The types of text we offer and take, best first.
const TEXT_TYPES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
/// The types of image we take, best first.
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

pub struct Window {
    pub conn: Connection,
    pub queue: EventQueue<State>,
    pub qh: QueueHandle<State>,
    pub state: State,
    pub surface: wl_surface::WlSurface,
    viewport: Option<wp_viewport::WpViewport>,
    presentation: Option<wp_presentation::WpPresentation>,
    compositor: wl_compositor::WlCompositor,
    subcompositor: Option<wl_subcompositor::WlSubcompositor>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    alpha_modifier: Option<wp_alpha_modifier_v1::WpAlphaModifierV1>,
    xdg_surface: xdg_surface::XdgSurface,
    data_manager: Option<wl_data_device_manager::WlDataDeviceManager>,
    data_device: Option<wl_data_device::WlDataDevice>,
    primary_manager: Option<zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1>,
    primary_device: Option<zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1>,
    /// Pastes and drops being read, never waited for.
    reads: Vec<Reading>,
    wm_base: xdg_wm_base::XdgWmBase,
    seat: Option<wl_seat::WlSeat>,
    toplevel: xdg_toplevel::XdgToplevel,
    /// For taking the focus with a token another client gave (a tray's click, a launcher).
    activation: Option<xdg_activation_v1::XdgActivationV1>,
    _fractional: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    _decoration: Option<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1>,
}

impl Window {
    /// Opens the window and waits for its first configure.
    pub fn new(title: &str, app_id: &str) -> Result<Window> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=6, ())?;
        let wm_base: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ())?;
        let wm = wm_base.clone();
        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        toplevel.set_title(title.to_owned());
        toplevel.set_app_id(app_id.to_owned());

        let decoration = globals.bind::<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, _, _>(&qh, 1..=1, ()).ok().map(|m| {
            let d = m.get_toplevel_decoration(&toplevel, &qh, ());
            d.set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
            d
        });
        let viewporter = globals.bind::<wp_viewporter::WpViewporter, _, _>(&qh, 1..=1, ()).ok();
        let fractional_mgr = globals.bind::<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ()).ok();
        // Fractional scaling needs both: the scale to draw at, and the viewport to show the
        // larger buffer at the logical size.
        let (viewport, fractional) = match (&viewporter, fractional_mgr) {
            (Some(v), Some(f)) => (Some(v.get_viewport(&surface, &qh, ())), Some(f.get_fractional_scale(&surface, &qh, ()))),
            _ => (None, None),
        };
        // Layers: subsurfaces, faded by the compositor.
        let subcompositor = globals.bind::<wl_subcompositor::WlSubcompositor, _, _>(&qh, 1..=1, ()).ok();
        let alpha_modifier = globals.bind::<wp_alpha_modifier_v1::WpAlphaModifierV1, _, _>(&qh, 1..=1, ()).ok();
        // Version 8 for wheel notches in 120ths, and pointer frames that group a scroll's events.
        let seat: Option<wl_seat::WlSeat> = globals.bind(&qh, 1..=8, ()).ok();
        // The clipboard: a data device on the seat.
        let data_manager = globals.bind::<wl_data_device_manager::WlDataDeviceManager, _, _>(&qh, 1..=3, ()).ok();
        let data_device = match (&data_manager, &seat) {
            (Some(m), Some(seat)) => Some(m.get_data_device(seat, &qh, ())),
            _ => None,
        };
        // The primary selection: what was selected last, pasted with the middle button.
        let primary_manager = globals.bind::<zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1, _, _>(&qh, 1..=1, ()).ok();
        let primary_device = match (&primary_manager, &seat) {
            (Some(m), Some(seat)) => Some(m.get_device(seat, &qh, ())),
            _ => None,
        };
        let seat_for_grab = seat.clone();
        let cursor_shape = globals.bind::<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1, _, _>(&qh, 1..=1, ()).ok();
        // Version 3 for the hold gesture: fingers resting on the touchpad, which stop a fling.
        let gestures = globals.bind::<zwp_pointer_gestures_v1::ZwpPointerGesturesV1, _, _>(&qh, 3..=3, ()).ok();
        // When each frame actually reached the screen: animations are worked out for then.
        let presentation = globals.bind::<wp_presentation::WpPresentation, _, _>(&qh, 1..=2, ()).ok();
        let activation = globals.bind::<xdg_activation_v1::XdgActivationV1, _, _>(&qh, 1..=1, ()).ok();

        let mut state = State {
            configured_size: None,
            configured: false,
            reconfigured: false,
            scale120: 120,
            rescaled: false,
            close: false,
            frame_pending: false,
            input: Vec::new(),
            presented: Vec::new(),
            presentation_clock: None,
            axis: [0.0; 2],
            axis120: [0; 2],
            axis_time: 0,
            axis_stop: None,
            axis_source: None,
            gestures,
            cursor_shape,
            cursor_device: None,
            enter_serial: 0,
            cursor_reset: false,
            serial: 0,
            input_time: 0,
            pointer: None,
            keyboard_device: None,
            keyboard: None,
            selection_offer: None,
            copy_source: None,
            primary_offer: None,
            primary_source: None,
            drag: None,
            dropped: None,
            fullscreen: false,
            maximized: false,
            popup_events: Vec::new(),
        };
        surface.commit();
        while !state.configured {
            queue.blocking_dispatch(&mut state)?;
        }
        Ok(Window { conn, queue, qh, state, surface, viewport, presentation, compositor, subcompositor, viewporter, alpha_modifier, xdg_surface, data_manager, data_device, primary_manager, primary_device, reads: Vec::new(), wm_base: wm, seat: seat_for_grab, toplevel, activation, _fractional: fractional, _decoration: decoration })
    }

    /// Unmaps the window: no buffer, so the compositor shows nothing of it (its layers go with
    /// it). Nothing is to be drawn into it until `remap`.
    pub fn unmap(&mut self) {
        self.surface.attach(None, 0, 0);
        self.surface.commit();
        self.state.frame_pending = false;
        self.state.configured = false;
        let _ = self.queue.flush();
    }

    /// Maps it again: the first commit with no buffer, and its configure waited for; the next
    /// frame shows it.
    pub fn remap(&mut self) -> Result<()> {
        // A configure sent before the unmap reached the compositor (a resize, a focus change)
        // isn't the answer to this commit: take what is on its way first.
        self.queue.roundtrip(&mut self.state)?;
        self.state.configured = false;
        self.surface.commit();
        while !self.state.configured {
            self.queue.blocking_dispatch(&mut self.state)?;
        }
        Ok(())
    }

    /// Asks for the focus with `token` (an xdg-activation token).
    pub fn activate(&self, token: &str) {
        if let Some(a) = &self.activation {
            a.activate(token.to_owned(), &self.surface);
        }
    }

    /// Its title, as the window list and the title bar show it.
    pub fn set_title(&self, title: &str) {
        self.toplevel.set_title(title.to_owned());
    }

    /// Asks for it full screen, or back; the compositor's configure says what it became.
    pub fn set_fullscreen(&self, on: bool) {
        if on { self.toplevel.set_fullscreen(None) } else { self.toplevel.unset_fullscreen() }
    }

    /// Asks for it maximized, or back.
    pub fn set_maximized(&self, on: bool) {
        if on { self.toplevel.set_maximized() } else { self.toplevel.unset_maximized() }
    }

    pub fn display_ptr(&self) -> *mut std::ffi::c_void {
        self.conn.backend().display_ptr().cast()
    }

    pub fn surface_ptr(&self) -> *mut std::ffi::c_void {
        self.surface.id().as_ptr().cast()
    }

    pub fn scale(&self) -> f32 {
        if self.viewport.is_some() { self.state.scale120 as f32 / 120.0 } else { 1.0 }
    }

    /// Shows the buffer at `w`×`h` logical pixels; takes effect with the next commit (the
    /// driver's, at present).
    pub fn set_logical_size(&self, w: u32, h: u32) {
        if let Some(v) = &self.viewport {
            v.set_destination(w as i32, h as i32);
        }
        // The window is its own surface only: without this, the compositor counts its layers in,
        // and one moved partly outside would make the window larger.
        self.xdg_surface.set_window_geometry(0, 0, w as i32, h as i32);
    }

    /// A layer: a subsurface of the window, synced to it (its state shows with the window's next
    /// commit), taking no pointer input (which goes to the window), with a viewport to size and
    /// crop it, and an alpha modifier to fade it. `None` without subsurfaces or a viewporter.
    pub fn new_layer(&self) -> Option<LayerSurface> {
        let (sub, viewporter) = (self.subcompositor.as_ref()?, self.viewporter.as_ref()?);
        let surface = self.compositor.create_surface(&self.qh, ());
        let subsurface = sub.get_subsurface(&surface, &self.surface, &self.qh, ());
        subsurface.set_sync();
        let nothing = self.compositor.create_region(&self.qh, ());
        surface.set_input_region(Some(&nothing));
        nothing.destroy();
        let viewport = viewporter.get_viewport(&surface, &self.qh, ());
        let alpha = self.alpha_modifier.as_ref().map(|m| m.get_surface(&surface, &self.qh, ()));
        Some(LayerSurface { surface, subsurface, viewport, alpha, applied: None })
    }

    /// A popup's surface, placed by the compositor as `info` asks: committed without a buffer, to
    /// be drawn once it is configured (`PopupEvent::Ready`). `None` without a viewporter.
    pub fn new_popup(&self, info: &PopupInfo) -> Option<PopupSurface> {
        let viewporter = self.viewporter.as_ref()?;
        let surface = self.compositor.create_surface(&self.qh, ());
        let xdg = self.wm_base.get_xdg_surface(&surface, &self.qh, info.id);
        let positioner = self.positioner(info);
        let popup = xdg.get_popup(Some(&self.xdg_surface), &positioner, &self.qh, info.id);
        positioner.destroy();
        let viewport = viewporter.get_viewport(&surface, &self.qh, ());
        let alpha = self.alpha_modifier.as_ref().map(|m| m.get_surface(&surface, &self.qh, ()));
        let mut p = PopupSurface { surface, xdg, popup, viewport, alpha, info: *info, alpha_set: None };
        p.shape(self, info);
        if info.spec.grab
            && let Some(seat) = &self.seat
        {
            p.popup.grab(seat, self.state.serial);
        }
        p.surface.commit();
        Some(p)
    }

    /// Where a popup goes: beside its anchor, flipped to the other side or slid along if it
    /// doesn't fit. The gap is baked into the anchor rectangle along the popup's axis instead of
    /// `set_offset`, because Wayland's `FlipY`/`FlipX` does not invert the offset sign (which
    /// would otherwise push a flipped popup back over its anchor).
    fn positioner(&self, info: &PopupInfo) -> xdg_positioner::XdgPositioner {
        use xdg_positioner::{Anchor as A, ConstraintAdjustment as C, Gravity as G};
        let p = self.wm_base.create_positioner(&self.qh, ());
        let [x, y, w, h] = info.anchor;
        let w = w.max(1);
        let h = h.max(1);
        let gap = info.spec.gap.round() as i32;
        let (ax, ay, aw, ah) = match info.spec.side {
            Side::Below | Side::Above => (x, y - gap, w, (h + 2 * gap).max(1)),
            Side::Left | Side::Right => (x - gap, y, (w + 2 * gap).max(1), h),
        };
        p.set_anchor_rect(ax, ay, aw, ah);
        p.set_size(info.size.0.max(1), info.size.1.max(1));
        let (anchor, gravity, adjust) = match (info.spec.side, info.spec.align) {
            (Side::Below, Align::Start) => (A::BottomLeft, G::BottomRight, C::FlipY | C::SlideX | C::SlideY),
            (Side::Below, Align::Center) => (A::Bottom, G::Bottom, C::FlipY | C::SlideX | C::SlideY),
            (Side::Below, Align::End) => (A::BottomRight, G::BottomLeft, C::FlipY | C::SlideX | C::SlideY),
            (Side::Above, Align::Start) => (A::TopLeft, G::TopRight, C::FlipY | C::SlideX | C::SlideY),
            (Side::Above, Align::Center) => (A::Top, G::Top, C::FlipY | C::SlideX | C::SlideY),
            (Side::Above, Align::End) => (A::TopRight, G::TopLeft, C::FlipY | C::SlideX | C::SlideY),
            (Side::Right, Align::Start) => (A::TopRight, G::BottomRight, C::FlipX | C::SlideX | C::SlideY),
            (Side::Right, Align::Center) => (A::Right, G::Right, C::FlipX | C::SlideX | C::SlideY),
            (Side::Right, Align::End) => (A::BottomRight, G::TopRight, C::FlipX | C::SlideX | C::SlideY),
            (Side::Left, Align::Start) => (A::TopLeft, G::BottomLeft, C::FlipX | C::SlideX | C::SlideY),
            (Side::Left, Align::Center) => (A::Left, G::Left, C::FlipX | C::SlideX | C::SlideY),
            (Side::Left, Align::End) => (A::BottomLeft, G::TopLeft, C::FlipX | C::SlideX | C::SlideY),
        };
        // At a point (a context menu), it flips to the other side either way, as menus do.
        let adjust = if info.spec.point { C::FlipX | C::FlipY | C::SlideX | C::SlideY } else { adjust };
        p.set_anchor(anchor);
        p.set_gravity(gravity);
        p.set_offset(0, 0);
        p.set_constraint_adjustment(adjust);
        p
    }

    /// Asks the compositor to place a popup again (its size or its anchor's box changed).
    pub fn reposition_popup(&self, p: &mut PopupSurface, info: &PopupInfo) {
        if p.popup.version() >= 3 {
            let positioner = self.positioner(info);
            p.popup.reposition(&positioner, 0);
            positioner.destroy();
        }
        p.shape(self, info);
        p.surface.commit();
    }

    /// Sets the pointer's shape over the window, if the compositor lets apps choose it.
    pub fn set_cursor(&self, shape: crate::ui::CursorShape) {
        use crate::ui::CursorShape as C;
        use wp_cursor_shape_device_v1::Shape;
        let shape = match shape {
            C::Default => Shape::Default,
            C::Pointer => Shape::Pointer,
            C::Text => Shape::Text,
            C::Grab => Shape::Grab,
            C::Grabbing => Shape::Grabbing,
            C::NotAllowed => Shape::NotAllowed,
            C::ColResize => Shape::ColResize,
            C::RowResize => Shape::RowResize,
            C::EwResize => Shape::EwResize,
            C::NsResize => Shape::NsResize,
            C::Move => Shape::Move,
            C::Crosshair => Shape::Crosshair,
            C::ZoomIn => Shape::ZoomIn,
            C::ZoomOut => Shape::ZoomOut,
        };
        if let Some(d) = &self.state.cursor_device {
            d.set_shape(self.state.enter_serial, shape);
        }
    }

    /// Puts `text` on the clipboard, as of the latest key or button press.
    pub fn set_clipboard(&mut self, text: String) {
        let (Some(manager), Some(device)) = (&self.data_manager, &self.data_device) else { return };
        let source = manager.create_data_source(&self.qh, Arc::<str>::from(text));
        for t in TEXT_TYPES {
            source.offer(t.to_owned());
        }
        device.set_selection(Some(&source), self.state.serial);
        if let Some(old) = self.state.copy_source.replace(source) {
            old.destroy();
        }
    }

    /// Puts `text` in the primary selection (what a middle click pastes), as of the latest key or
    /// button press.
    pub fn set_primary(&mut self, text: String) {
        let (Some(manager), Some(device)) = (&self.primary_manager, &self.primary_device) else { return };
        let source = manager.create_source(&self.qh, Arc::<str>::from(text));
        for t in TEXT_TYPES {
            source.offer(t.to_owned());
        }
        device.set_selection(Some(&source), self.state.serial);
        if let Some(old) = self.state.primary_source.replace(source) {
            old.destroy();
        }
    }

    /// Asks for the clipboard's text, or with `images` its image when it has no text: it comes as
    /// `Input::Paste` or `Input::PasteImage` once read, without the loop ever waiting for it. A
    /// paste asked for while one is read replaces it.
    pub fn request_paste(&mut self, images: bool) {
        let Some(offer) = self.state.selection_offer.clone() else { return };
        let types = offer.data::<Mutex<Vec<String>>>().map(|t| t.lock().unwrap().clone()).unwrap_or_default();
        let has = |t: &&&str| types.iter().any(|x| x == **t);
        // What is copied with words (spreadsheet cells come with a picture of them) is pasted as
        // words: an image only when the clipboard has no text.
        let text = TEXT_TYPES.iter().find(has);
        let image = images.then(|| IMAGE_TYPES.iter().find(has)).flatten().filter(|_| text.is_none());
        let Some(mime) = image.or(text) else { return };
        let what = match image {
            Some(t) => ReadFor::Image((*t).to_owned()),
            None => ReadFor::Text,
        };
        self.read_from(|fd| offer.receive((*mime).to_owned(), fd), what);
    }

    /// Asks for the primary selection's text: it comes as `Input::Paste` once read. It replaces
    /// a paste being read, as `request_paste` does.
    pub fn request_primary_paste(&mut self) {
        let Some(offer) = self.state.primary_offer.clone() else { return };
        let types = offer.data::<Mutex<Vec<String>>>().map(|t| t.lock().unwrap().clone()).unwrap_or_default();
        let Some(mime) = TEXT_TYPES.iter().find(|t| types.iter().any(|x| x == **t)) else { return };
        self.read_from(|fd| offer.receive((*mime).to_owned(), fd), ReadFor::Text);
    }

    /// Whether the drag over the window would be taken where it is: told to its source (which
    /// shows it), when that changes.
    pub fn drag_accept(&mut self, take: bool) {
        let Some(d) = self.state.drag.as_mut() else { return };
        let take = take && d.kind.is_some();
        if d.accepted == Some(take) {
            return;
        }
        d.accepted = Some(take);
        d.offer.accept(d.serial, d.kind.filter(|_| take).map(|(mime, _)| mime.to_owned()));
    }

    /// The drag let go: with `take`, what it holds is read (`Input::Dropped` once read); else it
    /// is refused.
    pub fn take_drop(&mut self, take: bool) {
        let Some(d) = self.state.dropped.take() else { return };
        match d.kind.filter(|_| take && d.accepted == Some(true)) {
            Some((mime, kind)) => {
                let offer = d.offer.clone();
                self.read_from(|fd| offer.receive(mime.to_owned(), fd), ReadFor::Drop(d.offer, kind));
            }
            None => d.offer.destroy(),
        }
    }

    /// Starts reading what `receive` asks another client to write into a pipe: the loop polls it
    /// and reads what has come, never waiting. A paste replaces a paste being read.
    fn read_from(&mut self, receive: impl FnOnce(BorrowedFd), what: ReadFor) {
        let Ok((read, write)) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC) else { return };
        // Only our end is non-blocking: the other client writes as it likes.
        if rustix::io::ioctl_fionbio(&read, true).is_err() {
            return;
        }
        receive(write.as_fd());
        // The request holds its own copy of the write end, sent at the next flush.
        let _ = self.conn.flush();
        drop(write);
        if !matches!(what, ReadFor::Drop(..)) {
            self.reads.retain(|r| matches!(r.what, ReadFor::Drop(..)));
        }
        self.reads.push(Reading { fd: read, buf: Vec::new(), what });
    }

    /// Reads what the `i`th transfer's pipe has; at its end, what it held as input.
    fn read_pipe(&mut self, i: usize) {
        let mut chunk = [0u8; 16384];
        loop {
            let r = &mut self.reads[i];
            match rustix::io::read(&r.fd, &mut chunk) {
                Ok(0) => {
                    let r = self.reads.remove(i);
                    let input = match r.what {
                        ReadFor::Text => Input::Paste(String::from_utf8_lossy(&r.buf).into_owned()),
                        ReadFor::Image(mime) => Input::PasteImage(mime, r.buf),
                        ReadFor::Drop(offer, kind) => {
                            if offer.version() >= 3 {
                                offer.finish();
                            }
                            offer.destroy();
                            Input::Dropped(Dropped::read(kind, &r.buf))
                        }
                    };
                    self.state.input.push(input);
                    return;
                }
                Ok(n) => r.buf.extend_from_slice(&chunk[..n]),
                Err(rustix::io::Errno::AGAIN) => return,
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => {
                    if let ReadFor::Drop(offer, _) = self.reads.remove(i).what {
                        offer.destroy();
                    }
                    return;
                }
            }
        }
    }

    /// Commits the window without a new buffer: for frames where only layers moved or changed.
    pub fn commit(&self) {
        self.surface.commit();
    }

    /// Asks for a frame callback, committed by the next present.
    /// One callback outstanding at a time: a frame drawn while one is (input, drawn at once)
    /// rides on it, which the compositor sends when it next wants a frame.
    pub fn request_frame(&mut self) {
        if !self.state.frame_pending {
            self.surface.frame(&self.qh, ());
            self.state.frame_pending = true;
        }
    }

    /// Asks when the next commit (`committed`, the present about to happen) reaches the screen.
    pub fn request_presentation(&mut self, committed: Instant) {
        if let Some(p) = &self.presentation {
            p.feedback(&self.surface, &self.qh, committed);
        }
    }

    /// Handles what has arrived, then sleeps until more does or `timeout` passes.
    pub fn wait(&mut self, timeout: Option<Duration>) -> Result<()> {
        // Events another reader took off the socket for us (the Vulkan driver reads it while
        // presenting): a click that came during the last frame is here, not on the socket, and
        // nothing would wake the poll for it. Handled now, without sleeping.
        if self.queue.dispatch_pending(&mut self.state)? > 0 {
            self.queue.flush()?;
            return Ok(());
        }
        self.queue.flush()?;
        if let Some(guard) = self.queue.prepare_read() {
            let ts = timeout.map(|t| rustix::time::Timespec { tv_sec: t.as_secs() as i64, tv_nsec: t.subsec_nanos() as i64 });
            let fd = guard.connection_fd();
            // Woken by another thread's message too (`mail.rs`): its handlers run in the update.
            let (ready, wayland, reads) = crate::mail::with_wake_fd(|wake| {
                let mut fds = vec![rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN), rustix::event::PollFd::new(&wake, rustix::event::PollFlags::IN)];
                fds.extend(self.reads.iter().map(|r| rustix::event::PollFd::new(&r.fd, rustix::event::PollFlags::IN)));
                // Something already sent: no sleeping.
                let ts = if crate::mail::woken() { Some(rustix::time::Timespec { tv_sec: 0, tv_nsec: 0 }) } else { ts };
                let ready = match rustix::event::poll(&mut fds, ts.as_ref()) {
                    Ok(n) => n,
                    Err(rustix::io::Errno::INTR) => 0,
                    Err(e) => return Err(e),
                };
                if !fds[1].revents().is_empty() {
                    crate::mail::clear_wake();
                }
                Ok((ready, fds[0].revents(), fds[2..].iter().map(|f| !f.revents().is_empty()).collect::<Vec<bool>>()))
            })?;
            if ready > 0 && !wayland.is_empty() {
                guard.read()?;
            } else {
                drop(guard);
            }
            // From the last: reading one to its end removes it.
            for i in (0..reads.len()).rev() {
                if reads[i] {
                    self.read_pipe(i);
                }
            }
        }
        self.queue.dispatch_pending(&mut self.state)?;
        Ok(())
    }
}

fn axis_index(axis: wl_pointer::Axis) -> usize {
    if axis == wl_pointer::Axis::HorizontalScroll { 0 } else { 1 }
}

impl State {
    /// The scrolling a pointer frame carried, as input: a touchpad's push or lift, a wheel's
    /// notches, or a plain jump.
    fn flush_axis(&mut self) {
        let ([dx, dy], [dx120, dy120], time) = (self.axis, self.axis120, self.axis_time);
        let moved = dx != 0.0 || dy != 0.0;
        match self.axis_source {
            Some(wl_pointer::AxisSource::Finger) => {
                if moved {
                    self.input.push(Input::ScrollFinger { dx, dy, time });
                }
                if let Some(time) = self.axis_stop {
                    self.input.push(Input::ScrollStop { time });
                }
            }
            Some(wl_pointer::AxisSource::Wheel | wl_pointer::AxisSource::WheelTilt) => {
                let notches = |v120: i32, v: f32| if v120 != 0 { v120 as f32 / 120.0 } else { v / KWIN_NOTCH };
                let (nx, ny) = (notches(dx120, dx), notches(dy120, dy));
                if nx != 0.0 || ny != 0.0 {
                    self.input.push(Input::ScrollWheel { nx, ny });
                }
            }
            _ => {
                if moved {
                    self.input.push(Input::ScrollJump { dx, dy });
                }
            }
        }
        self.axis = [0.0; 2];
        self.axis120 = [0; 2];
        self.axis_stop = None;
    }
}

/// A popup's surface: its card and the margin around it, the card being its window geometry.
pub struct PopupSurface {
    pub surface: wl_surface::WlSurface,
    xdg: xdg_surface::XdgSurface,
    popup: xdg_popup::XdgPopup,
    viewport: wp_viewport::WpViewport,
    alpha: Option<wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1>,
    /// What it was made or last placed for.
    pub info: PopupInfo,
    alpha_set: Option<f32>,
}

impl PopupSurface {
    pub fn ptr(&self) -> *mut std::ffi::c_void {
        self.surface.id().as_ptr().cast()
    }

    /// Its geometry (the card within the margin), input region (the card, or nothing for a
    /// tooltip) and size, as `info` says.
    fn shape(&mut self, win: &Window, info: &PopupInfo) {
        let (m, (w, h)) = (info.margin, info.size);
        self.xdg.set_window_geometry(m, m, w.max(1), h.max(1));
        let region = win.compositor.create_region(&win.qh, ());
        if info.spec.input {
            region.add(m, m, w, h);
        }
        self.surface.set_input_region(Some(&region));
        region.destroy();
        self.viewport.set_destination((w + 2 * m).max(1), (h + 2 * m).max(1));
        self.info = *info;
    }

    /// Its opacity, if it changed; returns whether it did (then it needs a commit).
    pub fn set_alpha(&mut self, alpha: f32) -> bool {
        if self.alpha_set == Some(alpha) {
            return false;
        }
        self.alpha_set = Some(alpha);
        if let Some(a) = &self.alpha {
            a.set_multiplier((alpha.clamp(0.0, 1.0) as f64 * u32::MAX as f64) as u32);
        }
        true
    }

    pub fn commit(&self) {
        self.surface.commit();
    }

    pub fn destroy(self) {
        if let Some(a) = self.alpha {
            a.destroy();
        }
        self.viewport.destroy();
        self.popup.destroy();
        self.xdg.destroy();
        self.surface.destroy();
    }
}

/// A layer's surface.
pub struct LayerSurface {
    pub surface: wl_surface::WlSurface,
    subsurface: wl_subsurface::WlSubsurface,
    viewport: wp_viewport::WpViewport,
    alpha: Option<wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1>,
    /// What was last set, so that unchanged state isn't sent again.
    applied: Option<LayerPlacement>,
}

/// Where a layer is, what of its buffer shows, and how opaque it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerPlacement {
    pub position: (i32, i32),
    pub size: (i32, i32),
    pub source: Option<(f64, f64, f64, f64)>,
    pub alpha: f32,
}

impl LayerSurface {
    pub fn ptr(&self) -> *mut std::ffi::c_void {
        self.surface.id().as_ptr().cast()
    }

    /// Sets where it is (above `below`), what shows, and how opaque, if changed. The position and
    /// stacking show with the window's next commit, the rest with this surface's (which, synced,
    /// also waits for the window's). Returns whether its own state changed (then it needs a
    /// commit, if no buffer is presented to it).
    pub fn apply(&mut self, p: LayerPlacement, below: &wl_surface::WlSurface) -> bool {
        self.subsurface.place_above(below);
        if self.applied.is_none_or(|a| a.position != p.position) {
            self.subsurface.set_position(p.position.0, p.position.1);
        }
        let own_changed = self.applied.is_none_or(|a| a.size != p.size || a.source != p.source || a.alpha != p.alpha);
        if own_changed {
            self.viewport.set_destination(p.size.0.max(1), p.size.1.max(1));
            match p.source {
                Some((x, y, w, h)) => self.viewport.set_source(x, y, w, h),
                None => self.viewport.set_source(-1.0, -1.0, -1.0, -1.0),
            }
            if let Some(a) = &self.alpha {
                a.set_multiplier((p.alpha.clamp(0.0, 1.0) as f64 * u32::MAX as f64) as u32);
            }
        }
        self.applied = Some(p);
        own_changed
    }

    pub fn commit(&self) {
        self.surface.commit();
    }

    pub fn destroy(self) {
        if let Some(a) = self.alpha {
            a.destroy();
        }
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(_: &mut Self, wm: &xdg_wm_base::XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(state: &mut Self, s: &xdg_surface::XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = event {
            s.ack_configure(serial);
            state.configured = true;
            state.reconfigured = true;
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, NodeId> for State {
    fn event(state: &mut Self, s: &xdg_surface::XdgSurface, event: xdg_surface::Event, id: &NodeId, _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = event {
            s.ack_configure(serial);
            state.popup_events.push((*id, PopupEvent::Ready));
        }
    }
}

impl Dispatch<xdg_popup::XdgPopup, NodeId> for State {
    fn event(state: &mut Self, _: &xdg_popup::XdgPopup, event: xdg_popup::Event, id: &NodeId, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            xdg_popup::Event::Configure { x, y, .. } => state.popup_events.push((*id, PopupEvent::Configure(x, y))),
            xdg_popup::Event::PopupDone => state.popup_events.push((*id, PopupEvent::Done)),
            _ => {}
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(state: &mut Self, _: &xdg_toplevel::XdgToplevel, event: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            xdg_toplevel::Event::Configure { width, height, states } => {
                state.configured_size = Some((width.max(0) as u32, height.max(0) as u32));
                let has = |s: xdg_toplevel::State| states.chunks_exact(4).any(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]) == s as u32);
                state.fullscreen = has(xdg_toplevel::State::Fullscreen);
                state.maximized = has(xdg_toplevel::State::Maximized);
            }
            xdg_toplevel::Event::Close => state.close = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn event(state: &mut Self, _: &wl_callback::WlCallback, event: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_callback::Event::Done { .. } = event {
            state.frame_pending = false;
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for State {
    fn event(state: &mut Self, _: &wp_fractional_scale_v1::WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && scale != state.scale120
        {
            state.scale120 = scale;
            state.rescaled = true;
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(state: &mut Self, seat: &wl_seat::WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = event {
            if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                let pointer = seat.get_pointer(qh, ());
                if let Some(g) = &state.gestures {
                    g.get_hold_gesture(&pointer, qh, ());
                }
                state.pointer = Some(pointer);
            }
            if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard_device.is_none() {
                state.keyboard_device = Some(seat.get_keyboard(qh, ()));
            }
        }
    }
}

impl Dispatch<wp_presentation::WpPresentation, ()> for State {
    fn event(state: &mut Self, _: &wp_presentation::WpPresentation, event: wp_presentation::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            state.presentation_clock = Some(clk_id);
        }
    }
}

impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, Instant> for State {
    fn event(state: &mut Self, _: &wp_presentation_feedback::WpPresentationFeedback, event: wp_presentation_feedback::Event, committed: &Instant, _: &Connection, _: &QueueHandle<Self>) {
        if let wp_presentation_feedback::Event::Presented { tv_sec_hi, tv_sec_lo, tv_nsec, refresh, .. } = event
            && let Some(shown) = state.presentation_clock.and_then(|clock| to_instant(clock, ((tv_sec_hi as u64) << 32) | tv_sec_lo as u64, tv_nsec))
        {
            let refresh = (refresh > 0).then(|| Duration::from_nanos(refresh as u64));
            state.presented.push((*committed, shown, refresh));
        }
    }
}

/// A presentation timestamp as an `Instant`, which on Linux is `CLOCK_MONOTONIC` too: through
/// the distance from the clock's now.
fn to_instant(clock: u32, secs: u64, nanos: u32) -> Option<Instant> {
    if clock != 1 {
        return None;
    }
    let (now, ts) = (Instant::now(), rustix::time::clock_gettime(rustix::time::ClockId::Monotonic));
    let then = Duration::new(secs, nanos);
    let at = Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32);
    Some(if then <= at { now.checked_sub(at - then)? } else { now + (then - at) })
}

impl Dispatch<zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1, ()> for State {
    fn event(state: &mut Self, _: &zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1, event: zwp_pointer_gesture_hold_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            // One or two fingers resting: the start of a scroll, or a touch to stop one.
            zwp_pointer_gesture_hold_v1::Event::Begin { fingers, .. } if fingers <= 2 => state.input.push(Input::HoldBegin),
            zwp_pointer_gesture_hold_v1::Event::End { cancelled, .. } => state.input.push(Input::HoldEnd { cancelled: cancelled != 0 }),
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(state: &mut Self, pointer: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            wl_pointer::Event::Enter { serial, surface, surface_x, surface_y } => {
                if state.cursor_device.is_none()
                    && let Some(m) = &state.cursor_shape
                {
                    state.cursor_device = Some(m.get_pointer(pointer, qh, ()));
                }
                if let Some(d) = &state.cursor_device {
                    d.set_shape(serial, wp_cursor_shape_device_v1::Shape::Default);
                }
                state.enter_serial = serial;
                state.cursor_reset = true;
                state.input.push(Input::Enter { surface: surface.id(), x: surface_x as f32, y: surface_y as f32 });
            }
            wl_pointer::Event::Leave { .. } => state.input.push(Input::Leave),
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => state.input.push(Input::Motion(surface_x as f32, surface_y as f32)),
            wl_pointer::Event::Button { button, state: WEnum::Value(s), serial, time } => {
                // A press or a release (a click lands on it) is waited for.
                state.input_time = time;
                if s == wl_pointer::ButtonState::Pressed {
                    state.serial = serial;
                }
                state.input.push(if s == wl_pointer::ButtonState::Pressed { Input::Press(button) } else { Input::Release(button) });
            }
            wl_pointer::Event::AxisSource { axis_source: WEnum::Value(source) } => state.axis_source = Some(source),
            // Either axis's stop ends the gesture (a second stop finds it ended: KWin before
            // Plasma 6 sent them in frames of their own).
            wl_pointer::Event::AxisStop { time, .. } => {
                state.axis_stop = Some(time);
                if pointer.version() < 5 {
                    state.flush_axis();
                }
            }
            wl_pointer::Event::Axis { time, axis: WEnum::Value(axis), value } => {
                state.axis[axis_index(axis)] += value as f32;
                state.axis_time = time;
                if pointer.version() < 5 {
                    state.flush_axis();
                }
            }
            wl_pointer::Event::AxisValue120 { axis: WEnum::Value(axis), value120 } => {
                state.axis120[axis_index(axis)] += value120;
            }
            wl_pointer::Event::Frame => state.flush_axis(),
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(state: &mut Self, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                state.keyboard = Keyboard::from_fd(fd, size);
            }
            wl_keyboard::Event::Enter { .. } => state.input.push(Input::KeyboardFocus(true)),
            wl_keyboard::Event::Leave { .. } => state.input.push(Input::KeyboardFocus(false)),
            wl_keyboard::Event::Key { serial, key, state: WEnum::Value(s), time } => {
                if s == wl_keyboard::KeyState::Pressed {
                    state.input_time = time;
                    state.serial = serial;
                    if let Some((event, repeats)) = state.keyboard.as_mut().and_then(|k| k.press(key)) {
                        state.input.push(Input::Key { code: key, event, repeats });
                    }
                } else {
                    state.input.push(Input::KeyRelease(key));
                }
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(k) = state.keyboard.as_mut() {
                    let mods = k.modifiers(mods_depressed, mods_latched, mods_locked, group);
                    state.input.push(Input::Modifiers(mods));
                }
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => state.input.push(Input::RepeatInfo { rate: rate.max(0) as u32, delay: delay.max(0) as u32 }),
            _ => {}
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
    fn event(state: &mut Self, _: &wl_data_device::WlDataDevice, event: wl_data_device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_device::Event::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut state.selection_offer, id) {
                    old.destroy();
                }
            }
            wl_data_device::Event::Enter { serial, surface, x, y, id } => {
                if let Some(old) = state.drag.take() {
                    old.offer.destroy();
                }
                let kind = id.as_ref().and_then(drop_type);
                if let Some(offer) = id {
                    // Copied, never moved: the file manager keeps its files.
                    if offer.version() >= 3 {
                        offer.set_actions(wl_data_device_manager::DndAction::Copy, wl_data_device_manager::DndAction::Copy);
                    }
                    state.drag = Some(Drag { offer, serial, kind, accepted: None });
                }
                state.input.push(Input::DragEnter { surface: surface.id(), x: x as f32, y: y as f32, kind: kind.map(|k| k.1) });
            }
            wl_data_device::Event::Motion { x, y, .. } => state.input.push(Input::DragMotion(x as f32, y as f32)),
            wl_data_device::Event::Leave => {
                if let Some(old) = state.drag.take() {
                    old.offer.destroy();
                }
                state.input.push(Input::DragLeave);
            }
            // The offer stays until the loop takes or refuses the drop (a leave follows).
            wl_data_device::Event::Drop => {
                if let Some(old) = std::mem::replace(&mut state.dropped, state.drag.take()) {
                    old.offer.destroy();
                }
                state.input.push(Input::Drop);
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, Mutex::new(Vec::new())),
    ]);
}

impl Dispatch<wl_data_offer::WlDataOffer, Mutex<Vec<String>>> for State {
    fn event(_: &mut Self, _: &wl_data_offer::WlDataOffer, event: wl_data_offer::Event, types: &Mutex<Vec<String>>, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            types.lock().unwrap().push(mime_type);
        }
    }
}

/// What views would take of what a drag offers: a list of files or links first, else text.
fn drop_type(offer: &wl_data_offer::WlDataOffer) -> Option<(&'static str, DropKind)> {
    let types = offer.data::<Mutex<Vec<String>>>()?.lock().unwrap();
    let has = |t: &str| types.iter().any(|x| x == t);
    if has("text/uri-list") {
        return Some(("text/uri-list", DropKind::Uris));
    }
    TEXT_TYPES.into_iter().find(|t| has(t)).map(|t| (t, DropKind::Text))
}

impl Dispatch<zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, ()> for State {
    fn event(state: &mut Self, _: &zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, event: zwp_primary_selection_device_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let zwp_primary_selection_device_v1::Event::Selection { id } = event
            && let Some(old) = std::mem::replace(&mut state.primary_offer, id)
        {
            old.destroy();
        }
    }

    wayland_client::event_created_child!(State, zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, Mutex::new(Vec::new())),
    ]);
}

impl Dispatch<zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, Mutex<Vec<String>>> for State {
    fn event(_: &mut Self, _: &zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, event: zwp_primary_selection_offer_v1::Event, types: &Mutex<Vec<String>>, _: &Connection, _: &QueueHandle<Self>) {
        if let zwp_primary_selection_offer_v1::Event::Offer { mime_type } = event {
            types.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1, Arc<str>> for State {
    fn event(state: &mut Self, source: &zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1, event: zwp_primary_selection_source_v1::Event, text: &Arc<str>, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            // As the clipboard's: from a thread of its own.
            zwp_primary_selection_source_v1::Event::Send { fd, .. } => {
                let text = text.clone();
                std::thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(text.as_bytes());
                });
            }
            zwp_primary_selection_source_v1::Event::Cancelled => {
                if state.primary_source.as_ref() == Some(source) {
                    state.primary_source = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, Arc<str>> for State {
    fn event(state: &mut Self, source: &wl_data_source::WlDataSource, event: wl_data_source::Event, text: &Arc<str>, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            // Written from a thread of its own: a slow reader never holds the loop.
            wl_data_source::Event::Send { fd, .. } => {
                let text = text.clone();
                std::thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(text.as_bytes());
                });
            }
            wl_data_source::Event::Cancelled => {
                if state.copy_source.as_ref() == Some(source) {
                    state.copy_source = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore xdg_activation_v1::XdgActivationV1);
delegate_noop!(State: ignore wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(State: ignore zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1);
delegate_noop!(State: ignore xdg_positioner::XdgPositioner);
delegate_noop!(State: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(State: ignore wl_subsurface::WlSubsurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wp_alpha_modifier_v1::WpAlphaModifierV1);
delegate_noop!(State: ignore wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1);
delegate_noop!(State: ignore zwp_pointer_gestures_v1::ZwpPointerGesturesV1);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(State: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(State: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
delegate_noop!(State: ignore zxdg_decoration_manager_v1::ZxdgDecorationManagerV1);
delegate_noop!(State: ignore zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1);
