//! The widgets: rows and columns, text, a button, a spinner, a text field, and keyed lists.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;
use std::time::Duration;

use taffy::{Dimension, FlexDirection, LengthPercentage, Position, Style};

use crate::style::StyleRun;
use crate::text::{Span, SpanStyle, TextStyle};
use crate::theme::{Theme, TypeSize};
use crate::reactive::{self, Scope, Signal};
use crate::motion;
use crate::images::{Fit, ImageData};
use crate::ui::{Align, Axes, BoxStyle, Color, EditMode, LinkHandler, NodeId, PopupSpec, Side, Stroke};
use crate::view::{Cx, IntoProp, Prop, View, ViewSeq};

const SPIN_STEP: Duration = Duration::from_nanos(1_000_000_000 / 12);

// Rows and columns.

pub struct Stack<C> {
    direction: FlexDirection,
    children: C,
}

/// Children one under the other, stretched to its width.
pub fn column<C: ViewSeq>(children: C) -> Stack<C> {
    Stack { direction: FlexDirection::Column, children }
}

/// Children side by side.
pub fn row<C: ViewSeq>(children: C) -> Stack<C> {
    Stack { direction: FlexDirection::Row, children }
}

impl<C: ViewSeq> View for Stack<C> {
    fn build(self, cx: &mut Cx) -> NodeId {
        let id = new_stack(cx, self.direction);
        let children = self.children.build_seq(cx);
        fill_stack(cx, id, children);
        id
    }
}

fn fill_stack(cx: &mut Cx, id: NodeId, children: Vec<NodeId>) {
    cx.ui.borrow_mut().set_children(id, &children);
}

fn new_stack(cx: &mut Cx, direction: FlexDirection) -> NodeId {
    cx.ui.borrow_mut().new_box(BoxStyle::default(), Style { flex_direction: direction, ..Style::default() })
}

// Scrolling.

pub struct Scroll<V> {
    content: V,
    axes: Axes,
    follow_end: bool,
    control: Option<ScrollControl>,
    tracked: bool,
}

/// Drives a scroll area from outside, and says where it is: made with `ScrollControl::new()`,
/// given to `scroll(…).control(c)`, then used from handlers (a "newest" button).
#[derive(Clone)]
pub struct ScrollControl {
    area: Rc<RefCell<Option<(NodeId, std::rc::Weak<RefCell<crate::ui::Ui>>)>>>,
    near_end: Signal<bool>,
    /// Where to show from, asked before the area was built.
    pending_y: Rc<std::cell::Cell<Option<f32>>>,
    /// A row to bring into view, asked before the area was built.
    pending_row: Rc<std::cell::Cell<Option<(usize, f32)>>>,
}

impl ScrollControl {
    /// One for a scroll area not built yet; its signal is owned by the current scope.
    pub fn new() -> ScrollControl {
        ScrollControl { area: Rc::default(), near_end: reactive::signal(true), pending_y: Rc::default(), pending_row: Rc::default() }
    }

    fn with(&self, f: impl FnOnce(&mut crate::ui::Ui, NodeId) -> bool) -> bool {
        let Some((id, ui)) = self.area.borrow().as_ref().and_then(|(id, ui)| Some((*id, ui.upgrade()?))) else { return false };
        let moved = f(&mut ui.borrow_mut(), id);
        moved
    }

    /// Whether the area is within half its height of its end (true until it is built).
    pub fn near_end(&self) -> Signal<bool> {
        self.near_end
    }

    /// Jumps to the end: following its end, it follows again.
    pub fn to_end(&self) -> bool {
        self.with(|ui, id| ui.scroll_to_end(id))
    }

    pub fn to_start(&self) -> bool {
        self.with(|ui, id| ui.scroll_to_start(id))
    }

    /// Jumps so that its content's `y` (logical, from the content's top) is at the top of what
    /// shows. Asked before the area is built or laid out, it goes there once it is.
    pub fn to_y(&self, y: f32) -> bool {
        if self.area.borrow().is_none() {
            self.pending_y.set(Some(y));
            return false;
        }
        self.with(|ui, id| ui.scroll_to_y(id, y))
    }

    /// Brings row `i` of the list it shows (the first `for_rows` or list inside it) into view,
    /// `align` saying where: 0 its top at the top of what shows, 0.5 centred, 1 its bottom at the
    /// bottom. It lands there exactly, even when the rows between had only estimated heights.
    /// Asked before the area is built, it goes there once it is.
    pub fn to_row(&self, i: usize, align: f32) -> bool {
        if self.area.borrow().is_none() {
            self.pending_row.set(Some((i, align)));
            return false;
        }
        self.with(|ui, id| ui.list_row_in(id, i).is_some_and(|row| ui.scroll_to_view(id, row, align)))
    }

    /// Brings `view` (a node inside the area) into view, `align` as for `to_row`.
    pub fn to_view(&self, view: NodeId, align: f32) -> bool {
        self.with(|ui, id| ui.scroll_to_view(id, view, align))
    }
}

impl Default for ScrollControl {
    fn default() -> ScrollControl {
        ScrollControl::new()
    }
}

/// Shows `content` clipped to its own box, scrolled up and down by the wheel, the touchpad or
/// its scrollbar. Give it a height, or `.grow(1.0)` in a column, or it is as tall as its content
/// and has nothing to scroll. Scrolling moves the content without laying anything out again, and
/// damages only this box. Scroll areas nest: see `ui::scrolling` for which one a gesture moves.
pub fn scroll<V: View>(content: V) -> Scroll<V> {
    Scroll { content, axes: Axes::VERTICAL, follow_end: false, control: None, tracked: false }
}

impl<V> Scroll<V> {
    /// Scrolls sideways instead: its content keeps its own width.
    pub fn horizontal(mut self) -> Scroll<V> {
        self.axes = Axes::HORIZONTAL;
        self
    }

    /// Scrolls both ways.
    pub fn both(mut self) -> Scroll<V> {
        self.axes = Axes::BOTH;
        self
    }

    /// Opens at its end and stays there as its content grows, while it rests there: a chat
    /// being written. Scrolling away stops following; scrolling back to the end starts it again.
    pub fn follow_end(mut self) -> Scroll<V> {
        self.follow_end = true;
        self
    }

    /// Its scrollbars always 8 px wide over a faint track, the thumb as short as a twentieth of
    /// it (a long chat or file, where the bar says where you are), instead of thin until hovered.
    pub fn tracked(mut self) -> Scroll<V> {
        self.tracked = true;
        self
    }

    /// Lets `control` drive it and say where it is.
    pub fn control(mut self, control: ScrollControl) -> Scroll<V> {
        self.control = Some(control);
        self
    }
}

impl<V: View> View for Scroll<V> {
    fn build(self, cx: &mut Cx) -> NodeId {
        let zero = taffy::LengthPercentageAuto::length(0.0);
        let id = cx.ui.borrow_mut().new_scroll(Style { min_size: taffy::Size { width: zero, height: zero }, ..Style::default() }, self.axes);
        let content = self.content.build(cx);
        cx.ui.borrow_mut().set_children(id, &[content]);
        if self.follow_end {
            cx.ui.borrow_mut().set_follow_end(id, true);
        }
        if self.tracked {
            cx.ui.borrow_mut().set_scroll_tracked(id, true);
        }
        if let Some(control) = self.control {
            *control.area.borrow_mut() = Some((id, Rc::downgrade(&cx.ui)));
            cx.ui.borrow_mut().set_near_end_signal(id, control.near_end);
            if let Some(y) = control.pending_y.take() {
                cx.ui.borrow_mut().scroll_to_y(id, y);
            }
            if let Some((i, align)) = control.pending_row.take() {
                let mut ui = cx.ui.borrow_mut();
                if let Some(row) = ui.list_row_in(id, i) {
                    ui.scroll_to_view(id, row, align);
                }
            }
        }
        id
    }
}

// Text.

pub struct Text {
    content: Prop<String>,
    size: Option<f32>,
    color: Option<Prop<Color>>,
    dim: bool,
    selectable: bool,
    elide: bool,
    elide_middle: bool,
}

/// Text: a string, or a signal or closure that gives one.
pub fn text(content: impl IntoProp<String>) -> Text {
    Text { content: content.into_prop(), size: None, color: None, dim: false, selectable: false, elide: false, elide_middle: false }
}

impl Text {
    /// Its font size, logical pixels.
    pub fn size(mut self, size: f32) -> Text {
        self.size = Some(size);
        self
    }

    pub fn color(mut self, color: impl IntoProp<Color>) -> Text {
        self.color = Some(color.into_prop());
        self
    }

    /// One line, cut short with an ellipsis when its box is narrower; in a row it gives way to
    /// what is beside it. Not with `.selectable()`.
    pub fn elide(mut self) -> Text {
        self.elide = true;
        self
    }

    /// As `elide`, but cut in the middle: it keeps its start and its end, and a path keeps its
    /// whole file name while that fits (`~/src/…/widgets.rs`).
    pub fn elide_middle(mut self) -> Text {
        self.elide = true;
        self.elide_middle = true;
        self
    }

    /// The theme's dim color, for secondary text.
    pub fn dim(mut self) -> Text {
        self.dim = true;
        self
    }

    /// The user can select it (drag, double or triple click, Ctrl+A) and copy it.
    pub fn selectable(mut self) -> Text {
        self.selectable = true;
        self
    }
}

/// Makes a text node selectable, in the theme's colours.
fn make_selectable(cx: &Cx, id: NodeId) {
    let theme = &cx.theme;
    cx.ui.borrow_mut().set_editing(id, EditMode::Select, theme.accent, theme.accent_soft);
}

/// How the theme sets text: its families, and the body size unless `size` says otherwise, on
/// the type scale's line height for that size (a size off the scale: the font's own).
fn text_style(theme: &Theme, size: Option<f32>, color: Color) -> TextStyle {
    let size = size.unwrap_or(theme.type_scale.body.size);
    TextStyle { family: theme.ui_font.clone(), mono_family: theme.mono_font.clone(), size, line: theme.type_scale.line_for(size), color, code: None }
}

impl View for Text {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let color = if self.dim { theme.text_dim } else { theme.text };
        let initial = self.content.get_untracked();
        let id = cx.ui.borrow_mut().new_styled_text(&initial, text_style(&theme, self.size, color));
        if let Prop::Dyn(_) = self.content {
            let ui = cx.ui.clone();
            self.content.bind(move |s| ui.borrow_mut().set_text(id, &s));
        }
        if let Some(c) = self.color {
            let ui = cx.ui.clone();
            c.bind(move |c| ui.borrow_mut().set_text_color(id, c));
        }
        if self.elide {
            cx.ui.borrow_mut().set_elide(id, true);
            cx.ui.borrow_mut().set_elide_middle(id, self.elide_middle);
        } else if self.selectable {
            make_selectable(cx, id);
        }
        id
    }
}

// Styled text.

pub struct Rich {
    spans: Prop<Vec<Span>>,
    size: Option<TypeSize>,
    color: Option<Prop<Color>>,
    on_link: Option<LinkHandler>,
    selectable: bool,
    elide: bool,
    elide_middle: bool,
}

/// Text made of spans, each with its own weight, style, size, colour, code background or link:
/// `rich(vec![span("Read "), span("the guide").link("…"), span(" first.")])`. A link shows in
/// the theme's link colour, underlines while hovered, and hands its target to `.on_link`.
pub fn rich(spans: impl IntoProp<Vec<Span>>) -> Rich {
    Rich { spans: spans.into_prop(), size: None, color: None, on_link: None, selectable: false, elide: false, elide_middle: false }
}

impl Rich {
    /// One of the theme's type sizes, with its line height (body otherwise).
    pub fn size(mut self, size: TypeSize) -> Rich {
        self.size = Some(size);
        self
    }

    pub fn color(mut self, color: impl IntoProp<Color>) -> Rich {
        self.color = Some(color.into_prop());
        self
    }

    /// Called with a link's target when it is clicked.
    pub fn on_link(mut self, f: impl FnMut(&str) + 'static) -> Rich {
        self.on_link = Some(Rc::new(RefCell::new(f)));
        self
    }

    /// One line, cut short with an ellipsis when its box is narrower (see `Text::elide`).
    pub fn elide(mut self) -> Rich {
        self.elide = true;
        self
    }

    /// One line, cut in the middle when its box is narrower (see `Text::elide_middle`).
    pub fn elide_middle(mut self) -> Rich {
        self.elide = true;
        self.elide_middle = true;
        self
    }

    /// The user can select it and copy it.
    pub fn selectable(mut self) -> Rich {
        self.selectable = true;
        self
    }
}

/// The theme's colours for what spans ask by role: code on `code`, links in `link`.
fn themed(theme: &Theme, mut spans: Vec<Span>) -> Vec<Span> {
    for s in &mut spans {
        if s.style.code && s.style.background.is_none() {
            s.style.background = Some(theme.code);
        }
        if s.style.link.is_some() && s.style.color.is_none() {
            s.style.color = Some(theme.link);
        }
    }
    spans
}

impl View for Rich {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let size = self.size.unwrap_or(theme.type_scale.body);
        let style = TextStyle { line: Some(size.line), ..text_style(&theme, Some(size.size), theme.text) };
        let id = cx.ui.borrow_mut().new_rich(&themed(&theme, self.spans.get_untracked()), style);
        if let Prop::Dyn(_) = self.spans {
            let ui = cx.ui.clone();
            let theme = theme.clone();
            self.spans.bind(move |s| ui.borrow_mut().set_spans(id, &themed(&theme, s)));
        }
        if let Some(c) = self.color {
            let ui = cx.ui.clone();
            c.bind(move |c| ui.borrow_mut().set_text_color(id, c));
        }
        if let Some(h) = self.on_link {
            cx.ui.borrow_mut().set_on_link(id, h, Scope::current());
        }
        if self.elide {
            cx.ui.borrow_mut().set_elide(id, true);
            cx.ui.borrow_mut().set_elide_middle(id, self.elide_middle);
        } else if self.selectable {
            make_selectable(cx, id);
        }
        id
    }
}

// Icons.

/// A picture (`image`): its pixels and how it fills its box.
pub struct ImageView {
    data: Prop<ImageData>,
    fit: Prop<Fit>,
}

/// A picture of the pixels `data` gives (a value, a signal or a closure): as large as its pixels
/// (a device pixel each), shrunk to the width it is given and to its `max_width` and
/// `max_height`, keeping its shape, unless given a size. Its corners follow its `radius`. A new
/// picture repaints it, or lays it out again if its size differs.
pub fn image(data: impl IntoProp<ImageData>) -> ImageView {
    ImageView { data: data.into_prop(), fit: Prop::Const(Fit::Contain) }
}

impl ImageView {
    /// How it fills its box (`Fit::Contain` unless told): a viewer's `Fit::Zoom` changing with
    /// its zoom and centre repaints its box and nothing else.
    pub fn fit(mut self, fit: impl IntoProp<Fit>) -> ImageView {
        self.fit = fit.into_prop();
        self
    }
}

impl View for ImageView {
    fn build(self, cx: &mut Cx) -> NodeId {
        let id = cx.ui.borrow_mut().new_image(self.data.get_untracked());
        let ui = cx.ui.clone();
        if let Prop::Dyn(_) = &self.data {
            self.data.bind(move |d| ui.borrow_mut().set_image(id, d));
        }
        let ui = cx.ui.clone();
        self.fit.bind(move |f| ui.borrow_mut().set_fit(id, f));
        id
    }
}

pub struct IconView {
    icon: crate::icons::Glyph,
    size: f32,
    color: Option<Prop<Color>>,
    rotation: Option<Prop<f32>>,
}

/// A line icon (or a filled shape, `filled(path)`), 16 logical pixels square, in the theme's dim
/// text colour unless given one.
pub fn icon(icon: impl Into<crate::icons::Glyph>) -> IconView {
    IconView { icon: icon.into(), size: 16.0, color: None, rotation: None }
}

impl IconView {
    /// Its width and height, logical pixels.
    pub fn size(mut self, size: f32) -> IconView {
        self.size = size;
        self
    }

    pub fn color(mut self, color: impl IntoProp<Color>) -> IconView {
        self.color = Some(color.into_prop());
        self
    }

    /// Turned clockwise by this many degrees about its centre (a chevron opening): a paint
    /// change, nothing laid out. Ink further than half its size from its centre can be cut off
    /// at angles other than right angles.
    pub fn rotation(mut self, degrees: impl IntoProp<f32>) -> IconView {
        self.rotation = Some(degrees.into_prop());
        self
    }
}

impl View for IconView {
    fn build(self, cx: &mut Cx) -> NodeId {
        let id = cx.ui.borrow_mut().new_icon(self.icon, self.size, cx.theme.text_dim);
        if let Some(c) = self.color {
            let ui = cx.ui.clone();
            c.bind(move |c| ui.borrow_mut().set_icon_color(id, c));
        }
        if let Some(r) = self.rotation {
            let ui = cx.ui.clone();
            r.bind(move |r| ui.borrow_mut().set_rotation(id, r));
        }
        id
    }
}

// Spinner.

pub struct Spinner;

// Empty.

pub struct Empty;

/// Nothing: no space, and no gap in the row or column it is in. What a `switch` builds when
/// there is nothing to show; the switch then drops out of its parent's gaps too.
pub fn empty() -> Empty {
    Empty
}

impl View for Empty {
    fn build(self, cx: &mut Cx) -> NodeId {
        cx.ui.borrow_mut().new_box(BoxStyle::default(), Style { display: taffy::Display::None, ..Style::default() })
    }
}

// Switch.

/// What `switch` makes. Not generic over the key and the view, so that all it does is compiled
/// once.
pub struct Switch {
    /// Works out the key again: whether it is another than last time.
    changed: Box<dyn FnMut() -> bool>,
    /// Builds the view of the key last worked out.
    build: Box<dyn Fn(&mut Cx) -> NodeId>,
}

/// A view made again whenever `key` gives something new: the old one, and all it made, goes.
/// For a page per state (signed out, connected, settings), or a part whose shape follows data
/// (a select whose options arrive later). Only `key` is watched: what `build` reads directly
/// doesn't make it again (what the views it builds read, they follow themselves). Its box is a
/// column holding the view, and takes on how the view sits in a row or column (its grow and
/// shrink, its least and most size, its own alignment): a switch is laid out as its view is. Its
/// own modifiers win over that.
pub fn switch<K, V>(key: impl Fn() -> K + 'static, build: impl Fn(K) -> V + 'static) -> Switch
where
    K: PartialEq + Clone + 'static,
    V: View + 'static,
{
    erased(Box::new(key), Box::new(move |k, cx| build(k).build(cx)))
}

/// `switch`, compiled once per type of key and not per closure.
fn erased<K: PartialEq + Clone + 'static>(key: Box<dyn Fn() -> K>, build: Box<dyn Fn(K, &mut Cx) -> NodeId>) -> Switch {
    let last: Rc<RefCell<Option<K>>> = Rc::new(RefCell::new(None));
    let current = last.clone();
    let changed = move || {
        let k = key();
        let changed = last.borrow().as_ref() != Some(&k);
        if changed {
            *last.borrow_mut() = Some(k);
        }
        changed
    };
    let build = move |cx: &mut Cx| {
        let k = current.borrow().clone().expect("the key is worked out before the view is built");
        build(k, cx)
    };
    Switch { changed: Box::new(changed), build: Box::new(build) }
}

impl View for Switch {
    fn build(self, cx: &mut Cx) -> NodeId {
        let holder = cx.ui.borrow_mut().new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, ..Style::default() });
        let owner = Scope::current();
        let mut cx = cx.fork();
        let (mut changed, build) = (self.changed, self.build);
        let mut shown: Option<(Scope, NodeId)> = None;
        // How the view sits in its parent, as last taken on: a value the holder no longer has was
        // set on the switch itself (a modifier), and stays.
        let mut taken = ItemStyle::of(&Style::default());
        reactive::effect(move || {
            if !changed() {
                return;
            }
            if let Some((scope, node)) = shown.take() {
                scope.dispose();
                cx.ui.borrow_mut().remove(node);
            }
            let scope = owner.child();
            let node = scope.run(|| reactive::untrack(|| build(&mut cx)));
            let mut ui = cx.ui.borrow_mut();
            ui.set_children(holder, &[node]);
            // Showing nothing (`empty()`), it is nothing too: no gap around it.
            let display = if ui.display(node) == taffy::Display::None { taffy::Display::None } else { taffy::Display::Flex };
            ui.update_style(holder, |s| s.display = display);
            let wanted = ui.style(node).map(|s| ItemStyle::of(&s)).unwrap_or(taken);
            ui.update_style(holder, |s| taken = taken.take_on(s, wanted));
            drop(ui);
            shown = Some((scope, node));
        });
        holder
    }
}

/// How a view sits in the row or column it is in.
#[derive(Clone, Copy, PartialEq)]
struct ItemStyle {
    grow: f32,
    shrink: f32,
    basis: Dimension,
    min: taffy::Size<taffy::LengthPercentageAuto>,
    max: taffy::Size<taffy::LengthPercentageAuto>,
    align_self: Option<taffy::AlignSelf>,
}

impl ItemStyle {
    fn of(s: &Style) -> ItemStyle {
        ItemStyle { grow: s.flex_grow, shrink: s.flex_shrink, basis: s.flex_basis, min: s.min_size, max: s.max_size, align_self: s.align_self }
    }

    /// Puts `wanted` into `s` wherever `s` still has what was taken on last (`self`); a value
    /// set since, by someone else, stays. Returns what is taken on now.
    fn take_on(self, s: &mut Style, wanted: ItemStyle) -> ItemStyle {
        let mut now = self;
        macro_rules! field {
            ($own:ident, $style:expr) => {
                if $style == self.$own {
                    $style = wanted.$own;
                    now.$own = wanted.$own;
                }
            };
        }
        field!(grow, s.flex_grow);
        field!(shrink, s.flex_shrink);
        field!(basis, s.flex_basis);
        field!(min, s.min_size);
        field!(max, s.max_size);
        field!(align_self, s.align_self);
        now
    }
}

// Strokes.

pub struct Strokes {
    lines: Prop<Vec<Stroke>>,
}

/// Lines through points, in a box sized by its modifiers (`.size`, `.width`, `.grow`): a graph,
/// a connector. Points are logical, from the box's top-left; new ones repaint the box alone.
pub fn strokes(lines: impl IntoProp<Vec<Stroke>>) -> Strokes {
    Strokes { lines: lines.into_prop() }
}

impl View for Strokes {
    fn build(self, cx: &mut Cx) -> NodeId {
        let id = cx.ui.borrow_mut().new_strokes(Style::default());
        let ui = cx.ui.clone();
        self.lines.bind(move |lines| ui.borrow_mut().set_strokes(id, lines));
        id
    }
}

/// Eight dots turning, 12 steps a second, while it's shown; hidden, it costs nothing. Every
/// spinner steps on one clock (`reactive::interval_aligned`): several show the same step and
/// wake the loop together. With reduced motion (`Theme::reduced_motion`) it stands still. 22 px
/// unless given a `.size(w, h)`.
pub fn spinner() -> Spinner {
    Spinner
}

/// The shared clock's spinner step at `now`.
fn spin_step(now: std::time::Instant) -> u32 {
    (now.saturating_duration_since(reactive::clock_epoch()).as_nanos() / SPIN_STEP.as_nanos()) as u32
}

impl View for Spinner {
    fn build(self, cx: &mut Cx) -> NodeId {
        // Never squeezed by what is beside it in a row, as an icon isn't: it would turn smaller
        // and larger as a long text beside it changed.
        let style = Style { size: taffy::Size { width: Dimension::length(22.0), height: Dimension::length(22.0) }, flex_shrink: 0.0, ..Style::default() };
        let id = cx.ui.borrow_mut().new_spinner(cx.theme.accent, style);
        if cx.theme.reduced_motion || motion::reduced() {
            return id;
        }
        let shown = cx.ui.borrow_mut().shown_signal(id);
        let ui = cx.ui.clone();
        // The timer lives in the effect's run: when the spinner is hidden, the rerun stops it.
        reactive::effect(move || {
            if !shown.get() {
                return;
            }
            // Shown, it takes the step the others show now.
            ui.borrow_mut().set_spinner_step(id, spin_step(reactive::now()));
            let ui = ui.clone();
            reactive::interval_aligned(SPIN_STEP, move || {
                ui.borrow_mut().set_spinner_step(id, spin_step(reactive::now()));
            });
        });
        id
    }
}

// Editor.

/// An editor's styling hook: a text in, its runs out.
pub(crate) type StyleHook = Rc<dyn Fn(&str) -> Vec<StyleRun>>;

pub struct Editor {
    pub(crate) value: Signal<String>,
    pub(crate) multiline: bool,
    pub(crate) placeholder: Prop<String>,
    pub(crate) size: Option<TypeSize>,
    pub(crate) styling: Option<StyleHook>,
    /// Code, with tab stops so many characters apart (`TextStyle::code`).
    pub(crate) code: Option<u8>,
}

/// Text the user edits, two-way with `value`: typing sets it, setting it replaces the text. One
/// line unless `.multiline()`; Enter then breaks the line, else it goes on to the views around
/// (a form's submit). The caret is the accent, the selection `accent_soft`; the caret blinks
/// only while it has the focus and the window has the keyboard.
pub fn editor(value: Signal<String>) -> Editor {
    Editor { value, multiline: false, placeholder: Prop::Const(String::new()), size: None, styling: None, code: None }
}

impl Editor {
    pub fn multiline(mut self) -> Editor {
        self.multiline = true;
        self
    }

    /// Shown dim while it is empty.
    pub fn placeholder(mut self, text: impl IntoProp<String>) -> Editor {
        self.placeholder = text.into_prop();
        self
    }

    /// One of the theme's type sizes (body otherwise).
    pub fn size(mut self, size: TypeSize) -> Editor {
        self.size = Some(size);
        self
    }

    /// Styles the text as it is typed: `hook` gives runs of `style` flags for a text (Kapelle's
    /// `composer_style::runs`), called once per change of the text. Bold, italic, struck, code,
    /// links, code blocks and headings are drawn as such; a `SYMBOL` run shows dimmed on the
    /// caret's line and takes no space elsewhere (unless its line holds nothing else);
    /// `BLOCK_SYMBOL`s always show, dimmed.
    pub fn styling(mut self, hook: impl Fn(&str) -> Vec<StyleRun> + 'static) -> Editor {
        self.styling = Some(Rc::new(hook));
        self
    }
}

/// The spans an editor's runs make, the caret on `line`: from the hook's runs for `text`, kept
/// in `cache` while the text stays the same.
fn style_spans(theme: &Theme, base: f32, hook: &dyn Fn(&str) -> Vec<StyleRun>, cache: &RefCell<Option<(String, Vec<StyleRun>)>>, text: &str, line: std::ops::Range<usize>) -> Vec<(std::ops::Range<usize>, SpanStyle)> {
    use crate::style::*;
    let mut cache = cache.borrow_mut();
    if cache.as_ref().is_none_or(|(t, _)| t != text) {
        *cache = Some((text.to_owned(), hook(text)));
    }
    let runs = &cache.as_ref().unwrap().1;
    // Symbols alone on their line stay: hidden, the line would take no height.
    let mut symbol = vec![false; text.len()];
    for r in runs.iter().filter(|r| r.flags & SYMBOL != 0) {
        if let Some(s) = symbol.get_mut(r.range.clone()) {
            s.fill(true);
        }
    }
    let bare = |at: usize| {
        let l = hard_line(text, at);
        text[l.clone()].char_indices().all(|(i, c)| c.is_whitespace() || symbol[l.start + i])
    };
    runs.iter()
        // The hook's ranges come from outside: only those on characters of this text.
        .filter(|r| r.range.end <= text.len() && !r.range.is_empty() && text.is_char_boundary(r.range.start) && text.is_char_boundary(r.range.end))
        .map(|r| {
            let f = r.flags;
            let mut s = SpanStyle::default();
            if f & STRONG != 0 {
                s.weight = Some(600);
            }
            if f & EMPHASIS != 0 {
                s.italic = true;
            }
            if f & STRIKE != 0 {
                s.strike = true;
            }
            if f & CODE != 0 {
                s.code = true;
                s.mono = true;
                s.background = Some(theme.code);
            }
            if f & LINK != 0 {
                s.color = Some(theme.link);
                s.underline = true;
            }
            if f & CODE_BLOCK != 0 {
                s.mono = true;
            }
            // Headings take the type scale's larger steps, with their line heights.
            let level = (f & HEADING_MASK) >> HEADING_SHIFT;
            if level > 0 {
                if let Some(step) = theme.type_scale.heading_step(base, level) {
                    s.size = Some(step.size);
                    s.line = Some(step.line);
                }
                s.weight = Some(600);
            }
            if f & BLOCK_SYMBOL != 0 {
                s.color = Some(theme.text_faint);
            }
            if f & SYMBOL != 0 {
                let revealed = r.range.start >= line.start && r.range.start <= line.end;
                if revealed || bare(r.range.start) {
                    s.color = Some(theme.text_faint);
                } else {
                    s.hidden = true;
                }
            }
            (r.range.clone(), s)
        })
        .collect()
}

/// The hard line (between line breaks) holding byte `at` of `text`.
fn hard_line(text: &str, at: usize) -> std::ops::Range<usize> {
    let at = text.floor_char_boundary(at);
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

impl View for Editor {
    fn build(self, cx: &mut Cx) -> NodeId {
        self.build_parts(cx).0
    }
}

impl Editor {
    /// Builds it: the box holding it and its placeholder, its text node, and whether that has
    /// the focus.
    pub(crate) fn build_parts(self, cx: &mut Cx) -> (NodeId, NodeId, Signal<bool>) {
        let theme = cx.theme.clone();
        let size = self.size.unwrap_or(theme.type_scale.body);
        let style = TextStyle { line: Some(size.line), code: self.code, ..text_style(&theme, Some(size.size), theme.text) };
        let value = self.value;
        let (id, holder) = {
            let mut ui = cx.ui.borrow_mut();
            let id = ui.new_styled_text(&value.get_untracked(), style);
            // Empty, it is still a line tall, to click into.
            ui.update_style(id, |s| s.min_size.height = taffy::LengthPercentageAuto::length(size.line));
            ui.set_editing(id, EditMode::Edit { multiline: self.multiline }, theme.accent, theme.accent_soft);
            ui.set_edit_value(id, value);
            if let Some(hook) = self.styling {
                let theme = theme.clone();
                let cache = RefCell::new(None);
                let base = size.size;
                ui.set_styler(id, Rc::new(move |text: &str, line| style_spans(&theme, base, &*hook, &cache, text, line)));
            }
            let holder = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, ..Style::default() });
            (id, holder)
        };
        let placeholder = Text { content: self.placeholder, size: Some(size.size), color: None, dim: true, selectable: false, elide: false, elide_middle: false }.build(cx);
        {
            let mut ui = cx.ui.borrow_mut();
            ui.update_style(placeholder, |s| {
                s.position = Position::Absolute;
                s.inset = taffy::Rect { left: LengthPercentage::length(0.0).into(), top: LengthPercentage::length(0.0).into(), right: taffy::LengthPercentageAuto::auto(), bottom: taffy::LengthPercentageAuto::auto() };
            });
            ui.set_children(holder, &[id, placeholder]);
        }
        let ui = cx.ui.clone();
        reactive::effect(move || {
            let empty = value.with(|v| v.is_empty());
            ui.borrow_mut().set_visible(placeholder, empty);
        });
        // Set from outside: the text follows (an edit's own value is its text already).
        let ui = cx.ui.clone();
        reactive::effect(move || value.with(|v| ui.borrow_mut().set_text(id, v)));
        let focus = reactive::signal(false);
        let activity = reactive::signal(0u32);
        {
            let mut ui = cx.ui.borrow_mut();
            ui.set_focus_signal(id, focus);
            ui.set_edit_activity(id, activity);
        }
        // The blink lives in the effect's run: losing the focus or the keyboard stops it, and
        // each edit or move starts it again from shown. After `caret_rest` without either, it
        // stays lit (and wakes nothing), as Qt's does.
        let active = cx.window_active();
        let (blink, rest) = (theme.caret_blink, theme.caret_rest);
        let resting = reactive::signal(false);
        reactive::effect(move || {
            activity.get();
            let on = focus.get() && active.get();
            reactive::untrack(|| resting.set(false));
            if on && !rest.is_zero() && !blink.is_zero() {
                reactive::timeout(rest, move || resting.set(true));
            }
        });
        let ui = cx.ui.clone();
        reactive::effect(move || {
            activity.get();
            let on = focus.get() && active.get();
            ui.borrow_mut().set_caret_on(id, on);
            if !on || blink.is_zero() || resting.get() {
                return;
            }
            let ui = ui.clone();
            let mut shown = true;
            reactive::interval(blink, move || {
                shown = !shown;
                ui.borrow_mut().set_caret_on(id, shown);
            });
        });
        (holder, id, focus)
    }
}

// Popups.

/// Where and how a popup opens: `Popup::below()` (or `above`, `right`, `left`), aligned at the
/// anchor's start unless told otherwise, 4 px from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Popup {
    side: Side,
    align: Align,
    gap: f32,
    grab: bool,
    input: bool,
    radius: Option<f32>,
    at: Option<Signal<usize>>,
    point: Option<Signal<(f32, f32)>>,
}

impl Popup {
    fn on(side: Side) -> Popup {
        Popup { side, align: Align::Start, gap: 4.0, grab: false, input: true, radius: None, at: None, point: None }
    }

    /// At a point of its view (logical, from its top-left, as a `Click` gives it): its card's
    /// corner there, opening down and right, or flipped up or left by the compositor where that
    /// wouldn't fit on screen. A right-click's menu.
    pub fn at(point: Signal<(f32, f32)>) -> Popup {
        Popup { gap: 0.0, point: Some(point), ..Popup::on(Side::Below) }
    }

    pub fn below() -> Popup {
        Popup::on(Side::Below)
    }

    pub fn above() -> Popup {
        Popup::on(Side::Above)
    }

    pub fn right() -> Popup {
        Popup::on(Side::Right)
    }

    pub fn left() -> Popup {
        Popup::on(Side::Left)
    }

    pub fn align_start(mut self) -> Popup {
        self.align = Align::Start;
        self
    }

    pub fn align_center(mut self) -> Popup {
        self.align = Align::Center;
        self
    }

    pub fn align_end(mut self) -> Popup {
        self.align = Align::End;
        self
    }

    /// Its distance from the anchor, logical pixels.
    pub fn gap(mut self, gap: f32) -> Popup {
        self.gap = gap;
        self
    }

    /// A menu's: it takes the keyboard, and a click outside it or Escape closes it.
    pub fn grab(mut self) -> Popup {
        self.grab = true;
        self
    }

    /// A tooltip's: the pointer passes through it.
    pub fn no_input(mut self) -> Popup {
        self.input = false;
        self
    }

    /// Beside byte `at` of its view's text (an editor's or a selectable text's), not its box: a
    /// field's suggestions beside the word they complete. It follows the byte as it changes.
    pub fn at_text(mut self, at: Signal<usize>) -> Popup {
        self.at = Some(at);
        self
    }

    /// Its card's corners (the theme's large radius otherwise).
    pub fn radius(mut self, radius: f32) -> Popup {
        self.radius = Some(radius);
        self
    }
}

/// How far a popup's card slides in from, toward its anchor.
const SLIDE: f32 = 4.0;
/// How long a closing popup fades before it goes: the theme's quick tween, and a frame.
const CLOSE: Duration = Duration::from_millis(140);

/// An open popup: the scope its content lives in, and whether it is to show (false while it fades
/// out).
type OpenPopup = (Scope, Signal<bool>, NodeId);

/// Opens `content` in a popup beside `anchor` while `open` holds; see `ViewExt::popup`.
pub(crate) fn attach_popup(cx: &Cx, anchor: NodeId, open: Signal<bool>, spec: Popup, content: Rc<dyn Fn(&mut Cx) -> NodeId>) {
    let owner = Scope::current();
    let cx = cx.fork();
    // The popup's scope (a child of the anchor's: the popup goes with its view), and whether it
    // is to show (false while it fades out).
    let current: Rc<std::cell::Cell<Option<OpenPopup>>> = Default::default();
    reactive::effect(move || {
        let want = open.get();
        let now = current.get();
        // Dismissed, its surface is the compositor's no longer: opened again, it is made anew.
        let dismissed = now.is_some_and(|(_, _, root)| cx.ui.borrow().popup_is_dismissed(root));
        match (want, now) {
            (true, Some((_, shown, _))) if !dismissed => shown.set(true),
            (true, old) => {
                if let Some((scope, _, _)) = old {
                    scope.dispose();
                }
                let scope = owner.child();
                let (shown, root) = scope.run(|| build_popup(&cx, anchor, open, spec, &*content));
                current.set(Some((scope, shown, root)));
            }
            (false, Some((scope, shown, _))) => {
                shown.set(false);
                // Owned by this run: opening again before it fires stops it.
                let current = current.clone();
                reactive::timeout(CLOSE, move || {
                    current.set(None);
                    scope.dispose();
                });
            }
            (false, None) => {}
        }
    });
}

/// Builds a popup's card around its content and opens it; returns whether it is to show, set
/// true at once so that it animates in.
fn build_popup(cx: &Cx, anchor: NodeId, open: Signal<bool>, spec: Popup, content: &dyn Fn(&mut Cx) -> NodeId) -> (Signal<bool>, NodeId) {
    let mut cx = cx.fork();
    let theme = cx.theme.clone();
    let inner = content(&mut cx);
    let ui = cx.ui.clone();
    let shadow = theme.shadow_float;
    let margin = (shadow.spread + 3.0 * shadow.blur + shadow.offset.0.abs().max(shadow.offset.1.abs()) + SLIDE + 1.0).ceil();
    let (root, card) = {
        let mut ui = ui.borrow_mut();
        let border_color = if theme.controls.strong_popup_border { theme.border_strong } else { theme.border };
        let card = ui.new_box(
            BoxStyle { background: Some(theme.raised), border: theme.controls.border, border_color, radius: spec.radius.unwrap_or(theme.radii.large), shadow: Some(shadow), ..BoxStyle::default() },
            Style { flex_direction: FlexDirection::Column, ..Style::default() },
        );
        ui.set_children(card, &[inner]);
        let root = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, ..Style::default() });
        ui.set_children(root, &[card]);
        ui.set_opacity(root, 0.0);
        ui.open_popup(root, anchor, PopupSpec { side: spec.side, align: spec.align, gap: spec.gap, grab: spec.grab, input: spec.input, margin, point: spec.point.is_some() }, Some(open));
        ui.set_popup_at(root, spec.at);
        ui.set_popup_point(root, spec.point);
        (root, card)
    };
    let shown = reactive::signal(false);
    let target = move || if shown.get() { 1.0 } else { 0.0 };
    let fade = motion::animated(Prop::Dyn(Rc::new(target)), theme.motion.quick);
    let grow = motion::animated(Prop::Dyn(Rc::new(target)), theme.motion.gentle);
    let toward = match spec.side {
        Side::Below => (0.0, -SLIDE),
        Side::Above => (0.0, SLIDE),
        Side::Right => (-SLIDE, 0.0),
        Side::Left => (SLIDE, 0.0),
    };
    let u = ui.clone();
    reactive::effect(move || u.borrow_mut().set_opacity(root, fade.get()));
    let u = ui.clone();
    reactive::effect(move || {
        let g = grow.get();
        let mut ui = u.borrow_mut();
        ui.set_scale(card, 1.0 - 0.03 * (1.0 - g));
        ui.set_offset(card, (toward.0 * (1.0 - g), toward.1 * (1.0 - g)));
    });
    reactive::on_cleanup(move || ui.borrow_mut().remove(root));
    shown.set(true);
    (shown, root)
}

// Keyed lists.

pub struct ForEach<T, K, KF, VF> {
    items: Signal<Vec<T>>,
    key: KF,
    view: VF,
    _k: std::marker::PhantomData<fn() -> K>,
}

/// A list with a view per item of `items`, keyed by `key`: the views stack top to bottom at the
/// list's width, each laid out on its own (see `Ui::new_list`). A change inserts, removes and
/// moves only the items it touches; a kept item's view is never rebuilt, but its signal is set to
/// the item's new value (which reruns nothing if the value is the same).
pub fn for_each<T, K, V, KF, VF>(items: Signal<Vec<T>>, key: KF, view: VF) -> ForEach<T, K, KF, VF>
where
    T: Clone + PartialEq + 'static,
    K: Hash + Eq + 'static,
    V: View,
    KF: Fn(&T) -> K + 'static,
    VF: Fn(Signal<T>) -> V + 'static,
{
    ForEach { items, key, view, _k: std::marker::PhantomData }
}

struct Item<T> {
    scope: Scope,
    value: Signal<T>,
    node: NodeId,
}

impl<T, K, V, KF, VF> View for ForEach<T, K, KF, VF>
where
    T: Clone + PartialEq + 'static,
    K: Hash + Eq + 'static,
    V: View,
    KF: Fn(&T) -> K + 'static,
    VF: Fn(Signal<T>) -> V + 'static,
{
    fn build(self, cx: &mut Cx) -> NodeId {
        let id = cx.ui.borrow_mut().new_list(Style::default());
        // Items live under the list's own scope, not the effect's run: a rerun mustn't dispose
        // the items it keeps.
        let owner = Scope::current();
        // The items, in the order shown.
        let items: Rc<RefCell<Vec<Item<T>>>> = Rc::new(RefCell::new(Vec::new()));
        let mut cx = cx.fork();
        let (key, view, list) = (self.key, self.view, self.items);
        reactive::effect(move || {
            list.with(|values| {
                let mut shown = items.borrow_mut();
                // The common case: the same keys in the same order. Only the items whose value
                // changed are told; the tree isn't touched.
                let same = shown.len() == values.len() && shown.iter().zip(values).all(|(item, v)| item.value.with_untracked(|old| key(old) == key(v)));
                if same {
                    for (item, v) in shown.iter().zip(values) {
                        if item.value.with_untracked(|old| old != v) {
                            item.value.set(v.clone());
                        }
                    }
                    return;
                }
                let mut old: HashMap<K, Item<T>> = shown.drain(..).map(|item| (item.value.with_untracked(|v| key(v)), item)).collect();
                let mut children = Vec::with_capacity(values.len());
                for v in values {
                    let item = match old.remove(&key(v)) {
                        Some(item) => {
                            if item.value.with_untracked(|old| old != v) {
                                item.value.set(v.clone());
                            }
                            item
                        }
                        None => {
                            let scope = owner.child();
                            let (value, node) = scope.run(|| {
                                let value = reactive::signal(v.clone());
                                (value, view(value).build(&mut cx))
                            });
                            Item { scope, value, node }
                        }
                    };
                    children.push(item.node);
                    shown.push(item);
                }
                for (_, item) in old {
                    item.scope.dispose();
                    cx.ui.borrow_mut().remove(item.node);
                }
                cx.ui.borrow_mut().set_children(id, &children);
            });
        });
        id
    }
}

// Rows: a list whose items change one at a time.

/// A list for `for_rows`, each item in a signal of its own: changing an item reruns only what
/// reads that item, and nothing walks the list. Inserting and removing change the list. Made for
/// data that arrives as operations on rows (Kapelle's `RowOp::{Set, Insert, Remove}`).
///
/// A removed item's signal is disposed by the `for_rows` showing it, once its view is gone.
pub struct Rows<T: 'static> {
    items: Signal<Vec<(Scope, Signal<T>)>>,
    owner: Scope,
}

impl<T> Clone for Rows<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Rows<T> {}

impl<T: PartialEq + 'static> Rows<T> {
    /// Rows holding `values`, owned by the current scope.
    pub fn new(values: impl IntoIterator<Item = T>) -> Rows<T> {
        let owner = Scope::current();
        let items = values.into_iter().map(|v| Self::make(owner, v)).collect();
        Rows { items: reactive::signal(items), owner }
    }

    fn make(owner: Scope, value: T) -> (Scope, Signal<T>) {
        let scope = owner.child();
        (scope, scope.run(|| reactive::signal(value)))
    }

    /// How many there are; the running effect now depends on the list (not on any item).
    pub fn len(&self) -> usize {
        self.items.with(Vec::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The signal of item `i`.
    pub fn row(&self, i: usize) -> Signal<T> {
        self.items.with_untracked(|v| v[i].1)
    }

    /// Sets item `i`; nothing happens if it is the same.
    pub fn set(&self, i: usize, value: T) {
        self.row(i).set(value);
    }

    /// Changes item `i` in place.
    pub fn update(&self, i: usize, f: impl FnOnce(&mut T)) {
        self.row(i).update(f);
    }

    /// Inserts `value` at `i`, shifting what follows.
    pub fn insert(&self, i: usize, value: T) {
        let item = Self::make(self.owner, value);
        self.items.update(|v| v.insert(i, item));
    }

    pub fn push(&self, value: T) {
        let n = self.items.with_untracked(Vec::len);
        self.insert(n, value);
    }

    /// Moves item `from` to `to` (an index once it is out): its view, kept, moves with it.
    pub fn move_row(&self, from: usize, to: usize) {
        if from == to {
            return;
        }
        self.items.update(|v| {
            let item = v.remove(from);
            v.insert(to, item);
        });
    }

    /// Removes item `i`.
    pub fn remove(&self, i: usize) {
        self.items.update(|v| {
            v.remove(i);
        });
    }

    /// Replaces every item with `values`, in one change of the list: the old items' views go and
    /// each new one is made (another thread opened).
    pub fn replace(&self, values: impl IntoIterator<Item = T>) {
        let items: Vec<_> = values.into_iter().map(|v| Self::make(self.owner, v)).collect();
        self.items.update(|v| *v = items);
    }

    /// How many there are, without depending on the list.
    pub fn len_untracked(&self) -> usize {
        self.items.with_untracked(Vec::len)
    }

    /// Item `i`'s value now, without depending on it.
    pub fn get_untracked(&self, i: usize) -> T
    where
        T: Clone,
    {
        self.row(i).get_untracked()
    }
}

/// An item `for_rows` shows, in order: the item's own scope and signal, its view's scope, and
/// its view's node (a placeholder until its view is made).
type Shown<T> = (Scope, Signal<T>, Scope, Rc<std::cell::Cell<NodeId>>);

pub struct ForRows<T: 'static, VF> {
    rows: Rows<T>,
    view: VF,
}

/// A list with a view per item of `rows`, each made from the item's own signal: a changed item
/// updates its view and touches nothing else; an inserted or removed one changes the list (see
/// `for_each` for how the views are laid out).
pub fn for_rows<T, V, VF>(rows: Rows<T>, view: VF) -> ForRows<T, VF>
where
    T: PartialEq + 'static,
    V: View,
    VF: Fn(Signal<T>) -> V + 'static,
{
    ForRows { rows, view }
}

impl<T, V, VF> View for ForRows<T, VF>
where
    T: PartialEq + 'static,
    V: View,
    VF: Fn(Signal<T>) -> V + 'static,
{
    fn build(self, cx: &mut Cx) -> NodeId {
        let id = cx.ui.borrow_mut().new_list(Style::default());
        let owner = Scope::current();
        let shown: Rc<RefCell<Vec<Shown<T>>>> = Rc::new(RefCell::new(Vec::new()));
        let cx = Rc::new(cx.fork());
        let (view, items) = (Rc::new(self.view), self.rows.items);
        reactive::effect(move || {
            items.with(|items| {
                let mut shown = shown.borrow_mut();
                // What stayed at either end, by identity: a change in between (an insertion, a
                // removal) is all that is looked at.
                let prefix = shown.iter().zip(items).take_while(|(s, i)| s.1 == i.1).count();
                let room = shown.len().min(items.len()) - prefix;
                let suffix = shown.iter().rev().zip(items.iter().rev()).take(room).take_while(|(s, i)| s.1 == i.1).count();
                let (old_end, new_end) = (shown.len() - suffix, items.len() - suffix);
                if prefix == old_end && prefix == new_end {
                    return;
                }
                let mut old: HashMap<Signal<T>, Shown<T>> = shown.drain(prefix..old_end).map(|s| (s.1, s)).collect();
                // A few rows put where rows are near the view (a reply added at the end) are made
                // at once, as they'd be in the next pass anyway; many (a list filled) wait.
                let at_once = new_end - prefix <= 16 && cx.ui.borrow().near_insert(id, prefix);
                let middle: Vec<_> = items[prefix..new_end]
                    .iter()
                    .map(|&(row_scope, row)| {
                        old.remove(&row).unwrap_or_else(|| {
                            if at_once {
                                let scope = owner.child();
                                let mut cx = cx.fork();
                                let node = scope.run(|| reactive::untrack(|| view(row).build(&mut cx)));
                                return (row_scope, row, scope, Rc::new(std::cell::Cell::new(node)));
                            }
                            // A placeholder now; its view is made when it first comes near the
                            // view, and takes its place: a long list opens at the cost of what
                            // shows.
                            let scope = owner.child();
                            let placeholder = cx.ui.borrow_mut().new_box(BoxStyle::default(), Style::default());
                            let node = Rc::new(std::cell::Cell::new(placeholder));
                            let (view, cx, made) = (view.clone(), cx.clone(), node.clone());
                            cx.ui.clone().borrow_mut().defer_row(placeholder, Box::new(move || {
                                if !scope.is_alive() {
                                    return;
                                }
                                let mut cx = cx.fork();
                                let built = scope.run(|| reactive::untrack(|| view(row).build(&mut cx)));
                                cx.ui.borrow_mut().put_made_row(placeholder, built);
                                made.set(built);
                            }));
                            (row_scope, row, scope, node)
                        })
                    })
                    .collect();
                let nodes: Vec<NodeId> = middle.iter().map(|m| m.3.get()).collect();
                shown.splice(prefix..prefix, middle);
                cx.ui.borrow_mut().splice_children(id, prefix..old_end, &nodes);
                // Out of the list first (removing a node takes it out of its parent's children,
                // which would shift the splice), then gone.
                for (_, (row_scope, _, scope, node)) in old {
                    scope.dispose();
                    row_scope.dispose();
                    cx.ui.borrow_mut().remove(node.get());
                }
            });
        });
        id
    }
}
