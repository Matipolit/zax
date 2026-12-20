//! The run loop. It sleeps in `poll` on the Wayland connection with no timeout unless a timer
//! is due, draws only when something is damaged, and at most once per frame callback: while a
//! frame is pending, timers wait too, so a hidden window (which gets no frame callbacks) wakes
//! for nothing but input.
//!
//! Each iteration: input becomes hover, press and click handling; due timers run; effects
//! flush; layout runs if anything layout-class changed; then, if anything is damaged, a frame.
//! `Driver` holds that sequence apart from Wayland and Vulkan, so tests run it headless.
//!
//! `ZAX_STATS=1` prints a line per frame; `ZAX_DEBUG_DAMAGE=1` tints what each frame redrew
//! for a moment (which costs the frames that erase the tint). For measuring:
//! `ZAX_REDRAW=full` draws every frame whole, and `ZAX_NO_INCREMENTAL=1` tells the compositor
//! nothing of the damage.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::clock::FrameClock;
use crate::damage::{DamageHistory, Region};
use crate::geom::Rect;
use crate::reactive::{self, Scope};
use crate::render::{Batch, FrameDraw, Gpu, Instance, Target};
use crate::keys::{Key, KeyEvent, KeyHandler, Mods};
use crate::ui::{CursorShape, MouseButton, NodeId, Ui, Wheel};
use crate::theme::Theme;
use crate::view::{Cx, View};
use crate::wayland::{Input, LayerPlacement, LayerSurface, PopupEvent, PopupSurface, Window};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const OVERLAY_TIME: Duration = Duration::from_millis(250);

pub struct Options {
    pub title: String,
    pub app_id: String,
    /// The size to open at, logical pixels, unless the compositor says otherwise.
    pub size: (u32, u32),
    pub theme: Theme,
}

impl Default for Options {
    fn default() -> Options {
        Options { title: "zax".into(), app_id: "zax".into(), size: (800, 600), theme: Theme::plasma() }
    }
}

/// The UI and the order things happen in, apart from the window: input in, timers, effects,
/// layout, and the damage that comes out.
pub struct Driver {
    pub ui: Rc<RefCell<Ui>>,
    scope: Scope,
    pointer: (f32, f32),
    /// The key held that repeats, and how keys repeat: per second (0: never), after what delay.
    repeat: Option<Repeat>,
    repeat_rate: (u32, Duration),
    /// The last press: when, where, and which click in a row it was.
    last_press: Option<(Instant, (f32, f32), u8)>,
    /// The type scale's sizes and line heights, for the design lint.
    type_sizes: Vec<(f32, f32)>,
    /// How far a wheel notch scrolls, logical pixels (the theme's).
    wheel_step: f32,
}

/// Presses this close in time make a double (or triple) click.
const MULTI_CLICK: Duration = Duration::from_millis(400);

/// A held key, sent again every `period` from `next` on.
struct Repeat {
    code: u32,
    event: KeyEvent,
    next: Instant,
    period: Duration,
}

impl Driver {
    /// Builds the view, then flushes and lays it out.
    pub fn new<V: View>(scale: f32, size: (u32, u32), theme: Theme, build: impl FnOnce(&mut Cx) -> V) -> Driver {
        Driver::new_erased(scale, size, theme, Box::new(|cx: &mut Cx| build(cx).build(cx)))
    }

    /// `new`, not generic: compiled once, not in every app.
    fn new_erased(scale: f32, size: (u32, u32), theme: Theme, build: Box<dyn FnOnce(&mut Cx) -> NodeId + '_>) -> Driver {
        let ts = theme.type_scale;
        let wheel_step = theme.wheel_step;
        let type_sizes = [ts.caption, ts.small, ts.body, ts.title, ts.heading].iter().map(|t| (t.size, t.line)).collect();
        let ui = Rc::new(RefCell::new(Ui::new(scale, size)));
        crate::motion::set_reduced(theme.reduced_motion);
        {
            let mut ui = ui.borrow_mut();
            ui.background = theme.canvas;
            ui.focus_ring = theme.focus_ring;
            let thumb = |a: f32| [theme.text[0], theme.text[1], theme.text[2], a];
            ui.thumb_colors = (thumb(0.28), thumb(0.5));
        }
        let scope = reactive::root().child();
        let mut cx = Cx::new(ui.clone(), Rc::new(theme));
        scope.run(|| {
            // Until told otherwise, the window has the keyboard.
            ui.borrow_mut().set_window_active_signal(reactive::signal(true));
            ui.borrow_mut().set_window_shown_signal(reactive::signal(true));
            ui.borrow_mut().set_window_modes_signals(reactive::signal(false), reactive::signal(false));
            ui.borrow_mut().set_text_focus_signal(reactive::signal(false));
            let root = build(&mut cx);
            ui.borrow_mut().set_root(root);
        });
        let mut driver = Driver { ui, scope, pointer: (0.0, 0.0), repeat: None, repeat_rate: (25, Duration::from_millis(600)), last_press: None, type_sizes, wheel_step };
        driver.update();
        driver.ui.borrow_mut().damage_all();
        driver
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        self.ui.borrow_mut().pointer_move(x, y);
        self.run_calls();
    }

    /// Runs the handlers the input queued (a drag's, another button's), each in its scope.
    fn run_calls(&mut self) {
        let calls = self.ui.borrow_mut().take_calls();
        for (scope, call) in calls {
            if scope.is_alive() {
                scope.run(call);
            }
        }
    }

    /// The pointer is in a popup's surface (`None`: the window's); positions stay the window's.
    pub fn pointer_surface(&mut self, surface: Option<NodeId>) {
        self.ui.borrow_mut().set_pointer_surface(surface);
    }

    /// The compositor dismissed a popup (a click outside it): its view closes it.
    pub fn popup_dismissed(&mut self, id: NodeId) {
        self.ui.borrow_mut().popup_dismissed(id);
    }

    pub fn pointer_leave(&mut self) {
        self.ui.borrow_mut().pointer_leave();
    }

    pub fn press(&mut self) {
        self.press_at(Instant::now());
    }

    /// A press at `now`: one close in time and place to the last counts as its second click (or
    /// third; a fourth starts again).
    pub fn press_at(&mut self, now: Instant) {
        let (x, y) = self.pointer;
        let clicks = match self.last_press {
            Some((at, (px, py), n)) if now.saturating_duration_since(at) <= MULTI_CLICK && (px - x).abs() <= 4.0 && (py - y).abs() <= 4.0 => n % 3 + 1,
            _ => 1,
        };
        self.last_press = Some((now, (x, y), clicks));
        self.ui.borrow_mut().press_n(x, y, clicks);
        self.run_calls();
    }

    /// A release; a click runs its handler, in the scope that made it.
    pub fn release(&mut self) {
        let (x, y) = self.pointer;
        let dragged = self.ui.borrow().dragging();
        let click = self.ui.borrow_mut().release(x, y);
        if dragged {
            // The drag had the pointer: what is under it now is hovered again.
            self.ui.borrow_mut().pointer_move(x, y);
        }
        self.run_calls();
        if let Some((handler, scope)) = click
            && scope.is_alive()
        {
            scope.run(|| (handler.borrow_mut())());
        }
    }

    /// A middle press where the pointer is: on a field, the primary selection is pasted at that
    /// point (`wants_primary_paste`, then `paste`). Returns whether it was on one.
    pub fn middle_press(&mut self) -> bool {
        let (x, y) = self.pointer;
        self.ui.borrow_mut().middle_press(x, y)
    }

    /// A drag from another window came over this one at `x`, `y`, holding `kind` (`None`: nothing
    /// a view takes). Returns whether a view there takes it.
    pub fn drag_enter(&mut self, x: f32, y: f32, kind: Option<crate::ui::DropKind>) -> bool {
        self.ui.borrow_mut().drag_enter(x, y, kind)
    }

    /// The drag moved to `x`, `y`: whether a view there takes it.
    pub fn drag_motion(&mut self, x: f32, y: f32) -> bool {
        self.ui.borrow_mut().drop_drag_move(x, y)
    }

    pub fn drag_leave(&mut self) {
        self.ui.borrow_mut().drag_leave();
    }

    /// The drag was let go: whether a view takes it. What it held, once read, goes to `dropped`.
    pub fn drag_drop(&mut self) -> bool {
        self.ui.borrow_mut().drag_drop()
    }

    /// What the last drop held, to the view it was let go on.
    pub fn dropped(&mut self, d: crate::ui::Dropped) {
        let target = self.ui.borrow_mut().take_drop_handler();
        if let Some((handler, scope)) = target {
            scope.run(|| (handler.borrow_mut())(d));
        }
    }

    /// A button pressed: the primary as `press`; the others to the views that take them
    /// (`on_secondary_click`, `context_menu`, `on_middle_click`).
    pub fn press_button(&mut self, button: MouseButton) {
        if button == MouseButton::Primary {
            return self.press();
        }
        let (x, y) = self.pointer;
        self.ui.borrow_mut().press_other(x, y, button);
        self.run_calls();
    }

    /// A button released: the primary as `release`; another clicks what it was pressed on, if
    /// still over it.
    pub fn release_button(&mut self, button: MouseButton) {
        if button == MouseButton::Primary {
            return self.release();
        }
        let (x, y) = self.pointer;
        self.ui.borrow_mut().release_other(x, y, button);
        self.run_calls();
    }

    /// Offers the wheel to the views under the pointer that take it (`ViewExt::on_wheel`),
    /// nearest first: whether one took it.
    fn offer_wheel(&mut self, dx: f32, dy: f32, notches: (f32, f32), touchpad: bool) -> bool {
        let (x, y) = self.pointer;
        let (hooks, mods) = {
            let ui = self.ui.borrow();
            (ui.wheel_hooks(x, y), ui.mods())
        };
        hooks.into_iter().any(|(handler, scope, (ox, oy))| {
            let wheel = Wheel { dx, dy, notches, touchpad, x: x - ox, y: y - oy, mods };
            scope.is_alive() && scope.run(|| (handler.borrow_mut())(wheel))
        })
    }

    /// Scrolls the scroll area under the pointer by `dy` logical pixels, at once.
    pub fn scroll(&mut self, dy: f32) -> bool {
        self.scroll_jump(0.0, dy)
    }

    /// Scrolls the scroll areas under the pointer by `dx`, `dy`, at once.
    pub fn scroll_jump(&mut self, dx: f32, dy: f32) -> bool {
        if self.offer_wheel(dx, dy, (0.0, 0.0), false) {
            return true;
        }
        let (x, y) = self.pointer;
        self.ui.borrow_mut().scroll_at(x, y, dx, dy)
    }

    /// Touchpad fingers push the content under the pointer by `dy` at `time` (ms).
    pub fn scroll_finger(&mut self, dy: f32, time: u32) {
        self.scroll_finger_xy(0.0, dy, time);
    }

    /// Touchpad fingers push the content under the pointer by `dx`, `dy` at `time` (ms).
    pub fn scroll_finger_xy(&mut self, dx: f32, dy: f32, time: u32) {
        if self.offer_wheel(dx, dy, (0.0, 0.0), true) {
            return;
        }
        let (x, y) = self.pointer;
        self.ui.borrow_mut().scroll_finger(x, y, dx, dy, time);
    }

    /// The fingers lift: a fling, or a spring back.
    pub fn scroll_stop(&mut self, time: u32, now: Instant) {
        self.ui.borrow_mut().scroll_finger_end(time, now);
    }

    /// A wheel's `dy`: a glide.
    pub fn scroll_wheel(&mut self, dy: f32, now: Instant) -> bool {
        self.scroll_wheel_xy(0.0, dy, now)
    }

    /// A wheel's `dx`, `dy` logical pixels (a tilting wheel scrolls sideways), as notches of the
    /// theme's `wheel_step`: see `wheel`.
    pub fn scroll_wheel_xy(&mut self, dx: f32, dy: f32, now: Instant) -> bool {
        let step = self.wheel_step;
        self.wheel_px(dx, dy, (dx / step, dy / step), now)
    }

    /// A wheel turned by `nx`, `ny` notches (fractions from a high-resolution wheel), each the
    /// theme's `wheel_step`. Offered first to the views under the pointer that take the wheel;
    /// else a scroll area glides. Alt swaps the axes (the wheel scrolls sideways); Ctrl or
    /// Shift scroll a page a notch.
    pub fn wheel(&mut self, nx: f32, ny: f32, now: Instant) -> bool {
        let step = self.wheel_step;
        self.wheel_px(nx * step, ny * step, (nx, ny), now)
    }

    fn wheel_px(&mut self, dx: f32, dy: f32, notches: (f32, f32), now: Instant) -> bool {
        if self.offer_wheel(dx, dy, notches, false) {
            return true;
        }
        let (x, y) = self.pointer;
        let mods = self.ui.borrow().mods();
        let ((dx, dy), (nx, ny)) = if mods.alt { ((dy, dx), (notches.1, notches.0)) } else { ((dx, dy), notches) };
        if mods.ctrl || mods.shift {
            self.ui.borrow_mut().scroll_wheel_pages(x, y, nx, ny, now)
        } else {
            self.ui.borrow_mut().scroll_wheel(x, y, dx, dy, now)
        }
    }

    /// Fingers touch the touchpad: what coasts stops.
    pub fn hold(&mut self, now: Instant) {
        self.ui.borrow_mut().scroll_hold(now);
    }

    /// The fingers lift without scrolling.
    pub fn hold_end(&mut self, now: Instant) {
        self.ui.borrow_mut().scroll_hold_end(now);
    }

    /// Moves what animates (scroll areas, animated values) to where it is at `now`, the time
    /// the frame will be shown.
    pub fn animate(&mut self, now: Instant) {
        self.ui.borrow_mut().tick(now);
        reactive::run_frame_tasks(now);
    }

    /// Whether something moves on its own, so that frames are wanted.
    /// The pointer's look where it last moved.
    pub fn cursor(&self) -> CursorShape {
        self.ui.borrow().cursor()
    }

    pub fn animating(&self) -> bool {
        self.ui.borrow().animating() || reactive::frames_wanted()
    }

    /// Runs the timers due at `now`, and the held key's repeat if due. Returns how many ran.
    pub fn run_timers(&mut self, now: Instant) -> usize {
        let mut n = reactive::run_timers(now);
        if let Some(r) = self.repeat.as_mut()
            && r.next <= now
        {
            // Late (frames held the timers back): the next repeat a period from now, no burst.
            r.next += r.period;
            if r.next <= now {
                r.next = now + r.period;
            }
            let event = r.event.clone();
            self.key(&event);
            n += 1;
        }
        n
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        [reactive::next_deadline(), self.next_key_repeat()].into_iter().flatten().min()
    }

    /// When the held key repeats next, if one is held and repeats.
    pub fn next_key_repeat(&self) -> Option<Instant> {
        self.repeat.as_ref().map(|r| r.next)
    }

    // Keys.

    /// A key, to the focused view, then the views around it from the nearest out, then the
    /// window's handlers; the first that handles it ends it. Returns whether one did.
    pub fn key(&mut self, ev: &KeyEvent) -> bool {
        // An open menu has the keyboard: Escape closes it before anything else hears it.
        if ev.is(Key::Escape, Mods::NONE) && self.ui.borrow_mut().dismiss_grabbing_popup() {
            return true;
        }
        let run = |list: &[(KeyHandler, Scope)]| list.iter().any(|(h, s)| s.is_alive() && s.run(|| (h.borrow_mut())(ev)));
        // Its keys, and nothing else's: the focus stays where it was meanwhile.
        let grab = self.ui.borrow().grab_keys();
        if let Some(menu) = grab {
            return run(&menu);
        }
        let (own, up, window) = self.ui.borrow_mut().key_route();
        if run(&own) {
            return true;
        }
        // The focused text's own keys (selecting, editing) come after its handlers, which may
        // take a key first (Enter to send).
        let edited = self.ui.borrow_mut().edit_key(ev);
        if edited {
            return true;
        }
        // Tab moves the focus; Space or Enter clicks the button (or row) Tab came to.
        if self.ui.borrow_mut().tab_key(ev) {
            return true;
        }
        let click = self.ui.borrow().focus_activation(ev);
        if let Some((h, s)) = click {
            s.run(|| (h.borrow_mut())());
            return true;
        }
        run(&up) || run(&window)
    }

    /// A key pressed (`code`: the keyboard's, to match its release): sent, and if it `repeats`,
    /// sent again while held, at the rate `set_key_repeat` gave.
    pub fn key_down(&mut self, code: u32, ev: KeyEvent, repeats: bool, now: Instant) -> bool {
        let handled = self.key(&ev);
        let (rate, delay) = self.repeat_rate;
        if repeats && rate > 0 {
            let period = Duration::from_secs(1) / rate;
            self.repeat = Some(Repeat { code, event: KeyEvent { repeat: true, ..ev }, next: now + delay, period });
        }
        handled
    }

    /// A key released: it stops repeating.
    pub fn key_up(&mut self, code: u32) {
        if self.repeat.as_ref().is_some_and(|r| r.code == code) {
            self.repeat = None;
        }
    }

    /// How held keys repeat: `rate` times a second (0: never) after `delay`.
    pub fn set_key_repeat(&mut self, rate: u32, delay: Duration) {
        self.repeat_rate = (rate, delay);
        if rate == 0 {
            self.repeat = None;
        }
    }

    /// The window gained or lost the keyboard: without it nothing repeats, and no caret blinks.
    pub fn keyboard_focus(&mut self, on: bool) {
        if !on {
            self.repeat = None;
        }
        let active = self.ui.borrow().window_active();
        if let Some(s) = active {
            s.set(on);
        }
    }

    /// What breaks the design's rules in the window and its popups (see `ui::lint`).
    pub fn design_lint(&self) -> Vec<String> {
        self.ui.borrow().design_lint(&self.type_sizes)
    }

    /// Text copied since the last call, for the clipboard.
    pub fn take_copy(&mut self) -> Option<String> {
        self.ui.borrow_mut().take_copy()
    }

    /// Whether a paste was asked for since the last call: the clipboard's text then goes to
    /// `paste`.
    pub fn wants_paste(&mut self) -> bool {
        self.ui.borrow_mut().take_paste_request()
    }

    /// The clipboard's text, into the focused editor.
    pub fn paste(&mut self, text: &str) {
        self.ui.borrow_mut().paste(text);
    }

    /// Text selected since the last call, for the primary selection.
    pub fn take_primary(&mut self) -> Option<String> {
        self.ui.borrow_mut().take_primary()
    }

    /// Whether a paste of the primary selection was asked for since the last call: its text then
    /// goes to `paste`.
    pub fn wants_primary_paste(&mut self) -> bool {
        self.ui.borrow_mut().take_primary_paste_request()
    }

    /// Whether what has the focus takes an image pasted (`ViewExt::on_paste_image`): then an
    /// image on the clipboard is asked for before its text.
    pub fn paste_takes_images(&self) -> bool {
        self.ui.borrow().image_paste_target().is_some()
    }

    /// An image off the clipboard, to what takes it: its type and bytes.
    pub fn paste_image(&mut self, mime: &str, bytes: Vec<u8>) {
        let target = self.ui.borrow().image_paste_target();
        if let Some((handler, scope)) = target {
            scope.run(|| (handler.borrow_mut())(mime, bytes));
        }
    }

    /// The modifiers held.
    pub fn modifiers(&mut self, mods: Mods) {
        self.ui.borrow_mut().set_mods(mods);
    }

    /// Reruns what changes marked, then lays out what moved; again if laying out changed what
    /// effects read (a spinner scrolled into view starts in the same iteration, not at the
    /// next input).
    pub fn update(&mut self) {
        // What other threads sent, first: its handlers' changes go through this update.
        crate::mail::deliver();
        let mut passes = 0;
        loop {
            reactive::flush();
            self.ui.borrow_mut().layout();
            passes += 1;
            // Rows come near the view are made, then laid out (each pass makes only rows near the
            // view, so this ends).
            let wanted = self.ui.borrow_mut().take_wanted_rows();
            let made = !wanted.is_empty();
            for build in wanted {
                build();
            }
            if !made && (!reactive::pending() || passes >= 4) {
                break;
            }
        }
        self.ui.borrow_mut().finish_select_all();
    }

    /// The compositor asks to close the window: whether to (the app's close handler decides;
    /// without one, yes).
    pub fn close_requested(&mut self) -> bool {
        let handler = self.ui.borrow().close_handler();
        match handler {
            Some((h, scope)) => scope.run(|| (h.borrow_mut())()),
            None => true,
        }
    }

    /// What the app asked of the window since the last call.
    pub fn take_window_requests(&mut self) -> Vec<crate::ui::WindowRequest> {
        self.ui.borrow_mut().take_window_requests()
    }

    /// The oldest screenshot asked for was written (or not): its asker is told.
    pub fn screenshot_taken(&mut self, result: std::io::Result<()>) {
        let done = self.ui.borrow_mut().take_shot_done();
        if let Some((f, scope)) = done
            && scope.is_alive()
        {
            scope.run(|| f(result));
        }
    }

    /// The compositor says whether the window is full screen, and maximized.
    pub fn window_modes(&mut self, fullscreen: bool, maximized: bool) {
        let modes = self.ui.borrow().window_modes();
        if let Some((f, m)) = modes {
            f.set(fullscreen);
            m.set(maximized);
        }
    }

    /// What the run loop does once the window shows: finds, on a thread of its own, the fonts
    /// that symbols and emoji fall back to, so that the first text needing one doesn't wait.
    pub fn warm_fallbacks(&self, families: Vec<String>) {
        self.ui.borrow().text.warm_fallbacks(families);
    }

    pub fn resize(&mut self, scale: f32, size: (u32, u32)) {
        self.ui.borrow_mut().resize(scale, size);
        self.update();
    }

    /// Takes the window's damage and builds what the run loop would draw for it, without
    /// drawing: for measuring and tests.
    pub fn paint(&mut self) -> PaintStats {
        let mut ui = self.ui.borrow_mut();
        let damage = ui.take_damage();
        let batches = ui.batches(&damage);
        PaintStats { rects: batches.len(), instances: batches.iter().map(|b| b.instances.len()).sum(), area: damage.area() }
    }
}

/// What `Driver::paint` built: damage rectangles, instances in them, damaged physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaintStats {
    pub rects: usize,
    pub instances: usize,
    pub area: i64,
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.scope.dispose();
        reactive::flush();
    }
}

#[derive(Default)]
struct Stats {
    enabled: bool,
    frames: u64,
    full: u64,
    painted: i64,
    presented: i64,
    window: i64,
}

/// A surface's swapchain and what its images hold.
struct Painted {
    target: Target,
    history: DamageHistory,
}

/// What a frame drew into a surface.
struct Drawn {
    image: u32,
    age: u64,
    full: bool,
    painted: Region,
    presented: bool,
}

impl Painted {
    fn new(gpu: &Gpu, mut target: Target, size: (u32, u32)) -> Result<Painted> {
        target.resize(gpu, size.0, size.1)?;
        let history = DamageHistory::new(target.image_count());
        Ok(Painted { target, history })
    }

    fn resize(&mut self, gpu: &Gpu, size: (u32, u32)) -> Result<()> {
        self.target.resize(gpu, size.0, size.1)?;
        self.history.reset(self.target.image_count());
        Ok(())
    }

    /// Draws a frame whose damage is `damage` (plus what the image acquired lacks), with the
    /// primitives `batches` gives for a region, and presents it with that damage.
    fn frame(&mut self, gpu: &Gpu, damage: &Region, force_full: bool, background: [f32; 4], batches: impl Fn(&Region) -> Vec<Batch>, textures: impl FnOnce() -> crate::images::TextureWork) -> Result<Drawn> {
        let image = loop {
            match self.target.acquire(gpu)? {
                Some(i) => break i,
                None => {
                    let e = self.target.extent;
                    self.resize(gpu, (e.width, e.height))?;
                }
            }
        };
        let whole = Rect::new(0, 0, self.target.extent.width as i32, self.target.extent.height as i32);
        let age = self.history.age(image as usize);
        let mut repaint = self.history.begin(image as usize, damage);
        if force_full {
            repaint = None;
        }
        let full = repaint.is_none();
        let painted = repaint.unwrap_or_else(|| Region::from_rect(whole));
        let batches = batches(&painted);
        // Painting gave the pictures it drew textures: made (and the unused freed) first.
        let textures = textures();
        let presented = self.target.draw(gpu, &FrameDraw { image, full, batches: &batches, background, present_damage: Some(damage.rects()), textures: &textures })?;
        if !presented {
            let e = self.target.extent;
            self.resize(gpu, (e.width, e.height))?;
        }
        Ok(Drawn { image, age, full, painted, presented })
    }
}

/// A layer's surface and its swapchain.
struct Layer {
    surface: LayerSurface,
    painted: Option<Painted>,
    buffer: (u32, u32),
}

/// A popup's surface, its swapchain once it is configured, and whether it is.
struct PopupWin {
    surface: PopupSurface,
    painted: Option<Painted>,
    buffer: (u32, u32),
    ready: bool,
}

/// A present mode's name as Vulkan spells it (ash's `Debug`, without compiling ash's `Debug` for
/// every Vulkan type).
fn present_mode_name(mode: ash::vk::PresentModeKHR) -> &'static str {
    use ash::vk::PresentModeKHR as M;
    match mode {
        M::MAILBOX => "MAILBOX",
        M::FIFO => "FIFO",
        M::FIFO_RELAXED => "FIFO_RELAXED",
        M::IMMEDIATE => "IMMEDIATE",
        _ => "another present mode",
    }
}

/// Whether another thread sent something since the loop last looked.
#[cfg(test)]
pub(crate) fn woken() -> bool {
    crate::mail::woken()
}

/// Opens a window showing what `build` makes, and runs until it's closed.
pub fn run<V: View>(options: Options, build: impl FnOnce(&mut Cx) -> V) -> Result<()> {
    run_erased(options, Box::new(|cx: &mut Cx| build(cx).build(cx)))
}

/// `run`, not generic: the event loop is compiled once, not in every app.
fn run_erased(options: Options, build: Box<dyn FnOnce(&mut Cx) -> NodeId + '_>) -> Result<()> {
    // When each step of starting was done, for `ZAX_STATS`.
    let started = Instant::now();
    let families = vec![options.theme.ui_font.clone(), options.theme.mono_font.clone()];
    crate::text::preload_fonts(families.clone());
    let mut win = Window::new(&options.title, &options.app_id)?;
    let connected = started.elapsed();
    let mut logical = choose_size(win.state.configured_size, options.size);
    let mut scale = win.scale();
    win.state.reconfigured = false;
    win.state.rescaled = false;

    let (mut gpu, target) = unsafe { Gpu::new(win.display_ptr(), win.surface_ptr())? };
    let mut main = Painted::new(&gpu, target, physical(logical, scale))?;
    win.set_logical_size(logical.0, logical.1);
    let extent = main.target.extent;
    let gpu_ready = started.elapsed();
    let mut driver = Driver::new_erased(scale, (extent.width, extent.height), options.theme, build);
    let built = started.elapsed();
    // The keyboard comes with the compositor's enter.
    driver.keyboard_focus(false);
    let mut layers: HashMap<NodeId, Layer> = HashMap::new();
    let mut popups: HashMap<NodeId, PopupWin> = HashMap::new();
    // The popup the pointer is in (`None`: the window): positions come relative to its surface.
    let mut pointer_in: Option<NodeId> = None;
    // Whether the window has shown a frame: before, the compositor doesn't know where it is, and
    // places popups against nothing (KWin flips them for no reason).
    let mut window_shown = false;
    // ZAX_LINT=1: the design lint's findings, each once.
    let lint = std::env::var_os("ZAX_LINT").is_some();
    let mut linted: std::collections::HashSet<String> = std::collections::HashSet::new();

    let debug_damage = std::env::var_os("ZAX_DEBUG_DAMAGE").is_some();
    // For measuring what partial redraw saves: every frame drawn whole, its damage still told.
    let force_full = std::env::var("ZAX_REDRAW").is_ok_and(|v| v == "full");
    let mut overlays: Vec<(Rect, Instant)> = Vec::new();
    let mut last_cursor: Option<CursorShape> = None;
    let mut clock = FrameClock::default();
    let mut stats = Stats { enabled: std::env::var_os("ZAX_STATS").is_some(), ..Stats::default() };
    if stats.enabled {
        eprintln!(
            "zax: {} on {}, {} with {} images, incremental present {}, {}x{} at scale {}",
            options.title,
            gpu.device_name,
            present_mode_name(main.target.present_mode),
            main.target.image_count(),
            gpu.incremental_present,
            extent.width,
            extent.height,
            scale
        );
    }

    // Input that a person waits to see (a key, a click, a paste): its frame is drawn at once, even
    // with a frame callback pending; with mailbox presentation the compositor shows the newest
    // buffer at its next refresh, so the wait for the callback would only add up to a refresh.
    // ZAX_STATS=1 also says how long each such input took to reach the screen.
    // ZAX_PACED_INPUT=1 waits for the callback as everything else does, for comparing.
    // Under FIFO a present while a frame is queued can block: there, input waits too.
    let paced_input = std::env::var_os("ZAX_PACED_INPUT").is_some() || main.target.present_mode != ash::vk::PresentModeKHR::MAILBOX;
    let mut in_flight: Vec<(Instant, Instant)> = Vec::new();
    let mut waited_on: Option<Instant> = None;
    // Whether the window is mapped (`WindowControl::hide` unmaps it); and a token to ask for the
    // focus with once a frame shows: from the launcher that started us, or a later `show`.
    let mut mapped = true;
    // The token is used once; it stays in the environment (other threads may be reading it, and
    // a used token does nothing).
    let mut activate_with: Option<String> = std::env::var("XDG_ACTIVATION_TOKEN").ok().filter(|t| !t.is_empty());
    loop {
        let mut urgent = false;
        for input in std::mem::take(&mut win.state.input) {
            if matches!(input, Input::Key { .. } | Input::Press(_) | Input::Release(_) | Input::Paste(_)) {
                urgent = true;
                // When it happened, by the compositor's clock (CLOCK_MONOTONIC milliseconds).
                let at = event_instant(win.state.input_time);
                waited_on = Some(waited_on.map_or(at, |w: Instant| w.min(at)));
            }
            match input {
                Input::Enter { surface, x, y } => {
                    pointer_in = popups.iter().find(|(_, p)| wayland_client::Proxy::id(&p.surface.surface) == surface).map(|(id, _)| *id);
                    driver.pointer_surface(pointer_in);
                    let o = pointer_in.map_or((0.0, 0.0), |p| driver.ui.borrow().popup_origin(p));
                    driver.pointer_move(x + o.0, y + o.1);
                }
                Input::Motion(x, y) => {
                    let o = pointer_in.map_or((0.0, 0.0), |p| driver.ui.borrow().popup_origin(p));
                    driver.pointer_move(x + o.0, y + o.1);
                }
                Input::Leave => driver.pointer_leave(),
                Input::Press(code) => {
                    // A middle press on a field pastes the primary selection there; elsewhere it
                    // goes to the views that take the middle button.
                    match MouseButton::from_code(code) {
                        Some(MouseButton::Middle) if driver.middle_press() => {}
                        Some(b) => driver.press_button(b),
                        None => {}
                    }
                }
                Input::Release(code) => {
                    if let Some(b) = MouseButton::from_code(code) {
                        driver.release_button(b);
                    }
                }
                Input::ScrollFinger { dx, dy, time } => driver.scroll_finger_xy(dx, dy, time),
                Input::ScrollStop { time } => driver.scroll_stop(time, Instant::now()),
                Input::ScrollWheel { nx, ny } => {
                    driver.wheel(nx, ny, Instant::now());
                }
                Input::ScrollJump { dx, dy } => {
                    driver.scroll_jump(dx, dy);
                }
                Input::HoldBegin => driver.hold(Instant::now()),
                // Cancelled: the fingers went on to scroll, and the scroll's own lift ends it.
                Input::HoldEnd { cancelled: false } => driver.hold_end(Instant::now()),
                Input::HoldEnd { cancelled: true } => {}
                Input::Key { code, event, repeats } => {
                    driver.key_down(code, event, repeats, Instant::now());
                }
                Input::KeyRelease(code) => driver.key_up(code),
                Input::Modifiers(mods) => driver.modifiers(mods),
                Input::KeyboardFocus(on) => driver.keyboard_focus(on),
                Input::RepeatInfo { rate, delay } => driver.set_key_repeat(rate, Duration::from_millis(delay as u64)),
                Input::Paste(text) => driver.paste(&text),
                Input::PasteImage(mime, bytes) => driver.paste_image(&mime, bytes),
                // A drag from another window: taken by the view under it that takes drops, over
                // the window's own surface only.
                Input::DragEnter { surface, x, y, kind } => {
                    let kind = kind.filter(|_| surface == wayland_client::Proxy::id(&win.surface));
                    let take = driver.drag_enter(x, y, kind);
                    win.drag_accept(take);
                }
                Input::DragMotion(x, y) => {
                    let take = driver.drag_motion(x, y);
                    win.drag_accept(take);
                }
                Input::DragLeave => driver.drag_leave(),
                Input::Drop => {
                    let take = driver.drag_drop();
                    win.take_drop(take);
                }
                Input::Dropped(d) => driver.dropped(d),
            }
        }
        if let Some(text) = driver.take_copy() {
            win.set_clipboard(text);
        }
        if driver.wants_paste() {
            win.request_paste(driver.paste_takes_images());
        }
        if let Some(text) = driver.take_primary() {
            win.set_primary(text);
        }
        if driver.wants_primary_paste() {
            win.request_primary_paste();
        }
        for (id, event) in std::mem::take(&mut win.state.popup_events) {
            match event {
                PopupEvent::Configure(x, y) => driver.ui.borrow_mut().popup_configured(id, x, y),
                PopupEvent::Ready => {
                    if let Some(p) = popups.get_mut(&id) {
                        p.ready = true;
                    }
                }
                PopupEvent::Done => {
                    // Unmapped by the compositor: nothing more is drawn into it until it goes.
                    if let Some(p) = popups.get_mut(&id) {
                        p.ready = false;
                    }
                    driver.popup_dismissed(id);
                }
            }
        }
        // A close request: the app's handler decides (it may hide to a tray instead).
        if std::mem::take(&mut win.state.close) && driver.close_requested() {
            break;
        }
        // Entering, the pointer took the default shape.
        if std::mem::take(&mut win.state.cursor_reset) {
            last_cursor = Some(CursorShape::Default);
        }
        if let Some(shape) = cursor_change(&mut last_cursor, driver.cursor()) {
            win.set_cursor(shape);
        }
        if win.state.reconfigured || win.state.rescaled {
            win.state.reconfigured = false;
            win.state.rescaled = false;
            driver.window_modes(win.state.fullscreen, win.state.maximized);
            let new_logical = choose_size(win.state.configured_size, logical);
            let new_scale = win.scale();
            if new_logical != logical || new_scale != scale {
                if stats.enabled {
                    eprintln!("zax: now {}x{} at scale {} (was {}x{} at {})", new_logical.0, new_logical.1, new_scale, logical.0, logical.1, scale);
                }
                logical = new_logical;
                scale = new_scale;
                main.resize(&gpu, physical(logical, scale))?;
                win.set_logical_size(logical.0, logical.1);
                let e = main.target.extent;
                driver.resize(scale, (e.width, e.height));
            }
        }

        for (committed, shown, refresh) in std::mem::take(&mut win.state.presented) {
            if let Some(k) = in_flight.iter().position(|(c, _)| *c == committed) {
                let (_, input) = in_flight.swap_remove(k);
                if stats.enabled {
                    eprintln!(
                        "zax: input to screen {:.1} ms (input to commit {:.1} ms)",
                        shown.saturating_duration_since(input).as_secs_f64() * 1000.0,
                        committed.saturating_duration_since(input).as_secs_f64() * 1000.0
                    );
                }
            }
            clock.presented(committed, shown, refresh);
        }
        let now = Instant::now();
        let mut erase = Region::new();
        if !win.state.frame_pending {
            driver.run_timers(now);
            // Animations step once per frame callback, to where they will be when this frame is
            // on the screen.
            driver.animate(clock.predict(now));
            overlays.retain(|&(r, until)| {
                if until <= now {
                    erase.add(r);
                    false
                } else {
                    true
                }
            });
        }

        driver.update();
        // What handlers asked of the window, in this turn (a timer's, a click's, another
        // thread's): done before drawing, and before the loop sleeps.
        let mut quit = false;
        for request in driver.take_window_requests() {
            match request {
                crate::ui::WindowRequest::Quit => quit = true,
                crate::ui::WindowRequest::Hide if mapped => {
                    // Its popups go first: they belong to what is unmapped.
                    for id in driver.ui.borrow().popups() {
                        driver.ui.borrow_mut().popup_dismissed(id);
                    }
                    win.unmap();
                    mapped = false;
                    window_shown = false;
                }
                crate::ui::WindowRequest::Hide => {}
                crate::ui::WindowRequest::Title(title) => win.set_title(&title),
                crate::ui::WindowRequest::Fullscreen(on) => win.set_fullscreen(on),
                crate::ui::WindowRequest::Maximized(on) => win.set_maximized(on),
                crate::ui::WindowRequest::Screenshot(path) => {
                    let result = screenshot(&mut gpu, &mut driver.ui.borrow_mut(), &path);
                    driver.screenshot_taken(result);
                }
                crate::ui::WindowRequest::Show(token) => {
                    if !mapped {
                        win.remap()?;
                        mapped = true;
                        // What the images hold was the compositor's while unmapped: all of it
                        // is drawn again.
                        main.history.reset(main.target.image_count());
                        driver.ui.borrow_mut().damage_all();
                    }
                    if token.is_some() {
                        activate_with = token;
                    }
                }
            }
        }
        if quit {
            break;
        }
        if lint {
            for line in driver.design_lint() {
                if linted.insert(line.clone()) {
                    eprintln!("zax lint: {line}");
                }
            }
        }
        let mut ui = driver.ui.borrow_mut();
        // Layer surfaces follow the tree.
        for id in ui.take_removed_layers() {
            if let Some(mut layer) = layers.remove(&id) {
                if let Some(p) = layer.painted.as_mut() {
                    p.target.destroy(&gpu);
                }
                layer.surface.destroy();
            }
            if let Some(mut popup) = popups.remove(&id) {
                if let Some(p) = popup.painted.as_mut() {
                    p.target.destroy(&gpu);
                }
                popup.surface.destroy();
                if pointer_in == Some(id) {
                    pointer_in = None;
                }
            }
        }
        // Popups: made when they open, placed again when their size or anchor changes.
        let popup_ids = ui.popups();
        for &id in &popup_ids {
            let Some(info) = ui.popup_info(id) else { continue };
            match popups.get_mut(&id) {
                None if !window_shown => {}
                None => {
                    if let Some(surface) = win.new_popup(&info) {
                        popups.insert(id, PopupWin { surface, painted: None, buffer: (0, 0), ready: false });
                    }
                }
                Some(p) if p.ready && p.surface.info != info => win.reposition_popup(&mut p.surface, &info),
                Some(_) => {}
            }
        }
        let popup_work = popup_ids.iter().any(|id| popups.get(id).is_some_and(|p| p.ready) && ui.layer_pending(*id));
        let ids = ui.layers();
        for &id in &ids {
            if !layers.contains_key(&id)
                && let Some(surface) = win.new_layer()
            {
                layers.insert(id, Layer { surface, painted: None, buffer: (0, 0) });
            }
        }
        let layer_work = ids.iter().any(|&id| layers.contains_key(&id) && ui.layer_pending(id));
        let work = ui.has_damage() || !erase.is_empty() || layer_work || popup_work;
        let draw = mapped && (!win.state.frame_pending || (urgent && !paced_input)) && work;
        if urgent && !draw && !win.state.frame_pending {
            // The input changed nothing on screen: nothing to time.
            waited_on = None;
        }
        if draw {
            gpu.upload_atlas(&mut ui.text.atlas)?;
            // The frame callback and the presentation feedback ride on the window's commit.
            win.request_frame();
            let committed = Instant::now();
            win.request_presentation(committed);
            if let Some(input) = waited_on.take() {
                in_flight.push((committed, input));
                in_flight.retain(|(c, _)| committed.duration_since(*c) < Duration::from_secs(2));
            }

            // Layers first, bottom up: each is placed, then drawn if its content changed.
            let mut below = win.surface.clone();
            for &id in &ids {
                let (Some(layer), Some(info)) = (layers.get_mut(&id), ui.layer_info(id)) else { continue };
                ui.take_layer_changed(id);
                let placement = LayerPlacement { position: info.position, size: info.size, source: info.source, alpha: info.alpha };
                let own_changed = layer.surface.apply(placement, &below);
                below = layer.surface.surface.clone();
                if layer.buffer != info.buffer {
                    match layer.painted.as_mut() {
                        Some(p) => p.resize(&gpu, info.buffer)?,
                        None => layer.painted = Some(Painted::new(&gpu, unsafe { gpu.layer_target(layer.surface.ptr())? }, info.buffer)?),
                    }
                    layer.buffer = info.buffer;
                    ui.damage_layer_all(id);
                }
                // Hidden, it keeps its damage for when it shows again.
                let damage = if info.alpha > 0.0 { ui.take_layer_damage(id) } else { Region::new() };
                let painted = layer.painted.as_mut().unwrap();
                if !damage.is_empty() {
                    let drawn = painted.frame(&gpu, &damage, force_full, [0.0; 4], |r| ui.batches_for(Some(id), r), || ui.images.borrow_mut().take_work())?;
                    if !drawn.presented {
                        ui.damage_layer_all(id);
                    }
                    if stats.enabled {
                        eprintln!("zax: layer {id:?} image {} age {}: {} {} px, at {:?}", drawn.image, drawn.age, if drawn.full { "drew whole," } else { "redrew" }, drawn.painted.area(), info.position);
                    }
                } else if own_changed {
                    layer.surface.commit();
                }
            }

            // Popups, once configured: each drawn into its own surface, which isn't synced to the
            // window's.
            for &id in &popup_ids {
                let (Some(p), Some(info)) = (popups.get_mut(&id), ui.layer_info(id)) else { continue };
                if !p.ready {
                    continue;
                }
                ui.take_layer_changed(id);
                let alpha_changed = p.surface.set_alpha(info.alpha);
                if p.buffer != info.buffer {
                    match p.painted.as_mut() {
                        Some(painted) => painted.resize(&gpu, info.buffer)?,
                        None => p.painted = Some(Painted::new(&gpu, unsafe { gpu.layer_target(p.surface.ptr())? }, info.buffer)?),
                    }
                    p.buffer = info.buffer;
                    ui.damage_layer_all(id);
                }
                let damage = if info.alpha > 0.0 { ui.take_layer_damage(id) } else { Region::new() };
                let painted = p.painted.as_mut().unwrap();
                if !damage.is_empty() {
                    let drawn = painted.frame(&gpu, &damage, force_full, [0.0; 4], |r| ui.batches_for(Some(id), r), || ui.images.borrow_mut().take_work())?;
                    if !drawn.presented {
                        ui.damage_layer_all(id);
                    }
                } else if alpha_changed {
                    p.surface.commit();
                }
            }

            // The window: drawn if damaged, else committed as it is, which shows the layers' moves.
            if ui.has_damage() || !erase.is_empty() {
                let app_damage = ui.take_damage();
                let mut damage = app_damage.clone();
                damage.add_region(&erase);
                if debug_damage {
                    overlays.extend(app_damage.rects().iter().map(|&r| (r, now + OVERLAY_TIME)));
                }
                let background = ui.background;
                let drawn = main.frame(&gpu, &damage, force_full, background, |r| {
                    let mut batches = ui.batches(r);
                    if debug_damage {
                        add_overlays(&mut batches, &overlays);
                    }
                    batches
                }, || ui.images.borrow_mut().take_work())?;
                // Shown: the fonts a chat's symbols fall back to are found meanwhile.
                if drawn.presented && !window_shown {
                    ui.text.warm_fallbacks(families.clone());
                }
                window_shown |= drawn.presented;
                if !drawn.presented {
                    // Nothing was committed, so no frame callback will come.
                    if stats.enabled {
                        eprintln!("zax: the swapchain is out of date at present; made again");
                    }
                    win.state.frame_pending = false;
                    let e = main.target.extent;
                    ui.resize(scale, (e.width, e.height));
                    ui.layout();
                }
                if stats.enabled {
                    let whole = Rect::new(0, 0, main.target.extent.width as i32, main.target.extent.height as i32);
                    stats.frames += 1;
                    if stats.frames == 1 {
                        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
                        eprintln!(
                            "zax: started: window {:.1} ms, GPU {:.1} ms, views {:.1} ms, first frame {:.1} ms",
                            ms(connected),
                            ms(gpu_ready),
                            ms(built),
                            ms(started.elapsed())
                        );
                    }
                    stats.full += drawn.full as u64;
                    stats.painted += drawn.painted.area();
                    stats.presented += damage.area();
                    stats.window = whole.area();
                    eprintln!(
                        "zax: frame {} image {} age {}: {} {} rect(s) {} px ({:.2}% of the window), presented {} rect(s) {:?}, commit-to-screen {}",
                        stats.frames,
                        drawn.image,
                        drawn.age,
                        if drawn.full { "drew whole," } else { "redrew" },
                        drawn.painted.rects().len(),
                        drawn.painted.area(),
                        100.0 * drawn.painted.area() as f64 / whole.area() as f64,
                        damage.rects().len(),
                        damage.rects().iter().map(|r| (r.x0, r.y0, r.width(), r.height())).collect::<Vec<_>>(),
                        clock.lag().map_or("unknown".to_owned(), |l| format!("{:.1} ms", l.as_secs_f64() * 1000.0)),
                    );
                }
            } else {
                win.commit();
                if stats.enabled {
                    eprintln!("zax: window committed as it is (only layers changed)");
                }
            }
        }

        drop(ui);
        // Shown, with a frame on screen: the focus asked for.
        if mapped
            && window_shown
            && let Some(token) = activate_with.take()
        {
            win.activate(&token);
        }
        let timeout = if win.state.frame_pending {
            None
        } else if mapped && driver.animating() {
            // Moving, but this step changed no pixel (a slow tail): look again in a frame.
            Some(clock.refresh())
        } else {
            let next = [driver.next_deadline(), overlays.iter().map(|o| o.1).min()].into_iter().flatten().min();
            next.map(|d| d.saturating_duration_since(Instant::now()))
        };
        win.wait(timeout)?;
    }
    for (_, mut layer) in layers.drain() {
        if let Some(p) = layer.painted.as_mut() {
            p.target.destroy(&gpu);
        }
        layer.surface.destroy();
    }
    for (_, mut popup) in popups.drain() {
        if let Some(p) = popup.painted.as_mut() {
            p.target.destroy(&gpu);
        }
        popup.surface.destroy();
    }
    main.target.destroy(&gpu);
    if stats.enabled && stats.frames > 0 {
        eprintln!(
            "zax: {} frames ({} whole); painted {:.2} windows' worth of pixels in all, presented {:.2}",
            stats.frames,
            stats.full,
            stats.painted as f64 / stats.window as f64,
            stats.presented as f64 / stats.window as f64
        );
    }
    Ok(())
}

/// Draws the window as it is now, with its layers and popups, apart from the screen, and writes
/// it to `path` as a PNG.
fn screenshot(gpu: &mut Gpu, ui: &mut Ui, path: &std::path::Path) -> std::io::Result<()> {
    gpu.upload_atlas(&mut ui.text.atlas).map_err(|e| std::io::Error::other(e.to_string()))?;
    let (w, h) = ui.physical_size();
    let batches = crate::shot::batches(ui);
    let textures = ui.images.get_mut().take_work();
    let rgba = gpu.capture(w, h, ui.background, &batches, &textures).map_err(|e| std::io::Error::other(e.to_string()))?;
    crate::shot::write_png(path, w, h, &rgba)
}

fn add_overlays(batches: &mut [Batch], overlays: &[(Rect, Instant)]) {
    for b in batches {
        for (r, _) in overlays {
            if r.intersects(&b.scissor) {
                b.instances.push(Instance::quad(*r, [1.0, 0.2, 0.3, 0.35], 0.0, 0.0));
            }
        }
    }
}

/// An input event's time (the compositor's, CLOCK_MONOTONIC milliseconds) as an `Instant`; now
/// if it can't be (no time, another clock).
fn event_instant(ms: u32) -> Instant {
    let now = Instant::now();
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    let now_ms = (ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000) as u32;
    let age = now_ms.wrapping_sub(ms);
    if ms == 0 || age > 10_000 { now } else { now.checked_sub(Duration::from_millis(age as u64)).unwrap_or(now) }
}

/// The shape to set, if it differs from the one set last (`last`, which it updates).
pub(crate) fn cursor_change(last: &mut Option<CursorShape>, now: CursorShape) -> Option<CursorShape> {
    if *last == Some(now) {
        return None;
    }
    *last = Some(now);
    Some(now)
}

fn choose_size(configured: Option<(u32, u32)>, fallback: (u32, u32)) -> (u32, u32) {
    match configured {
        Some((w, h)) => (if w == 0 { fallback.0 } else { w }, if h == 0 { fallback.1 } else { h }),
        None => fallback,
    }
}

fn physical(logical: (u32, u32), scale: f32) -> (u32, u32) {
    (((logical.0 as f32) * scale).round() as u32, ((logical.1 as f32) * scale).round() as u32)
}
