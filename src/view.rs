//! Views: descriptions of UI that build their nodes once. A property is a constant, a signal or
//! a closure; a dynamic one becomes an effect that sets that one property of that one node when
//! what it reads changes. Nothing else reruns.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use taffy::{AlignItems, Dimension, JustifyContent, LengthPercentage, Style};

use crate::motion::{self, Animatable, Transition};
use crate::reactive::{self, Scope, Signal, Timer};
use crate::theme::{Shadow, Theme};
use crate::keys::{KeyEvent, KeyHandler};
use crate::ui::{Click, Color, CursorShape, Drag, Handler, MouseButton, NodeId, On, Ui, Wheel};

/// What views build with: the tree, the theme, and the reactive runtime.
pub struct Cx {
    pub(crate) ui: Rc<RefCell<Ui>>,
    pub(crate) theme: Rc<Theme>,
}

impl Cx {
    pub(crate) fn new(ui: Rc<RefCell<Ui>>, theme: Rc<Theme>) -> Cx {
        Cx { ui, theme }
    }

    pub(crate) fn fork(&self) -> Cx {
        Cx { ui: self.ui.clone(), theme: self.theme.clone() }
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// A signal owned by the current scope.
    pub fn signal<T: 'static>(&self, value: T) -> Signal<T> {
        reactive::signal(value)
    }

    /// An effect owned by the current scope; see `reactive::effect`.
    pub fn effect(&self, f: impl FnMut() + 'static) {
        reactive::effect(f)
    }

    pub fn interval(&self, period: Duration, f: impl FnMut() + 'static) -> Timer {
        reactive::interval(period, f)
    }

    pub fn timeout(&self, delay: Duration, f: impl FnMut() + 'static) -> Timer {
        reactive::timeout(delay, f)
    }

    /// Runs `f` for every key no view handled (shortcuts); true: handled.
    pub fn on_key(&self, f: impl FnMut(&KeyEvent) -> bool + 'static) {
        self.ui.borrow_mut().add_window_key(Rc::new(RefCell::new(f)), Scope::current());
    }

    /// A channel from other threads to `handler`: the `Sender` goes to a worker thread, and each
    /// value it sends reaches `handler` on this thread, in order, at the loop's next update (the
    /// send wakes it). The channel goes with the current scope; then sends are refused.
    pub fn channel<T: Send + 'static>(&self, handler: impl FnMut(T) + 'static) -> crate::mail::Sender<T> {
        crate::mail::channel(handler)
    }

    /// The window: show it (raising it, with an activation token if one came), hide it, quit;
    /// its title, full screen, a screenshot.
    pub fn window(&self) -> WindowControl {
        let shown = self.ui.borrow().window_shown().unwrap_or_else(|| reactive::signal(true));
        let (fullscreen, maximized) = self.ui.borrow().window_modes().unwrap_or_else(|| (reactive::signal(false), reactive::signal(false)));
        WindowControl { ui: self.ui.clone(), shown, fullscreen, maximized }
    }

    /// Asks `f` what a request to close the window does: true closes it and ends the run loop;
    /// false keeps it (hide it there to go to a tray). Without one, closing quits.
    pub fn on_close(&self, f: impl FnMut() -> bool + 'static) {
        self.ui.borrow_mut().set_on_close(Rc::new(RefCell::new(f)), Scope::current());
    }

    /// The window's scale: device pixels a logical pixel (1.25 on a screen scaled so), as of now.
    pub fn scale(&self) -> f32 {
        self.ui.borrow().scale()
    }

    /// The clipboard, for handlers: `clipboard.copy(text)` puts text on it.
    pub fn clipboard(&self) -> Clipboard {
        Clipboard(self.ui.clone())
    }

    /// Whether a text the user edits (a field) has the keyboard: an app deciding whether
    /// something new may take it (a prompt arriving while a rename is being typed).
    pub fn text_focus(&self) -> Signal<bool> {
        let focus = self.ui.borrow().text_focus();
        focus.unwrap_or_else(|| reactive::signal(false))
    }

    /// Whether the window has the keyboard: a caret blinks only while it does.
    pub fn window_active(&self) -> Signal<bool> {
        let active = self.ui.borrow().window_active();
        active.unwrap_or_else(|| reactive::signal(true))
    }

    /// A signal that follows `target` (a value, signal or closure) by `transition`: see
    /// `motion::animated`.
    pub fn animated<T: Animatable>(&self, target: impl IntoProp<T>, transition: Transition) -> Signal<T> {
        motion::animated(target.into_prop(), transition)
    }
}

/// The clipboard, from a handler (see `Cx::clipboard`).
#[derive(Clone)]
pub struct Clipboard(Rc<RefCell<Ui>>);

impl Clipboard {
    /// Puts `text` on the clipboard, as a copy.
    pub fn copy(&self, text: impl Into<String>) {
        self.0.borrow_mut().request_copy(text.into());
    }

    /// Puts `text` in the primary selection, what a middle click pastes: for a selection a view
    /// makes on its own (selectable texts and fields put theirs there already).
    pub fn set_primary(&self, text: impl Into<String>) {
        self.0.borrow_mut().request_primary(text.into());
    }

    /// Pastes the primary selection into the focused field, at its caret, once it is read.
    pub fn paste_primary(&self) {
        self.0.borrow_mut().request_primary_paste();
    }

    /// What is selected now (see `Selected`), if anything.
    pub fn selected(&self) -> Option<Selected> {
        self.0.borrow_mut().selection_now()
    }

    /// Clears the selection, as Escape does.
    pub fn clear_selection(&self) {
        self.0.borrow_mut().clear_selection();
    }

    /// Copies what Ctrl+C would: the selection of the focused text, or of its selection group
    /// (a context menu's Copy). Returns whether anything was selected.
    pub fn copy_selection(&self) -> bool {
        self.0.borrow_mut().copy_selection()
    }
}

/// What is selected (`Clipboard::selected`): its text as Ctrl+C copies it; for a selection
/// within one text, its bytes there and that text whole (a reader quoting the lines selected).
#[derive(Clone, Debug, PartialEq)]
pub struct Selected {
    pub text: String,
    pub range: Option<std::ops::Range<usize>>,
    pub whole: Option<String>,
}

/// Any view, its type erased: for choosing between views of different types.
pub struct AnyView(Box<dyn FnOnce(&mut Cx) -> NodeId>);

impl AnyView {
    pub fn new(view: impl View + 'static) -> AnyView {
        AnyView(Box::new(move |cx| view.build(cx)))
    }
}

impl View for AnyView {
    fn build(self, cx: &mut Cx) -> NodeId {
        (self.0)(cx)
    }

    fn into_styled(self) -> Styled {
        Styled { inner: self.0, modifiers: Vec::new() }
    }
}

/// Something that builds nodes, once.
pub trait View {
    fn build(self, cx: &mut Cx) -> NodeId;

    /// It with its type erased and no modifiers yet, for `ViewExt`'s methods to add theirs to;
    /// one that has some is given back as it is.
    #[doc(hidden)]
    fn into_styled(self) -> Styled
    where
        Self: Sized + 'static,
    {
        Styled { inner: Box::new(move |cx: &mut Cx| self.build(cx)), modifiers: Vec::new() }
    }
}

/// Children: a tuple of views, or a `Vec` of one kind.
pub trait ViewSeq {
    fn build_seq(self, cx: &mut Cx) -> Vec<NodeId>;
}

impl<V: View> ViewSeq for Vec<V> {
    fn build_seq(self, cx: &mut Cx) -> Vec<NodeId> {
        self.into_iter().map(|v| v.build(cx)).collect()
    }
}

/// No children: an empty box (a spacer, with `.grow(1.0)`).
impl ViewSeq for () {
    fn build_seq(self, _: &mut Cx) -> Vec<NodeId> {
        Vec::new()
    }
}

macro_rules! view_tuples {
    ($($name:ident)+) => {
        impl<$($name: View),+> ViewSeq for ($($name,)+) {
            #[allow(non_snake_case)]
            fn build_seq(self, cx: &mut Cx) -> Vec<NodeId> {
                let ($($name,)+) = self;
                vec![$($name.build(cx)),+]
            }
        }
    };
}

view_tuples!(A);
view_tuples!(A B);
view_tuples!(A B C);
view_tuples!(A B C D);
view_tuples!(A B C D E);
view_tuples!(A B C D E F);
view_tuples!(A B C D E F G);
view_tuples!(A B C D E F G H);
view_tuples!(A B C D E F G H I);
view_tuples!(A B C D E F G H I J);
view_tuples!(A B C D E F G H I J K);
view_tuples!(A B C D E F G H I J K L);

// Properties.

/// A property's value: fixed, or worked out again whenever what it reads changes.
pub enum Prop<T> {
    Const(T),
    Dyn(Rc<dyn Fn() -> T>),
}

impl<T: 'static> Prop<T> {
    /// Calls `apply` with the value now and, if dynamic, again whenever it changes.
    pub fn bind(self, mut apply: impl FnMut(T) + 'static) {
        match self {
            Prop::Const(v) => apply(v),
            Prop::Dyn(f) => reactive::effect(move || apply(f())),
        }
    }

    /// The value now, without depending on it.
    pub fn get_untracked(&self) -> T
    where
        T: Clone,
    {
        match self {
            Prop::Const(v) => v.clone(),
            Prop::Dyn(f) => reactive::untrack(|| f()),
        }
    }
}

/// What a builder method takes for a property: a value, a signal, or a closure.
pub trait IntoProp<T> {
    fn into_prop(self) -> Prop<T>;
}

impl<T, F, R> IntoProp<T> for F
where
    F: Fn() -> R + 'static,
    R: Into<T>,
{
    fn into_prop(self) -> Prop<T> {
        Prop::Dyn(Rc::new(move || self().into()))
    }
}

impl<T> IntoProp<T> for Prop<T> {
    fn into_prop(self) -> Prop<T> {
        self
    }
}

impl<T: Clone + 'static> IntoProp<T> for Signal<T> {
    fn into_prop(self) -> Prop<T> {
        Prop::Dyn(Rc::new(move || self.get()))
    }
}

impl IntoProp<String> for &str {
    fn into_prop(self) -> Prop<String> {
        Prop::Const(self.to_owned())
    }
}

impl IntoProp<String> for String {
    fn into_prop(self) -> Prop<String> {
        Prop::Const(self)
    }
}

impl IntoProp<f32> for f32 {
    fn into_prop(self) -> Prop<f32> {
        Prop::Const(self)
    }
}

impl IntoProp<bool> for bool {
    fn into_prop(self) -> Prop<bool> {
        Prop::Const(self)
    }
}

impl IntoProp<(f32, f32)> for (f32, f32) {
    fn into_prop(self) -> Prop<(f32, f32)> {
        Prop::Const(self)
    }
}

impl IntoProp<Option<Shadow>> for Shadow {
    fn into_prop(self) -> Prop<Option<Shadow>> {
        Prop::Const(Some(self))
    }
}

impl IntoProp<Option<Shadow>> for Option<Shadow> {
    fn into_prop(self) -> Prop<Option<Shadow>> {
        Prop::Const(self)
    }
}

impl IntoProp<Vec<crate::text::Span>> for Vec<crate::text::Span> {
    fn into_prop(self) -> Prop<Vec<crate::text::Span>> {
        Prop::Const(self)
    }
}

impl IntoProp<Vec<crate::ui::LineTint>> for Vec<crate::ui::LineTint> {
    fn into_prop(self) -> Prop<Vec<crate::ui::LineTint>> {
        Prop::Const(self)
    }
}

impl IntoProp<crate::images::ImageData> for crate::images::ImageData {
    fn into_prop(self) -> Prop<crate::images::ImageData> {
        Prop::Const(self)
    }
}

impl IntoProp<crate::images::Fit> for crate::images::Fit {
    fn into_prop(self) -> Prop<crate::images::Fit> {
        Prop::Const(self)
    }
}

impl IntoProp<(Color, Color)> for (Color, Color) {
    fn into_prop(self) -> Prop<(Color, Color)> {
        Prop::Const(self)
    }
}

impl IntoProp<Vec<crate::ui::Stroke>> for Vec<crate::ui::Stroke> {
    fn into_prop(self) -> Prop<Vec<crate::ui::Stroke>> {
        Prop::Const(self)
    }
}

impl IntoProp<Color> for Color {
    fn into_prop(self) -> Prop<Color> {
        Prop::Const(self)
    }
}

// Modifiers every view takes.

pub(crate) enum Modifier {
    /// Changes the node's Taffy style: layout class.
    Layout(Box<dyn FnOnce(&mut Style)>),
    Background(Prop<Color>),
    Gradient(Prop<(Color, Color)>),
    Border(f32, Prop<Color>),
    Radius(f32),
    Shadow(Prop<Option<Shadow>>),
    Visible(Prop<bool>),
    Inert(Prop<bool>),
    Offset(Prop<(f32, f32)>),
    Scale(Prop<f32>),
    Opacity(Prop<f32>),
    Layer,
    OnClick(Handler),
    OnKey(KeyHandler),
    Clip,
    Hovered(Signal<bool>),
    HoverWithin(Signal<bool>),
    Pressed(Signal<bool>),
    Cursor(CursorShape),
    Measure(Signal<(f32, f32)>),
    Popup(Rc<dyn Fn(&mut Cx) -> NodeId>, Signal<bool>, crate::widgets::Popup),
    /// A size along one axis that may change: layout class.
    Width(Prop<f32>),
    Height(Prop<f32>),
    Tooltip(Prop<String>),
    Corners([f32; 4]),
    PanelPart(crate::components::PanelPart),
    Stripe(Prop<Color>),
    Menu(Signal<bool>, Rc<dyn Fn() -> Vec<crate::components::MenuItem>>),
    OnPasteImage(crate::ui::ImageHandler),
    SelectionGroup,
    OnDrop(crate::ui::DropHandler),
    DropHover(Signal<bool>),
    OnButton(MouseButton, On, crate::ui::ClickHandler),
    OnDrag(crate::ui::DragHandler),
    OnWheel(crate::ui::WheelHandler),
    ContextMenu(Rc<dyn Fn() -> Vec<crate::components::MenuItem>>),
    TabStop(bool),
}

/// A view with the modifiers applied, in order, after it's built. Not generic over the view:
/// each modifier of each view would be a type of its own, compiled again (an app has hundreds).
pub struct Styled {
    inner: Box<dyn FnOnce(&mut Cx) -> NodeId>,
    modifiers: Vec<Modifier>,
}

impl View for Styled {
    fn build(self, cx: &mut Cx) -> NodeId {
        let id = (self.inner)(cx);
        for modifier in self.modifiers {
            apply(cx, id, modifier);
        }
        id
    }

    fn into_styled(self) -> Styled {
        self
    }
}

/// Applies a modifier to a built node.
fn apply(cx: &mut Cx, id: NodeId, modifier: Modifier) {
    let ui = cx.ui.clone();
    match modifier {
        Modifier::Layout(f) => ui.borrow_mut().update_style(id, f),
        Modifier::Background(p) => p.bind(move |c| ui.borrow_mut().set_background(id, Some(c))),
        Modifier::Gradient(p) => p.bind(move |g| ui.borrow_mut().set_gradient(id, Some(g))),
        Modifier::Border(width, p) => p.bind(move |c| ui.borrow_mut().set_border(id, width, c)),
        Modifier::Radius(r) => ui.borrow_mut().set_radius(id, r),
        Modifier::Shadow(p) => p.bind(move |s| ui.borrow_mut().set_shadow(id, s)),
        Modifier::Visible(p) => p.bind(move |v| ui.borrow_mut().set_visible(id, v)),
        Modifier::Inert(p) => p.bind(move |v| ui.borrow_mut().set_inert(id, v)),
        Modifier::Offset(p) => p.bind(move |o| ui.borrow_mut().set_offset(id, o)),
        Modifier::Scale(p) => p.bind(move |k| ui.borrow_mut().set_scale(id, k)),
        Modifier::Opacity(p) => p.bind(move |a| ui.borrow_mut().set_opacity(id, a)),
        Modifier::Layer => ui.borrow_mut().set_layer(id, true),
        Modifier::OnClick(h) => ui.borrow_mut().set_on_click(id, h, Scope::current()),
        Modifier::OnKey(h) => ui.borrow_mut().set_on_key(id, h, Scope::current()),
        Modifier::Clip => ui.borrow_mut().set_clip(id, true),
        Modifier::Hovered(s) => ui.borrow_mut().set_hover_signal(id, s),
        Modifier::HoverWithin(s) => ui.borrow_mut().add_hover_watcher(id, s),
        Modifier::Pressed(s) => ui.borrow_mut().set_pressed_signal(id, s),
        Modifier::Cursor(c) => ui.borrow_mut().set_cursor(id, c),
        Modifier::TabStop(on) => ui.borrow_mut().set_tab_stop(id, on),
        Modifier::Measure(s) => ui.borrow_mut().set_measure(id, s),
        Modifier::Popup(content, open, spec) => crate::widgets::attach_popup(cx, id, open, spec, content),
        Modifier::Width(p) => p.bind(move |w| ui.borrow_mut().update_style(id, |s| s.size.width = Dimension::length(w))),
        Modifier::Height(p) => p.bind(move |h| ui.borrow_mut().update_style(id, |s| s.size.height = Dimension::length(h))),
        Modifier::Tooltip(words) => crate::components::tooltip::attach(cx, id, words),
        Modifier::Corners(c) => ui.borrow_mut().set_corners(id, Some(c)),
        Modifier::PanelPart(part) => {
            let theme = cx.theme.clone();
            crate::components::apply_panel_part(cx, id, part, &theme);
        }
        Modifier::Stripe(p) => p.bind(move |c| ui.borrow_mut().set_stripe(id, Some(c))),
        Modifier::Menu(open, items) => crate::components::attach_menu(cx, id, open, items),
        Modifier::SelectionGroup => ui.borrow_mut().set_selection_group(id, true),
        Modifier::OnPasteImage(h) => ui.borrow_mut().set_on_paste_image(id, h, Scope::current()),
        Modifier::OnDrop(h) => ui.borrow_mut().set_on_drop(id, h, Scope::current()),
        Modifier::DropHover(s) => ui.borrow_mut().set_drop_hover(id, s),
        Modifier::OnButton(button, on, h) => ui.borrow_mut().add_button_handler(id, button, on, h, Scope::current()),
        Modifier::OnDrag(h) => ui.borrow_mut().set_on_drag(id, h, Scope::current()),
        Modifier::OnWheel(h) => ui.borrow_mut().set_on_wheel(id, h, Scope::current()),
        Modifier::ContextMenu(items) => crate::components::attach_context_menu(cx, id, items),
    }
}

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

fn styled(mut view: Styled, modifier: Modifier) -> Styled {
    view.modifiers.push(modifier);
    view
}

/// The app's window (`Cx::window`).
#[derive(Clone)]
pub struct WindowControl {
    ui: Rc<RefCell<Ui>>,
    shown: Signal<bool>,
    fullscreen: Signal<bool>,
    maximized: Signal<bool>,
}

impl WindowControl {
    /// Shows it if hidden, and asks for the focus: with `token` (from the tray's click, or
    /// another instance's start), the compositor gives it.
    pub fn show(&self, token: Option<String>) {
        self.shown.set(true);
        self.ui.borrow_mut().request_window(crate::ui::WindowRequest::Show(token));
    }

    /// Unmaps it: it keeps what it shows, and draws nothing until shown again.
    pub fn hide(&self) {
        self.shown.set(false);
        self.ui.borrow_mut().request_window(crate::ui::WindowRequest::Hide);
    }

    /// Ends the run loop.
    pub fn quit(&self) {
        self.ui.borrow_mut().request_window(crate::ui::WindowRequest::Quit);
    }

    /// Whether it is shown.
    pub fn shown(&self) -> Signal<bool> {
        self.shown
    }

    /// Its title, in the title bar and the task manager (`Options::title` until then).
    pub fn set_title(&self, title: impl Into<String>) {
        self.ui.borrow_mut().request_window(crate::ui::WindowRequest::Title(title.into()));
    }

    /// Asks the compositor for it full screen, or back; `fullscreen()` follows what it did.
    pub fn set_fullscreen(&self, on: bool) {
        self.ui.borrow_mut().request_window(crate::ui::WindowRequest::Fullscreen(on));
    }

    /// Full screen if it isn't, back if it is.
    pub fn toggle_fullscreen(&self) {
        self.set_fullscreen(!self.fullscreen.get_untracked());
    }

    /// Whether it is full screen, as the compositor last said.
    pub fn fullscreen(&self) -> Signal<bool> {
        self.fullscreen
    }

    /// Asks for it maximized, or back; `maximized()` follows what the compositor did.
    pub fn set_maximized(&self, on: bool) {
        self.ui.borrow_mut().request_window(crate::ui::WindowRequest::Maximized(on));
    }

    /// Whether it is maximized, as the compositor last said.
    pub fn maximized(&self) -> Signal<bool> {
        self.maximized
    }

    /// Writes a picture of the window to `path`, a PNG at its buffer's size: what it shows once
    /// this update is laid out, its layers and open popups included, drawn apart from the screen
    /// (hidden, it is still drawn). `done` is told how that went, on this thread; quit from there,
    /// not right after asking.
    pub fn screenshot(&self, path: impl Into<std::path::PathBuf>, done: impl FnOnce(std::io::Result<()>) + 'static) {
        self.ui.borrow_mut().request_screenshot(path.into(), Box::new(done), Scope::current());
    }
}

/// Builder methods for every view.
pub trait ViewExt: View + Sized + 'static {
    fn layout(self, f: impl FnOnce(&mut Style) + 'static) -> Styled {
        styled(self.into_styled(), Modifier::Layout(Box::new(f)))
    }

    fn padding(self, all: f32) -> Styled {
        self.layout(move |s| s.padding = taffy::Rect { left: lp(all), right: lp(all), top: lp(all), bottom: lp(all) })
    }

    fn padding_xy(self, x: f32, y: f32) -> Styled {
        self.layout(move |s| s.padding = taffy::Rect { left: lp(x), right: lp(x), top: lp(y), bottom: lp(y) })
    }

    fn gap(self, gap: f32) -> Styled {
        self.layout(move |s| s.gap = taffy::Size { width: lp(gap), height: lp(gap) })
    }

    fn size(self, w: f32, h: f32) -> Styled {
        self.layout(move |s| s.size = taffy::Size { width: Dimension::length(w), height: Dimension::length(h) })
    }

    /// Its width, logical pixels: a value, or a signal or closure (an animated width).
    fn width(self, w: impl IntoProp<f32>) -> Styled {
        styled(self.into_styled(), Modifier::Width(w.into_prop()))
    }

    /// Its height, logical pixels: a value, or a signal or closure (a panel growing open).
    fn height(self, h: impl IntoProp<f32>) -> Styled {
        styled(self.into_styled(), Modifier::Height(h.into_prop()))
    }

    fn min_width(self, w: f32) -> Styled {
        self.layout(move |s| s.min_size.width = taffy::LengthPercentageAuto::length(w))
    }

    fn min_height(self, h: f32) -> Styled {
        self.layout(move |s| s.min_size.height = taffy::LengthPercentageAuto::length(h))
    }

    fn max_width(self, w: f32) -> Styled {
        self.layout(move |s| s.max_size.width = taffy::LengthPercentageAuto::length(w))
    }

    fn max_height(self, h: f32) -> Styled {
        self.layout(move |s| s.max_size.height = taffy::LengthPercentageAuto::length(h))
    }

    /// Takes this share of the space left in its row or column, and may be smaller than what it
    /// holds that way when there is less (a scroll area inside it then scrolls). Without it, a box
    /// is at least as large as what it holds, as in CSS.
    fn grow(self, factor: f32) -> Styled {
        self.layout(move |s| s.flex_grow = factor)
    }

    /// Children centered across the main axis (vertically in a row).
    fn align_center(self) -> Styled {
        self.layout(|s| s.align_items = AlignItems::CENTER)
    }

    /// Children kept at the start across the main axis instead of stretched.
    fn align_start(self) -> Styled {
        self.layout(|s| s.align_items = AlignItems::START)
    }

    fn justify_center(self) -> Styled {
        self.layout(|s| s.justify_content = JustifyContent::CENTER)
    }

    fn justify_between(self) -> Styled {
        self.layout(|s| s.justify_content = JustifyContent::SPACE_BETWEEN)
    }

    /// Its children flow onto more lines when they don't fit (a row of chips), its `.gap()`
    /// between them and between the lines; its lines keep to the start across. It wraps at its
    /// own width: let it stretch across its column, or give it one (in an `align_start` column a
    /// row is as wide as all its children, and never wraps).
    fn wrap(self) -> Styled {
        self.layout(|s| {
            s.flex_wrap = taffy::FlexWrap::Wrap;
            s.align_content = taffy::AlignContent::START;
        })
    }

    fn background(self, color: impl IntoProp<Color>) -> Styled {
        styled(self.into_styled(), Modifier::Background(color.into_prop()))
    }

    /// A fill from the first colour at its top to the second at its bottom, over its background
    /// and within its radius (a fade under a button floating over text).
    fn background_gradient(self, colors: impl IntoProp<(Color, Color)>) -> Styled {
        styled(self.into_styled(), Modifier::Gradient(colors.into_prop()))
    }

    /// A border drawn inside the box; it takes no space.
    fn border(self, width: f32, color: impl IntoProp<Color>) -> Styled {
        styled(self.into_styled(), Modifier::Border(width, color.into_prop()))
    }

    fn radius(self, radius: f32) -> Styled {
        styled(self.into_styled(), Modifier::Radius(radius))
    }

    /// A radius per corner: top-left, top-right, bottom-right, bottom-left (a panel's part,
    /// rounded only at the panel's ends).
    fn corners(self, corners: [f32; 4]) -> Styled {
        styled(self.into_styled(), Modifier::Corners(corners))
    }

    /// That part of a panel spread over a list's rows: `sunken`, rounded only at the panel's
    /// ends (see `components::panel`).
    fn panel_part(self, part: crate::components::PanelPart) -> Styled {
        styled(self.into_styled(), Modifier::PanelPart(part))
    }

    /// A 3 px bar down its left side, inside its box: a quote's, a speaker's. Give it room with
    /// padding.
    fn stripe(self, color: impl IntoProp<Color>) -> Styled {
        styled(self.into_styled(), Modifier::Stripe(color.into_prop()))
    }

    /// A shadow under it (the theme has `shadow_rest` and `shadow_float`), following its
    /// corners. It paints past the box and takes no space.
    fn shadow(self, shadow: impl IntoProp<Option<Shadow>>) -> Styled {
        styled(self.into_styled(), Modifier::Shadow(shadow.into_prop()))
    }

    /// Hidden, it keeps its space and paints nothing, nor does anything under it.
    fn visible(self, visible: impl IntoProp<bool>) -> Styled {
        styled(self.into_styled(), Modifier::Visible(visible.into_prop()))
    }

    /// Inert, it shows but takes no pointer, focus or keys, nor does anything under it (what a
    /// dialog or a page covers). `screens` makes what its screens cover inert.
    fn inert(self, on: impl IntoProp<bool>) -> Styled {
        styled(self.into_styled(), Modifier::Inert(on.into_prop()))
    }

    /// Moves it (and what it holds) by `dx`, `dy` logical pixels, without taking or giving up
    /// layout space: nothing is laid out again. Animate it with `cx.animated`. On a `.layer()`
    /// the compositor moves it, in whole logical pixels, with nothing redrawn.
    fn offset(self, offset: impl IntoProp<(f32, f32)>) -> Styled {
        styled(self.into_styled(), Modifier::Offset(offset.into_prop()))
    }

    /// Scales it, and what it holds, about its centre, without taking or giving up layout space:
    /// nothing is laid out again; text is drawn stretched, so keep scales near 1 or brief (a
    /// press, something appearing). Animate it with `cx.animated`. A `.layer()` under it is
    /// placed by the scale but not drawn scaled.
    fn scale(self, scale: impl IntoProp<f32>) -> Styled {
        styled(self.into_styled(), Modifier::Scale(scale.into_prop()))
    }

    /// Its opacity, 0 to 1, multiplied into what it holds. Fully transparent, it paints nothing
    /// (but still takes pointer input). On a `.layer()` the compositor applies it.
    fn opacity(self, opacity: impl IntoProp<f32>) -> Styled {
        styled(self.into_styled(), Modifier::Opacity(opacity.into_prop()))
    }

    /// Renders it, and what it holds, into a surface of its own that the compositor places,
    /// fades and crops: moving or fading it then redraws nothing. It floats above everything
    /// that isn't in a layer, and costs a swapchain; use it for large things that move.
    fn layer(self) -> Styled {
        styled(self.into_styled(), Modifier::Layer)
    }

    /// Sets `into` while the pointer is over it (and over nothing above it that takes the
    /// pointer).
    fn hovered(self, into: Signal<bool>) -> Styled {
        styled(self.into_styled(), Modifier::Hovered(into))
    }

    /// Sets `into` while the pointer is anywhere within it, over what it holds too (a button in a
    /// row): what shows on a row's hover stays while the pointer goes on to it. Unlike `hovered`,
    /// it doesn't make it take the pointer: a click goes on to what it would.
    fn hover_within(self, into: Signal<bool>) -> Styled {
        styled(self.into_styled(), Modifier::HoverWithin(into))
    }

    /// Sets `into` while a press that went down on it is held.
    fn pressed(self, into: Signal<bool>) -> Styled {
        styled(self.into_styled(), Modifier::Pressed(into))
    }

    /// The pointer's look over it, and over what it holds that has none of its own: `Text` over
    /// text to select, `Pointer` over something to click.
    fn cursor(self, shape: CursorShape) -> Styled {
        styled(self.into_styled(), Modifier::Cursor(shape))
    }

    /// Whether Tab stops on it (what takes a click does, unless told otherwise): focused by
    /// Tab, it shows a ring, and Space or Enter clicks it.
    fn tab_stop(self, on: bool) -> Styled {
        styled(self.into_styled(), Modifier::TabStop(on))
    }

    /// Cuts what it holds to its box: it paints and takes the pointer only inside.
    fn clip(self) -> Styled {
        styled(self.into_styled(), Modifier::Clip)
    }

    /// Tells `into` its laid-out size, logical (before any offset or scale), after each layout
    /// pass that changes it. What reads it runs after that pass; if that changes layout (a box
    /// taking the height its content measured), one more pass follows in the same update,
    /// never a loop. In a list, a row far from the view isn't laid out and tells nothing.
    fn measure(self, into: Signal<(f32, f32)>) -> Styled {
        styled(self.into_styled(), Modifier::Measure(into))
    }

    /// Runs `f` on a click: pressed and released over it.
    fn on_click(self, f: impl FnMut() + 'static) -> Styled {
        styled(self.into_styled(), Modifier::OnClick(Rc::new(RefCell::new(f))))
    }

    /// Runs `f` on a click of the secondary (right) button: pressed and released over it, or
    /// over what it holds unless that takes the button itself. It moves no focus and leaves any
    /// selection as it is. `f` gets where, from its top-left: open a popup there with
    /// `Popup::at`.
    fn on_secondary_click(self, f: impl FnMut(Click) + 'static) -> Styled {
        styled(self.into_styled(), Modifier::OnButton(MouseButton::Secondary, On::Click, Rc::new(RefCell::new(f))))
    }

    /// Runs `f` on a click of the middle button (the wheel's press), as `on_secondary_click`.
    fn on_middle_click(self, f: impl FnMut(Click) + 'static) -> Styled {
        styled(self.into_styled(), Modifier::OnButton(MouseButton::Middle, On::Click, Rc::new(RefCell::new(f))))
    }

    /// Runs `f` when `button` (secondary or middle) goes down over it, or over what it holds
    /// unless that takes the button itself; the release clicks nothing then.
    fn on_button_press(self, button: MouseButton, f: impl FnMut(Click) + 'static) -> Styled {
        styled(self.into_styled(), Modifier::OnButton(button, On::Press, Rc::new(RefCell::new(f))))
    }

    /// A menu of what `items` makes, at the pointer, when the secondary (right) button goes down
    /// over it (or over what it holds, unless that has a menu of its own). `items` runs as it
    /// opens, so it can read what is selected then: the press moves no focus and leaves the
    /// selection be (`cx.clipboard().copy_selection()` for a Copy item). The menu takes the
    /// keyboard as `.menu` does; the compositor flips it to stay on screen.
    fn context_menu(self, items: impl Fn() -> Vec<crate::components::MenuItem> + 'static) -> Styled {
        styled(self.into_styled(), Modifier::ContextMenu(Rc::new(items)))
    }

    /// Makes it draggable with the primary button: `f` is told the drag's start (the press),
    /// each move while the button is held (the pointer stays with it outside its box and the
    /// window), and its end (the release). Positions come from its top-left as it was at the
    /// press, logical pixels. It takes the pointer as a clickable view does; its `cursor` stays
    /// while it is dragged, `Grab` turning to `Grabbing`.
    fn on_drag(self, f: impl FnMut(Drag) + 'static) -> Styled {
        styled(self.into_styled(), Modifier::OnDrag(Rc::new(RefCell::new(f))))
    }

    /// Offers `f` the wheel (and touchpad scrolling) over it before any scroll area under the
    /// pointer moves: with its modifiers and where the pointer is. True takes it: nothing
    /// scrolls (Ctrl+wheel zooming an image). The nearest view's comes first.
    fn on_wheel(self, f: impl FnMut(Wheel) -> bool + 'static) -> Styled {
        styled(self.into_styled(), Modifier::OnWheel(Rc::new(RefCell::new(f))))
    }

    /// While `open` holds, shows what `content` builds in a popup beside it: a raised card with
    /// the theme's floating shadow, in a surface of its own above the window, placed where `spec`
    /// says (the compositor moves it to stay on screen). It fades and slides in, and fades out
    /// before it goes; what `content` built goes with it. Dismissed (a click outside a `grab`
    /// popup, Escape, this view gone), it sets `open` false.
    fn popup<V: View + 'static>(self, open: Signal<bool>, spec: crate::widgets::Popup, content: impl Fn() -> V + 'static) -> Styled {
        styled(self.into_styled(), Modifier::Popup(Rc::new(move |cx: &mut Cx| content().build(cx)), open, spec))
    }

    /// While `open` holds, a menu of what `items` makes, below it: it takes the keyboard (Up,
    /// Down, Enter), and choosing an item, Escape or a click elsewhere closes it (see
    /// `components::menus`). Open it from the view's `.on_click`.
    fn menu(self, open: Signal<bool>, items: impl Fn() -> Vec<crate::components::MenuItem> + 'static) -> Styled {
        styled(self.into_styled(), Modifier::Menu(open, Rc::new(items)))
    }

    /// A few words about it, shown above it once the pointer has rested on it for 600 ms (see
    /// `components::tooltip`). An empty text shows nothing.
    fn tooltip(self, words: impl IntoProp<String>) -> Styled {
        styled(self.into_styled(), Modifier::Tooltip(words.into_prop()))
    }

    /// Lets one selection run across the selectable texts it holds, as a chat's paragraphs, lists
    /// and code read as one: a drag goes from one into the next, Shift and a press extends it,
    /// Ctrl+A takes them all, Ctrl+C copies the parts a blank line apart, and Escape or a press
    /// elsewhere clears it. Texts far from the view (in a long list) are selected and copied too.
    fn selection_group(self) -> Styled {
        styled(self.into_styled(), Modifier::SelectionGroup)
    }

    /// Takes an image pasted (Ctrl+V) while it, or a field inside it, has the focus: `f` gets its
    /// type (`image/png` first, then JPEG, WebP, GIF) and bytes. A clipboard with text as well is
    /// pasted as its text (spreadsheet cells come with a picture of them).
    fn on_paste_image(self, f: impl FnMut(&str, Vec<u8>) + 'static) -> Styled {
        styled(self.into_styled(), Modifier::OnPasteImage(Rc::new(RefCell::new(f))))
    }

    /// Takes files, links or text dragged onto it from another window (a file manager, a
    /// browser): `f` gets what was dropped once it is read. A list of links (`text/uri-list`) is
    /// taken first, as local paths and other links; else text. The innermost view under the drag
    /// that takes drops gets it; a drop elsewhere is refused (the source shows that).
    fn on_drop(self, f: impl FnMut(crate::ui::Dropped) + 'static) -> Styled {
        styled(self.into_styled(), Modifier::OnDrop(Rc::new(RefCell::new(f))))
    }

    /// Sets `into` while a drag that a view's `.on_drop` would take is over it or over a view
    /// inside it ("Drop to attach"); it clears when the drag leaves or is let go.
    fn drop_hover(self, into: Signal<bool>) -> Styled {
        styled(self.into_styled(), Modifier::DropHover(into))
    }

    /// Runs `f` for each key while it, or a view inside it, has the focus: the focused view's
    /// own first, then outward. True: handled, it goes no further.
    fn on_key(self, f: impl FnMut(&KeyEvent) -> bool + 'static) -> Styled {
        styled(self.into_styled(), Modifier::OnKey(Rc::new(RefCell::new(f))))
    }
}

impl<V: View + 'static> ViewExt for V {}
