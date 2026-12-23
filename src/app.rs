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
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::clock::FrameClock;
use crate::damage::{DamageHistory, Region};
use crate::geom::Rect;
use crate::reactive::{self, Scope};
use crate::render::{Batch, FrameDraw, Gpu, Instance, Target};
use crate::keys::{Key, KeyEvent, KeyHandler, Mods};
use crate::platform::{Input, LayerPlacement, LayerSurface, PopupEvent, PopupSurface, SurfaceId, Window};
use crate::ui::{CursorShape, MouseButton, NodeId, Ui, Wheel};
use crate::theme::Theme;
use crate::view::{Cx, View};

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

    /// All of it, physical pixels.
    fn whole(&self) -> Rect {
        let (w, h) = self.target.size();
        Rect::new(0, 0, w as i32, h as i32)
    }

    /// Draws a frame whose damage is `damage` (plus what the image acquired lacks), with the
    /// primitives `batches` gives for a region, and presents it with that damage.
    fn frame(&mut self, gpu: &Gpu, damage: &Region, force_full: bool, background: [f32; 4], batches: impl Fn(&Region) -> Vec<Batch>, textures: impl FnOnce() -> crate::images::TextureWork) -> Result<Drawn> {
        let image = loop {
            match self.target.acquire(gpu)? {
                Some(i) => break i,
                None => self.resize(gpu, self.target.size())?,
            }
        };
        let whole = self.whole();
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
            self.resize(gpu, self.target.size())?;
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

/// Whether another thread sent something since the loop last looked.
#[cfg(test)]
pub(crate) fn woken() -> bool {
    crate::mail::woken()
}

/// Opens a window showing what `build` makes, and runs until it's closed.
pub fn run<V: View>(options: Options, build: impl FnOnce(&mut Cx) -> V) -> Result<()> {
    run_erased(options, Box::new(|cx: &mut Cx| build(cx).build(cx)))
}

/// When each step of starting was done, for `ZAX_STATS`.
struct Started {
    at: Instant,
    connected: Duration,
    gpu: Duration,
    views: Duration,
}

/// What the loop does after a step.
enum Next {
    /// Sleeps until something comes, or this long if it says how long.
    Sleep(Option<Duration>),
    Quit,
}

/// An app running in its window: what the loop's steps share.
struct App {
    popups: HashMap<NodeId, PopupWin>,
    layers: HashMap<NodeId, Layer>,
    driver: Driver,
    /// The window's own surface.
    main: Painted,
    gpu: Gpu,
    win: Window,
    /// The window's size, logical pixels, and its scale.
    logical: (u32, u32),
    scale: f32,
    families: Vec<String>,
    /// The popup the pointer is in (`None`: the window): positions come relative to its surface.
    pointer_in: Option<NodeId>,
    /// Whether the window has shown a frame: before, the compositor doesn't know where it is, and
    /// places popups against nothing (KWin flips them for no reason).
    window_shown: bool,
    /// Whether the window is mapped (`WindowControl::hide` unmaps it); and a token to ask for the
    /// focus with once a frame shows: from the launcher that started us, or a later `show`.
    mapped: bool,
    activate_with: Option<String>,
    last_cursor: Option<CursorShape>,
    clock: FrameClock,
    /// Input that a person waits to see (a key, a click, a paste): its frame is drawn at once, even
    /// with a frame callback pending; with mailbox presentation the compositor shows the newest
    /// buffer at its next refresh, so the wait for the callback would only add up to a refresh.
    /// ZAX_STATS=1 also says how long each such input took to reach the screen.
    /// ZAX_PACED_INPUT=1 waits for the callback as everything else does, for comparing.
    /// Under FIFO a present while a frame is queued can block: there, input waits too.
    paced_input: bool,
    /// Frames drawn for such input and not on the screen yet: when committed, and the input's time.
    in_flight: Vec<(Instant, Instant)>,
    waited_on: Option<Instant>,
    /// ZAX_LINT=1: the design lint's findings, each once.
    lint: bool,
    linted: HashSet<String>,
    debug_damage: bool,
    /// For measuring what partial redraw saves: every frame drawn whole, its damage still told.
    force_full: bool,
    overlays: Vec<(Rect, Instant)>,
    stats: Stats,
    started: Started,
}

/// `run`, not generic: the event loop is compiled once, not in every app.
fn run_erased(options: Options, build: Box<dyn FnOnce(&mut Cx) -> NodeId + '_>) -> Result<()> {
    let mut app = App::open(options, build)?;
    while let Next::Sleep(timeout) = app.step()? {
        app.win.wait(timeout)?;
    }
    app.close();
    Ok(())
}

impl App {
    fn open(options: Options, build: Box<dyn FnOnce(&mut Cx) -> NodeId + '_>) -> Result<App> {
        let started = Instant::now();
        let families = vec![options.theme.ui_font.clone(), options.theme.mono_font.clone()];
        crate::text::preload_fonts(families.clone());
        let mut win = Window::new(&options.title, &options.app_id)?;
        let connected = started.elapsed();
        let logical = choose_size(win.state.configured_size, options.size);
        let scale = win.scale();
        win.state.reconfigured = false;
        win.state.rescaled = false;

        let (gpu, target) = unsafe { Gpu::new(win.display_ptr(), win.surface_ptr())? };
        let main = Painted::new(&gpu, target, physical(logical, scale))?;
        win.set_logical_size(logical.0, logical.1);
        let gpu_ready = started.elapsed();
        let mut driver = Driver::new_erased(scale, main.target.size(), options.theme, build);
        let built = started.elapsed();
        // The keyboard comes with the compositor's enter.
        driver.keyboard_focus(false);
        let stats = Stats { enabled: std::env::var_os("ZAX_STATS").is_some(), ..Stats::default() };
        if stats.enabled {
            let (w, h) = main.target.size();
            eprintln!(
                "zax: {} on {}, {} with {} images, incremental present {}, {w}x{h} at scale {scale}",
                options.title,
                gpu.device_name,
                main.target.present_mode_name(),
                main.target.image_count(),
                gpu.incremental_present,
            );
        }
        Ok(App {
            popups: HashMap::new(),
            layers: HashMap::new(),
            pointer_in: None,
            window_shown: false,
            mapped: true,
            // The token is used once; it stays in the environment (other threads may be reading
            // it, and a used token does nothing).
            activate_with: std::env::var("XDG_ACTIVATION_TOKEN").ok().filter(|t| !t.is_empty()),
            last_cursor: None,
            clock: FrameClock::default(),
            paced_input: std::env::var_os("ZAX_PACED_INPUT").is_some() || !main.target.replaces_waiting(),
            in_flight: Vec::new(),
            waited_on: None,
            lint: std::env::var_os("ZAX_LINT").is_some(),
            linted: HashSet::new(),
            debug_damage: std::env::var_os("ZAX_DEBUG_DAMAGE").is_some(),
            force_full: std::env::var("ZAX_REDRAW").is_ok_and(|v| v == "full"),
            overlays: Vec::new(),
            stats,
            started: Started { at: started, connected, gpu: gpu_ready, views: built },
            driver,
            main,
            gpu,
            win,
            logical,
            scale,
            families,
        })
    }

    /// One turn of the loop: what came since the last is handled, and a frame drawn if one is
    /// due. It never waits, so whoever owns the loop may call it: `run_erased`, or a window
    /// system that runs a loop of its own (Windows does while a window is moved or resized).
    fn step(&mut self) -> Result<Next> {
        let urgent = self.take_input();
        self.exchange_clipboard();
        self.take_popup_events();
        // A close request: the app's handler decides (it may hide to a tray instead).
        if std::mem::take(&mut self.win.state.close) && self.driver.close_requested() {
            return Ok(Next::Quit);
        }
        // Entering, the pointer took the default shape.
        if std::mem::take(&mut self.win.state.cursor_reset) {
            self.last_cursor = Some(CursorShape::Default);
        }
        if let Some(shape) = cursor_change(&mut self.last_cursor, self.driver.cursor()) {
            self.win.set_cursor(shape);
        }
        self.follow_configure()?;
        self.take_presented();
        let now = Instant::now();
        let erase = self.run_timers(now);
        self.driver.update();
        if self.carry_out_requests()? {
            return Ok(Next::Quit);
        }
        if self.lint {
            for line in self.driver.design_lint() {
                if self.linted.insert(line.clone()) {
                    eprintln!("zax lint: {line}");
                }
            }
        }
        self.draw(urgent, now, &erase)?;
        // Shown, with a frame on screen: the focus asked for.
        if self.mapped
            && self.window_shown
            && let Some(token) = self.activate_with.take()
        {
            self.win.activate(&token);
        }
        Ok(Next::Sleep(self.timeout()))
    }

    /// Hands the window's input to the driver; returns whether a person waits to see its effect.
    fn take_input(&mut self) -> bool {
        let mut urgent = false;
        for input in std::mem::take(&mut self.win.state.input) {
            if matches!(input, Input::Key { .. } | Input::Press(_) | Input::Release(_) | Input::Paste(_)) {
                urgent = true;
                let at = self.win.state.input_at();
                self.waited_on = Some(self.waited_on.map_or(at, |w: Instant| w.min(at)));
            }
            match input {
                Input::Enter { surface, x, y } => {
                    self.pointer_in = match surface {
                        SurfaceId::Popup(id) if self.popups.contains_key(&id) => Some(id),
                        _ => None,
                    };
                    self.driver.pointer_surface(self.pointer_in);
                    let o = self.pointer_in.map_or((0.0, 0.0), |p| self.driver.ui.borrow().popup_origin(p));
                    self.driver.pointer_move(x + o.0, y + o.1);
                }
                Input::Motion(x, y) => {
                    let o = self.pointer_in.map_or((0.0, 0.0), |p| self.driver.ui.borrow().popup_origin(p));
                    self.driver.pointer_move(x + o.0, y + o.1);
                }
                Input::Leave => self.driver.pointer_leave(),
                Input::Press(code) => {
                    // A middle press on a field pastes the primary selection there; elsewhere it
                    // goes to the views that take the middle button.
                    match MouseButton::from_code(code) {
                        Some(MouseButton::Middle) if self.driver.middle_press() => {}
                        Some(b) => self.driver.press_button(b),
                        None => {}
                    }
                }
                Input::Release(code) => {
                    if let Some(b) = MouseButton::from_code(code) {
                        self.driver.release_button(b);
                    }
                }
                Input::ScrollFinger { dx, dy, time } => self.driver.scroll_finger_xy(dx, dy, time),
                Input::ScrollStop { time } => self.driver.scroll_stop(time, Instant::now()),
                Input::ScrollWheel { nx, ny } => {
                    self.driver.wheel(nx, ny, Instant::now());
                }
                Input::ScrollJump { dx, dy } => {
                    self.driver.scroll_jump(dx, dy);
                }
                Input::HoldBegin => self.driver.hold(Instant::now()),
                // Cancelled: the fingers went on to scroll, and the scroll's own lift ends it.
                Input::HoldEnd { cancelled: false } => self.driver.hold_end(Instant::now()),
                Input::HoldEnd { cancelled: true } => {}
                Input::Key { code, event, repeats } => {
                    self.driver.key_down(code, event, repeats, Instant::now());
                }
                Input::KeyRelease(code) => self.driver.key_up(code),
                Input::Modifiers(mods) => self.driver.modifiers(mods),
                Input::KeyboardFocus(on) => self.driver.keyboard_focus(on),
                Input::RepeatInfo { rate, delay } => self.driver.set_key_repeat(rate, Duration::from_millis(delay as u64)),
                Input::Paste(text) => self.driver.paste(&text),
                Input::PasteImage(mime, bytes) => self.driver.paste_image(&mime, bytes),
                // A drag from another window: taken by the view under it that takes drops, over
                // the window's own surface only.
                Input::DragEnter { surface, x, y, kind } => {
                    let kind = kind.filter(|_| surface == SurfaceId::Window);
                    let take = self.driver.drag_enter(x, y, kind);
                    self.win.drag_accept(take);
                }
                Input::DragMotion(x, y) => {
                    let take = self.driver.drag_motion(x, y);
                    self.win.drag_accept(take);
                }
                Input::DragLeave => self.driver.drag_leave(),
                Input::Drop => {
                    let take = self.driver.drag_drop();
                    self.win.take_drop(take);
                }
                Input::Dropped(d) => self.driver.dropped(d),
            }
        }
        urgent
    }

    /// What handlers copied goes to the clipboard, and what they paste is asked for.
    fn exchange_clipboard(&mut self) {
        if let Some(text) = self.driver.take_copy() {
            self.win.set_clipboard(text);
        }
        if self.driver.wants_paste() {
            self.win.request_paste(self.driver.paste_takes_images());
        }
        if let Some(text) = self.driver.take_primary() {
            self.win.set_primary(text);
        }
        if self.driver.wants_primary_paste() {
            self.win.request_primary_paste();
        }
    }

    /// What the window system said of popups.
    fn take_popup_events(&mut self) {
        for (id, event) in std::mem::take(&mut self.win.state.popup_events) {
            match event {
                PopupEvent::Configure(x, y) => self.driver.ui.borrow_mut().popup_configured(id, x, y),
                PopupEvent::Ready => {
                    if let Some(p) = self.popups.get_mut(&id) {
                        p.ready = true;
                    }
                }
                PopupEvent::Done => {
                    // Unmapped by the compositor: nothing more is drawn into it until it goes.
                    if let Some(p) = self.popups.get_mut(&id) {
                        p.ready = false;
                    }
                    self.driver.popup_dismissed(id);
                }
            }
        }
    }

    /// The window's size, scale and state, if they changed.
    fn follow_configure(&mut self) -> Result<()> {
        if self.win.state.reconfigured || self.win.state.rescaled {
            self.win.state.reconfigured = false;
            self.win.state.rescaled = false;
            self.driver.window_modes(self.win.state.fullscreen, self.win.state.maximized);
            let new_logical = choose_size(self.win.state.configured_size, self.logical);
            let new_scale = self.win.scale();
            if new_logical != self.logical || new_scale != self.scale {
                if self.stats.enabled {
                    eprintln!("zax: now {}x{} at scale {} (was {}x{} at {})", new_logical.0, new_logical.1, new_scale, self.logical.0, self.logical.1, self.scale);
                }
                self.logical = new_logical;
                self.scale = new_scale;
                self.main.resize(&self.gpu, physical(self.logical, self.scale))?;
                self.win.set_logical_size(self.logical.0, self.logical.1);
                self.driver.resize(self.scale, self.main.target.size());
            }
        }
        Ok(())
    }

    /// Frames that reached the screen.
    fn take_presented(&mut self) {
        for (committed, shown, refresh) in std::mem::take(&mut self.win.state.presented) {
            if let Some(k) = self.in_flight.iter().position(|(c, _)| *c == committed) {
                let (_, input) = self.in_flight.swap_remove(k);
                if self.stats.enabled {
                    eprintln!(
                        "zax: input to screen {:.1} ms (input to commit {:.1} ms)",
                        shown.saturating_duration_since(input).as_secs_f64() * 1000.0,
                        committed.saturating_duration_since(input).as_secs_f64() * 1000.0
                    );
                }
            }
            self.clock.presented(committed, shown, refresh);
        }
    }

    /// Due timers and animations, unless a frame is pending. Returns where tints are to be erased.
    fn run_timers(&mut self, now: Instant) -> Region {
        let mut erase = Region::new();
        if !self.win.state.frame_pending {
            self.driver.run_timers(now);
            // Animations step once per frame callback, to where they will be when this frame is
            // on the screen.
            self.driver.animate(self.clock.predict(now));
            self.overlays.retain(|&(r, until)| {
                if until <= now {
                    erase.add(r);
                    false
                } else {
                    true
                }
            });
        }
        erase
    }

    /// What handlers asked of the window, in this turn (a timer's, a click's, another thread's):
    /// done before drawing, and before the loop sleeps. Returns whether to quit.
    fn carry_out_requests(&mut self) -> Result<bool> {
        let mut quit = false;
        for request in self.driver.take_window_requests() {
            match request {
                crate::ui::WindowRequest::Quit => quit = true,
                crate::ui::WindowRequest::Hide if self.mapped => {
                    // Its popups go first: they belong to what is unmapped.
                    for id in self.driver.ui.borrow().popups() {
                        self.driver.ui.borrow_mut().popup_dismissed(id);
                    }
                    self.win.unmap();
                    self.mapped = false;
                    self.window_shown = false;
                }
                crate::ui::WindowRequest::Hide => {}
                crate::ui::WindowRequest::Title(title) => self.win.set_title(&title),
                crate::ui::WindowRequest::Fullscreen(on) => self.win.set_fullscreen(on),
                crate::ui::WindowRequest::Maximized(on) => self.win.set_maximized(on),
                crate::ui::WindowRequest::Screenshot(path) => {
                    let result = screenshot(&mut self.gpu, &mut self.driver.ui.borrow_mut(), &path);
                    self.driver.screenshot_taken(result);
                }
                crate::ui::WindowRequest::Show(token) => {
                    if !self.mapped {
                        self.win.remap()?;
                        self.mapped = true;
                        // What the images hold was the compositor's while unmapped: all of it
                        // is drawn again.
                        self.main.history.reset(self.main.target.image_count());
                        self.driver.ui.borrow_mut().damage_all();
                    }
                    if token.is_some() {
                        self.activate_with = token;
                    }
                }
            }
        }
        Ok(quit)
    }

    /// Draws a frame if something changed and one may be drawn now.
    fn draw(&mut self, urgent: bool, now: Instant, erase: &Region) -> Result<()> {
        let ui = self.driver.ui.clone();
        let ui = &mut *ui.borrow_mut();
        let (ids, popup_ids) = self.follow_tree(ui);
        let popup_work = popup_ids.iter().any(|id| self.popups.get(id).is_some_and(|p| p.ready) && ui.layer_pending(*id));
        let layer_work = ids.iter().any(|&id| self.layers.contains_key(&id) && ui.layer_pending(id));
        let work = ui.has_damage() || !erase.is_empty() || layer_work || popup_work;
        let draw = self.mapped && (!self.win.state.frame_pending || (urgent && !self.paced_input)) && work;
        if urgent && !draw && !self.win.state.frame_pending {
            // The input changed nothing on screen: nothing to time.
            self.waited_on = None;
        }
        if !draw {
            return Ok(());
        }
        self.gpu.upload_atlas(&mut ui.text.atlas)?;
        // The frame callback and the presentation feedback ride on the window's commit.
        self.win.request_frame();
        let committed = Instant::now();
        self.win.request_presentation(committed);
        if let Some(input) = self.waited_on.take() {
            self.in_flight.push((committed, input));
            self.in_flight.retain(|(c, _)| committed.duration_since(*c) < Duration::from_secs(2));
        }
        self.draw_layers(ui, &ids)?;
        self.draw_popups(ui, &popup_ids)?;
        self.draw_window(ui, now, erase)
    }

    /// Surfaces for the tree's layers and popups, as it has them now. Returns both, bottom up.
    fn follow_tree(&mut self, ui: &mut Ui) -> (Vec<NodeId>, Vec<NodeId>) {
        // Layer surfaces follow the tree.
        for id in ui.take_removed_layers() {
            if let Some(mut layer) = self.layers.remove(&id) {
                if let Some(p) = layer.painted.as_mut() {
                    p.target.destroy(&self.gpu);
                }
                layer.surface.destroy();
            }
            if let Some(mut popup) = self.popups.remove(&id) {
                if let Some(p) = popup.painted.as_mut() {
                    p.target.destroy(&self.gpu);
                }
                popup.surface.destroy();
                if self.pointer_in == Some(id) {
                    self.pointer_in = None;
                }
            }
        }
        // Popups: made when they open, placed again when their size or anchor changes.
        let popup_ids = ui.popups();
        for &id in &popup_ids {
            let Some(info) = ui.popup_info(id) else { continue };
            match self.popups.get_mut(&id) {
                None if !self.window_shown => {}
                None => {
                    if let Some(surface) = self.win.new_popup(&info) {
                        self.popups.insert(id, PopupWin { surface, painted: None, buffer: (0, 0), ready: false });
                    }
                }
                Some(p) if p.ready && p.surface.info != info => self.win.reposition_popup(&mut p.surface, &info),
                Some(_) => {}
            }
        }
        let ids = ui.layers();
        for &id in &ids {
            if !self.layers.contains_key(&id)
                && let Some(surface) = self.win.new_layer()
            {
                self.layers.insert(id, Layer { surface, painted: None, buffer: (0, 0) });
            }
        }
        (ids, popup_ids)
    }

    /// Layers, bottom up: each is placed, then drawn if its content changed.
    fn draw_layers(&mut self, ui: &mut Ui, ids: &[NodeId]) -> Result<()> {
        let mut below = self.win.surface.clone();
        for &id in ids {
            let (Some(layer), Some(info)) = (self.layers.get_mut(&id), ui.layer_info(id)) else { continue };
            ui.take_layer_changed(id);
            let placement = LayerPlacement { position: info.position, size: info.size, source: info.source, alpha: info.alpha };
            let own_changed = layer.surface.apply(placement, &below);
            below = layer.surface.surface.clone();
            if layer.buffer != info.buffer {
                match layer.painted.as_mut() {
                    Some(p) => p.resize(&self.gpu, info.buffer)?,
                    None => layer.painted = Some(Painted::new(&self.gpu, unsafe { self.gpu.layer_target(layer.surface.ptr())? }, info.buffer)?),
                }
                layer.buffer = info.buffer;
                ui.damage_layer_all(id);
            }
            // Hidden, it keeps its damage for when it shows again.
            let damage = if info.alpha > 0.0 { ui.take_layer_damage(id) } else { Region::new() };
            let painted = layer.painted.as_mut().unwrap();
            if !damage.is_empty() {
                let drawn = painted.frame(&self.gpu, &damage, self.force_full, [0.0; 4], |r| ui.batches_for(Some(id), r), || ui.images.borrow_mut().take_work())?;
                if !drawn.presented {
                    ui.damage_layer_all(id);
                }
                if self.stats.enabled {
                    eprintln!("zax: layer {id:?} image {} age {}: {} {} px, at {:?}", drawn.image, drawn.age, if drawn.full { "drew whole," } else { "redrew" }, drawn.painted.area(), info.position);
                }
            } else if own_changed {
                layer.surface.commit();
            }
        }
        Ok(())
    }

    /// Popups, once configured: each drawn into its own surface, which isn't synced to the window's.
    fn draw_popups(&mut self, ui: &mut Ui, ids: &[NodeId]) -> Result<()> {
        for &id in ids {
            let (Some(p), Some(info)) = (self.popups.get_mut(&id), ui.layer_info(id)) else { continue };
            if !p.ready {
                continue;
            }
            ui.take_layer_changed(id);
            let alpha_changed = p.surface.set_alpha(info.alpha);
            if p.buffer != info.buffer {
                match p.painted.as_mut() {
                    Some(painted) => painted.resize(&self.gpu, info.buffer)?,
                    None => p.painted = Some(Painted::new(&self.gpu, unsafe { self.gpu.layer_target(p.surface.ptr())? }, info.buffer)?),
                }
                p.buffer = info.buffer;
                ui.damage_layer_all(id);
            }
            let damage = if info.alpha > 0.0 { ui.take_layer_damage(id) } else { Region::new() };
            let painted = p.painted.as_mut().unwrap();
            if !damage.is_empty() {
                let drawn = painted.frame(&self.gpu, &damage, self.force_full, [0.0; 4], |r| ui.batches_for(Some(id), r), || ui.images.borrow_mut().take_work())?;
                if !drawn.presented {
                    ui.damage_layer_all(id);
                }
            } else if alpha_changed {
                p.surface.commit();
            }
        }
        Ok(())
    }

    /// The window: drawn if damaged, else committed as it is, which shows the layers' moves.
    fn draw_window(&mut self, ui: &mut Ui, now: Instant, erase: &Region) -> Result<()> {
        if ui.has_damage() || !erase.is_empty() {
            let app_damage = ui.take_damage();
            let mut damage = app_damage.clone();
            damage.add_region(erase);
            if self.debug_damage {
                self.overlays.extend(app_damage.rects().iter().map(|&r| (r, now + OVERLAY_TIME)));
            }
            let background = ui.background;
            let drawn = self.main.frame(&self.gpu, &damage, self.force_full, background, |r| {
                let mut batches = ui.batches(r);
                if self.debug_damage {
                    add_overlays(&mut batches, &self.overlays);
                }
                batches
            }, || ui.images.borrow_mut().take_work())?;
            // Shown: the fonts a chat's symbols fall back to are found meanwhile.
            if drawn.presented && !self.window_shown {
                ui.text.warm_fallbacks(self.families.clone());
            }
            self.window_shown |= drawn.presented;
            if !drawn.presented {
                // Nothing was committed, so no frame callback will come.
                if self.stats.enabled {
                    eprintln!("zax: the swapchain is out of date at present; made again");
                }
                self.win.state.frame_pending = false;
                ui.resize(self.scale, self.main.target.size());
                ui.layout();
            }
            if self.stats.enabled {
                let whole = self.main.whole();
                self.stats.frames += 1;
                if self.stats.frames == 1 {
                    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
                    eprintln!(
                        "zax: started: window {:.1} ms, GPU {:.1} ms, views {:.1} ms, first frame {:.1} ms",
                        ms(self.started.connected),
                        ms(self.started.gpu),
                        ms(self.started.views),
                        ms(self.started.at.elapsed())
                    );
                }
                self.stats.full += drawn.full as u64;
                self.stats.painted += drawn.painted.area();
                self.stats.presented += damage.area();
                self.stats.window = whole.area();
                eprintln!(
                    "zax: frame {} image {} age {}: {} {} rect(s) {} px ({:.2}% of the window), presented {} rect(s) {:?}, commit-to-screen {}",
                    self.stats.frames,
                    drawn.image,
                    drawn.age,
                    if drawn.full { "drew whole," } else { "redrew" },
                    drawn.painted.rects().len(),
                    drawn.painted.area(),
                    100.0 * drawn.painted.area() as f64 / whole.area() as f64,
                    damage.rects().len(),
                    damage.rects().iter().map(|r| (r.x0, r.y0, r.width(), r.height())).collect::<Vec<_>>(),
                    self.clock.lag().map_or("unknown".to_owned(), |l| format!("{:.1} ms", l.as_secs_f64() * 1000.0)),
                );
            }
        } else {
            self.win.commit();
            if self.stats.enabled {
                eprintln!("zax: window committed as it is (only layers changed)");
            }
        }
        Ok(())
    }

    /// How long the loop may sleep (`None`: until something comes).
    fn timeout(&self) -> Option<Duration> {
        if self.win.state.frame_pending {
            None
        } else if self.mapped && self.driver.animating() {
            // Moving, but this step changed no pixel (a slow tail): look again in a frame.
            Some(self.clock.refresh())
        } else {
            let next = [self.driver.next_deadline(), self.overlays.iter().map(|o| o.1).min()].into_iter().flatten().min();
            next.map(|d| d.saturating_duration_since(Instant::now()))
        }
    }

    /// Lets go of the surfaces and says what the frames came to.
    fn close(mut self) {
        for (_, mut layer) in self.layers.drain() {
            if let Some(p) = layer.painted.as_mut() {
                p.target.destroy(&self.gpu);
            }
            layer.surface.destroy();
        }
        for (_, mut popup) in self.popups.drain() {
            if let Some(p) = popup.painted.as_mut() {
                p.target.destroy(&self.gpu);
            }
            popup.surface.destroy();
        }
        self.main.target.destroy(&self.gpu);
        if self.stats.enabled && self.stats.frames > 0 {
            eprintln!(
                "zax: {} frames ({} whole); painted {:.2} windows' worth of pixels in all, presented {:.2}",
                self.stats.frames,
                self.stats.full,
                self.stats.painted as f64 / self.stats.window as f64,
                self.stats.presented as f64 / self.stats.window as f64
            );
        }
    }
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
