//! The retained tree under the views: nodes with parents and children, laid out by Taffy, each
//! knowing what it paints and which pixels that touches.
//!
//! A node keeps where it is relative to its parent, and the bounds of its whole subtree relative
//! to itself. Where it is in the window, its clip and its opacity are worked out while walking
//! down the tree, so painting and hit-testing skip every subtree outside the damage or away from
//! the pointer, and a parent that moves carries its subtree along without visiting it.
//!
//! Every change has a class. A paint change (colors, visibility, a spinner's step) damages the
//! node where it is. A layout change (text, font size, style) marks the node and its ancestors
//! dirty; the next layout pass runs Taffy, then goes down only along dirty paths and into nodes
//! whose size changed: a node that only moved is damaged where it was and where it is, as a
//! whole, and not entered. Scrolling changes a scroll area's offset and damages its viewport;
//! nothing is placed again. A setter that changes nothing damages nothing.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use taffy::{AvailableSpace, TaffyTree};

use crate::damage::Region;
use crate::geom::{LRect, Rect};
use crate::reactive::{Scope, Signal};
use crate::render::{Batch, Instance};

mod caret;
mod drops;
mod editing;
mod focus;
mod groups;
mod images;
mod layers;
mod lint;
mod lists;
mod numbers;
mod pointer;
mod popups;
mod scrolling;

pub use popups::{Align, PopupInfo, PopupSpec, Side};
pub use pointer::{MouseButton, Click, Drag, DragPhase, Wheel};
pub(crate) use pointer::{Call, ClickHandler, DragHandler, On, WheelHandler};

pub use editing::EditMode;
pub use drops::{DropKind, Dropped};
pub(crate) use drops::DropHandler;
use editing::EditState;

use images::ImageNode;
use layers::LayerState;
use lists::ListState;
pub use scrolling::{Axes, Axis};
use scrolling::{BarDrag, Gesture, ScrollState};
use crate::text::{Band, Change, Ghost, Last, Painted, Span, SpanStyle, TextBlock, TextStyle, TextSystem, join_spans, text_change};
use crate::theme::Shadow;
use crate::keys::{KeyHandler, Mods};

pub use taffy::Style;

/// Straight RGBA, sRGB-encoded, 0..1.
pub type Color = [f32; 4];

/// A color from `0xRRGGBB`.
pub fn rgb(hex: u32) -> Color {
    let c = |s: u32| ((hex >> s) & 0xff) as f32 / 255.0;
    [c(16), c(8), c(0), 1.0]
}

pub(crate) type Handler = Rc<RefCell<dyn FnMut()>>;
pub(crate) type LinkHandler = Rc<RefCell<dyn FnMut(&str)>>;
pub(crate) type KeyHandlers = Vec<(KeyHandler, Scope)>;
/// What takes an image pasted: its type (`image/png`) and its bytes, as the clipboard had them.
pub(crate) type ImageHandler = Rc<RefCell<dyn FnMut(&str, Vec<u8>)>>;

/// The pointer's look over a view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Default,
    /// Something to click: a link.
    Pointer,
    /// Text to select or edit: the I-beam.
    Text,
    Grab,
    Grabbing,
    NotAllowed,
    /// A splitter between columns, and between rows.
    ColResize,
    RowResize,
    /// An edge to drag sideways, or up and down.
    EwResize,
    NsResize,
    Move,
    Crosshair,
    ZoomIn,
    ZoomOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId {
    index: u32,
    generation: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoxStyle {
    pub background: Option<Color>,
    /// A fill from its top colour to its bottom one, over its background.
    pub gradient: Option<(Color, Color)>,
    /// Drawn only; it takes no layout space.
    pub border: f32,
    pub border_color: Color,
    pub radius: f32,
    /// A radius per corner instead (top-left, top-right, bottom-right, bottom-left): a panel's
    /// part rounded only at the panel's ends. A shadow keeps `radius`.
    pub corners: Option<[f32; 4]>,
    /// A bar down its left side, inside its box (a quote's, a speaker's).
    pub stripe: Option<Color>,
    /// Painted under it, past its box.
    pub shadow: Option<Shadow>,
}

/// How wide a stripe is: a decoration, like a border, not spacing.
pub const STRIPE: f32 = 3.0;

struct TextNode {
    text: String,
    style: TextStyle,
    /// Byte ranges of `text` styled their own way; empty for plain text.
    spans: Vec<(std::ops::Range<usize>, SpanStyle)>,
    block: Option<TextBlock>,
    /// Its width unbroken, physical pixels: a box at least this wide doesn't wrap it.
    natural: f32,
    /// Its paragraphs as on screen while its new text waits for the next layout pass: that pass
    /// damages only where the two differ.
    painted: Option<Painted>,
    /// Its last shape, while its new text waits to be shaped: the paragraphs that stay the same
    /// are kept from it, not shaped again.
    stale: Option<TextBlock>,
    /// Where its text and spans differ from what `stale` was shaped from, if known.
    change: Option<Change>,
    /// It changed while on screen: its next shape says what its paragraphs in this band of it
    /// (what shows, and as much around) were.
    want_ghosts: Option<Band>,
    /// Set when it can be selected (and edited).
    edit: Option<Box<EditState>>,
    /// Runs of lines drawn tinted behind the glyphs, across its whole box.
    tints: Vec<LineTint>,
    /// One line, cut short with an ellipsis when its box is narrower (`elide`); and the
    /// characters its shape now keeps, if it was cut, with the width it was cut for.
    elide: bool,
    elided: Option<(usize, f32)>,
    /// Elided, it is cut in the middle (a path keeps its file name), not at its end.
    elide_middle: bool,
}

/// What an elided text ends in.
const ELLIPSIS: &str = "…";

/// A run of a text's lines (its `\n`-separated lines, counted from 0) tinted behind its glyphs,
/// across the text's whole box: a diff's added and removed lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineTint {
    pub first: usize,
    pub count: usize,
    pub color: Color,
}

/// A rect moved down by `y` (a paragraph's top).
fn shift_y(r: Rect, y: f32) -> Rect {
    let dy = y as i32;
    if r.is_empty() { r } else { Rect { y0: r.y0 + dy, y1: r.y1 + dy, ..r } }
}

/// Shapes its text if it isn't, from its last shape's paragraphs where they still hold, and
/// keeps what was on screen if it is to damage only what changed.
fn ensure_block(text: &mut TextSystem, t: &mut TextNode, scale: f32) {
    if t.block.is_some() {
        return;
    }
    let band = t.want_ghosts.take().filter(|_| t.painted.is_none());
    let (shown, spans) = if t.elide { elide_line(&t.text, &t.spans) } else { (Cow::Borrowed(t.text.as_str()), Cow::Borrowed(t.spans.as_slice())) };
    let (mut block, painted) = text.reshape(&shown, &t.style, &spans, scale, Last { block: t.stale.take(), change: t.change.take(), band, lines: t.edit.as_deref().and_then(|e| e.lines.as_ref()) });
    if painted.is_some() {
        t.painted = painted;
    }
    t.natural = TextSystem::size_at(&mut block, None).0;
    t.block = Some(block);
}

/// What a text's glyphs cover, physical pixels relative to its text origin: exact once its glyph
/// quads are made; before, its layout box with an em around it. That holds the ink of any text but
/// marks stacked more than an em past their line, which can show a scroll step late at the edge
/// of a view: a text whose estimate reaches into view gets its quads, and then its real ink.
fn text_ink(t: &TextNode, scale: f32) -> Rect {
    let marks = t.edit.as_deref().map_or(Rect::EMPTY, |e| e.marks_bounds());
    marks.union(&match &t.block {
        None => Rect::EMPTY,
        Some(b) if b.rasterized => b.ink,
        Some(b) => {
            let size = t.spans.iter().filter_map(|(_, s)| s.size).fold(t.style.size, f32::max);
            let m = (size * scale).ceil() as i32;
            Rect::new(-m, -m, b.size.0.ceil() as i32 + 2 * m, b.size.1.ceil() as i32 + 2 * m)
        }
    })
}

/// An icon: its image in the atlas once it was shown, and the size in physical pixels that
/// image is for.
struct IconNode {
    icon: crate::icons::Glyph,
    size: f32,
    color: Color,
    /// Clockwise, radians.
    rotation: f32,
    image: Option<(u32, Rect)>,
}

enum Kind {
    Box,
    Text(Box<TextNode>),
    Icon(IconNode),
    Spinner { step: u32, color: Color },
    Strokes(Vec<Stroke>),
    Image(ImageNode),
    Numbers(Box<numbers::Numbers>),
}

/// A line through points (logical, from its node's top-left), `width` wide with round caps and
/// joins. A translucent one darkens where its segments meet: give a graph's lines opaque
/// colours.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub points: Vec<(f32, f32)>,
    pub width: f32,
    pub color: Color,
}

struct Node {
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    taffy: taffy::NodeId,
    kind: Kind,
    /// Background, border and corners: any node can have them, painted under what it holds.
    decor: BoxStyle,
    /// Its padding and layout border (left, top, right, bottom): where its content starts.
    inset: [f32; 4],
    /// Its own visibility; `shown` also needs every ancestor's.
    visible: bool,
    /// It and everything under it take no pointer, focus or keys (`ViewExt::inert`).
    inert: bool,
    shown: bool,
    shown_signal: Option<Signal<bool>>,
    /// Where Taffy put it within its parent's content, and its size, logical, as last placed.
    loc: (f32, f32),
    size: (f32, f32),
    /// Moved by this much, logical, without taking layout space; and the move last placed (a
    /// layer's in whole logical pixels).
    offset: (f32, f32),
    placed_offset: (f32, f32),
    /// Scaled by this about its centre, with what it holds, without taking or giving up layout
    /// space; and the scale last placed.
    scale: f32,
    placed_scale: f32,
    /// Its own opacity, multiplied into what it holds.
    opacity: f32,
    /// What it holds is cut to its box.
    clips: bool,
    /// Told its size, logical, each time a layout pass gives it a new one.
    measure: Option<Signal<(f32, f32)>>,
    /// Told its box within its parent's (logical; a list's row: where the list stacked it) each
    /// time a layout pass moves or sizes it.
    place_watch: Option<Signal<LRect>>,
    /// Set when it's the root of a layer.
    layer: Option<Box<LayerState>>,
    placed: bool,
    /// Its own content changed (text, inset, scale): prepared and repainted on the next pass.
    content_dirty: bool,
    /// It or something under it changed since the last pass: the pass goes down to it.
    dirty: bool,
    /// What it and everything under it may paint or take the pointer in, logical, relative to
    /// its top-left; layers under it are left out (they paint elsewhere). A scroll area's is its
    /// own box: what it holds is clipped to it.
    sub: LRect,
    /// A layer is somewhere under it.
    has_layers: bool,
    /// Scratch for one pass over a set of nodes (`Ui::epoch` marks those in the set).
    mark: u32,
    /// Whether any of it showed within its scroll areas and the window, as last looked
    /// (only for nodes with a `shown_signal`).
    in_view: bool,
    /// Set when it's a list (see `lists.rs`).
    list: Option<Box<ListState>>,
    /// In a list: the root it is laid out under, and where the list stacked it (logical, within
    /// the list's content).
    wrapper: Option<taffy::NodeId>,
    stack: (f32, f32),
    /// The height it was stacked with: its own if it was laid out, else its list's estimate.
    row_h: f32,
    /// In a list: laid out (it was near the view). A row never laid out has no layout, no
    /// glyphs, is not placed and paints nothing.
    row_laid: bool,
    /// Its height was known once (laid out, then dropped at a new width): that, not the list's
    /// estimate, is where it is stacked until laid out again.
    row_known: bool,
    on_click: Option<(Handler, Scope)>,
    on_link: Option<(LinkHandler, Scope)>,
    /// Told keys while it or a view under it has the focus.
    on_key: Vec<(KeyHandler, Scope)>,
    /// Takes an image pasted while it or a view under it has the focus (`ViewExt::on_paste_image`).
    on_paste_image: Option<(ImageHandler, Scope)>,
    /// Its other buttons', drag's and wheel's handlers (`pointer.rs`).
    hooks: Option<Box<pointer::Hooks>>,
    /// The pointer's look over it (and what it holds that says nothing).
    cursor: Option<CursorShape>,
    /// Told while the pointer is over it, and while a press on it is held: the widget's own,
    /// and any watcher's.
    hover: Vec<Signal<bool>>,
    pressed: Vec<Signal<bool>>,
    /// Counted up on each press within it: a press and its release in one batch still count.
    presses: Vec<Signal<u32>>,
    /// Told while the pointer is anywhere within it, what is above notwithstanding; watching
    /// takes nothing from what is under the pointer (a tooltip's view).
    watch_hover: Vec<Signal<bool>>,
    focus: Option<Signal<bool>>,
    /// A press on it focuses this instead (a field's text, pressed in the field's padding).
    focus_to: Option<NodeId>,
    /// Takes no press, click or focus, nor does anything under it; still takes hover.
    disabled: bool,
    scroll: Option<Box<ScrollState>>,
    /// A selection group: a selection can run across the texts under it (`groups.rs`).
    group: bool,
    /// Whether Tab stops on it (`focus.rs`): unset, it doesn't.
    tab: Option<bool>,
}

/// Where a parent places its children: its content's origin (logical, in the window), the
/// surface they paint into and its origin (logical, in the window), the clip (physical, in the
/// surface), the opacity so far, and what of the window the pointer can reach there.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ctx {
    origin: (f32, f32),
    surface: Option<NodeId>,
    surface_origin: (f32, f32),
    clip: Option<Rect>,
    alpha: f32,
    reach: Option<LRect>,
    /// How much its children are scaled, by the scales of their ancestors.
    zoom: f32,
}

/// A node where it is: its box in the window and in its surface, and what it paints with.
#[derive(Clone, Copy, Debug)]
struct Placed {
    bounds: LRect,
    local: LRect,
    surface: Option<NodeId>,
    surface_origin: (f32, f32),
    clip: Option<Rect>,
    alpha: f32,
    reach: Option<LRect>,
    /// How much it is scaled, its own scale and its ancestors': its box is scaled already; what
    /// it draws inside is scaled by this.
    zoom: f32,
}

/// How many nodes the last passes visited, for measuring and tests: placed by a layout pass,
/// moved whole without being entered, painted (passed the damage test), and tested for the
/// pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Visits {
    pub placed: usize,
    pub moved: usize,
    pub painted: usize,
    pub hit: usize,
    /// List children laid out on their own.
    pub rows: usize,
    /// Texts whose glyph quads were made on coming into view.
    pub rasterized: usize,
    /// Layout passes run.
    pub passes: usize,
}

/// How many pixels beyond its rectangle a primitive may paint: none. Every quad is drawn as its
/// own whole-pixel rectangle (anti-aliasing fades within it), so its rectangle is exactly what it
/// can touch, and damage needs no margin.
const AA: i32 = 0;
/// Spinner dots, and the part of its box each dot's diameter takes.
const DOTS: u32 = 8;
const DOT: f32 = 0.22;
/// At or under this opacity, a node and what it holds paint nothing.
const INVISIBLE: f32 = 0.002;

pub struct Ui {
    nodes: Vec<(u32, Option<Node>)>,
    free: Vec<u32>,
    taffy: TaffyTree<NodeId>,
    /// The window's own Taffy node, sized to it, holding the root.
    window: taffy::NodeId,
    root: Option<NodeId>,
    scale: f32,
    /// Physical pixels.
    size: (u32, u32),
    pub background: Color,
    /// Scrollbar thumbs, at rest and hot: the theme's text, translucent.
    pub thumb_colors: (Color, Color),
    damage: Region,
    pub text: TextSystem,
    /// The pictures' textures, CPU side: painting gives a picture one (`images.rs`).
    pub(crate) images: RefCell<crate::images::ImageCache>,
    layout_dirty: bool,
    /// A layer's place, opacity or crop may have changed without a layout pass (a scroll, a fade).
    layers_dirty: bool,
    /// The layers' roots, in no order.
    layer_ids: Vec<NodeId>,
    hovered: Option<NodeId>,
    pressed: Option<NodeId>,
    /// The link under the pointer (a text and its span), and the one a press went down on.
    hovered_link: Option<(NodeId, u16)>,
    pressed_link: Option<(NodeId, u16)>,
    /// An editing text whose caret moved or text changed: after the next layout, the scroll area
    /// it is in shows its caret's line.
    reveal: Option<NodeId>,
    /// The nodes with hover watchers the pointer is within.
    watching: Vec<NodeId>,
    /// The pointer's look where it last moved.
    cursor: CursorShape,
    focused: Option<NodeId>,
    /// Told keys no view handled: shortcuts.
    window_keys: Vec<(KeyHandler, Scope)>,
    /// The modifiers held, as the keyboard last said.
    mods: Mods,
    /// Whether the window has the keyboard (made by the driver, in its scope).
    active: Option<Signal<bool>>,
    /// The popups' roots, in the order they opened; and the one the pointer is in, if any.
    popup_ids: Vec<NodeId>,
    pointer_surface: Option<NodeId>,
    /// Text copied, for the clipboard; and a paste asked for (into the focused editor).
    copy_request: Option<String>,
    paste_request: bool,
    /// Text selected, for the primary selection; and a paste of it asked for.
    primary_request: Option<String>,
    primary_paste_request: bool,
    /// The views that take drops, and the drag over the window.
    drops: drops::Drops,
    /// Scroll areas moving on their own.
    animating: Vec<NodeId>,
    /// The nodes that number a text's lines (`numbers.rs`).
    numbers: Vec<NodeId>,
    /// The scroll areas a touchpad gesture is attached to.
    gesture: Gesture,
    /// Scroll areas a hold caught.
    held: Vec<NodeId>,
    /// Layers removed since the run loop last looked.
    removed_layers: Vec<NodeId>,
    /// A view being dragged; the view a press of another button went to; handlers to run.
    drag: Option<pointer::DragState>,
    button_press: Option<(MouseButton, NodeId)>,
    calls: Vec<Call>,
    /// A scrollbar thumb being dragged, and the scrollbar under the pointer.
    bar_drag: Option<BarDrag>,
    bar_hover: Option<(NodeId, Axis)>,
    visits: Cell<Visits>,
    /// Counts passes that mark nodes (see `Node::mark`).
    epoch: u32,
    /// The lists, in no order.
    lists: Vec<NodeId>,
    /// Rows of lists whose views are made when they first come near the view (`for_rows`), by
    /// their holder: what makes them, and whether a layout found them near.
    deferred: std::collections::HashMap<NodeId, (Box<dyn FnOnce()>, bool)>,
    /// The deferred rows a layout found near the view, to be made (`take_wanted_rows`).
    wanted: Vec<NodeId>,
    /// A text whose group was selected whole (Ctrl+A) while rows of its lists weren't made: the
    /// group is selected whole again once they are.
    select_all_after: Option<NodeId>,
    /// Scroll areas bringing something into view (`scroll_to_view`).
    aiming: Vec<NodeId>,
    /// Nodes with a `shown_signal`, and whether what is in view may have changed for them.
    watched: Vec<NodeId>,
    views_dirty: bool,
    /// Some text may lack glyph quads it now needs: in view, or come into view.
    raster_pending: bool,
    /// A scroll moved: rows of a list may have come near the view.
    bands_dirty: bool,
    /// A selection across a group's texts; and whether rows or texts changed under it since it
    /// was drawn.
    group: Option<Box<groups::GroupSel>>,
    group_dirty: bool,
    /// A held selection scrolling its area (`scrolling.rs`).
    edge: Option<scrolling::EdgeScroll>,
    /// How many times a group's members were found by walking its tree (for tests).
    group_walks: Cell<u32>,
    /// Counts additions and removals of nodes (a group's members found are good until it moves).
    tree_gen: u64,
    members_cache: RefCell<groups::MembersCache>,
    /// Whether the window is shown (made by the driver), what the app asked of the window since
    /// the loop last looked, and what a close request asks first.
    window_shown: Option<Signal<bool>>,
    window_requests: Vec<WindowRequest>,
    on_close: Option<(CloseHandler, Scope)>,
    /// The window was asked to hide: nothing in it is in view (a spinner stops, a clock waits).
    window_hidden: bool,
    /// Whether the window is full screen, and maximized, as the compositor says (made by the
    /// driver).
    window_modes: Option<(Signal<bool>, Signal<bool>)>,
    /// What to tell when each screenshot asked for is written, in order.
    shots_done: std::collections::VecDeque<(ShotDone, Scope)>,
    /// The focus came from the keyboard (Tab): the focused view shows its ring (`focus.rs`).
    focus_visible: bool,
    pub focus_ring: Color,
    /// Whether a text the user edits has the focus (made by the driver).
    text_focus: Option<Signal<bool>>,
}

/// What the app asks of its window (`Cx::window`): the run loop does it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowRequest {
    /// Map it again if hidden, and ask for the focus with an activation token if given (from a
    /// tray icon's click, or another instance's start).
    Show(Option<String>),
    /// Unmap it: it keeps its state, and draws nothing until shown.
    Hide,
    /// End the run loop.
    Quit,
    /// Set its title.
    Title(String),
    /// Ask for it full screen, or back.
    Fullscreen(bool),
    /// Ask for it maximized, or back.
    Maximized(bool),
    /// Write a picture of it, as it is now, to a PNG file.
    Screenshot(std::path::PathBuf),
}

/// Asked when the compositor asks to close the window: true closes it (the loop ends).
pub type CloseHandler = Rc<RefCell<dyn FnMut() -> bool>>;

/// Told whether a screenshot was written.
pub(crate) type ShotDone = Box<dyn FnOnce(std::io::Result<()>)>;

impl Ui {
    pub fn new(scale: f32, size: (u32, u32)) -> Ui {
        let mut taffy = TaffyTree::new();
        // Edges are snapped to pixels when painted; Taffy's own rounding to whole logical pixels
        // could make a text box narrower than its text and wrap it.
        taffy.disable_rounding();
        let window = taffy.new_leaf(Style::default()).unwrap();
        let mut ui = Ui {
            nodes: Vec::new(),
            free: Vec::new(),
            taffy,
            window,
            root: None,
            scale,
            size,
            background: rgb(0),
            thumb_colors: ([1.0, 1.0, 1.0, 0.28], [1.0, 1.0, 1.0, 0.5]),
            damage: Region::new(),
            text: TextSystem::new(),
            images: RefCell::new(crate::images::ImageCache::new()),
            layout_dirty: true,
            layers_dirty: false,
            layer_ids: Vec::new(),
            hovered: None,
            hovered_link: None,
            reveal: None,
            watching: Vec::new(),
            pressed_link: None,
            cursor: CursorShape::Default,
            pressed: None,
            focused: None,
            window_keys: Vec::new(),
            mods: Mods::NONE,
            active: None,
            popup_ids: Vec::new(),
            pointer_surface: None,
            copy_request: None,
            paste_request: false,
            primary_request: None,
            primary_paste_request: false,
            drops: drops::Drops::default(),
            animating: Vec::new(),
            numbers: Vec::new(),
            gesture: Gesture::default(),
            held: Vec::new(),
            drag: None,
            button_press: None,
            calls: Vec::new(),
            bar_drag: None,
            bar_hover: None,
            removed_layers: Vec::new(),
            visits: Cell::new(Visits::default()),
            epoch: 0,
            lists: Vec::new(),
            deferred: std::collections::HashMap::new(),
            wanted: Vec::new(),
            select_all_after: None,
            aiming: Vec::new(),
            watched: Vec::new(),
            views_dirty: false,
            raster_pending: false,
            bands_dirty: false,
            group: None,
            group_dirty: false,
            edge: None,
            group_walks: Cell::new(0),
            tree_gen: 0,
            members_cache: RefCell::new(None),
            window_shown: None,
            window_requests: Vec::new(),
            on_close: None,
            window_hidden: false,
            window_modes: None,
            shots_done: std::collections::VecDeque::new(),
            focus_visible: false,
            focus_ring: rgb(0x3b82f6),
            text_focus: None,
        };
        ui.size_window();
        ui
    }

    fn size_window(&mut self) {
        let (w, h) = self.logical_size();
        let style = Style {
            size: taffy::Size { width: taffy::Dimension::length(w), height: taffy::Dimension::length(h) },
            flex_direction: taffy::FlexDirection::Column,
            ..Style::default()
        };
        self.taffy.set_style(self.window, style).unwrap();
        self.layout_dirty = true;
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The window's size in logical pixels.
    pub fn logical_size(&self) -> (f32, f32) {
        (self.size.0 as f32 / self.scale, self.size.1 as f32 / self.scale)
    }

    pub fn physical_size(&self) -> (u32, u32) {
        self.size
    }

    /// A new size or scale: everything is laid out and painted anew, the whole window damaged.
    pub fn resize(&mut self, scale: f32, size: (u32, u32)) {
        let rescaled = scale != self.scale;
        self.scale = scale;
        self.size = size;
        let ids: Vec<NodeId> = self.ids().collect();
        for id in ids {
            let node = self.node_mut(id);
            node.content_dirty = true;
            node.dirty = true;
            if rescaled && let Kind::Text(t) = &mut node.kind {
                t.block = None;
                let tn = node.taffy;
                self.taffy.mark_dirty(tn).unwrap();
            }
        }
        for l in self.lists.clone() {
            self.relayout_list(l);
        }
        self.size_window();
        self.layers_dirty = true;
        self.views_dirty = true;
        self.raster_pending = true;
        self.damage_all();
    }

    pub fn damage_all(&mut self) {
        self.damage.clear();
        self.damage.add(Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32));
        self.damage_all_layers();
        self.damage_all_popups();
    }

    /// Damage in the surface `surface` (a layer's root, or the window's).
    fn damage_in(&mut self, surface: Option<NodeId>, r: Rect) {
        if r.is_empty() {
            return;
        }
        match surface.and_then(|l| self.get(l).is_some().then_some(l)) {
            Some(l) => {
                if let Some(state) = self.node_mut(l).layer.as_deref_mut() {
                    state.damage.add(r);
                }
            }
            None => self.damage.add(r),
        }
    }

    pub fn has_damage(&self) -> bool {
        !self.damage.is_empty()
    }

    pub fn needs_layout(&self) -> bool {
        self.layout_dirty
    }

    /// The damage since the last call, within the window.
    pub fn take_damage(&mut self) -> Region {
        let mut d = std::mem::take(&mut self.damage);
        d.clip(Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32));
        d
    }

    /// The visits counted since the last call.
    pub fn take_visits(&self) -> Visits {
        self.visits.take()
    }

    fn count(&self, f: impl FnOnce(&mut Visits)) {
        let mut v = self.visits.get();
        f(&mut v);
        self.visits.set(v);
    }

    // Nodes.

    pub(crate) fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.iter().enumerate().filter(|(_, (_, n))| n.is_some()).map(|(i, (g, _))| NodeId { index: i as u32, generation: *g })
    }

    fn get(&self, id: NodeId) -> Option<&Node> {
        match self.nodes.get(id.index as usize) {
            Some((g, Some(n))) if *g == id.generation => Some(n),
            _ => None,
        }
    }

    fn node(&self, id: NodeId) -> &Node {
        self.get(id).expect("a live node")
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node {
        match self.nodes.get_mut(id.index as usize) {
            Some((g, Some(n))) if *g == id.generation => n,
            _ => panic!("{id:?} is not a live node"),
        }
    }

    pub fn is_alive(&self, id: NodeId) -> bool {
        self.get(id).is_some()
    }

    /// The window's root view, once built.
    pub fn root(&self) -> Option<NodeId> {
        self.root
    }

    pub fn children(&self, id: NodeId) -> Vec<NodeId> {
        self.node(id).children.clone()
    }

    /// Disabled, it and everything under it take no press, click or focus (hover still: a
    /// disabled button's tooltip shows), and the pointer over it has its default look. Disabling
    /// what holds the focus takes the focus away.
    pub fn set_enabled(&mut self, id: NodeId, on: bool) {
        self.node_mut(id).disabled = !on;
        if !on && self.focused.is_some_and(|f| self.is_within(f, id)) {
            self.set_focus(None);
        }
    }

    /// A text node's text.
    pub fn text_of(&self, id: NodeId) -> Option<&str> {
        match &self.get(id)?.kind {
            Kind::Text(t) => Some(&t.text),
            _ => None,
        }
    }

    /// Whether it and every view above it are enabled.
    pub fn is_enabled(&self, id: NodeId) -> bool {
        let mut at = Some(id);
        while let Some(n) = at.and_then(|a| self.get(a)) {
            if n.disabled {
                return false;
            }
            at = n.parent;
        }
        true
    }

    /// Whether `id` is `ancestor` or under it.
    fn is_within(&self, id: NodeId, ancestor: NodeId) -> bool {
        let mut at = Some(id);
        while let Some(a) = at {
            if a == ancestor {
                return true;
            }
            at = self.get(a).and_then(|n| n.parent);
        }
        false
    }

    fn insert(&mut self, kind: Kind, mut style: Style) -> NodeId {
        // Every box holds what is placed absolutely inside it (Taffy's default, as CSS's, would
        // place it against the window).
        if style.position == taffy::Position::Static {
            style.position = taffy::Position::Relative;
        }
        let id = match self.free.pop() {
            Some(index) => NodeId { index, generation: self.nodes[index as usize].0 + 1 },
            None => {
                self.nodes.push((0, None));
                NodeId { index: self.nodes.len() as u32 - 1, generation: 0 }
            }
        };
        let taffy = match kind {
            Kind::Text(_) | Kind::Image(_) => self.taffy.new_leaf_with_context(style, id).unwrap(),
            _ => self.taffy.new_leaf(style).unwrap(),
        };
        let node = Node {
            parent: None,
            children: Vec::new(),
            taffy,
            kind,
            decor: BoxStyle::default(),
            inset: [0.0; 4],
            visible: true,
            inert: false,
            shown: true,
            shown_signal: None,
            loc: (0.0, 0.0),
            size: (0.0, 0.0),
            offset: (0.0, 0.0),
            placed_offset: (0.0, 0.0),
            scale: 1.0,
            placed_scale: 1.0,
            clips: false,
            measure: None,
            place_watch: None,
            opacity: 1.0,
            layer: None,
            placed: false,
            content_dirty: true,
            dirty: true,
            sub: LRect::default(),
            has_layers: false,
            mark: 0,
            in_view: true,
            list: None,
            wrapper: None,
            stack: (0.0, 0.0),
            row_h: 0.0,
            row_laid: false,
            row_known: false,
            on_click: None,
            on_link: None,
            on_key: Vec::new(),
            on_paste_image: None,
            hooks: None,
            cursor: None,
            hover: Vec::new(),
            pressed: Vec::new(),
            presses: Vec::new(),
            watch_hover: Vec::new(),
            focus: None,
            focus_to: None,
            disabled: false,
            scroll: None,
            group: false,
            tab: None,
        };
        self.nodes[id.index as usize] = (id.generation, Some(node));
        self.layout_dirty = true;
        id
    }

    pub fn new_box(&mut self, style: BoxStyle, layout: Style) -> NodeId {
        let id = self.insert(Kind::Box, layout);
        self.node_mut(id).decor = style;
        id
    }

    pub fn new_text(&mut self, text: &str, size: f32, color: Color) -> NodeId {
        self.new_styled_text(text, TextStyle::plain(size, color))
    }

    /// Text set as `style` says.
    pub fn new_styled_text(&mut self, text: &str, style: TextStyle) -> NodeId {
        self.insert(Kind::Text(Box::new(TextNode { text: text.to_owned(), style, spans: Vec::new(), block: None, natural: 0.0, painted: None, stale: None, change: None, want_ghosts: None, edit: None, tints: Vec::new(), elide: false, elided: None, elide_middle: false })), Style::default())
    }

    /// Text made of `spans`, each styled its own way over `style`.
    pub fn new_rich(&mut self, spans: &[Span], style: TextStyle) -> NodeId {
        let (text, spans) = join_spans(spans);
        self.insert(Kind::Text(Box::new(TextNode { text, style, spans, block: None, natural: 0.0, painted: None, stale: None, change: None, want_ghosts: None, edit: None, tints: Vec::new(), elide: false, elided: None, elide_middle: false })), Style::default())
    }

    /// An icon `size`×`size` logical pixels; its image is made when it first shows.
    pub fn new_icon(&mut self, icon: impl Into<crate::icons::Glyph>, size: f32, color: Color) -> NodeId {
        let icon = icon.into();
        let style = Style { size: taffy::Size { width: taffy::Dimension::length(size), height: taffy::Dimension::length(size) }, flex_shrink: 0.0, ..Style::default() };
        self.insert(Kind::Icon(IconNode { icon, size, color, rotation: 0.0, image: None }), style)
    }

    pub fn new_spinner(&mut self, color: Color, layout: Style) -> NodeId {
        self.insert(Kind::Spinner { step: 0, color }, layout)
    }

    /// Lines drawn in its box, sized by `layout` (see `set_strokes`).
    pub fn new_strokes(&mut self, layout: Style) -> NodeId {
        self.insert(Kind::Strokes(Vec::new()), layout)
    }

    /// Its lines: its box is repainted, nothing laid out.
    pub fn set_strokes(&mut self, id: NodeId, strokes: Vec<Stroke>) {
        if matches!(&self.node(id).kind, Kind::Strokes(s) if *s != strokes) {
            self.repaint(id, move |ui| {
                if let Kind::Strokes(s) = &mut ui.node_mut(id).kind {
                    *s = strokes;
                }
            });
        }
    }

    /// Marks it and its ancestors: the next layout pass goes down to it.
    fn mark_dirty(&mut self, id: NodeId) {
        let mut cur = Some(id);
        while let Some(c) = cur {
            let Some(n) = self.get(c) else { break };
            if n.dirty && c != id {
                break;
            }
            let n = self.node_mut(c);
            n.dirty = true;
            let (parent, in_list) = (n.parent, n.wrapper.is_some());
            if in_list
                && let Some(p) = parent
                && let Some(state) = self.node_mut(p).list.as_deref_mut()
            {
                state.dirty_rows.push(c);
            }
            cur = parent;
        }
        self.layout_dirty = true;
    }

    /// Marks its ancestors: the next layout pass looks at where it is, without entering it.
    fn mark_parent_dirty(&mut self, id: NodeId) {
        match self.node(id).parent {
            Some(p) => self.mark_dirty(p),
            None => self.layout_dirty = true,
        }
    }

    /// Makes `id` the window's content.
    pub fn set_root(&mut self, id: NodeId) {
        // It fills the window's height (so a child can grow into what's left), and may be
        // shorter than its content: what doesn't fit is below the window.
        self.update_style(id, |s| {
            s.flex_grow = 1.0;
            s.min_size.height = taffy::LengthPercentageAuto::length(0.0);
        });
        self.root = Some(id);
        let t = self.node(id).taffy;
        self.taffy.set_children(self.window, &[t]).unwrap();
        self.update_shown(id, true);
        self.mark_dirty(id);
        self.layers_dirty = true;
    }

    /// `children` become `parent`'s, in this order; children it had before and doesn't keep
    /// are detached, not removed.
    /// A child that grows along `parent`'s main axis (`ViewExt::grow`) may also be smaller than
    /// what it holds along it, unless it says how small: a scroll area inside it then scrolls,
    /// instead of the child taking its content's length (CSS's automatic minimum). Across the
    /// axis it keeps that minimum: a field growing in a row stays as tall as its text.
    fn let_growers_shrink(&mut self, parent: NodeId, children: &[NodeId]) {
        let row = matches!(self.taffy.style(self.node(parent).taffy).map(|s| s.flex_direction), Ok(taffy::FlexDirection::Row | taffy::FlexDirection::RowReverse));
        for &c in children {
            let t = self.node(c).taffy;
            let Ok(style) = self.taffy.style(t) else { continue };
            let along = if row { style.min_size.width } else { style.min_size.height };
            if style.flex_grow > 0.0 && along == taffy::LengthPercentageAuto::auto() {
                let mut style = style.clone();
                if row {
                    style.min_size.width = taffy::LengthPercentageAuto::length(0.0);
                } else {
                    style.min_size.height = taffy::LengthPercentageAuto::length(0.0);
                }
                let _ = self.taffy.set_style(t, style);
            }
        }
    }

    pub fn set_children(&mut self, parent: NodeId, children: &[NodeId]) {
        let n = self.node(parent).children.len();
        self.splice_children(parent, 0..n, children);
    }

    /// `new` take the place of `parent`'s children in `range`; those it replaces and doesn't keep
    /// are detached, not removed. The rest stay as they are: inserting a row into a long list
    /// touches the row, not the list.
    pub fn splice_children(&mut self, parent: NodeId, range: std::ops::Range<usize>, new: &[NodeId]) {
        self.let_growers_shrink(parent, new);
        let old: Vec<NodeId> = self.node(parent).children[range.clone()].to_vec();
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        for &c in new {
            self.node_mut(c).mark = epoch;
        }
        for &c in &old {
            if self.get(c).is_some_and(|n| n.mark != epoch) {
                self.damage_sub_now(c);
                self.node_mut(c).parent = None;
                self.unwrap_list_child(c);
            }
        }
        if self.node(parent).scroll.is_some() {
            // A scroll area's content keeps its height instead of shrinking to the area's.
            for &c in new {
                self.update_style(c, |s| s.flex_shrink = 0.0);
            }
        }
        let parent_taffy = self.node(parent).taffy;
        let whole = range.start == 0 && range.end == self.node(parent).children.len();
        if self.node(parent).list.is_some() {
            // A list lays out each child on its own, under a wrapper: it stays a leaf to Taffy.
            for &c in new {
                self.wrap_list_child(c);
            }
            let state = self.node_mut(parent).list.as_deref_mut().unwrap();
            state.restack_from = state.restack_from.min(range.start);
            state.dirty_rows.extend_from_slice(new);
            self.taffy.mark_dirty(parent_taffy).unwrap();
        } else if whole {
            let taffy_children: Vec<taffy::NodeId> = new.iter().map(|c| self.node(*c).taffy).collect();
            self.taffy.set_children(parent_taffy, &taffy_children).unwrap();
        } else {
            self.taffy.remove_children_range(parent_taffy, range.clone()).unwrap();
            for (i, &c) in new.iter().enumerate() {
                let t = self.node(c).taffy;
                self.taffy.insert_child_at_index(parent_taffy, range.start + i, t).unwrap();
            }
        }
        self.node_mut(parent).children.splice(range, new.iter().copied());
        self.tree_gen += 1;
        self.group_dirty |= self.in_selection_group(parent);
        let shown = self.node(parent).shown;
        for &c in new {
            let node = self.node_mut(c);
            if node.parent != Some(parent) {
                // Somewhere new: placed (and painted) there as a whole.
                node.parent = Some(parent);
                node.placed = false;
            }
            self.update_shown(c, shown);
        }
        self.mark_dirty(parent);
        self.layers_dirty = true;
    }

    /// Removes `id` and everything under it, damaging where they were.
    pub fn remove(&mut self, id: NodeId) {
        if !self.is_alive(id) {
            return;
        }
        self.damage_sub_now(id);
        self.tree_gen += 1;
        self.group_dirty |= self.in_selection_group(id);
        if let Some(p) = self.node(id).parent
            && self.is_alive(p)
        {
            let at = self.node(p).children.iter().position(|c| *c == id);
            let parent = self.node_mut(p);
            parent.children.retain(|c| *c != id);
            // A list stacks what followed it again, from where it was.
            if let (Some(state), Some(at)) = (parent.list.as_deref_mut(), at) {
                state.restack_from = state.restack_from.min(at);
            }
            self.mark_dirty(p);
        }
        self.remove_subtree(id);
        self.layout_dirty = true;
        self.layers_dirty = true;
        self.sync_text_focus();
    }

    fn remove_subtree(&mut self, id: NodeId) {
        let children = std::mem::take(&mut self.node_mut(id).children);
        for c in children {
            self.remove_subtree(c);
        }
        if self.node(id).wrapper.is_some() {
            self.deferred.remove(&id);
        }
        self.unwrap_list_child(id);
        if let Kind::Image(i) = &self.node(id).kind {
            let data = i.data.clone();
            self.images.get_mut().unhold(&data);
        }
        let node = self.node(id);
        let (t, layer, list) = (node.taffy, node.layer.is_some(), node.list.is_some());
        if list {
            self.lists.retain(|l| *l != id);
        }
        if self.node(id).shown_signal.is_some() {
            self.watched.retain(|w| *w != id);
        }
        if layer {
            self.removed_layers.push(id);
            self.layer_ids.retain(|l| *l != id);
            self.popup_ids.retain(|l| *l != id);
            if self.pointer_surface == Some(id) {
                self.pointer_surface = None;
            }
        }
        self.taffy.remove(t).unwrap();
        self.forget_scroll_area(id);
        for slot in [&mut self.hovered, &mut self.pressed, &mut self.focused] {
            if *slot == Some(id) {
                *slot = None;
            }
        }
        self.nodes[id.index as usize].1 = None;
        self.free.push(id.index);
    }

    // Where things are.

    /// Where the root is placed from: the window's own origin.
    fn root_ctx(&self) -> Ctx {
        let o = self.taffy.layout(self.window).unwrap().location;
        Ctx { origin: (o.x, o.y), surface: None, surface_origin: (0.0, 0.0), clip: None, alpha: 1.0, reach: None, zoom: 1.0 }
    }

    /// It, placed by a parent that places children as `ctx` says.
    fn placed(&self, id: NodeId, ctx: &Ctx) -> Placed {
        let n = self.node(id);
        let (z, k) = (ctx.zoom, n.placed_scale);
        let (x, y) = (ctx.origin.0 + (n.loc.0 + n.placed_offset.0) * z, ctx.origin.1 + (n.loc.1 + n.placed_offset.1) * z);
        let bounds = if k == 1.0 || n.layer.is_some() {
            // A layer is placed by its ancestors' scales, not drawn scaled: the compositor shows it.
            let z = if n.layer.is_some() { 1.0 } else { z };
            LRect::new(x, y, n.size.0 * z, n.size.1 * z)
        } else {
            let (w, h) = (n.size.0 * z, n.size.1 * z);
            LRect::new(x + w * (1.0 - k) / 2.0, y + h * (1.0 - k) / 2.0, w * k, h * k)
        };
        if n.layer.as_deref().is_some_and(|l| l.popup.is_some()) {
            return self.placed_popup(id, bounds);
        }
        if n.layer.is_some() {
            // A layer starts a surface of its own, at whole logical pixels: what's inside is
            // placed within it, at full opacity; where it is, how opaque and what of it shows
            // are its state, for the compositor.
            let so = (bounds.x.round(), bounds.y.round());
            let reach = self.layer_info(id).map(|i| if i.alpha > 0.0 { LRect::new(i.position.0 as f32, i.position.1 as f32, i.size.0 as f32, i.size.1 as f32) } else { LRect::default() });
            Placed { bounds, local: bounds.translate(-so.0, -so.1), surface: Some(id), surface_origin: so, clip: None, alpha: 1.0, reach, zoom: 1.0 }
        } else {
            let local = bounds.translate(-ctx.surface_origin.0, -ctx.surface_origin.1);
            Placed { bounds, local, surface: ctx.surface, surface_origin: ctx.surface_origin, clip: ctx.clip, alpha: ctx.alpha * n.opacity, reach: ctx.reach, zoom: z * k }
        }
    }

    /// How it places its children, being where `p` says: a scroll area moves them by its offsets
    /// and clips them to its box.
    fn child_ctx(&self, id: NodeId, p: &Placed) -> Ctx {
        self.child_ctx_at(id, p, false)
    }

    /// As `child_ctx`; `shown`: a scroll area's content where it was last placed or painted, not
    /// where its offsets are now.
    fn child_ctx_at(&self, id: NodeId, p: &Placed, shown: bool) -> Ctx {
        let base = Ctx { origin: (p.bounds.x, p.bounds.y), surface: p.surface, surface_origin: p.surface_origin, clip: p.clip, alpha: p.alpha, reach: p.reach, zoom: p.zoom };
        match self.node(id).scroll.as_deref() {
            Some(state) => {
                let viewport = p.local.snap(self.scale);
                let (ox, oy) = if shown { state.shown } else { state.offset() };
                Ctx {
                    origin: (p.bounds.x - ox * p.zoom, p.bounds.y - oy * p.zoom),
                    clip: Some(p.clip.map_or(viewport, |c| c.intersect(&viewport))),
                    reach: Some(p.reach.map_or(p.bounds, |r| r.intersect(&p.bounds))),
                    ..base
                }
            }
            None if self.node(id).clips => {
                let own = p.local.snap(self.scale);
                Ctx { clip: Some(p.clip.map_or(own, |c| c.intersect(&own))), reach: Some(p.reach.map_or(p.bounds, |r| r.intersect(&p.bounds))), ..base }
            }
            None => base,
        }
    }

    /// How its parent places it, from the root down; `None` if it isn't in the window's tree.
    fn ctx_of(&self, id: NodeId) -> Option<Ctx> {
        let mut chain = Vec::new();
        let mut top = id;
        while let Some(p) = self.node(top).parent {
            chain.push(p);
            top = p;
        }
        let mut ctx = if Some(top) == self.root {
            self.root_ctx()
        } else if self.is_popup(top) {
            self.popup_ctx(top)
        } else {
            return None;
        };
        for &a in chain.iter().rev() {
            let p = self.placed(a, &ctx);
            ctx = self.child_ctx(a, &p);
        }
        Some(ctx)
    }

    /// Where it is now, if it was laid out and is in the window's tree.
    fn placed_of(&self, id: NodeId) -> Option<Placed> {
        if !self.get(id)?.placed {
            return None;
        }
        let ctx = self.ctx_of(id)?;
        Some(self.placed(id, &ctx))
    }

    /// Where its glyphs start, physical pixels in its surface: inside its padding.
    fn text_origin(n: &Node, p: &Placed, scale: f32) -> (i32, i32) {
        let [left, top, ..] = n.inset;
        (((p.local.x + left * p.zoom) * scale).round() as i32, ((p.local.y + top * p.zoom) * scale).round() as i32)
    }

    /// The pixels it paints itself, placed as `p` says: exactly what `emit` can touch.
    fn own_extent(&self, id: NodeId, p: &Placed) -> Rect {
        let n = self.node(id);
        let text = match &n.kind {
            Kind::Text(t) => text_ink(t, self.scale),
            _ => Rect::EMPTY,
        };
        self.extent_with(id, p, text)
    }

    /// The pixels it paints itself, placed as `p` says, its glyphs covering `ink` (relative to its
    /// text origin).
    fn extent_with(&self, id: NodeId, p: &Placed, ink: Rect) -> Rect {
        if p.alpha <= INVISIBLE {
            return Rect::EMPTY;
        }
        let n = self.node(id);
        let scale = self.scale;
        let r = p.local.snap(scale);
        let d = &n.decor;
        let tinted = matches!(&n.kind, Kind::Text(t) if !t.tints.is_empty());
        let mut e = if d.background.is_some() || d.gradient.is_some() || d.border > 0.0 || d.stripe.is_some() || tinted || matches!(n.kind, Kind::Spinner { .. } | Kind::Numbers(_)) { r.outset(AA) } else { Rect::EMPTY };
        if let Some(s) = &d.shadow {
            e = e.union(&shadow_quad(p.local, s, d.radius, scale, p.zoom).bounds());
        }
        if let Kind::Icon(i) = &n.kind {
            e = e.union(&icon_quad(p, i.size, scale));
        }
        if let Kind::Image(i) = &n.kind {
            e = e.union(&self.image_extent(i, p));
        }
        if let Kind::Strokes(strokes) = &n.kind {
            // Its lines' caps and edges reach past its box by half their width and a pixel.
            let widest = strokes.iter().map(|s| s.width).fold(0.0f32, f32::max);
            if !strokes.is_empty() {
                e = e.union(&r.outset((widest * scale * p.zoom / 2.0).ceil() as i32 + 1));
            }
        }
        let ink = ink.scaled(p.zoom).outset(AA);
        if !ink.is_empty() {
            let (ox, oy) = Self::text_origin(n, p, scale);
            e = e.union(&Rect { x0: ink.x0 + ox, y0: ink.y0 + oy, x1: ink.x1 + ox, y1: ink.y1 + oy });
        }
        if let Some(state) = n.scroll.as_deref() {
            for t in &state.thumbs(p.local, p.zoom, scale, self.thumb_colors) {
                e = e.union(&t.bounds());
            }
        }
        if let Some(c) = p.clip {
            e = e.intersect(&c);
        }
        e
    }

    /// Its own pixels where it is now, and their surface; `None` if it paints nowhere.
    fn own_damage(&self, id: NodeId) -> Option<(Option<NodeId>, Rect)> {
        let n = self.get(id)?;
        if !n.shown {
            return None;
        }
        let p = self.placed_of(id)?;
        Some((p.surface, self.own_extent(id, &p)))
    }

    fn damage_own(&mut self, d: Option<(Option<NodeId>, Rect)>) {
        if let Some((surface, r)) = d {
            self.damage_in(surface, r);
        }
    }

    /// Damages everything it and its subtree may paint, placed as `p` says.
    fn damage_sub(&mut self, id: NodeId, p: &Placed) {
        let n = self.node(id);
        if !n.shown || !n.placed || n.layer.is_some() || p.alpha <= INVISIBLE {
            return;
        }
        let mut r = n.sub.scaled(p.zoom).translate(p.local.x, p.local.y).cover(self.scale);
        if let Some(c) = p.clip {
            r = r.intersect(&c);
        }
        self.damage_in(p.surface, r);
    }

    fn damage_sub_now(&mut self, id: NodeId) {
        if let Some(p) = self.placed_of(id) {
            self.damage_sub(id, &p);
        }
    }

    /// Damages a scroll area's box, placed as `p` says: what it shows moved.
    fn damage_viewport(&mut self, id: NodeId, p: &Placed) {
        if !self.node(id).shown || p.alpha <= INVISIBLE {
            return;
        }
        let mut r = p.local.snap(self.scale);
        if let Some(c) = p.clip {
            r = r.intersect(&c);
        }
        self.damage_in(p.surface, r);
    }

    // Paint-class changes: the node repaints where it is.

    /// Applies `change`, damaging its own pixels before and after.
    fn repaint(&mut self, id: NodeId, change: impl FnOnce(&mut Ui)) {
        let before = self.own_damage(id);
        change(self);
        if self.node(id).placed {
            self.prepare(id);
            if let Some(p) = self.placed_of(id) {
                self.rasterize_if_in_view(id, &p);
            }
        }
        let after = self.own_damage(id);
        self.damage_own(before);
        self.damage_own(after);
    }

    pub fn set_background(&mut self, id: NodeId, color: Option<Color>) {
        if self.node(id).decor.background != color {
            self.repaint(id, |ui| ui.node_mut(id).decor.background = color);
        }
    }

    /// A fill from `top` to `bottom` over its background, or none.
    pub fn set_gradient(&mut self, id: NodeId, gradient: Option<(Color, Color)>) {
        if self.node(id).decor.gradient != gradient {
            self.repaint(id, |ui| ui.node_mut(id).decor.gradient = gradient);
        }
    }

    pub fn set_border(&mut self, id: NodeId, width: f32, color: Color) {
        let decor = &self.node(id).decor;
        if decor.border != width || decor.border_color != color {
            self.repaint(id, |ui| {
                let decor = &mut ui.node_mut(id).decor;
                decor.border = width;
                decor.border_color = color;
            });
        }
    }

    /// Runs of a text's lines tinted behind its glyphs (see `LineTint`).
    pub fn set_line_tints(&mut self, id: NodeId, tints: Vec<LineTint>) {
        if matches!(&self.node(id).kind, Kind::Text(t) if t.tints != tints) {
            self.repaint(id, |ui| {
                if let Kind::Text(t) = &mut ui.node_mut(id).kind {
                    t.tints = tints;
                }
            });
        }
    }

    /// Text for the clipboard, as a copy from a view's handler.
    pub fn request_copy(&mut self, text: String) {
        self.copy_request = Some(text);
    }

    /// A radius per corner (top-left, top-right, bottom-right, bottom-left), or none: `radius`.
    pub fn set_corners(&mut self, id: NodeId, corners: Option<[f32; 4]>) {
        if self.node(id).decor.corners != corners {
            self.repaint(id, |ui| ui.node_mut(id).decor.corners = corners);
        }
    }

    /// A bar down its left side, or none.
    pub fn set_stripe(&mut self, id: NodeId, color: Option<Color>) {
        if self.node(id).decor.stripe != color {
            self.repaint(id, |ui| ui.node_mut(id).decor.stripe = color);
        }
    }

    pub fn set_radius(&mut self, id: NodeId, radius: f32) {
        if self.node(id).decor.radius != radius {
            self.repaint(id, |ui| ui.node_mut(id).decor.radius = radius);
        }
    }

    /// A shadow under it, or none. It paints past the box: the subtree bounds up the tree grow
    /// with it, and nothing is laid out.
    pub fn set_shadow(&mut self, id: NodeId, shadow: Option<Shadow>) {
        if self.node(id).decor.shadow != shadow {
            self.repaint(id, |ui| ui.node_mut(id).decor.shadow = shadow);
            if self.node(id).placed {
                self.refresh_sub_up(id);
            }
        }
    }

    /// Works out the subtree bounds of it and its ancestors again: what it paints itself grew or
    /// shrank without a layout pass.
    fn refresh_sub_up(&mut self, id: NodeId) {
        let mut at = Some(id);
        while let Some(a) = at {
            let before = self.node(a).sub;
            self.update_sub(a);
            if a != id && self.node(a).sub == before {
                break;
            }
            at = self.node(a).parent;
        }
    }

    pub fn set_icon_color(&mut self, id: NodeId, color: Color) {
        if let Kind::Icon(i) = &self.node(id).kind
            && i.color != color
        {
            self.repaint(id, |ui| {
                if let Kind::Icon(i) = &mut ui.node_mut(id).kind {
                    i.color = color;
                }
            });
        }
    }

    /// Whether it is a text.
    pub fn is_text(&self, id: NodeId) -> bool {
        matches!(self.node(id).kind, Kind::Text(_))
    }

    /// An icon's turn, degrees.
    pub fn rotation_of(&self, id: NodeId) -> f32 {
        match &self.node(id).kind {
            Kind::Icon(i) => i.rotation.to_degrees(),
            _ => 0.0,
        }
    }

    /// Turns an icon clockwise by `degrees` about its centre, within its box: a paint change.
    pub fn set_rotation(&mut self, id: NodeId, degrees: f32) {
        let r = degrees.to_radians();
        if let Kind::Icon(i) = &self.node(id).kind
            && i.rotation != r
        {
            self.repaint(id, |ui| {
                if let Kind::Icon(i) = &mut ui.node_mut(id).kind {
                    i.rotation = r;
                }
            });
        }
    }

    pub fn set_text_color(&mut self, id: NodeId, color: Color) {
        if let Kind::Text(t) = &self.node(id).kind
            && t.style.color != color
        {
            self.repaint(id, |ui| {
                if let Kind::Text(t) = &mut ui.node_mut(id).kind {
                    t.style.color = color;
                    // The colour is in the glyph quads alone: they are made again, the shaping
                    // and line breaks kept.
                    if let Some(b) = t.block.as_mut() {
                        b.recolor(color);
                    }
                }
            });
        }
    }

    pub fn set_spinner_step(&mut self, id: NodeId, step: u32) {
        if let Kind::Spinner { step: s, .. } = &self.node(id).kind
            && *s != step
        {
            self.repaint(id, |ui| {
                if let Kind::Spinner { step: s, .. } = &mut ui.node_mut(id).kind {
                    *s = step;
                }
            });
        }
    }

    /// Hidden, it keeps its space; so do its descendants, hidden with it.
    /// Inert, it and everything under it take no pointer (no press, hover, tooltip, wheel or
    /// drop), no focus and no keys, and Tab passes them by; it still shows. Becoming inert, it
    /// gives up the focus and the pointer's hover if it held them.
    pub fn set_inert(&mut self, id: NodeId, on: bool) {
        if self.node(id).inert == on {
            return;
        }
        self.node_mut(id).inert = on;
        if !on {
            return;
        }
        let under = |ui: &Ui, n: Option<NodeId>| n.is_some_and(|n| ui.is_alive(n) && ui.is_under(n, id));
        if under(self, self.focused) {
            self.set_focus(None);
        }
        if under(self, self.hovered) || under(self, self.hovered_link.map(|l| l.0)) {
            self.set_watched(&[]);
            self.set_hovered(None);
            self.set_hovered_link(None);
            self.cursor = CursorShape::Default;
        }
    }

    /// Whether it, or a view it is under, is inert.
    pub fn is_inert(&self, id: NodeId) -> bool {
        let mut at = Some(id);
        while let Some(n) = at {
            if self.node(n).inert {
                return true;
            }
            at = self.node(n).parent;
        }
        false
    }

    /// Whether `id` is `root` or under it.
    pub fn is_under(&self, id: NodeId, root: NodeId) -> bool {
        let mut at = Some(id);
        while let Some(n) = at {
            if n == root {
                return true;
            }
            at = self.node(n).parent;
        }
        false
    }

    pub fn set_visible(&mut self, id: NodeId, visible: bool) {
        if self.node(id).visible == visible {
            return;
        }
        if !visible {
            self.damage_sub_now(id);
        }
        self.node_mut(id).visible = visible;
        let parent_shown = match self.node(id).parent {
            Some(p) => self.node(p).shown,
            None => true,
        };
        self.update_shown(id, parent_shown);
        if visible {
            self.damage_sub_now(id);
            self.raster_pending = true;
        }
        let n = self.node(id);
        if n.layer.is_some() || n.has_layers {
            self.layers_dirty = true;
        }
    }

    fn update_shown(&mut self, id: NodeId, parent_shown: bool) {
        let node = self.node_mut(id);
        let shown = parent_shown && node.visible;
        if shown == node.shown {
            return;
        }
        node.shown = shown;
        let (signal, in_view) = (node.shown_signal, node.in_view);
        if let Some(state) = node.layer.as_deref_mut() {
            state.shown = shown;
            state.changed = true;
        }
        if let Some(s) = signal {
            s.set(shown && in_view);
        }
        for c in self.node(id).children.clone() {
            self.update_shown(c, shown);
        }
    }

    /// A signal that follows whether `id` shows: it and all its ancestors visible, and some of
    /// it within its scroll areas and the window, not fully transparent. What runs only while
    /// something shows (a spinner's timer) stops when it is scrolled away.
    pub fn shown_signal(&mut self, id: NodeId) -> Signal<bool> {
        if let Some(s) = self.node(id).shown_signal {
            return s;
        }
        let n = self.node(id);
        let s = crate::reactive::signal(n.shown && n.in_view);
        self.node_mut(id).shown_signal = Some(s);
        self.watched.push(id);
        self.views_dirty = true;
        s
    }

    /// Looks again at whether each watched node is in view, and tells its signal.
    fn update_views(&mut self) {
        self.views_dirty = false;
        let window = Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32);
        for id in self.watched.clone() {
            if self.get(id).is_none() {
                continue;
            }
            // Not placed (in a row of a list never laid out, say), or the window hidden: not in
            // view.
            let in_view = !self.window_hidden && self.placed_of(id).is_some_and(|p| {
                let mut r = p.local.snap(self.scale);
                if let Some(c) = p.clip {
                    r = r.intersect(&c);
                }
                // In a layer: within its buffer, and the layer showing; else within the window.
                let surface = match p.surface {
                    Some(l) => self.layer_info(l).filter(|i| i.alpha > 0.0).map_or(Rect::EMPTY, |i| Rect::new(0, 0, i.buffer.0 as i32, i.buffer.1 as i32)),
                    None => window,
                };
                p.alpha > INVISIBLE && !r.intersect(&surface).is_empty()
            });
            let n = self.node_mut(id);
            if n.in_view != in_view {
                n.in_view = in_view;
                if let Some(s) = n.shown_signal {
                    s.set(n.shown && in_view);
                }
            }
        }
    }

    // Transform-class changes.

    /// Moves it by `offset`, logical, without taking layout space: the next pass moves it whole.
    pub fn set_offset(&mut self, id: NodeId, offset: (f32, f32)) {
        if self.node(id).offset != offset {
            self.node_mut(id).offset = offset;
            // A list looks only at the rows it is told about.
            if self.node(id).wrapper.is_some()
                && let Some(p) = self.node(id).parent
                && let Some(state) = self.node_mut(p).list.as_deref_mut()
            {
                state.touched.push(id);
            }
            self.mark_parent_dirty(id);
        }
    }

    /// Scales it, and what it holds, by `scale` about its centre, without taking or giving up
    /// layout space: the next pass moves it whole. A layer under it is placed by the scale but
    /// not drawn scaled.
    pub fn set_scale(&mut self, id: NodeId, scale: f32) {
        let scale = scale.max(0.0);
        if self.node(id).scale != scale {
            self.node_mut(id).scale = scale;
            if self.node(id).wrapper.is_some()
                && let Some(p) = self.node(id).parent
                && let Some(state) = self.node_mut(p).list.as_deref_mut()
            {
                state.touched.push(id);
            }
            self.mark_parent_dirty(id);
        }
    }

    /// Its opacity, 0 to 1, multiplied into what it holds. Painting applies it: nothing is
    /// placed again.
    pub fn set_opacity(&mut self, id: NodeId, opacity: f32) {
        let opacity = opacity.clamp(0.0, 1.0);
        if self.node(id).opacity == opacity {
            return;
        }
        self.damage_sub_now(id);
        self.node_mut(id).opacity = opacity;
        self.damage_sub_now(id);
        self.views_dirty = true;
        self.raster_pending = true;
        let n = self.node(id);
        if n.layer.is_some() || n.has_layers {
            self.layers_dirty = true;
        }
    }

    // Layout-class changes: the next layout pass finds out what moved.

    pub fn set_text(&mut self, id: NodeId, text: &str) {
        if self.is_editing(id) {
            // An editor's own spans are its styler's: only another text changes it (its own
            // edits come back here through its value, the same). A password's text is its
            // secret, not the dots shown.
            let same = match self.secret_of(id) {
                Some(secret) => secret == text,
                None => matches!(&self.node(id).kind, Kind::Text(t) if t.text == text),
            };
            if !same {
                self.set_edit_text(id, text);
            }
            return;
        }
        if let Kind::Text(t) = &self.node(id).kind
            && (t.text != text || !t.spans.is_empty())
        {
            self.replace_text(id, text.to_owned(), Vec::new());
        }
    }

    /// New spans for a text: a layout change, as `set_text`.
    pub fn set_spans(&mut self, id: NodeId, spans: &[Span]) {
        let (text, spans) = join_spans(spans);
        if let Kind::Text(t) = &self.node(id).kind
            && (t.text != text || t.spans != spans)
        {
            self.replace_text(id, text, spans);
        }
    }

    fn replace_text(&mut self, id: NodeId, text: String, spans: Vec<(std::ops::Range<usize>, SpanStyle)>) {
        let Kind::Text(t) = &self.node(id).kind else { return };
        // A text that lost lines at its start (a log's tail): what is selected stays on the same
        // characters, and a scroll area scrolled up keeps the same lines in view.
        let dropped = dropped_prefix(&t.text, &text);
        let change = t.block.is_some().then(|| text_change(&t.text, &text));
        if let Some(k) = dropped.filter(|&k| k > 0) {
            self.keep_after_drop(id, k);
        }
        if let Kind::Text(t) = &mut self.node_mut(id).kind {
            t.text = text;
        }
        self.text_replaced(id, change, spans);
    }

    /// Its text is another now, `change` of it (these bytes of the old, how many in their place)
    /// if that is known, styled as `spans` say: shaped again before it is next laid out.
    fn text_replaced(&mut self, id: NodeId, change: Option<(std::ops::Range<usize>, usize)>, spans: Vec<(std::ops::Range<usize>, SpanStyle)>) {
        // Its hovered link's underline isn't in its glyphs: it goes, with the hover, until the
        // pointer moves again (the link may be gone, or be another span).
        if self.hovered_link.is_some_and(|(at, _)| at == id) {
            self.set_hovered_link(None);
        }
        {
            let band = self.placed_of(id).filter(|_| self.node(id).placed).map(|p| self.band_showing(id, &p).with_margin());
            if let Kind::Text(t) = &mut self.node_mut(id).kind {
                // Known only from the text its last shape was made from, whole.
                t.change = change.filter(|_| t.block.is_some() && !t.elide).map(|(old, new_len)| Change::new(old, new_len, &t.spans, &spans));
                t.spans = spans;
                t.elided = None;
                // The old shape stays for the new one to keep what it can of; what was on screen
                // stays known until the next pass compares it with the new.
                if let Some(old) = t.block.take() {
                    t.stale = Some(old);
                }
                if band.is_some() {
                    t.want_ghosts = band;
                }
            }
            self.group_dirty |= self.in_selection_group(id);
            self.layout_changed(id);
        }
    }

    /// Keeps it to one line, cut short with an ellipsis when its box is narrower.
    pub fn set_elide(&mut self, id: NodeId, on: bool) {
        if let Kind::Text(t) = &mut self.node_mut(id).kind
            && t.elide != on
        {
            t.elide = on;
            t.elided = None;
            t.block = None;
            self.layout_changed(id);
        }
    }

    /// Elided, it is cut in the middle, keeping its start and its end (a path's file name),
    /// instead of at its end.
    pub fn set_elide_middle(&mut self, id: NodeId, on: bool) {
        if let Kind::Text(t) = &mut self.node_mut(id).kind
            && t.elide_middle != on
        {
            t.elide_middle = on;
            t.elided = None;
            t.block = None;
            self.layout_changed(id);
        }
    }

    /// What a text shows: its text, or the cut of it an elided one shows.
    pub fn shown_text(&self, id: NodeId) -> Option<String> {
        let Kind::Text(t) = &self.get(id)?.kind else { return None };
        Some(match t.elided {
            Some((k, _)) => {
                let (line, spans) = elide_line(&t.text, &t.spans);
                elided_cut(&line, &spans, t.elide_middle, k).0
            }
            None if t.elide => elide_line(&t.text, &t.spans).0.into_owned(),
            None => t.text.clone(),
        })
    }

    pub fn set_font_size(&mut self, id: NodeId, size: f32) {
        if let Kind::Text(t) = &self.node(id).kind
            && t.style.size != size
        {
            let before = self.own_damage(id);
            self.damage_own(before);
            if let Kind::Text(t) = &mut self.node_mut(id).kind {
                t.style.size = size;
                t.block = None;
                t.elided = None;
            }
            self.layout_changed(id);
        }
    }

    /// Its Taffy style, as it is now.
    pub fn style(&self, id: NodeId) -> Option<Style> {
        self.taffy.style(self.get(id)?.taffy).ok().cloned()
    }

    /// How it is laid out: `None` takes no space and no gap.
    pub fn display(&self, id: NodeId) -> taffy::Display {
        self.taffy.style(self.node(id).taffy).map_or(taffy::Display::Flex, |s| s.display)
    }

    /// Changes its Taffy style; nothing happens if it ends up the same.
    pub fn update_style(&mut self, id: NodeId, f: impl FnOnce(&mut Style)) {
        let t = self.node(id).taffy;
        let mut style = self.taffy.style(t).unwrap().clone();
        let before = style.clone();
        f(&mut style);
        if style != before {
            self.taffy.set_style(t, style).unwrap();
            self.layout_changed(id);
        }
    }

    fn layout_changed(&mut self, id: NodeId) {
        let node = self.node_mut(id);
        node.content_dirty = true;
        let t = node.taffy;
        self.taffy.mark_dirty(t).unwrap();
        self.mark_dirty(id);
    }

    // Layout.

    /// Lays out what changed, if anything did, and damages every node that moved or whose
    /// content changed. Returns whether it ran.
    pub fn layout(&mut self) -> bool {
        self.fit_numbers();
        if !self.layout_dirty && self.bands_dirty {
            self.bands_dirty = false;
            if self.lists.iter().any(|&l| self.band_needs_rows(l)) {
                self.layout_dirty = true;
            }
        }
        if !self.layout_dirty {
            if self.layers_dirty {
                self.update_layers();
            }
            // A scroll moves an anchor without a pass: its popup follows it, or closes when it
            // goes out of view.
            if !self.popup_ids.is_empty() {
                self.update_popups();
            }
            if self.views_dirty {
                self.update_views();
            }
            if self.raster_pending {
                self.rasterize_visible();
            }
            self.reveal_caret();
            self.group_changed();
            self.update_numbers();
            return false;
        }
        self.layout_dirty = false;
        self.count(|v| v.passes += 1);
        self.compute_layout();
        // An area aiming at a row far away: once there, the rows around it are laid out, which
        // tells where it really is.
        for _ in 0..4 {
            if !self.apply_aims() {
                break;
            }
            self.compute_layout();
        }
        if let Some(root) = self.root {
            let ctx = self.root_ctx();
            self.place(root, ctx, ctx);
        }
        self.update_layers();
        if !self.popup_ids.is_empty() {
            self.lay_out_popups();
        }
        if !self.watched.is_empty() {
            self.update_views();
        }
        if self.raster_pending {
            self.rasterize_visible();
        }
        self.reveal_caret();
        self.group_changed();
        self.update_numbers();
        if !self.aiming.is_empty() {
            self.layout_dirty = true;
        }
        #[cfg(test)]
        self.check_placement();
        true
    }

    /// Runs Taffy from `root` with `available` space, measuring texts and lists.
    fn compute_from(&mut self, root: taffy::NodeId, available: taffy::Size<AvailableSpace>) {
        let scale = self.scale;
        let (nodes, text) = (&mut self.nodes, &mut self.text);
        self.taffy
            .compute_layout_with_measure(root, available, |inputs, _, context, style| {
                taffy::compute_leaf_layout(inputs, style, |_, _| 0.0, |known, available| {
                    let Some(id) = context else { return taffy::Size::ZERO };
                    let Some((_, Some(node))) = nodes.get_mut(id.index as usize) else { return taffy::Size::ZERO };
                    if let Some(list) = node.list.as_deref() {
                        let given = match available.width {
                            AvailableSpace::Definite(w) => Some(w),
                            _ => None,
                        };
                        return taffy::Size { width: known.width.or(given).or(list.width).unwrap_or(0.0), height: known.height.unwrap_or(list.height) };
                    }
                    match &mut node.kind {
                        Kind::Text(t) => measure_text(text, t, scale, known, available),
                        Kind::Image(i) => images::measure_image(i, scale, style, known, available),
                        _ => taffy::Size::ZERO,
                    }
                })
            })
            .unwrap();
    }

    /// Where it is within its parent, logical, from its Taffy `layout`: for a list's child, where
    /// the list stacked it, inside the list's padding.
    fn taffy_loc(&self, id: NodeId, layout: &taffy::Layout) -> (f32, f32) {
        let n = self.node(id);
        match n.parent {
            Some(p) if n.wrapper.is_some() => {
                let inset = self.node(p).inset;
                (layout.location.x + n.stack.0 + inset[0], layout.location.y + n.stack.1 + inset[1])
            }
            _ => (layout.location.x, layout.location.y),
        }
    }

    /// Places it, its parent placing children as `ctx` says now and as `old_ctx` said at the last
    /// pass: takes Taffy's box, prepares its content, damages its own pixels if it moved or
    /// changed, and goes on to its children.
    fn place(&mut self, id: NodeId, ctx: Ctx, old_ctx: Ctx) {
        self.count(|v| v.placed += 1);
        let scale = self.scale;
        let was_placed = self.node(id).placed;
        let old = self.placed(id, &old_ctx);
        // Glyphs still on screen from before a text change: the old pixels are theirs.
        let painted = match &mut self.node_mut(id).kind {
            Kind::Text(t) => t.painted.take(),
            _ => None,
        };
        let old_own = match &painted {
            _ if !was_placed || !self.node(id).shown => Rect::EMPTY,
            Some(painted) => self.extent_with(id, &old, painted.bounds),
            None => self.own_extent(id, &old),
        };
        let layout = *self.taffy.layout(self.node(id).taffy).unwrap();
        let (p, b) = (layout.padding, layout.border);
        let inset = [p.left + b.left, p.top + b.top, p.right + b.right, p.bottom + b.bottom];
        let loc = self.taffy_loc(id, &layout);
        let size = (layout.size.width, layout.size.height);
        if let Some(m) = self.node(id).measure
            && (!was_placed || self.node(id).size != size)
        {
            // Its effects run after this pass, in the same update.
            m.set(size);
        }
        if let Some(w) = self.node(id).place_watch {
            w.set(LRect::new(loc.0, loc.1, size.0, size.1));
        }
        {
            let n = self.node_mut(id);
            if n.inset != inset {
                n.inset = inset;
                n.content_dirty = true;
            }
            n.loc = loc;
            n.size = (layout.size.width, layout.size.height);
            n.placed_offset = applied_offset(n);
            n.placed_scale = n.scale;
        }
        let new = self.placed(id, &ctx);
        let content = self.node(id).content_dirty;
        let moved = old.local != new.local || old.surface != new.surface || old.clip != new.clip || old.alpha != new.alpha || old.zoom != new.zoom;
        if content || moved || !was_placed {
            self.prepare(id);
            self.rasterize_if_in_view(id, &new);
        }
        // A scroll area learns how large its content is, and keeps its offsets within it. What it
        // shows is repainted if its offsets changed; if only its content's size did, only its
        // scrollbars move (they are its own pixels, repainted below).
        let mut bars_moved = false;
        if self.node(id).scroll.is_some() {
            let content_size = self.node(id).children.iter().fold((0.0f32, 0.0f32), |(w, h), c| {
                let l = self.taffy.layout(self.node(*c).taffy).unwrap();
                (w.max(l.location.x + l.size.width), h.max(l.location.y + l.size.height))
            });
            let state = self.node_mut(id).scroll.as_mut().unwrap();
            let (content_before, offset_before) = (state.content, state.offset());
            // Its own size, where its content is measured: a scale draws both larger or smaller.
            let own = self.node(id).size;
            let state = self.node_mut(id).scroll.as_mut().unwrap();
            state.set_bounds(content_size, own, scale);
            bars_moved = content_before != content_size;
            if offset_before != state.offset() || moved || !was_placed {
                if was_placed {
                    self.damage_viewport(id, &old);
                }
                self.damage_viewport(id, &new);
            }
            // Content that shrank under the offset starts a spring back to the edge: it is
            // ticked like any other motion.
            self.track(id);
        }
        // A clipping box that changed shows another part of what it holds, which keeps its place
        // and isn't entered: what it showed and shows is repainted, and text it brings into view
        // gets its glyphs.
        if self.node(id).clips && was_placed && moved {
            self.damage_viewport(id, &old);
            self.damage_viewport(id, &new);
            self.raster_pending = true;
        }
        let same_place = was_placed && old.local.x == new.local.x && old.local.y == new.local.y && old.surface == new.surface && old.clip == new.clip && old.alpha == new.alpha && old.zoom == new.zoom;
        match painted {
            // New text where the old was: only from its first changed glyph on (text appended to
            // a paragraph damages its last lines, not all of them).
            // Not with line tints: a reflow moves them while their glyphs may stay, so the whole
            // text is repainted.
            // Nor elided: its shape is a cut of its text, not its text.
            Some(painted) if same_place && !bars_moved && !matches!(&self.node(id).kind, Kind::Text(t) if !t.tints.is_empty() || t.elide) => self.damage_text_change(id, &old, &new, &painted),
            _ if content || moved || bars_moved || !was_placed => {
                self.damage_in(old.surface, old_own);
                if self.node(id).shown {
                    let e = self.own_extent(id, &new);
                    self.damage_in(new.surface, e);
                }
            }
            _ => {}
        }
        {
            let n = self.node_mut(id);
            n.placed = true;
            n.content_dirty = false;
            n.dirty = false;
        }
        if (content || moved || !was_placed) && self.is_editing(id) {
            // Its layout may have changed under its selection.
            self.refresh_marks(id);
        }
        let cctx = self.child_ctx(id, &new);
        let cold = if was_placed { self.child_ctx_at(id, &old, true) } else { cctx };
        if let Some(state) = self.node_mut(id).scroll.as_deref_mut() {
            state.shown = state.offset();
        }
        // A list knows which of its children it laid out or moved; the others kept their place
        // within it. A new list, or one whose padding changed, looks at them all.
        let children = match self.node_mut(id).list.as_deref_mut() {
            Some(state) if was_placed && !content => {
                // Each once: a second visit would take the first's work for a move.
                let mut touched = std::mem::take(&mut state.touched);
                self.epoch = self.epoch.wrapping_add(1);
                let epoch = self.epoch;
                touched.retain(|&c| {
                    // Rows still in it (one moved and then removed before this pass is gone).
                    if self.get(c).is_none_or(|n| n.parent != Some(id)) {
                        return false;
                    }
                    let n = self.node_mut(c);
                    let first = n.mark != epoch;
                    n.mark = epoch;
                    first
                });
                touched
            }
            Some(state) => {
                state.touched.clear();
                self.node(id).children.clone()
            }
            None => self.node(id).children.clone(),
        };
        for c in children {
            self.place_child(c, cctx, cold);
        }
        self.update_sub(id);
        if !was_placed {
            // New here: all of it paints.
            self.damage_sub(id, &new);
        }
    }

    /// The band of a text, placed as `p` says, that its clip and the window (or its surface) show.
    fn band_showing(&self, id: NodeId, p: &Placed) -> Band {
        let window = Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32);
        let shown = match (p.surface, p.clip) {
            (None, Some(c)) => c.intersect(&window),
            (None, None) => window,
            (Some(_), Some(c)) => c,
            (Some(_), None) => return Band::ALL,
        };
        Self::band_of(self.node(id), p, self.scale, &shown)
    }

    /// The band of a text, placed as `p` says, that `r` (physical pixels in its surface) covers.
    fn band_of(n: &Node, p: &Placed, scale: f32, r: &Rect) -> Band {
        if p.zoom <= 0.0 {
            return Band::ALL;
        }
        let (_, oy) = Self::text_origin(n, p, scale);
        Band { y0: (r.y0 - oy) as f32 / p.zoom, y1: (r.y1 - oy) as f32 / p.zoom }
    }

    /// Damages what changed of a text that stayed where it was, paragraph by paragraph, of those
    /// that show: one kept in its place is not touched; one kept but moved, where it was and is;
    /// one replaced in its
    /// place (a key typed into it) from its first changed glyph on; any other, where it was and
    /// where the new one is. Its decor too, if its box changed size.
    fn damage_text_change(&mut self, id: NodeId, old: &Placed, new: &Placed, painted: &Painted) {
        if !self.node(id).shown {
            return;
        }
        let scale = self.scale;
        let n = self.node(id);
        let Kind::Text(t) = &n.kind else { return };
        let Some(block) = t.block.as_ref() else { return };
        let em = block.em;
        let band = self.band_showing(id, new);
        if !painted.band.holds(&band) {
            // It moved and came back since: what showed there wasn't looked at.
            let damage = [self.extent_with(id, old, painted.bounds), self.own_extent(id, new)];
            for r in damage {
                self.damage_in(new.surface, r);
            }
            return;
        }
        let shown = block.paras_in(band);
        let index: std::collections::HashMap<u64, usize> = shown.clone().map(|i| (block.paras[i].id, i)).collect();
        let was: std::collections::HashSet<u64> = painted.ghosts.iter().map(|g| g.id).collect();
        let mut rects: Vec<Rect> = Vec::new();
        let mut gone: Vec<&Ghost> = Vec::new();
        for g in &painted.ghosts {
            match index.get(&g.id) {
                Some(&i) if block.y(i) == g.y => {}
                Some(&i) => {
                    rects.push(shift_y(g.reach, g.y));
                    rects.push(shift_y(block.paras[i].reach(em), block.y(i)));
                }
                // Out of view now, or broken anew.
                None if g.kept => rects.push(shift_y(g.reach, g.y)),
                None => gone.push(g),
            }
        }
        let mut came: Vec<(&crate::text::Para, f32)> = Vec::new();
        for i in shown {
            let (p, y) = (&*block.paras[i], block.y(i));
            if was.contains(&p.id) {
                continue;
            }
            if painted.is_new(p) { came.push((p, y)) } else { rects.push(shift_y(p.reach(em), y)) }
        }
        match (&gone[..], &came[..]) {
            ([g], [(p, y)]) if g.y == *y && g.rasterized && p.rasterized => {
                let same = g.glyphs.iter().zip(&p.glyphs).take_while(|(a, b)| a == b).count();
                // Decorations (a line's code background or strike) each on their own: those that
                // changed.
                let gone_decor = g.decor.iter().filter(|q| !p.decor.contains(q)).fold(Rect::EMPTY, |r, q| r.union(&q.bounds()));
                let came_decor = p.decor.iter().filter(|q| !g.decor.contains(q)).fold(Rect::EMPTY, |r, q| r.union(&q.bounds()));
                rects.push(shift_y(glyph_bounds(&g.glyphs[same..]).union(&gone_decor), g.y));
                rects.push(shift_y(glyph_bounds(&p.glyphs[same..]).union(&came_decor), *y));
            }
            _ => {
                rects.extend(gone.iter().map(|g| shift_y(g.reach, g.y)));
                rects.extend(came.iter().map(|(p, y)| shift_y(p.reach(em), *y)));
            }
        }
        let d = &n.decor;
        if (d.background.is_some() || d.border > 0.0) && old.local != new.local {
            // Its box changed size under the text: all of it, with what changed of the text.
            let all = rects.iter().fold(Rect::EMPTY, |a, r| a.union(r));
            let damage = [self.extent_with(id, old, all), self.extent_with(id, new, all)];
            for r in damage {
                self.damage_in(new.surface, r);
            }
            return;
        }
        let (ox, oy) = Self::text_origin(n, new, scale);
        let damage: Vec<Rect> = rects
            .into_iter()
            .filter(|g| !g.is_empty())
            .map(|g| {
                let g = g.scaled(new.zoom);
                let r = Rect { x0: g.x0 + ox, y0: g.y0 + oy, x1: g.x1 + ox, y1: g.y1 + oy };
                if new.alpha <= INVISIBLE { Rect::EMPTY } else { new.clip.map_or(r, |c| r.intersect(&c)) }
            })
            .collect();
        for r in damage {
            self.damage_in(new.surface, r);
        }
    }

    /// A child of a node being placed: entered if it changed, moved whole if only its place did,
    /// left alone otherwise.
    fn place_child(&mut self, c: NodeId, ctx: Ctx, old_ctx: Ctx) {
        let n = self.node(c);
        if n.wrapper.is_some() && !n.row_laid {
            // A list's row never laid out: not placed, until it comes near the view.
            return;
        }
        if n.dirty || n.content_dirty || !n.placed {
            return self.place(c, ctx, old_ctx);
        }
        let layout = *self.taffy.layout(n.taffy).unwrap();
        let (loc, size) = (self.taffy_loc(c, &layout), (layout.size.width, layout.size.height));
        let n = self.node(c);
        if size != n.size {
            return self.place(c, ctx, old_ctx);
        }
        let offset = applied_offset(n);
        // Where it is on screen, before and after: a row that moved in its list by as much as its
        // scroll area's offset (rows above it laid out, the view held still) stays where it was.
        let same = |a: f32, b: f32| (a - b).abs() < 0.01;
        let (now, was) = ((ctx.origin.0 + loc.0 * ctx.zoom, ctx.origin.1 + loc.1 * ctx.zoom), (old_ctx.origin.0 + n.loc.0 * old_ctx.zoom, old_ctx.origin.1 + n.loc.1 * old_ctx.zoom));
        if same(now.0, was.0) && same(now.1, was.1) && offset == n.placed_offset && n.scale == n.placed_scale && ctx.zoom == old_ctx.zoom && ctx.surface_origin == old_ctx.surface_origin {
            self.node_mut(c).loc = loc;
            self.tell_place(c);
            return;
        }
        // The same size and nothing in it changed: what it holds keeps its place within it. It
        // may bring text into view that was never drawn.
        self.count(|v| v.moved += 1);
        self.raster_pending = true;
        let old = self.placed(c, &old_ctx);
        self.damage_sub(c, &old);
        let n = self.node_mut(c);
        n.loc = loc;
        n.placed_offset = offset;
        n.placed_scale = n.scale;
        let new = self.placed(c, &ctx);
        self.damage_sub(c, &new);
        self.tell_place(c);
    }

    /// Tells its place watcher, if any, where it is now within its parent.
    fn tell_place(&self, id: NodeId) {
        let n = self.node(id);
        if let Some(w) = n.place_watch {
            w.set(LRect::new(n.loc.0, n.loc.1, n.size.0, n.size.1));
        }
    }

    /// Readies its content for its box: a text is shaped, broken at its content width and
    /// rasterized.
    fn prepare(&mut self, id: NodeId) {
        let scale = self.scale;
        let Some((_, Some(node))) = self.nodes.get_mut(id.index as usize) else { return };
        if let Kind::Text(t) = &mut node.kind {
            // Inside its padding: wrapped at the width left between.
            let [left, _, right, _] = node.inset;
            let content_width = (node.size.0 - left - right).max(0.0);
            ensure_block(&mut self.text, t, scale);
            if t.elide {
                elide(&mut self.text, t, content_width * scale, scale);
            }
            let natural = t.natural;
            let block = t.block.as_mut().unwrap();
            let wrap = if t.elide { None } else { wrap_width(content_width * scale, natural.max(block_natural(block))) };
            TextSystem::break_lines(block, wrap);
            // Glyph quads come later: at once if it shows (`rasterize_if_in_view`), else once it
            // comes into view.
            if !block.rasterized {
                self.raster_pending = true;
            }
        } else if let Kind::Icon(i) = &node.kind
            && i.image.is_none_or(|(px, _)| px != icon_px(i.size, scale))
        {
            self.raster_pending = true;
        }
    }

    /// Gives an icon its image at the current scale, if it lacks it.
    fn make_icon_image(&mut self, id: NodeId) -> bool {
        let scale = self.scale;
        let Some((_, Some(node))) = self.nodes.get_mut(id.index as usize) else { return false };
        let Kind::Icon(i) = &mut node.kind else { return false };
        let px = icon_px(i.size, scale);
        if i.image.is_some_and(|(at, _)| at == px) {
            return false;
        }
        i.image = Some((px, self.text.atlas.icon(i.icon, px)));
        if self.text.atlas.full {
            self.raster_pending = true;
        }
        true
    }

    /// A text placed where it shows gets its glyph quads at once, so that what it damages is
    /// exactly its ink, not the estimate.
    fn rasterize_if_in_view(&mut self, id: NodeId, p: &Placed) {
        let scale = self.scale;
        let n = self.node(id);
        if let Kind::Icon(i) = &n.kind {
            let q = icon_quad(p, i.size, scale);
            let shows = match p.clip {
                Some(c) => q.intersects(&c),
                None => true,
            } && (p.surface.is_some() || q.intersects(&Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32)));
            if n.shown && p.alpha > INVISIBLE && shows {
                self.make_icon_image(id);
            }
            return;
        }
        let Kind::Text(t) = &n.kind else { return };
        if !n.shown || t.block.as_ref().is_none_or(|b| b.rasterized) {
            return;
        }
        let estimate = self.extent_with(id, p, text_ink(t, scale));
        let shows = match p.surface {
            None => estimate.intersects(&Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32)),
            Some(_) => !estimate.is_empty(),
        };
        if shows {
            let Some((_, Some(node))) = self.nodes.get_mut(id.index as usize) else { return };
            if let Kind::Text(t) = &mut node.kind
                && let Some(block) = &mut t.block
            {
                self.text.rasterize(block);
            }
            // No room for some of its glyphs: the atlas starts over with what shows.
            if self.text.atlas.full {
                self.raster_pending = true;
            }
        }
    }

    /// Makes the glyph quads of every text in view that lacks them (in the window, and in each
    /// layer showing): before the atlas goes to the GPU and anything is drawn. A text out of view
    /// keeps none.
    fn rasterize_visible(&mut self) {
        self.rasterize_visible_once();
        // Full: what shows is drawn again in an atlas started over (once: what shows alone always
        // fits).
        if self.text.atlas.full {
            self.start_atlas_over();
            self.rasterize_visible_once();
        }
    }

    /// The atlas found no room for a glyph or an icon: it is emptied, every text and icon is to
    /// have its quads made again, and the window is drawn again whole.
    fn start_atlas_over(&mut self) {
        self.text.atlas.start_over();
        for (_, node) in self.nodes.iter_mut() {
            match node.as_mut().map(|n| &mut n.kind) {
                Some(Kind::Text(t)) => {
                    if let Some(block) = &mut t.block {
                        block.unrasterize();
                    }
                }
                Some(Kind::Icon(i)) => i.image = None,
                Some(Kind::Numbers(n)) => n.unrasterize(),
                _ => {}
            }
        }
        self.damage_all();
    }

    fn rasterize_visible_once(&mut self) {
        self.raster_pending = false;
        if let Some(root) = self.root
            && self.node(root).placed
        {
            let p = self.placed(root, &self.root_ctx());
            let window = Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32);
            self.raster_walk(root, &p, window);
        }
        for l in self.layer_ids.clone().into_iter().chain(self.popup_ids.clone()) {
            if let Some(info) = self.layer_info(l).filter(|i| i.alpha > 0.0)
                && let Some(p) = self.placed_of(l)
            {
                self.raster_walk(l, &p, Rect::new(0, 0, info.buffer.0 as i32, info.buffer.1 as i32));
            }
        }
    }

    /// Rasterizes the texts under `id` that paint within `area` (physical, in its surface),
    /// skipping what painting would skip.
    fn raster_walk(&mut self, id: NodeId, p: &Placed, area: Rect) {
        let n = self.node(id);
        if !n.visible || p.alpha <= INVISIBLE {
            return;
        }
        let mut reach = n.sub.scaled(p.zoom).translate(p.local.x, p.local.y).cover(self.scale);
        if let Some(c) = p.clip {
            reach = reach.intersect(&c);
        }
        let reach = reach.intersect(&area);
        if reach.is_empty() {
            return;
        }
        let Some((_, Some(node))) = self.nodes.get_mut(id.index as usize) else { return };
        if let Kind::Text(t) = &mut node.kind
            && let Some(block) = &mut t.block
            && !block.rasterized
        {
            self.text.rasterize(block);
            let mut v = self.visits.get();
            v.rasterized += 1;
            self.visits.set(v);
        } else if self.make_icon_image(id) {
            let mut v = self.visits.get();
            v.rasterized += 1;
            self.visits.set(v);
        }
        let ctx = self.child_ctx(id, p);
        let n = self.node(id);
        let range = match n.list {
            Some(_) => self.list_range(id, (reach.y0 as f32 / self.scale - p.local.y) / p.zoom, (reach.y1 as f32 / self.scale - p.local.y) / p.zoom),
            None => 0..n.children.len(),
        };
        let children: Vec<NodeId> = n.children[range].to_vec();
        for c in children {
            let cn = self.node(c);
            if cn.layer.is_some() || !cn.placed {
                continue;
            }
            let cp = self.placed(c, &ctx);
            self.raster_walk(c, &cp, area);
        }
    }

    /// Works out its subtree's bounds from its own and its children's.
    fn update_sub(&mut self, id: NodeId) {
        let scale = self.scale;
        let n = self.node(id);
        let mut sub = LRect::new(0.0, 0.0, n.size.0, n.size.1);
        if let Some(s) = &n.decor.shadow {
            sub = sub.union(&shadow_reach(sub, s, scale));
        }
        if let Kind::Icon(_) = &n.kind {
            // Its image sits at whole pixels, as large as made: a pixel past its box at most.
            let m = 1.0 / scale;
            sub = sub.union(&LRect::new(-m, -m, n.size.0 + 2.0 * m, n.size.1 + 2.0 * m));
        }
        if let Kind::Text(t) = &n.kind
            && let ink = text_ink(t, scale)
            && !ink.is_empty()
        {
            // Glyphs start at a rounded pixel: a pixel of margin covers that.
            let [left, top, ..] = n.inset;
            let ink = ink.outset(1);
            sub = sub.union(&LRect::new(left + ink.x0 as f32 / scale, top + ink.y0 as f32 / scale, ink.width() as f32 / scale, ink.height() as f32 / scale));
        }
        let mut has_layers = false;
        let mut overflow = 0.0f32;
        // What it holds can't paint or take the pointer outside its box.
        let scrolls = n.scroll.is_some() || n.clips;
        for &c in &n.children {
            let cn = self.node(c);
            if cn.layer.is_some() {
                has_layers = true;
                continue;
            }
            has_layers |= cn.has_layers;
            if !scrolls {
                let s = child_sub(cn);
                if !s.is_empty() {
                    overflow = overflow.max(cn.loc.1 - s.y).max(s.y + s.h - (cn.loc.1 + cn.size.1));
                }
                sub = sub.union(&s);
            }
        }
        let n = self.node_mut(id);
        n.sub = sub;
        n.has_layers = has_layers;
        if let Some(state) = n.list.as_deref_mut() {
            state.overflow = overflow;
        }
    }

    /// In tests, after every pass: every node in the tree is where Taffy put it, prepared for its
    /// box, and inside its parent's subtree bounds.
    #[cfg(test)]
    fn check_placement(&self) {
        fn walk(ui: &Ui, id: NodeId) {
            let n = ui.node(id);
            if n.wrapper.is_some() && !n.row_laid {
                return;
            }
            let l = ui.taffy.layout(n.taffy).unwrap();
            assert!(n.placed && !n.dirty && !n.content_dirty, "{id:?} was placed");
            assert_eq!(n.loc, ui.taffy_loc(id, l), "{id:?} is where Taffy put it");
            assert_eq!(n.size, (l.size.width, l.size.height), "{id:?} is the size Taffy made it");
            assert_eq!(n.placed_offset, applied_offset(n), "{id:?} is moved by its offset");
            if let Kind::Text(t) = &n.kind {
                let block = t.block.as_ref().expect("a placed text is shaped");
                let [left, _, right, _] = n.inset;
                let content = (n.size.0 - left - right).max(0.0) * ui.scale;
                if t.elide {
                    assert_eq!(block.broken_at, None, "{id:?}, elided, is one line");
                    assert_eq!(block.paras.len(), 1, "{id:?}, elided, is one paragraph");
                    // At its narrowest the ellipsis alone may be wider than its box.
                    assert!(block.size.0 <= content + 0.5 || t.elided.is_none_or(|(kept, _)| kept == 0), "{id:?} is cut to its box");
                } else {
                    assert_eq!(block.broken_at, wrap_width(content, t.natural.max(block_natural(block))), "{id:?} is broken at its content width");
                }
            }
            if let Some(state) = n.list.as_deref() {
                let raw = ui.taffy.style(n.taffy).unwrap().gap.height.into_raw();
                let gap = if raw.tag() == taffy::CompactLength::LENGTH_TAG { raw.value() } else { 0.0 };
                let mut y = 0.0;
                for (i, &c) in n.children.iter().enumerate() {
                    let cn = ui.node(c);
                    assert_eq!(cn.stack, (0.0, y), "row {i} of {id:?} is stacked after those above it");
                    if cn.row_laid {
                        let h = ui.taffy.layout(cn.wrapper.unwrap()).unwrap().size.height;
                        assert_eq!(cn.row_h, h, "row {i} of {id:?} was stacked at its height");
                    }
                    y += cn.row_h + if i + 1 < n.children.len() { gap } else { 0.0 };
                }
                assert_eq!(state.height, y, "{id:?} measures as its stack");
                assert!(state.touched.is_empty() && state.restack_from == usize::MAX, "{id:?} has nothing left to do");
                assert!(!ui.band_needs_rows(id), "{id:?} has laid out the rows near the view");
            }
            for &c in &n.children {
                let cn = ui.node(c);
                if cn.layer.is_none() && n.scroll.is_none() && !n.clips && !cn.sub.is_empty() {
                    let s = child_sub(cn);
                    let u = n.sub.union(&s);
                    assert!((u.x - n.sub.x).abs() < 1e-3 && (u.y - n.sub.y).abs() < 1e-3 && (u.w - n.sub.w).abs() < 1e-3 && (u.h - n.sub.h).abs() < 1e-3, "{c:?} is within {id:?}'s subtree bounds: {s:?} {:?}", n.sub);
                }
                walk(ui, c);
            }
        }
        if let Some(root) = self.root {
            walk(self, root);
        }
    }

    /// Makes its instances, placed as `p` says, that touch `scissor`: its decor, its spinner
    /// dots or glyphs, and its scrollbars (into `thumbs`, drawn above what it holds).
    fn emit(&self, id: NodeId, p: &Placed, scissor: &Rect, out: &mut Vec<Instance>, thumbs: &mut Vec<Instance>) {
        let n = self.node(id);
        let scale = self.scale;
        let r = p.local.snap(scale);
        let (alpha, clip) = (p.alpha, p.clip);
        let push = |out: &mut Vec<Instance>, mut i: Instance| {
            if alpha < 1.0 {
                i.color[3] *= alpha;
                if i.is_gradient() {
                    i.uv[3] *= alpha;
                }
            }
            if let Some(c) = clip {
                i = i.clipped(c);
            }
            if i.bounds().intersects(scissor) {
                out.push(i);
            }
        };
        let d = &n.decor;
        if let Some(s) = &d.shadow {
            push(out, shadow_quad(p.local, s, d.radius, scale, p.zoom));
        }
        let k = scale * p.zoom;
        let shape = |color: Color, border: f32| match d.corners {
            Some(c) => Instance::quad_corners(r, color, c.map(|v| v * k), border),
            None => Instance::quad(r, color, d.radius * k, border),
        };
        if let Some(bg) = d.background {
            push(out, shape(bg, 0.0));
        }
        if let Some((top, bottom)) = d.gradient {
            push(out, Instance::gradient(r, top, bottom, d.radius * k));
        }
        if self.shows_ring(id) {
            push(out, shape(self.focus_ring, focus::RING * k));
        } else if d.border > 0.0 {
            push(out, shape(d.border_color, d.border * k));
        }
        if let Some(c) = d.stripe {
            let w = (STRIPE * k).round().max(1.0);
            let bar = Rect { x1: r.x0 + w as i32, ..r };
            // Square at its ends: the stripes of rows one under the other (a message's) meet as
            // one, with no notch where rounded ends would.
            push(out, Instance::quad(bar, c, 0.0, 0.0));
        }
        match &n.kind {
            Kind::Box => {}
            Kind::Image(i) => {
                if let Some(q) = self.image_instance(i, p, d.radius * k) {
                    push(out, q);
                }
            }
            Kind::Icon(i) => {
                let px = icon_px(i.size, scale);
                if let Some((at, uv)) = i.image
                    && at == px
                {
                    push(out, Instance::glyph(icon_quad(p, i.size, scale), uv, i.color).rotated(i.rotation));
                }
            }
            Kind::Numbers(n) => {
                // Cut to its box: the first and last lines may show in part.
                let own = clip.map_or(r, |c| c.intersect(&r));
                for q in n.quads(r).map(|q| q.clipped(own)) {
                    if q.bounds().intersects(scissor) && !own.is_empty() {
                        out.push(Instance { color: [q.color[0], q.color[1], q.color[2], q.color[3] * alpha], ..q });
                    }
                }
            }
            Kind::Strokes(strokes) => {
                let l = p.local;
                let at = |(x, y): (f32, f32)| ((l.x + x * p.zoom) * scale, (l.y + y * p.zoom) * scale);
                for s in strokes {
                    for pair in s.points.windows(2) {
                        push(out, Instance::segment(at(pair[0]), at(pair[1]), s.width * k, s.color));
                    }
                }
            }
            Kind::Spinner { step, color } => {
                let l = p.local;
                let (cx, cy) = (l.x + l.w / 2.0, l.y + l.h / 2.0);
                let d = l.w.min(l.h) * DOT;
                let radius = l.w.min(l.h) / 2.0 - d / 2.0;
                for i in 0..DOTS {
                    let a = i as f32 / DOTS as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                    let dot = LRect::new(cx + radius * a.cos() - d / 2.0, cy + radius * a.sin() - d / 2.0, d, d).snap(scale);
                    // The leading dot is brightest; the ones behind it fade.
                    let behind = (*step + DOTS - i) % DOTS;
                    let mut c = *color;
                    c[3] *= 1.0 - behind as f32 / DOTS as f32 * 0.85;
                    push(out, Instance::quad(dot, c, d * scale / 2.0, 0.0));
                }
            }
            Kind::Text(t) => {
                if let Some(block) = &t.block {
                    let (ox, oy) = Self::text_origin(n, p, scale);
                    let zoom = p.zoom;
                    // A quad relative to the text's origin, `dy` below it, where it is drawn.
                    let place = |q: &Instance, dy: i32| if zoom == 1.0 { q.offset(ox, oy + dy) } else { q.offset(0, dy).scaled(zoom).offset_f(ox as f32, oy as f32) };
                    // Only the paragraphs in the damage are gone through.
                    let shows = |i: usize| {
                        let r = shift_y(block.paras[i].reach(block.em), block.y(i)).scaled(zoom);
                        let r = Rect { x0: r.x0 + ox, y0: r.y0 + oy, x1: r.x1 + ox, y1: r.y1 + oy };
                        r.intersects(scissor) && clip.is_none_or(|c| r.intersects(&c))
                    };
                    // One paragraph (most texts): the scissor test per quad is enough.
                    let shown = if block.paras.len() == 1 { 0..1 } else { block.paras_in(Self::band_of(n, p, scale, scissor)) };
                    let single = block.paras.len() == 1;
                    for tint in &t.tints {
                        // Lines past the end are left out: the run goes to the last line.
                        let n = block.paras.len();
                        if tint.count == 0 || tint.first >= n {
                            continue;
                        }
                        let last = tint.first.saturating_add(tint.count).min(n) - 1;
                        let y0 = oy + (block.y(tint.first) * zoom).round() as i32;
                        let y1 = oy + ((block.y(last) + block.paras[last].size.1) * zoom).round() as i32;
                        push(out, Instance::quad(Rect { y0, y1, ..r }, tint.color, 0.0, 0.0));
                    }
                    for i in shown.clone().filter(|&i| single || shows(i)) {
                        for q in &block.paras[i].decor {
                            push(out, place(q, block.y(i) as i32));
                        }
                    }
                    let edit = t.edit.as_deref();
                    for q in edit.map_or(&[][..], |e| &e.under) {
                        push(out, place(q, 0));
                    }
                    if let Some((at, span)) = self.hovered_link
                        && at == id
                    {
                        let color = t.spans.get(span as usize).and_then(|(_, s)| s.color).unwrap_or(t.style.color);
                        for l in block.links.iter().filter(|l| l.span == span) {
                            push(out, place(&Instance::quad(l.underline, color, 0.0, 0.0), 0));
                        }
                    }
                    for i in shown.filter(|&i| single || shows(i)) {
                        let dy = block.y(i) as i32;
                        for g in &block.paras[i].glyphs {
                            push(out, place(g, dy));
                        }
                    }
                    for q in edit.map_or(&[][..], |e| &e.over) {
                        push(out, place(q, 0));
                    }
                }
            }
        }
        if let Some(state) = n.scroll.as_deref() {
            for t in state.thumbs(p.local, p.zoom, scale, self.thumb_colors) {
                push(thumbs, t);
            }
        }
    }

    // Input.

    pub fn set_on_click(&mut self, id: NodeId, handler: Handler, scope: Scope) {
        // What takes a click takes Tab, unless told otherwise.
        self.default_tab_stop(id, true);
        self.node_mut(id).on_click = Some((handler, scope));
    }

    pub fn set_hover_signal(&mut self, id: NodeId, s: Signal<bool>) {
        self.node_mut(id).hover.push(s);
    }

    pub fn set_pressed_signal(&mut self, id: NodeId, s: Signal<bool>) {
        self.node_mut(id).pressed.push(s);
    }

    /// `s` follows whether the pointer is within it, whatever is above it there; unlike a hover
    /// signal, watching doesn't make it take the pointer: a click goes on to what it would.
    pub fn add_hover_watcher(&mut self, id: NodeId, s: Signal<bool>) {
        self.node_mut(id).watch_hover.push(s);
    }

    fn set_watched(&mut self, hits: &[(NodeId, LRect)]) {
        let now: Vec<NodeId> = hits.iter().map(|&(id, _)| id).filter(|&id| !self.node(id).watch_hover.is_empty()).collect();
        for (ids, on) in [(&self.watching, false), (&now, true)] {
            let other = if on { &self.watching } else { &now };
            for id in ids.iter().filter(|id| !other.contains(id)) {
                for s in self.get(*id).map_or(&[][..], |n| &n.watch_hover) {
                    s.set(on);
                }
            }
        }
        self.watching = now;
    }

    /// `s` counts the presses within it. Unlike the pressed state, a press and its release that
    /// come in one batch (a quick click) still count, so it suits what must react to every press.
    pub fn add_press_counter(&mut self, id: NodeId, s: Signal<u32>) {
        self.node_mut(id).presses.push(s);
    }

    /// Cuts what it holds to its box, or stops.
    pub fn set_clip(&mut self, id: NodeId, on: bool) {
        if self.node(id).clips != on {
            self.node_mut(id).clips = on;
            self.node_mut(id).content_dirty = true;
            self.mark_dirty(id);
        }
    }

    /// `s` is told its box within its parent's, logical, after each layout pass that moves or
    /// sizes it (and the first).
    pub fn set_place_watch(&mut self, id: NodeId, s: Signal<LRect>) {
        self.node_mut(id).place_watch = Some(s);
        if self.node(id).placed {
            let n = self.node(id);
            s.set(LRect::new(n.loc.0, n.loc.1, n.size.0, n.size.1));
        }
    }

    /// `s` is told its size, logical, after each layout pass that gives it a new one (and the
    /// first).
    pub fn set_measure(&mut self, id: NodeId, s: Signal<(f32, f32)>) {
        self.node_mut(id).measure = Some(s);
        if self.node(id).placed {
            s.set(self.node(id).size);
        }
    }

    /// How far it is moved from where layout put it, logical.
    pub fn offset_of(&self, id: NodeId) -> (f32, f32) {
        self.node(id).offset
    }

    /// Its border's width and colour.
    pub fn border_of(&self, id: NodeId) -> (f32, Color) {
        let d = &self.node(id).decor;
        (d.border, d.border_color)
    }

    /// Its scale about its centre.
    pub fn scale_of(&self, id: NodeId) -> f32 {
        self.node(id).scale
    }

    /// Its opacity, 0 to 1.
    pub fn opacity_of(&self, id: NodeId) -> f32 {
        self.node(id).opacity
    }

    /// Its background colour, if it has one.
    pub fn background_of(&self, id: NodeId) -> Option<Color> {
        self.node(id).decor.background
    }

    /// Its parent, if it has one.
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    /// A press on it focuses `target` instead, as if pressed there.
    pub fn set_focus_target(&mut self, id: NodeId, target: NodeId) {
        self.node_mut(id).focus_to = Some(target);
    }

    /// Makes it focusable; `s` follows whether it has the focus.
    pub fn set_focus_signal(&mut self, id: NodeId, s: Signal<bool>) {
        self.node_mut(id).focus = Some(s);
    }

    /// Every shown node a logical point is on, where it shows (within its scroll areas and its
    /// layer's crop), topmost first, with its box in the window.
    fn hits(&self, x: f32, y: f32) -> Vec<(NodeId, LRect)> {
        let mut out = Vec::new();
        // In a popup's surface, only what the popup holds.
        if let Some(popup) = self.pointer_popup() {
            if let Some(p) = self.placed_of(popup) {
                self.hit_walk(popup, &p, x, y, &mut out);
            }
            return out;
        }
        if let Some(root) = self.root
            && self.node(root).placed
        {
            let p = self.placed(root, &self.root_ctx());
            self.hit_walk(root, &p, x, y, &mut out);
        }
        out
    }

    fn hit_walk(&self, id: NodeId, p: &Placed, x: f32, y: f32, out: &mut Vec<(NodeId, LRect)>) {
        let n = self.node(id);
        if !n.visible || n.inert || p.reach.is_some_and(|r| !r.contains(x, y)) {
            return;
        }
        // Layers under it aren't in its subtree bounds: with any, it is always entered.
        if !n.has_layers && !n.sub.scaled(p.zoom).translate(p.bounds.x, p.bounds.y).contains(x, y) {
            return;
        }
        self.count(|v| v.hit += 1);
        let ctx = self.child_ctx(id, p);
        let range = match n.list {
            Some(_) if !n.has_layers => self.list_range(id, (y - p.bounds.y) / p.zoom, (y - p.bounds.y) / p.zoom),
            _ => 0..n.children.len(),
        };
        for &c in n.children[range].iter().rev() {
            if self.node(c).placed {
                let cp = self.placed(c, &ctx);
                self.hit_walk(c, &cp, x, y, out);
            }
        }
        if p.bounds.contains(x, y) {
            out.push((id, p.bounds));
        }
    }

    /// The topmost shown node under a logical point that takes pointer input.
    pub fn hit(&self, x: f32, y: f32) -> Option<NodeId> {
        self.takes_pointer(&self.hits(x, y))
    }

    fn takes_pointer(&self, hits: &[(NodeId, LRect)]) -> Option<NodeId> {
        hits.iter().map(|&(id, _)| id).find(|&id| {
            let n = self.node(id);
            n.on_click.is_some() || !n.hover.is_empty() || n.focus.is_some() || n.focus_to.is_some() || matches!(&n.kind, Kind::Text(t) if t.edit.is_some()) || self.drags(id)
        })
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) {
        // A drag has the pointer while its button is held, wherever it goes.
        if self.drag_move(x, y) {
            return;
        }
        // A grabbed or hovered scrollbar takes the pointer from what's under it.
        if self.move_bar(x, y) {
            self.set_watched(&[]);
            self.set_hovered(None);
            self.set_hovered_link(None);
            self.cursor = CursorShape::Default;
            return;
        }
        self.edit_drag(x, y);
        let hits = self.hits(x, y);
        self.set_watched(&hits);
        let over = self.takes_pointer(&hits);
        self.set_hovered(over);
        let link = self.link_in(&hits, x, y);
        self.set_hovered_link(link);
        // A link's pointer, else the nearest view under it that has a look of its own; over a
        // disabled view, the default.
        self.cursor = if over.is_some_and(|n| !self.is_enabled(n)) {
            CursorShape::Default
        } else if link.is_some() {
            CursorShape::Pointer
        } else {
            hits.iter().find_map(|&(id, _)| self.node(id).cursor).unwrap_or_default()
        };
    }

    pub fn pointer_leave(&mut self) {
        self.leave_bar();
        self.edge = None;
        self.set_watched(&[]);
        self.set_hovered(None);
        self.set_hovered_link(None);
        self.cursor = CursorShape::Default;
    }

    /// The pointer's look where it last moved.
    pub fn cursor(&self) -> CursorShape {
        self.cursor
    }

    /// The pointer's look over it, and over what it holds that has none of its own.
    pub fn set_cursor(&mut self, id: NodeId, shape: CursorShape) {
        self.node_mut(id).cursor = Some(shape);
    }

    /// The link under a point, of the topmost text under it that has links, unless something
    /// above that text takes the pointer (hits come topmost first, a node's ancestors after it:
    /// a link inside a button still is one).
    fn link_in(&self, hits: &[(NodeId, LRect)], x: f32, y: f32) -> Option<(NodeId, u16)> {
        let (id, links) = hits.iter().find_map(|&(id, _)| {
            let n = self.node(id);
            match &n.kind {
                Kind::Text(t) => t.block.as_ref().filter(|b| b.rasterized && !b.links.is_empty()).map(|b| Some((id, &b.links))),
                _ if n.on_click.is_some() || !n.hover.is_empty() || n.focus.is_some() || n.focus_to.is_some() => Some(None),
                _ => None,
            }
        })??;
        let p = self.placed_of(id)?;
        let (ox, oy) = Self::text_origin(self.node(id), &p, self.scale);
        // The point in the text's own physical pixels, before its zoom.
        let px = ((x - p.surface_origin.0) * self.scale - ox as f32) / p.zoom;
        let py = ((y - p.surface_origin.1) * self.scale - oy as f32) / p.zoom;
        links.iter().find(|l| l.rect.contains(px.floor() as i32, py.floor() as i32)).map(|l| (id, l.span))
    }

    /// The pixels a link of a text covers, underline included, in its surface; and the surface.
    fn link_damage(&self, (id, span): (NodeId, u16)) -> Option<(Option<NodeId>, Vec<Rect>)> {
        let n = self.get(id)?;
        let Kind::Text(t) = &n.kind else { return None };
        let block = t.block.as_ref()?;
        let p = self.placed_of(id)?;
        let (ox, oy) = Self::text_origin(n, &p, self.scale);
        let rects = block
            .links
            .iter()
            .filter(|l| l.span == span)
            .map(|l| {
                let r = l.rect.union(&l.underline).scaled(p.zoom);
                let r = Rect { x0: r.x0 + ox, y0: r.y0 + oy, x1: r.x1 + ox, y1: r.y1 + oy };
                p.clip.map_or(r, |c| r.intersect(&c))
            })
            .collect();
        Some((p.surface, rects))
    }

    fn set_hovered_link(&mut self, link: Option<(NodeId, u16)>) {
        if link == self.hovered_link {
            return;
        }
        let old = self.hovered_link.and_then(|l| self.link_damage(l));
        self.hovered_link = link;
        let new = link.and_then(|l| self.link_damage(l));
        for (surface, rects) in [old, new].into_iter().flatten() {
            for r in rects {
                self.damage_in(surface, r);
            }
        }
    }

    /// The link under the pointer: a text and which of its spans.
    pub fn hovered_link(&self) -> Option<(NodeId, u16)> {
        self.hovered_link
    }

    /// Where a text's links are, logical pixels in the window, line by line.
    pub fn link_bounds(&self, id: NodeId) -> Vec<LRect> {
        let Some(p) = self.placed_of(id) else { return Vec::new() };
        let n = self.node(id);
        let Kind::Text(t) = &n.kind else { return Vec::new() };
        let Some(block) = &t.block else { return Vec::new() };
        let (ox, oy) = Self::text_origin(n, &p, self.scale);
        let s = self.scale;
        block
            .links
            .iter()
            .map(|l| {
                let r = l.rect.scaled(p.zoom);
                LRect::new((r.x0 + ox) as f32 / s + p.surface_origin.0, (r.y0 + oy) as f32 / s + p.surface_origin.1, r.width() as f32 / s, r.height() as f32 / s)
            })
            .collect()
    }

    /// Runs `handler` with a link's target when one of its links is clicked.
    pub fn set_on_link(&mut self, id: NodeId, handler: LinkHandler, scope: Scope) {
        self.node_mut(id).on_link = Some((handler, scope));
    }

    fn set_hovered(&mut self, over: Option<NodeId>) {
        if over == self.hovered {
            return;
        }
        for (id, on) in [(self.hovered, false), (over, true)] {
            for s in id.and_then(|id| self.get(id)).map_or(&[][..], |n| &n.hover) {
                s.set(on);
            }
        }
        self.hovered = over;
    }

    /// A press: the node under it is pressed, and takes the focus if it can; a press anywhere
    /// else takes the focus away.
    pub fn press(&mut self, x: f32, y: f32) {
        self.press_n(x, y, 1);
    }

    /// A press, the `clicks`th in a row at that place: on selectable text, 2 select a word and
    /// 3 a line.
    pub fn press_n(&mut self, x: f32, y: f32, clicks: u8) {
        // A menu closes on a press outside it; the compositor says so only for presses on other
        // clients' windows.
        if self.press_outside_menus() {
            return;
        }
        if self.press_bar(x, y, Instant::now()) {
            return;
        }
        let hits = self.hits(x, y);
        self.pressed_link = self.link_in(&hits, x, y).filter(|&(id, _)| self.is_enabled(id));
        // A disabled view is pressed by nothing, and passes the press to nothing under it.
        let node = self.takes_pointer(&hits).filter(|&n| self.is_enabled(n));
        self.pressed = node;
        // A drag left unended (its release went elsewhere) ends before another starts.
        self.end_drag(x, y);
        if let Some(n) = node.filter(|&n| self.drags(n)) {
            self.start_drag(n, x, y);
        }
        for s in node.map_or(&[][..], |n| &self.node(n).pressed) {
            s.set(true);
        }
        for &(id, _) in &hits {
            for s in &self.node(id).presses {
                s.update(|c| *c += 1);
            }
        }
        // The pointer took over: no ring until Tab again.
        self.hide_ring();
        let focusable = node.filter(|&n| self.node(n).focus.is_some() || self.is_editing(n) || self.node(n).focus_to.is_some());
        let target = focusable.map(|n| self.node(n).focus_to.filter(|&t| self.is_alive(t)).unwrap_or(n));
        // In a popup (a field's suggestions, a menu), choosing leaves the focus where it was.
        if target.is_some() || self.pointer_popup().is_none() {
            self.set_focus(target);
        }
        if let Some(n) = target.filter(|&n| self.is_editing(n)) {
            self.edit_press(n, x, y, clicks);
            // A drag that started in the field's padding selects in its text.
            self.pressed = Some(n);
        }
    }

    /// A release: if over the node that was pressed, its click handler, to be run.
    pub fn release(&mut self, x: f32, y: f32) -> Option<(Handler, Scope)> {
        if self.release_bar(x, y) {
            return None;
        }
        self.end_drag(x, y);
        let pressed = self.pressed.take();
        // A held selection stops scrolling its area, whatever became of its text.
        self.edge = None;
        for s in pressed.and_then(|n| self.get(n)).map_or(&[][..], |n| &n.pressed) {
            s.set(false);
        }
        if let Some(n) = pressed.filter(|&n| self.is_alive(n)) {
            self.edit_release(n);
        }
        let hits = self.hits(x, y);
        if let Some(link) = self.pressed_link.take()
            && self.link_in(&hits, x, y) == Some(link)
            && let Some(clicked) = self.link_click(link)
        {
            return Some(clicked);
        }
        let node = self.takes_pointer(&hits)?;
        if Some(node) != pressed {
            return None;
        }
        self.node(node).on_click.clone()
    }

    /// A click on a link: its text's link handler, given the link's target.
    fn link_click(&self, (id, span): (NodeId, u16)) -> Option<(Handler, Scope)> {
        let n = self.get(id)?;
        let Kind::Text(t) = &n.kind else { return None };
        let target = t.spans.get(span as usize)?.1.link.clone()?;
        let (handler, scope) = n.on_link.clone()?;
        let run: Handler = Rc::new(RefCell::new(move || (handler.borrow_mut())(&target)));
        Some((run, scope))
    }

    /// The focused node, if any.
    pub fn focused(&self) -> Option<NodeId> {
        self.focused
    }

    pub fn mods(&self) -> Mods {
        self.mods
    }

    pub fn set_mods(&mut self, mods: Mods) {
        self.mods = mods;
    }

    /// Whether the window has the keyboard, as a signal (none outside a driver).
    pub fn window_active(&self) -> Option<Signal<bool>> {
        self.active
    }

    pub(crate) fn set_window_active_signal(&mut self, s: Signal<bool>) {
        self.active = Some(s);
    }

    /// Whether the window is shown, as a signal (none outside a driver).
    pub fn window_shown(&self) -> Option<Signal<bool>> {
        self.window_shown
    }

    pub(crate) fn set_window_shown_signal(&mut self, s: Signal<bool>) {
        self.window_shown = Some(s);
    }

    /// Asks the run loop to show, hide or quit.
    pub fn request_window(&mut self, r: WindowRequest) {
        let hidden = match r {
            WindowRequest::Hide => true,
            WindowRequest::Show(_) => false,
            _ => self.window_hidden,
        };
        if hidden != self.window_hidden {
            self.window_hidden = hidden;
            self.views_dirty = !self.watched.is_empty();
        }
        self.window_requests.push(r);
    }

    /// What was asked of the window since the last call.
    pub fn take_window_requests(&mut self) -> Vec<WindowRequest> {
        std::mem::take(&mut self.window_requests)
    }

    /// Asks for a screenshot written to `path`; `done` is told how that went.
    pub(crate) fn request_screenshot(&mut self, path: std::path::PathBuf, done: ShotDone, scope: Scope) {
        self.shots_done.push_back((done, scope));
        self.request_window(WindowRequest::Screenshot(path));
    }

    /// The oldest screenshot asked for was written, or not: what to tell.
    pub(crate) fn take_shot_done(&mut self) -> Option<(ShotDone, Scope)> {
        self.shots_done.pop_front()
    }

    /// Whether the window is full screen, and maximized, as signals (none outside a driver).
    pub fn window_modes(&self) -> Option<(Signal<bool>, Signal<bool>)> {
        self.window_modes
    }

    pub(crate) fn set_window_modes_signals(&mut self, fullscreen: Signal<bool>, maximized: Signal<bool>) {
        self.window_modes = Some((fullscreen, maximized));
    }

    /// Asks `handler` what a close request does.
    pub fn set_on_close(&mut self, handler: CloseHandler, scope: Scope) {
        self.on_close = Some((handler, scope));
    }

    /// The close handler, if its scope lives.
    pub(crate) fn close_handler(&self) -> Option<(CloseHandler, Scope)> {
        self.on_close.clone().filter(|(_, s)| s.is_alive())
    }

    /// Tells `handler` the keys that reach it while it or a view under it has the focus.
    pub fn set_on_key(&mut self, id: NodeId, handler: KeyHandler, scope: Scope) {
        self.node_mut(id).on_key.push((handler, scope));
    }

    /// Tells `handler` the keys no view handled.
    pub fn add_window_key(&mut self, handler: KeyHandler, scope: Scope) {
        self.window_keys.push((handler, scope));
    }

    /// Who a key goes to, in order: the focused node's handlers, then its ancestors' from the
    /// nearest out; and apart, the window's. Handlers of scopes gone are dropped.
    pub(crate) fn key_route(&mut self) -> (KeyHandlers, KeyHandlers, KeyHandlers) {
        self.window_keys.retain(|(_, s)| s.is_alive());
        let (mut own, mut up) = (Vec::new(), Vec::new());
        let focused = self.focused.filter(|&f| self.is_alive(f));
        let mut chain = Vec::new();
        let mut at = focused;
        while let Some(id) = at {
            chain.push(id);
            at = self.node(id).parent;
        }
        // A view that hands its focus to the focused one (a field to its text) is the focused
        // view too: its handlers come first.
        let own_to = chain.iter().rposition(|&id| self.node(id).focus_to == focused && focused.is_some()).unwrap_or(0);
        for (i, &id) in chain.iter().enumerate() {
            let into = if i <= own_to { &mut own } else { &mut up };
            into.extend(self.node(id).on_key.iter().filter(|(_, s)| s.is_alive()).cloned());
        }
        (own, up, self.window_keys.clone())
    }

    pub fn set_focus(&mut self, node: Option<NodeId>) {
        if node == self.focused {
            return;
        }
        self.group_focus_moved(node);
        for (id, on) in [(self.focused, false), (node, true)] {
            if let Some(s) = id.and_then(|id| self.get(id)).and_then(|n| n.focus) {
                s.set(on);
            }
        }
        let old = std::mem::replace(&mut self.focused, node);
        // A selection shows only while its text has the focus.
        for id in [old, node].into_iter().flatten() {
            if self.is_editing(id) {
                self.refresh_marks(id);
            }
        }
        self.focus_moved(old, node);
    }

    // Painting.

    /// For each rectangle of `region`, everything shown that paints under it, bottom first.
    pub(crate) fn batches(&self, region: &Region) -> Vec<Batch> {
        self.batches_for(None, region)
    }

    /// For each rectangle of `region`, everything shown that paints under it in `surface` (a
    /// layer's root, or the window's), bottom first.
    pub(crate) fn batches_for(&self, surface: Option<NodeId>, region: &Region) -> Vec<Batch> {
        let start = match surface {
            None => self.root.filter(|&r| self.node(r).placed).map(|r| (r, self.placed(r, &self.root_ctx()))),
            Some(l) => self.get(l).filter(|n| n.shown).and_then(|_| self.placed_of(l)).map(|p| (l, p)),
        };
        region
            .rects()
            .iter()
            .map(|&scissor| {
                let mut instances = Vec::new();
                if let Some((id, p)) = &start {
                    self.paint_walk(*id, p, &scissor, &mut instances);
                }
                Batch { scissor, instances }
            })
            .collect()
    }

    fn paint_walk(&self, id: NodeId, p: &Placed, scissor: &Rect, out: &mut Vec<Instance>) {
        let n = self.node(id);
        if !n.visible || p.alpha <= INVISIBLE {
            return;
        }
        let mut reach = n.sub.scaled(p.zoom).translate(p.local.x, p.local.y).cover(self.scale);
        if let Some(c) = p.clip {
            reach = reach.intersect(&c);
        }
        if !reach.intersects(scissor) {
            return;
        }
        self.count(|v| v.painted += 1);
        // A scroll area's scrollbars go above what it holds, and under what comes after it (a
        // page laid over it hides them).
        let mut thumbs = Vec::new();
        self.emit(id, p, scissor, out, &mut thumbs);
        let ctx = self.child_ctx(id, p);
        let range = match n.list {
            Some(_) => {
                let r = reach.intersect(scissor);
                self.list_range(id, (r.y0 as f32 / self.scale - p.local.y) / p.zoom, (r.y1 as f32 / self.scale - p.local.y) / p.zoom)
            }
            None => 0..n.children.len(),
        };
        for &c in &n.children[range] {
            let cn = self.node(c);
            // A layer paints into its own surface.
            if cn.layer.is_some() || !cn.placed {
                continue;
            }
            let cp = self.placed(c, &ctx);
            self.paint_walk(c, &cp, scissor, out);
        }
        out.extend(thumbs);
    }

    // For tests and tools.

    /// Where it is, logical pixels, as of the last layout pass.
    pub fn bounds(&self, id: NodeId) -> LRect {
        self.placed_of(id).map_or(LRect::default(), |p| p.bounds)
    }

    /// The pixels it paints itself, in its surface, where it is now.
    pub fn extent(&self, id: NodeId) -> Rect {
        self.placed_of(id).map_or(Rect::EMPTY, |p| self.own_extent(id, &p))
    }

    pub fn is_shown(&self, id: NodeId) -> bool {
        self.node(id).shown
    }

    /// The first text node under `root` (itself included), in paint order, whose text is `text`.
    pub fn find_text_in(&self, root: NodeId, text: &str) -> Option<NodeId> {
        if matches!(&self.node(root).kind, Kind::Text(t) if t.text == text) {
            return Some(root);
        }
        self.node(root).children.iter().find_map(|&c| self.find_text_in(c, text))
    }

    /// The first text node, in paint order, whose text is `text`.
    pub fn find_text(&self, text: &str) -> Option<NodeId> {
        fn walk(ui: &Ui, id: NodeId, text: &str) -> Option<NodeId> {
            let n = ui.node(id);
            if matches!(&n.kind, Kind::Text(t) if t.text == text) {
                return Some(id);
            }
            n.children.iter().find_map(|&c| walk(ui, c, text))
        }
        self.root.into_iter().chain(self.popup_ids.iter().copied()).find_map(|r| walk(self, r, text))
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len() - self.free.len()
    }
}

/// How many bytes `old` lost at its start to become `new`, at a line's start: `new` goes on
/// from what `old` holds after them (a log's tail that dropped lines and grew). `None` when it is
/// another text.
fn dropped_prefix(old: &str, new: &str) -> Option<usize> {
    if old.is_empty() || new.starts_with(old) {
        return Some(0);
    }
    let starts = std::iter::once(0).chain(old.match_indices('\n').map(|(i, _)| i + 1));
    starts.filter(|&k| k > 0 && k < old.len()).find(|&k| new.starts_with(&old[k..]))
}

/// What `glyphs` cover, relative to their text origin.
/// The quad of a shadow under a box at `local` (logical, in its surface) with corners `radius`.
fn shadow_quad(local: LRect, s: &Shadow, radius: f32, scale: f32, zoom: f32) -> Instance {
    let (spread, dx, dy) = (s.spread * zoom, s.offset.0 * zoom, s.offset.1 * zoom);
    let shape = LRect::new(local.x + dx - spread, local.y + dy - spread, local.w + 2.0 * spread, local.h + 2.0 * spread);
    Instance::shadow(shape.snap(scale), (radius + s.spread).max(0.0) * scale * zoom, s.blur * scale * zoom, s.color)
}

/// The size an icon's image is made at, physical pixels.
fn icon_px(size: f32, scale: f32) -> u32 {
    (size * scale).round().max(1.0) as u32
}

/// Where an icon's image is drawn: at the box's corner, whole pixels, as large as made (and
/// scaled by `p`'s zoom).
fn icon_quad(p: &Placed, size: f32, scale: f32) -> Rect {
    let q = (icon_px(size, scale) as f32 * p.zoom).round() as i32;
    Rect::new((p.local.x * scale).round() as i32, (p.local.y * scale).round() as i32, q, q)
}

/// What a child adds to its parent's subtree bounds, in the parent's content coordinates: its
/// own, moved by its offset and scaled about its centre.
fn child_sub(cn: &Node) -> LRect {
    let s = cn.sub;
    let k = cn.placed_scale;
    let s = if k == 1.0 || cn.layer.is_some() {
        s
    } else {
        let (cx, cy) = (cn.size.0 / 2.0, cn.size.1 / 2.0);
        LRect::new(cx + (s.x - cx) * k, cy + (s.y - cy) * k, s.w * k, s.h * k)
    };
    s.translate(cn.loc.0 + cn.placed_offset.0, cn.loc.1 + cn.placed_offset.1)
}

/// What a shadow under a box `b` may touch, logical, in the box's coordinates: a pixel more than
/// its quad, for the snapping.
fn shadow_reach(b: LRect, s: &Shadow, scale: f32) -> LRect {
    let out = s.spread + (3.0 * s.blur * scale).ceil() / scale + 1.0 / scale;
    LRect::new(b.x + s.offset.0 - out, b.y + s.offset.1 - out, b.w + 2.0 * out, b.h + 2.0 * out)
}

fn glyph_bounds(glyphs: &[Instance]) -> Rect {
    glyphs.iter().fold(Rect::EMPTY, |acc, g| acc.union(&g.bounds()))
}

/// The offset a node is placed with: a layer's in whole logical pixels, as the compositor
/// places it.
fn applied_offset(n: &Node) -> (f32, f32) {
    if n.layer.is_some() { (n.offset.0.round(), n.offset.1.round()) } else { n.offset }
}

/// The width to break lines at: none if the box holds the unbroken text (a box exactly as wide
/// as its text must not wrap its last word over a rounding error).
fn wrap_width(box_width: f32, natural: f32) -> Option<f32> {
    if box_width + 0.5 >= natural { None } else { Some(box_width.max(0.0)) }
}

fn block_natural(block: &TextBlock) -> f32 {
    if block.broken_at.is_none() { block.size.0 } else { 0.0 }
}

/// The single line an elided text is shaped from: line breaks (`\r\n`, `\n`, `\r`, line/paragraph
/// separators) flattened to a space, and its spans moved to match. Borrowed as-is when there are
/// none.
fn elide_line<'a>(text: &'a str, spans: &'a [(std::ops::Range<usize>, SpanStyle)]) -> (Cow<'a, str>, Cow<'a, [(std::ops::Range<usize>, SpanStyle)]>) {
    if !text.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return (Cow::Borrowed(text), Cow::Borrowed(spans));
    }
    let mut out = String::with_capacity(text.len());
    // Where each byte position of `text` (`0..=text.len()`) lands in `out`.
    let mut map = Vec::with_capacity(text.len() + 1);
    let mut chars = text.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        let len = ch.len_utf8();
        let at = out.len();
        map.resize(i + len, at);
        if ch == '\r' && chars.peek().is_some_and(|&(_, next)| next == '\n') {
            chars.next();
            map.push(at);
            out.push(' ');
        } else if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    map.push(out.len());
    let spans: Vec<_> = spans.iter().map(|(r, s)| (map[r.start]..map[r.end], s.clone())).filter(|(r, _)| !r.is_empty()).collect();
    (Cow::Owned(out), Cow::Owned(spans))
}

/// Cuts an elided text's shape to what fits `max` (physical pixels) with an ellipsis, or gives
/// it back its whole text when that fits: the most characters that fit, by bisection (a few
/// shapes, and only when its width or text changes). At its end, it keeps a prefix; in the
/// middle (`elide_middle`), a start and an end (see `middle_split`).
fn elide(text: &mut TextSystem, t: &mut TextNode, max: f32, scale: f32) {
    if t.natural <= max + 0.5 {
        if t.elided.take().is_some() {
            t.block = None;
            ensure_block(text, t, scale);
        }
        return;
    }
    if t.elided.is_some_and(|(_, at)| at == max) {
        return;
    }
    let (line, spans) = elide_line(&t.text, &t.spans);
    let n = line.chars().count();
    let shaped = |text: &mut TextSystem, k: usize| {
        let (cut, spans) = elided_cut(&line, &spans, t.elide_middle, k);
        let mut block = text.shape(&cut, &t.style, &spans, scale);
        let w = TextSystem::size_at(&mut block, None).0;
        (block, w)
    };
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if shaped(text, mid).1 <= max + 0.5 { lo = mid } else { hi = mid - 1 }
    }
    t.block = Some(shaped(text, lo).0);
    t.elided = Some((lo, max));
}

/// What an elided text shows keeping `k` of its characters, and its spans: a prefix and the
/// ellipsis, or (`elide_middle`) a start, the ellipsis and an end. The spans within what is kept,
/// the end's moved to where it now is; the ellipsis takes the style of the span before it.
fn elided_cut(text: &str, spans: &[(std::ops::Range<usize>, SpanStyle)], middle: bool, k: usize) -> (String, Vec<(std::ops::Range<usize>, SpanStyle)>) {
    let n = text.chars().count();
    let byte = |k: usize| text.char_indices().nth(k).map_or(text.len(), |(i, _)| i);
    let (pre, suf) = if middle { middle_split(k, file_name_chars(text)) } else { (k, 0) };
    let head = text[..byte(pre)].trim_end();
    let tail = if suf == 0 { "" } else { text[byte(n - suf)..].trim_start() };
    let tail_start = text.len() - tail.len();
    let cut = format!("{head}{ELLIPSIS}{tail}");
    let (end, shift) = (head.len(), head.len() + ELLIPSIS.len());
    let mut kept: Vec<_> = spans.iter().filter(|(r, _)| r.start < end).map(|(r, s)| (r.start..r.end.min(end), s.clone())).collect();
    if let Some(last) = kept.last_mut() {
        last.0.end = shift;
    }
    if !tail.is_empty() {
        kept.extend(spans.iter().filter(|(r, _)| r.end > tail_start).map(|(r, s)| (r.start.max(tail_start) - tail_start + shift..r.end - tail_start + shift, s.clone())));
    }
    (cut, kept)
}

/// How many characters a path's file name is: those after its last `/`; none without one.
fn file_name_chars(text: &str) -> usize {
    text.rfind('/').map_or(0, |i| text[i + 1..].chars().count())
}

/// How `k` characters kept around a middle cut are shared: the end gets half, or all of the file
/// name (`name` characters) if that is more, as far as `k` goes; the start the rest.
fn middle_split(k: usize, name: usize) -> (usize, usize) {
    let suf = (k / 2).max(name).min(k);
    (k - suf, suf)
}

fn measure_text(text: &mut TextSystem, t: &mut TextNode, scale: f32, known: taffy::Size<Option<f32>>, available: taffy::Size<AvailableSpace>) -> taffy::Size<f32> {
    // Shaped first, whatever Taffy knows: a changed text's shape says what it painted before.
    ensure_block(text, t, scale);
    if let (Some(width), Some(height)) = (known.width, known.height) {
        return taffy::Size { width, height };
    }
    if t.elide {
        // One line, as wide as it is unless less is given; at its narrowest, nothing (it
        // gives way to what is beside it).
        let line = TextSystem::size_at(t.block.as_mut().unwrap(), None).1;
        let width = match available.width {
            AvailableSpace::Definite(w) => (t.natural / scale).min(w),
            AvailableSpace::MinContent => 0.0,
            AvailableSpace::MaxContent => t.natural / scale,
        };
        return taffy::Size { width: known.width.unwrap_or(width), height: known.height.unwrap_or(line / scale) };
    }
    let block = t.block.as_mut().unwrap();
    let limit = known.width.or(match available.width {
        AvailableSpace::Definite(w) => Some(w),
        AvailableSpace::MinContent => Some(0.0),
        AvailableSpace::MaxContent => None,
    });
    let size = TextSystem::size_at(block, limit.and_then(|w| wrap_width(w * scale, t.natural)));
    taffy::Size { width: known.width.unwrap_or(size.0 / scale), height: known.height.unwrap_or(size.1 / scale) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::Icon;
    use crate::reactive::{self, flush};
    use taffy::{Dimension, FlexDirection, LengthPercentage};

    fn ui() -> Ui {
        Ui::new(1.25, (1000, 800))
    }

    /// A column that doesn't stretch its children, so that they keep their measured width.
    fn column(ui: &mut Ui, gap: f32, children: &[NodeId]) -> NodeId {
        let style = Style {
            flex_direction: FlexDirection::Column,
            align_items: taffy::AlignItems::START,
            gap: taffy::Size { width: LengthPercentage::length(gap), height: LengthPercentage::length(gap) },
            ..Style::default()
        };
        let id = ui.new_box(BoxStyle::default(), style);
        ui.set_children(id, children);
        id
    }

    fn row(ui: &mut Ui, gap: f32, children: &[NodeId]) -> NodeId {
        let style = Style {
            flex_direction: FlexDirection::Row,
            gap: taffy::Size { width: LengthPercentage::length(gap), height: LengthPercentage::length(gap) },
            ..Style::default()
        };
        let id = ui.new_box(BoxStyle::default(), style);
        ui.set_children(id, children);
        id
    }

    fn sized_box(ui: &mut Ui, w: f32, h: f32, color: u32) -> NodeId {
        let style = Style { size: taffy::Size { width: Dimension::length(w), height: Dimension::length(h) }, ..Style::default() };
        ui.new_box(BoxStyle { background: Some(rgb(color)), ..BoxStyle::default() }, style)
    }

    /// What of an extent lies in the test window: damage is clipped to it.
    fn clipped(r: Rect) -> Rect {
        r.intersect(&Rect::new(0, 0, 1000, 800))
    }

    /// Whether `region` touches what `id` painted, before or after.
    fn touches(region: &Region, extent: Rect) -> bool {
        region.rects().iter().any(|r| r.intersects(&extent))
    }

    fn shadow() -> Shadow {
        Shadow { offset: (0.0, 8.0), blur: 12.0, spread: 0.0, color: [0.0, 0.0, 0.0, 0.4] }
    }

    fn painted(ui: &Ui, r: Rect) -> Vec<Instance> {
        let mut region = Region::new();
        region.add(r);
        ui.batches(&region).into_iter().flat_map(|b| b.instances).collect()
    }

    const SIZES: &[(f32, f32)] = &[(12.0, 16.0), (13.0, 20.0), (15.0, 24.0), (18.0, 24.0), (22.0, 28.0)];

    /// A card of radius 14 holding, inset by 4, a row of radius `inner`.
    fn card_with_row(inner: f32) -> Ui {
        let mut ui = ui();
        let four = LengthPercentage::length(4.0);
        let row = ui.new_box(BoxStyle { background: Some(rgb(0x333333)), radius: inner, ..BoxStyle::default() }, Style { size: taffy::Size { width: Dimension::length(200.0), height: Dimension::length(36.0) }, ..Style::default() });
        let card = ui.new_box(BoxStyle { background: Some(rgb(0x222222)), radius: 14.0, ..BoxStyle::default() }, Style { padding: taffy::Rect { left: four, right: four, top: four, bottom: four }, flex_direction: FlexDirection::Column, ..Style::default() });
        ui.set_children(card, &[row]);
        let root = column(&mut ui, 0.0, &[card]);
        ui.set_root(root);
        ui.layout();
        ui
    }

    #[test]
    fn a_box_in_a_rounded_box_wants_the_concentric_radius() {
        let lint = card_with_row(6.0).design_lint(SIZES);
        assert_eq!(lint.len(), 1, "{lint:?}");
        assert!(lint[0].contains("wants 10"), "{lint:?}");
        assert!(card_with_row(10.0).design_lint(SIZES).is_empty());
    }

    #[test]
    fn spacing_off_the_grid_and_thick_borders_are_named() {
        let mut ui = ui();
        let a = sized_box(&mut ui, 40.0, 40.0, 0x111111);
        let b = sized_box(&mut ui, 40.0, 40.0, 0x111111);
        let root = column(&mut ui, 2.0, &[a, b]);
        ui.set_border(a, 1.5, rgb(0xffffff));
        ui.set_root(root);
        ui.layout();
        let lint = ui.design_lint(SIZES);
        assert!(lint.iter().any(|l| l.contains("gap 2 is off the 4 px grid")), "{lint:?}");
        assert!(lint.iter().any(|l| l.contains("border 1.5")), "{lint:?}");
    }

    /// Whether `region` covers every pixel of `r`.
    fn covers(region: &Region, r: Rect) -> bool {
        let inside: i64 = region.rects().iter().map(|x| x.intersect(&r).area()).sum();
        inside >= r.area()
    }

    #[test]
    fn a_new_text_and_a_new_colour_together_repaint_the_old_glyphs() {
        for change in 0..2 {
            let mut ui = ui();
            let t = ui.new_text("Connecting to the server", 15.0, rgb(0xffffff));
            let root = column(&mut ui, 0.0, &[t]);
            ui.set_root(root);
            ui.layout();
            let before = ui.extent(t);
            ui.take_damage();
            ui.set_text(t, "OK");
            if change == 0 {
                ui.set_text_color(t, rgb(0x00ff00));
            } else {
                ui.set_font_size(t, 13.0);
            }
            ui.layout();
            let d = ui.take_damage();
            assert!(covers(&d, clipped(before)), "change {change}: the old text {before:?} is repainted: {:?}", d.rects());
        }
    }

    #[test]
    fn a_shadow_paints_past_the_box_and_is_damaged_whole() {
        let mut ui = ui();
        let b = sized_box(&mut ui, 100.0, 40.0, 0xff0000);
        let pad = LengthPercentage::length(50.0);
        let root = ui.new_box(BoxStyle::default(), Style { padding: taffy::Rect { left: pad, right: pad, top: pad, bottom: pad }, align_items: taffy::AlignItems::START, ..Style::default() });
        ui.set_children(root, &[b]);
        ui.set_root(root);
        ui.layout();
        ui.take_damage();
        ui.set_shadow(b, Some(shadow()));
        let boxr = ui.bounds(b).snap(1.25);
        let reach = (3.0f32 * 12.0 * 1.25).ceil() as i32;
        let shape = Rect { x0: boxr.x0, y0: boxr.y0 + 10, x1: boxr.x1, y1: boxr.y1 + 10 }.outset(reach);
        let e = ui.extent(b);
        assert_eq!(e.union(&shape), e, "the extent {e:?} holds the shadow {shape:?}");
        let d = ui.take_damage();
        assert!(d.rects().iter().any(|r| r.contains(shape.x0, shape.y1 - 1)), "the new shadow's tail is damaged: {:?}", d.rects());
        let inst = painted(&ui, e);
        let shadow_at = inst.iter().position(|i| i.params[2] == 2.0).expect("a shadow instance");
        let bg_at = inst.iter().position(|i| i.params[2] == 0.0 && i.color == rgb(0xff0000)).expect("the background");
        assert!(shadow_at < bg_at, "the shadow goes under the background");
        ui.set_shadow(b, None);
        let d = ui.take_damage();
        assert!(d.rects().iter().any(|r| r.contains(shape.x0, shape.y1 - 1)), "the old shadow's tail is damaged: {:?}", d.rects());
        assert!(painted(&ui, e).iter().all(|i| i.params[2] != 2.0));
    }

    #[test]
    fn a_shadow_counts_in_its_parents_subtree_bounds() {
        let mut ui = Ui::new(1.0, (400, 400));
        let shadowed = sized_box(&mut ui, 200.0, 40.0, 0xffffff);
        let filler = sized_box(&mut ui, 200.0, 400.0, 0x101010);
        ui.set_background(filler, None);
        let content = column(&mut ui, 0.0, &[shadowed, filler]);
        let style = Style { size: taffy::Size { width: Dimension::length(200.0), height: Dimension::length(100.0) }, ..Style::default() };
        let area = ui.new_scroll(style, Axes::VERTICAL);
        ui.set_children(area, &[content]);
        let root = column(&mut ui, 0.0, &[area]);
        ui.set_root(root);
        ui.set_shadow(shadowed, Some(shadow()));
        ui.layout();
        ui.scroll_by(area, 60.0);
        ui.layout();
        assert!(ui.bounds(shadowed).y + ui.bounds(shadowed).h < 0.0, "scrolled out: {:?}", ui.bounds(shadowed));
        // Its tail (8 down, 36 of blur) still shows at the top of the area.
        let inst = painted(&ui, Rect::new(0, 0, 200, 10));
        assert!(inst.iter().any(|i| i.params[2] == 2.0), "the shadow's tail is painted");
    }

    #[test]
    fn changing_a_shadow_repaints_without_layout() {
        let mut ui = ui();
        let b = sized_box(&mut ui, 100.0, 40.0, 0xff0000);
        let col = column(&mut ui, 0.0, &[b]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        ui.take_visits();
        ui.set_shadow(b, Some(shadow()));
        assert!(!ui.needs_layout());
        ui.layout();
        assert_eq!(ui.take_visits().placed, 0);
    }

    /// A 100×100 box at (100, 100) holding a 50×50 box at (10, 10) in it.
    fn boxed(ui: &mut Ui) -> (NodeId, NodeId) {
        let child = sized_box(ui, 50.0, 50.0, 0x00ff00);
        let ten = LengthPercentage::length(10.0);
        let outer = ui.new_box(
            BoxStyle { background: Some(rgb(0xff0000)), ..BoxStyle::default() },
            Style { size: taffy::Size { width: Dimension::length(100.0), height: Dimension::length(100.0) }, padding: taffy::Rect { left: ten, right: ten, top: ten, bottom: ten }, align_items: taffy::AlignItems::START, ..Style::default() },
        );
        ui.set_children(outer, &[child]);
        let hundred = LengthPercentage::length(100.0);
        let root = ui.new_box(BoxStyle::default(), Style { padding: taffy::Rect { left: hundred, right: hundred, top: hundred, bottom: hundred }, align_items: taffy::AlignItems::START, ..Style::default() });
        ui.set_children(root, &[outer]);
        ui.set_root(root);
        ui.layout();
        ui.take_damage();
        (outer, child)
    }

    #[test]
    fn scaling_repaints_old_and_new_extent_without_layout() {
        let mut ui = ui();
        let (outer, child) = boxed(&mut ui);
        let old = ui.extent(outer);
        ui.take_visits();
        ui.set_scale(outer, 0.5);
        ui.layout();
        let v = ui.take_visits();
        assert_eq!(v.moved, 1, "moved whole: {v:?}");
        assert!(v.placed <= 1, "only the root is placed again: {v:?}");
        assert_eq!(ui.bounds(outer), LRect::new(125.0, 125.0, 50.0, 50.0));
        assert_eq!(ui.bounds(child), LRect::new(130.0, 130.0, 25.0, 25.0));
        let d = ui.take_damage();
        let new = ui.extent(outer);
        assert_eq!(new, LRect::new(125.0, 125.0, 50.0, 50.0).snap(1.25));
        for (x, y) in [(old.x0, old.y0), (old.x1 - 1, old.y1 - 1), (new.x0, new.y0)] {
            assert!(d.rects().iter().any(|r| r.contains(x, y)), "({x}, {y}) is damaged: {:?}", d.rects());
        }
    }

    #[test]
    fn the_pointer_reaches_a_scaled_view_by_its_scaled_box() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = ui();
            let (outer, child) = boxed(&mut ui);
            ui.set_hover_signal(outer, reactive::signal(false));
            ui.set_hover_signal(child, reactive::signal(false));
            assert_eq!(ui.hit(112.0, 112.0), Some(child));
            ui.set_scale(outer, 0.5);
            ui.layout();
            assert_eq!(ui.hit(112.0, 112.0), None, "in the old box, outside the new");
            assert_eq!(ui.hit(140.0, 140.0), Some(child));
            assert_eq!(ui.hit(127.0, 127.0), Some(outer));
        });
        s.dispose();
    }

    #[test]
    fn a_view_scaled_past_its_parent_is_painted_there() {
        let mut ui = ui();
        let child = sized_box(&mut ui, 50.0, 50.0, 0x00ff00);
        let holder = column(&mut ui, 0.0, &[child]);
        let root = column(&mut ui, 0.0, &[holder]);
        ui.update_style(root, |s| s.padding = taffy::Rect { left: LengthPercentage::length(100.0), right: LengthPercentage::length(0.0), top: LengthPercentage::length(100.0), bottom: LengthPercentage::length(0.0) });
        ui.set_root(root);
        ui.layout();
        ui.set_scale(child, 2.0);
        ui.layout();
        assert_eq!(ui.bounds(child), LRect::new(75.0, 75.0, 100.0, 100.0));
        // At (80, 80): inside the child as scaled, outside its parent's box.
        let inst = painted(&ui, LRect::new(80.0, 80.0, 4.0, 4.0).snap(1.25));
        assert!(inst.iter().any(|i| i.color == rgb(0x00ff00)), "the scaled child is painted past its parent");
    }

    #[test]
    fn new_text_in_a_scaled_view_damages_its_scaled_glyphs() {
        let mut ui = ui();
        let t = ui.new_text("abc", 16.0, rgb(0xffffff));
        ui.update_style(t, |s| s.size.width = Dimension::length(300.0));
        let col = column(&mut ui, 0.0, &[t]);
        let root = column(&mut ui, 0.0, &[col]);
        ui.update_style(root, |s| s.padding = taffy::Rect { left: LengthPercentage::length(300.0), right: LengthPercentage::length(0.0), top: LengthPercentage::length(200.0), bottom: LengthPercentage::length(0.0) });
        ui.set_root(root);
        ui.set_scale(col, 2.0);
        ui.layout();
        ui.take_damage();
        ui.set_text(t, "abcd");
        ui.layout();
        let d = ui.take_damage();
        let inst = painted(&ui, Rect::new(0, 0, 1000, 800));
        let last = inst.iter().filter(|i| i.params[2] == 1.0).max_by(|a, b| a.rect[0].total_cmp(&b.rect[0])).unwrap().bounds();
        let covered = d.rects().iter().fold(Rect::EMPTY, |a, r| a.union(r));
        assert_eq!(covered.union(&last), covered, "the new glyph {last:?} is damaged: {:?}", d.rects());
    }

    fn glyph_span(inst: &[Instance]) -> f32 {
        let gl: Vec<&Instance> = inst.iter().filter(|i| i.params[2] == 1.0).collect();
        gl.iter().map(|i| i.rect[2]).fold(f32::MIN, f32::max) - gl.iter().map(|i| i.rect[0]).fold(f32::MAX, f32::min)
    }

    #[test]
    fn scaled_text_draws_scaled_glyphs() {
        let mut ui = ui();
        let t = ui.new_text("Scaled", 16.0, rgb(0xffffff));
        let col = column(&mut ui, 0.0, &[t]);
        let root = column(&mut ui, 0.0, &[col]);
        ui.update_style(root, |s| s.padding = taffy::Rect { left: LengthPercentage::length(200.0), right: LengthPercentage::length(0.0), top: LengthPercentage::length(200.0), bottom: LengthPercentage::length(0.0) });
        ui.set_root(root);
        ui.layout();
        let window = Rect::new(0, 0, 1000, 800);
        let before = glyph_span(&painted(&ui, window));
        ui.set_scale(col, 2.0);
        ui.layout();
        let inst = painted(&ui, window);
        let after = glyph_span(&inst);
        assert!((after - 2.0 * before).abs() <= 2.0, "{before} → {after}");
        let e = ui.extent(t);
        for i in inst.iter().filter(|i| i.params[2] == 1.0) {
            assert_eq!(e.union(&i.bounds()), e, "the extent {e:?} holds {:?}", i.bounds());
        }
    }

    #[test]
    fn a_list_inside_a_scaled_view_paints_and_hits_its_rows() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = Ui::new(1.0, (400, 400));
            let rows: Vec<NodeId> = (0..50).map(|i| sized_box(&mut ui, 200.0, 20.0, 0x010101 * i)).collect();
            for &r in &rows {
                ui.set_hover_signal(r, reactive::signal(false));
            }
            let list = ui.new_list(Style::default());
            ui.set_children(list, &rows);
            let area = ui.new_scroll(sized(200.0, 200.0), Axes::VERTICAL);
            ui.set_children(area, &[list]);
            let holder = column(&mut ui, 0.0, &[area]);
            let root = column(&mut ui, 0.0, &[holder]);
            ui.set_root(root);
            ui.layout();
            ui.scroll_by(area, 100.0);
            ui.set_scale(holder, 0.5);
            ui.layout();
            // The area now shows 200 of content in 100×100 at (50, 50).
            assert_eq!(ui.bounds(area), LRect::new(50.0, 50.0, 100.0, 100.0));
            let center = Rect::new(60, 98, 80, 4);
            let inst = painted(&ui, center);
            let painted_rows: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| inst.iter().any(|i| i.color == ui.node(**r).decor.background.unwrap() && i.params[2] == 0.0)).map(|(i, _)| i).collect();
            let expected: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| { let b = ui.bounds(**r); b.y < 102.0 && b.y + b.h > 98.0 }).map(|(i, _)| i).collect();
            assert_eq!(painted_rows, expected);
            assert!(!expected.is_empty());
            let target = expected[0];
            let b = ui.bounds(rows[target]);
            assert_eq!(b.h, 10.0, "half height");
            assert_eq!(ui.hit(b.x + 5.0, b.y + b.h / 2.0), Some(rows[target]));
        });
        s.dispose();
    }

    fn ink(atlas: &crate::text::Atlas, uv: Rect) -> u32 {
        (uv.y0..uv.y1).flat_map(|y| (uv.x0..uv.x1).map(move |x| (x, y))).map(|(x, y)| atlas.pixels[(y as u32 * crate::text::ATLAS_SIZE + x as u32) as usize] as u32).sum()
    }

    #[test]
    fn icons_rasterize_once_per_size() {
        let mut ui = ui();
        let a = ui.new_icon(Icon::Copy, 16.0, rgb(0xffffff));
        let b = ui.new_icon(Icon::Copy, 16.0, rgb(0xffffff));
        let c = ui.new_icon(Icon::Copy, 20.0, rgb(0xffffff));
        let col = column(&mut ui, 4.0, &[a, b, c]);
        ui.set_root(col);
        ui.layout();
        let atlas = &ui.text.atlas;
        let mut keys: Vec<(crate::Glyph, u32)> = atlas.icons.keys().copied().collect();
        keys.sort_by_key(|k| k.1);
        assert_eq!(keys, [(Icon::Copy.into(), 20), (Icon::Copy.into(), 25)]);
        for slot in atlas.icons.values() {
            assert!(ink(atlas, slot.uv) > 0);
        }
        let inst = painted(&ui, Rect::new(0, 0, 1000, 800));
        assert_eq!(inst.iter().filter(|i| i.params[2] == 1.0).count(), 3, "one quad per icon");
    }

    #[test]
    fn an_icons_image_stays_inside_its_subtree_bounds() {
        for scale in [1.25, 1.75] {
            for size in [14.0, 16.0, 18.0] {
                for x in [0.4, 1.2, 2.0, 6.0, 10.0] {
                    let mut ui = Ui::new(scale, (400, 300));
                    let i = ui.new_icon(Icon::Copy, size, rgb(0xffffff));
                    let col = column(&mut ui, 0.0, &[i]);
                    ui.update_style(col, |s| s.padding = taffy::Rect { left: LengthPercentage::length(x), right: LengthPercentage::length(0.0), top: LengthPercentage::length(x), bottom: LengthPercentage::length(0.0) });
                    ui.set_root(col);
                    ui.layout();
                    let p = ui.placed_of(i).unwrap();
                    let reach = ui.node(i).sub.scaled(p.zoom).translate(p.local.x, p.local.y).cover(scale);
                    let e = ui.extent(i);
                    assert_eq!(reach.union(&e), reach, "scale {scale}, size {size}, at {x}: {e:?} outside {reach:?}");
                }
            }
        }
    }

    #[test]
    fn every_icon_has_ink() {
        for icon in Icon::ALL {
            let px = crate::icons::rasterize(icon.into(), 24);
            assert_eq!(px.len(), 24 * 24);
            assert!(px.iter().map(|&v| v as u32).sum::<u32>() > 24 * 255, "{icon:?} drew nothing");
        }
    }

    #[test]
    fn a_filled_shape_is_filled_where_a_stroke_would_leave_it_empty() {
        // A square from 4 to 20: filled, its middle is ink; stroked, only its edges would be.
        let square = crate::filled("M4 4h16v16H4Z");
        let px = crate::icons::rasterize(square, 24);
        assert_eq!(px[12 * 24 + 12], 255, "the middle is filled");
        assert_eq!(px[0], 0, "outside is empty");
    }

    #[test]
    fn rotating_an_icon_damages_only_its_box_and_lays_nothing_out() {
        let mut ui = ui();
        let i = ui.new_icon(Icon::ChevronRight, 16.0, rgb(0xffffff));
        let other = sized_box(&mut ui, 40.0, 40.0, 0xff0000);
        let col = column(&mut ui, 4.0, &[i, other]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        ui.set_rotation(i, 90.0);
        assert!(!ui.needs_layout());
        assert_eq!(ui.take_damage().rects(), &[ui.extent(i)]);
        let inst = painted(&ui, ui.extent(i));
        assert!(inst.iter().any(|q| q.params[2] == 1.0 && (q.params[3] - std::f32::consts::FRAC_PI_2).abs() < 1e-5), "drawn turned");
    }

    #[test]
    fn a_hidden_icon_is_never_rasterized() {
        let mut ui = ui();
        let i = ui.new_icon(Icon::Copy, 16.0, rgb(0xffffff));
        let col = column(&mut ui, 4.0, &[i]);
        ui.set_visible(col, false);
        let root = column(&mut ui, 0.0, &[col]);
        ui.set_root(root);
        ui.layout();
        assert!(ui.text.atlas.icons.is_empty());
        ui.set_visible(col, true);
        ui.layout();
        assert_eq!(ui.text.atlas.icons.len(), 1, "shown, it gets its image");
    }

    #[test]
    fn a_clipping_box_cuts_its_children_to_its_bounds() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = ui();
            let child = sized_box(&mut ui, 100.0, 200.0, 0x00ff00);
            ui.update_style(child, |s| s.flex_shrink = 0.0);
            ui.set_hover_signal(child, reactive::signal(false));
            let clip = column(&mut ui, 0.0, &[child]);
            ui.update_style(clip, |s| s.size = taffy::Size { width: Dimension::length(100.0), height: Dimension::length(40.0) });
            ui.set_clip(clip, true);
            let root = column(&mut ui, 0.0, &[clip]);
            ui.set_root(root);
            ui.layout();
            let boxr = ui.bounds(clip).snap(1.25);
            let inst = painted(&ui, Rect::new(0, 0, 1000, 800));
            let green: Vec<&Instance> = inst.iter().filter(|i| i.color == rgb(0x00ff00)).collect();
            assert_eq!(green.len(), 1);
            assert_eq!(green[0].bounds(), boxr, "cut to the box");
            ui.take_visits();
            assert!(painted(&ui, Rect::new(0, boxr.y1 + 10, 100, 20)).is_empty(), "below the box, nothing of it is painted");
            assert_eq!(ui.take_visits().painted, 1, "nor entered: only the root is");
            assert_eq!(ui.hit(50.0, 100.0), None, "below the box, the pointer doesn't reach it");
            assert_eq!(ui.hit(50.0, 20.0), Some(child));
        });
        s.dispose();
    }

    #[test]
    fn a_clipping_box_that_grows_shows_and_repaints_what_it_hid() {
        let mut ui = ui();
        let a = ui.new_text("first", 15.0, rgb(0xffffff));
        let b = ui.new_text("second", 15.0, rgb(0xffffff));
        for t in [a, b] {
            ui.update_style(t, |s| s.size.height = Dimension::length(20.0));
        }
        let spacer = sized_box(&mut ui, 10.0, 40.0, 0x000000);
        ui.set_background(spacer, None);
        let inner = column(&mut ui, 0.0, &[a, spacer, b]);
        ui.update_style(inner, |s| s.flex_shrink = 0.0);
        let clip = column(&mut ui, 0.0, &[inner]);
        ui.update_style(clip, |s| s.size.height = Dimension::length(20.0));
        ui.set_clip(clip, true);
        let root = column(&mut ui, 0.0, &[clip]);
        ui.set_root(root);
        ui.layout();
        assert_eq!(glyphs(&ui, b), 0, "hidden by the clip");
        ui.take_damage();
        ui.update_style(clip, |s| s.size.height = Dimension::length(80.0));
        ui.layout();
        assert!(glyphs(&ui, b) > 0, "shown, it has its glyphs");
        let d = ui.take_damage();
        let e = ui.extent(b);
        assert!(d.rects().iter().any(|r| r.intersects(&e)), "and is repainted: {e:?} {:?}", d.rects());
    }

    /// A 200×200 scroll area holding a column of `content` height, in a box scaled by `zoom`.
    fn scaled_area(content: f32, zoom: f32) -> (Ui, NodeId) {
        let mut ui = Ui::new(1.0, (400, 400));
        let inner = sized_box(&mut ui, 100.0, content, 0x303030);
        let area = ui.new_scroll(sized(200.0, 200.0), Axes::VERTICAL);
        ui.set_children(area, &[inner]);
        let holder = column(&mut ui, 0.0, &[area]);
        let root = column(&mut ui, 0.0, &[holder]);
        ui.set_root(root);
        ui.set_scale(holder, zoom);
        ui.layout();
        (ui, area)
    }

    #[test]
    fn a_scaled_scroll_area_scrolls_its_own_content_length() {
        for zoom in [0.5, 2.0] {
            let (mut ui, area) = scaled_area(1000.0, zoom);
            ui.scroll_by(area, 10_000.0);
            ui.layout();
            assert_eq!(ui.scroll_offset(area), 800.0, "content 1000, viewport 200, at zoom {zoom}");
        }
        let (ui, area) = scaled_area(150.0, 0.5);
        let p = ui.placed_of(area).unwrap();
        assert!(ui.node(area).scroll.as_deref().unwrap().thumbs(p.local, p.zoom, 1.0, ui.thumb_colors).is_empty(), "content that fits has no scrollbar");
    }

    #[test]
    fn a_column_stacks_its_children_and_text_measures_itself() {
        let mut ui = ui();
        let a = ui.new_text("Hello", 16.0, rgb(0xffffff));
        let b = ui.new_text("A longer line of text", 16.0, rgb(0xffffff));
        let col = column(&mut ui, 10.0, &[a, b]);
        ui.set_root(col);
        assert!(ui.layout());
        let (ra, rb) = (ui.bounds(a), ui.bounds(b));
        assert!(ra.h > 10.0 && ra.h < 40.0, "{ra:?}");
        assert!(rb.w > ra.w * 2.0, "the longer text is wider: {ra:?} {rb:?}");
        assert!((rb.y - (ra.y + ra.h + 10.0)).abs() < 0.01, "b is a gap below a: {ra:?} {rb:?}");
    }

    #[test]
    fn a_row_puts_its_children_side_by_side() {
        let mut ui = ui();
        let a = sized_box(&mut ui, 40.0, 20.0, 0xff0000);
        let b = sized_box(&mut ui, 30.0, 20.0, 0x00ff00);
        let r = row(&mut ui, 8.0, &[a, b]);
        ui.set_root(r);
        ui.layout();
        assert_eq!(ui.bounds(b).x, ui.bounds(a).x + 40.0 + 8.0);
    }

    #[test]
    fn nothing_dirty_means_no_layout() {
        let mut ui = ui();
        let a = sized_box(&mut ui, 40.0, 20.0, 0xff0000);
        ui.set_root(a);
        assert!(ui.layout());
        ui.take_damage();
        assert!(!ui.layout());
        assert!(!ui.has_damage());
    }

    #[test]
    fn a_paint_change_damages_only_its_node() {
        let mut ui = ui();
        let a = sized_box(&mut ui, 40.0, 20.0, 0xff0000);
        let b = sized_box(&mut ui, 40.0, 20.0, 0x00ff00);
        let col = column(&mut ui, 10.0, &[a, b]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        ui.set_background(b, Some(rgb(0x0000ff)));
        assert!(!ui.needs_layout());
        let d = ui.take_damage();
        assert_eq!(d.rects(), &[clipped(ui.extent(b))]);
    }

    #[test]
    fn new_text_of_the_same_size_damages_only_the_label() {
        let mut ui = ui();
        let above = ui.new_text("Title", 20.0, rgb(0xffffff));
        let label = ui.new_text("Clicked 1 times", 15.0, rgb(0xffffff));
        let after = sized_box(&mut ui, 50.0, 20.0, 0xff0000);
        let r = row(&mut ui, 8.0, &[label, after]);
        let col = column(&mut ui, 10.0, &[above, r]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        let before = ui.extent(label);
        ui.set_text(label, "Clicked 2 times");
        ui.layout();
        let d = ui.take_damage();
        assert!(touches(&d, before), "the label repaints: {d:?}");
        assert!(!touches(&d, ui.extent(above)), "the title doesn't: {d:?}");
        assert!(!touches(&d, ui.extent(after)) || ui.bounds(after).x != 0.0, "the box after it repaints only if it moved");
    }

    #[test]
    fn wider_text_moves_the_siblings_after_it_and_only_them() {
        let mut ui = ui();
        let above = ui.new_text("Title", 20.0, rgb(0xffffff));
        let label = ui.new_text("Spin", 15.0, rgb(0xffffff));
        let after = sized_box(&mut ui, 50.0, 20.0, 0xff0000);
        let r = row(&mut ui, 8.0, &[label, after]);
        let col = column(&mut ui, 10.0, &[above, r]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        let (before_label, before_after) = (ui.extent(label), ui.extent(after));
        ui.set_text(label, "Spinning around");
        assert!(!ui.has_damage(), "nothing until layout");
        ui.layout();
        let d = ui.take_damage();
        assert!(ui.extent(after).x0 > before_after.x0, "the box moved right");
        for e in [ui.extent(label), before_after, ui.extent(after)] {
            assert!(touches(&d, e), "{e:?} not in {d:?}");
        }
        assert!(!touches(&d, before_label), "\"Spin\" stays as it was, and isn't repainted: {d:?}");
        assert!(!touches(&d, ui.extent(above)), "the title doesn't move: {d:?}");
    }

    #[test]
    fn a_hidden_container_hides_its_children_and_says_so() {
        let mut ui = ui();
        let a = sized_box(&mut ui, 40.0, 20.0, 0xff0000);
        let inner = column(&mut ui, 0.0, &[a]);
        let col = column(&mut ui, 0.0, &[inner]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        let s = reactive::root().child();
        let shown = s.run(|| ui.shown_signal(a));
        ui.set_visible(inner, false);
        assert!(!ui.is_shown(a));
        assert!(!shown.get_untracked());
        assert_eq!(ui.take_damage().rects(), &[clipped(ui.extent(a))]);
        let everything = Region::from_rect(Rect::new(0, 0, 1000, 800));
        assert!(ui.batches(&everything)[0].instances.is_empty());
        // Hidden, a paint change damages nothing.
        ui.set_background(a, Some(rgb(0x00ff00)));
        assert!(!ui.has_damage());
        s.dispose();
    }

    #[test]
    fn removing_a_node_damages_where_it_was_and_moves_what_followed() {
        let mut ui = ui();
        let a = sized_box(&mut ui, 40.0, 20.0, 0xff0000);
        let b = sized_box(&mut ui, 40.0, 20.0, 0x00ff00);
        let col = column(&mut ui, 0.0, &[a, b]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        let (gone, b_before) = (ui.extent(a), ui.extent(b));
        ui.remove(a);
        ui.layout();
        let d = ui.take_damage();
        assert!(touches(&d, gone) && touches(&d, b_before));
        assert_eq!(ui.bounds(b).y, 0.0);
        assert!(!ui.is_alive(a));
    }

    #[test]
    fn hover_follows_the_pointer_between_nodes() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = ui();
            let a = sized_box(&mut ui, 40.0, 20.0, 0xff0000);
            let b = sized_box(&mut ui, 40.0, 20.0, 0x00ff00);
            let col = column(&mut ui, 0.0, &[a, b]);
            ui.set_root(col);
            let (ha, hb) = (reactive::signal(false), reactive::signal(false));
            ui.set_hover_signal(a, ha);
            ui.set_hover_signal(b, hb);
            ui.layout();
            ui.pointer_move(5.0, 5.0);
            assert!(ha.get_untracked() && !hb.get_untracked());
            ui.pointer_move(5.0, 25.0);
            assert!(!ha.get_untracked() && hb.get_untracked());
            ui.pointer_leave();
            assert!(!hb.get_untracked());
        });
        s.dispose();
        flush();
    }

    #[test]
    fn a_click_needs_press_and_release_on_the_same_node() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = ui();
            let a = sized_box(&mut ui, 40.0, 20.0, 0xff0000);
            let b = sized_box(&mut ui, 40.0, 20.0, 0x00ff00);
            let col = column(&mut ui, 0.0, &[a, b]);
            ui.set_root(col);
            let handler: Handler = Rc::new(RefCell::new(|| {}));
            ui.set_on_click(a, handler.clone(), Scope::current());
            ui.set_on_click(b, handler, Scope::current());
            ui.layout();
            ui.press(5.0, 5.0);
            assert!(ui.release(5.0, 6.0).is_some());
            ui.press(5.0, 5.0);
            assert!(ui.release(5.0, 25.0).is_none(), "released over another node");
        });
        s.dispose();
    }

    #[test]
    fn a_hidden_node_takes_no_pointer_input() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = ui();
            let a = sized_box(&mut ui, 40.0, 20.0, 0xff0000);
            let col = column(&mut ui, 0.0, &[a]);
            ui.set_root(col);
            ui.set_on_click(a, Rc::new(RefCell::new(|| {})), Scope::current());
            ui.layout();
            assert_eq!(ui.hit(5.0, 5.0), Some(a));
            ui.set_visible(col, false);
            assert_eq!(ui.hit(5.0, 5.0), None);
        });
        s.dispose();
    }

    #[test]
    fn a_press_moves_the_focus_and_a_press_elsewhere_clears_it() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = ui();
            let field = sized_box(&mut ui, 100.0, 30.0, 0x333333);
            let col = column(&mut ui, 0.0, &[field]);
            ui.set_root(col);
            let focus = reactive::signal(false);
            ui.set_focus_signal(field, focus);
            ui.layout();
            ui.press(10.0, 10.0);
            assert!(focus.get_untracked());
            ui.press(500.0, 500.0);
            assert!(!focus.get_untracked());
        });
        s.dispose();
    }

    #[test]
    fn a_spinner_step_damages_only_the_spinner() {
        let mut ui = ui();
        let title = ui.new_text("Title", 20.0, rgb(0xffffff));
        let style = Style { size: taffy::Size { width: Dimension::length(22.0), height: Dimension::length(22.0) }, ..Style::default() };
        let sp = ui.new_spinner(rgb(0x6ea8fe), style);
        let col = column(&mut ui, 10.0, &[title, sp]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        ui.set_spinner_step(sp, 3);
        assert_eq!(ui.take_damage().rects(), &[clipped(ui.extent(sp))]);
    }

    /// A title, then a 100-tall scroll area holding ten 40-tall boxes (400 of content).
    fn scrolling() -> (Ui, NodeId, NodeId, Vec<NodeId>) {
        let mut ui = Ui::new(1.0, (400, 400));
        let title = sized_box(&mut ui, 200.0, 30.0, 0xffffff);
        let boxes: Vec<NodeId> = (0..10).map(|i| sized_box(&mut ui, 200.0, 40.0, 0x100000 * i)).collect();
        let content = column(&mut ui, 0.0, &boxes);
        let style = Style { size: taffy::Size { width: Dimension::length(200.0), height: Dimension::length(100.0) }, ..Style::default() };
        let area = ui.new_scroll(style, Axes::VERTICAL);
        ui.set_children(area, &[content]);
        let col = column(&mut ui, 0.0, &[title, area]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        (ui, title, area, boxes)
    }

    #[test]
    fn an_area_following_its_end_starts_there_and_stays_while_its_content_grows() {
        let (mut ui, _, area, boxes) = scrolling();
        ui.set_follow_end(area, true);
        let content = ui.node(area).children[0];
        ui.mark_dirty(area);
        ui.layout();
        assert_eq!(ui.scroll_offset(area), 300.0, "content 400, viewport 100: at the end");
        let mut all = boxes.clone();
        let grow = |ui: &mut Ui, all: &mut Vec<NodeId>| {
            all.push(sized_box(ui, 200.0, 40.0, 0x00ff00));
            ui.set_children(content, all);
            ui.layout();
        };
        grow(&mut ui, &mut all);
        assert_eq!(ui.scroll_offset(area), 340.0, "it follows");
        ui.scroll_by(area, -50.0);
        grow(&mut ui, &mut all);
        assert_eq!(ui.scroll_offset(area), 290.0, "scrolled away, it stays where it was");
        ui.scroll_by(area, 10_000.0);
        grow(&mut ui, &mut all);
        assert_eq!(ui.scroll_offset(area), 420.0, "back at the end, it follows again");
    }

    #[test]
    fn following_survives_content_that_shrinks_then_grows() {
        let (mut ui, _, area, boxes) = scrolling();
        ui.set_follow_end(area, true);
        let content = ui.node(area).children[0];
        ui.mark_dirty(area);
        ui.layout();
        // Shorter: the view is past the new end, and would spring back to it.
        ui.set_children(content, &boxes[..8]);
        ui.layout();
        let now = Instant::now();
        ui.tick(now + std::time::Duration::from_millis(16));
        // Then longer again, mid-spring, as a stream does.
        let mut more = boxes.clone();
        more.push(sized_box(&mut ui, 200.0, 40.0, 0x00ff00));
        ui.set_children(content, &more);
        ui.layout();
        ui.tick(now + std::time::Duration::from_secs(2));
        ui.layout();
        assert_eq!(ui.scroll_offset(area), 340.0, "at the end: content 440, viewport 100");
        more.push(sized_box(&mut ui, 200.0, 40.0, 0x00ff00));
        ui.set_children(content, &more);
        ui.layout();
        assert_eq!(ui.scroll_offset(area), 380.0, "and still following");
    }

    #[test]
    fn scrolling_moves_the_content_and_stops_at_its_ends() {
        let (mut ui, _, area, boxes) = scrolling();
        assert_eq!(ui.bounds(boxes[0]).y, 30.0);
        assert!(ui.scroll_by(area, 50.0));
        ui.layout();
        assert_eq!(ui.bounds(boxes[0]).y, -20.0);
        ui.scroll_by(area, 10_000.0);
        ui.layout();
        assert_eq!(ui.scroll_offset(area), 300.0, "content 400, viewport 100");
        assert!(!ui.scroll_by(area, 5.0), "already at the end");
        ui.scroll_by(area, -10_000.0);
        assert_eq!(ui.scroll_offset(area), 0.0);
    }

    #[test]
    fn scrolling_damages_only_the_scroll_area() {
        let (mut ui, title, area, _) = scrolling();
        ui.scroll_by(area, 25.0);
        ui.layout();
        let d = ui.take_damage();
        assert!(!d.is_empty());
        let viewport = ui.bounds(area).snap(1.0).outset(AA);
        for r in d.rects() {
            assert_eq!(r.intersect(&viewport), *r, "{r:?} is outside the scroll area {viewport:?}");
        }
        assert!(!touches(&d, ui.extent(title)));
    }

    #[test]
    fn what_is_scrolled_out_of_view_paints_nothing_and_damages_nothing() {
        let (mut ui, _, _, boxes) = scrolling();
        let hidden = boxes[5];
        assert!(ui.extent(hidden).is_empty(), "below the viewport: {:?}", ui.extent(hidden));
        ui.set_background(hidden, Some(rgb(0x00ff00)));
        assert!(!ui.has_damage());
        let everything = Region::from_rect(Rect::new(0, 0, 400, 400));
        let drawn = ui.batches(&everything)[0].instances.len();
        assert_eq!(drawn, 1 + 3 + 1, "the title, the three boxes at least partly in view, and the scrollbar");
    }

    #[test]
    fn a_box_cut_by_the_scroll_area_is_drawn_only_inside_it() {
        let (ui, _, area, boxes) = scrolling();
        // Box 2 spans 110..150; the area ends at 130.
        let everything = Region::from_rect(Rect::new(0, 0, 400, 400));
        let batch = &ui.batches(&everything)[0];
        let cut = batch.instances.iter().find(|i| i.rect[1] == 110.0).expect("box 2");
        assert_eq!(cut.bounds().y1, 130);
        assert_eq!(ui.extent(boxes[2]).y1, ui.bounds(area).snap(1.0).y1);
    }

    #[test]
    fn the_pointer_reaches_only_what_is_in_view() {
        let s = reactive::root().child();
        s.run(|| {
            let (mut ui, _, area, boxes) = scrolling();
            for &b in &boxes {
                ui.set_on_click(b, Rc::new(RefCell::new(|| {})), Scope::current());
            }
            ui.layout();
            assert_eq!(ui.hit(10.0, 140.0), None, "box 2 goes on below the area, but isn't there");
            assert_eq!(ui.hit(10.0, 120.0), Some(boxes[2]));
            ui.scroll_by(area, 40.0);
            ui.layout();
            assert_eq!(ui.hit(10.0, 120.0), Some(boxes[3]));
        });
        s.dispose();
    }

    #[test]
    fn the_wheel_scrolls_the_area_under_the_pointer() {
        let (mut ui, _, area, _) = scrolling();
        assert!(!ui.scroll_at(10.0, 10.0, 0.0, 30.0), "over the title, nothing scrolls");
        assert!(ui.scroll_at(10.0, 60.0, 0.0, 30.0));
        assert_eq!(ui.scroll_offset(area), 30.0);
    }

    fn sized(w: f32, h: f32) -> Style {
        Style { size: taffy::Size { width: Dimension::length(w), height: Dimension::length(h) }, ..Style::default() }
    }

    #[test]
    fn a_horizontal_area_scrolls_sideways_only() {
        let mut ui = Ui::new(1.0, (400, 400));
        let boxes: Vec<NodeId> = (0..10).map(|i| sized_box(&mut ui, 50.0, 40.0, 0x101010 * i)).collect();
        let strip = row(&mut ui, 0.0, &boxes);
        let area = ui.new_scroll(sized(200.0, 60.0), Axes::HORIZONTAL);
        ui.set_children(area, &[strip]);
        let col = column(&mut ui, 0.0, &[area]);
        ui.set_root(col);
        ui.layout();
        assert!(ui.scroll_axis_by(area, Axis::X, 120.0));
        assert!(!ui.scroll_by(area, 10.0), "it doesn't scroll vertically");
        ui.layout();
        assert_eq!(ui.bounds(boxes[0]).x, -120.0);
        ui.scroll_axis_by(area, Axis::X, 10_000.0);
        assert_eq!(ui.scroll_offset_x(area), 300.0, "content 500, viewport 200");
        // Out of view to the right, a box paints nothing.
        ui.layout();
        assert!(ui.extent(boxes[0]).is_empty());
    }

    #[test]
    fn an_area_can_scroll_both_ways() {
        let mut ui = Ui::new(1.0, (400, 400));
        let rows: Vec<NodeId> = (0..6)
            .map(|_| {
                let cells: Vec<NodeId> = (0..6).map(|i| sized_box(&mut ui, 60.0, 60.0, 0x202020 * i)).collect();
                row(&mut ui, 0.0, &cells)
            })
            .collect();
        let grid = column(&mut ui, 0.0, &rows);
        let area = ui.new_scroll(sized(200.0, 200.0), Axes::BOTH);
        ui.set_children(area, &[grid]);
        let col = column(&mut ui, 0.0, &[area]);
        ui.set_root(col);
        ui.layout();
        ui.scroll_finger(100.0, 100.0, 30.0, 40.0, 0);
        assert_eq!((ui.scroll_offset_x(area), ui.scroll_offset(area)), (30.0, 40.0));
    }

    /// An outer area 150 tall holding an inner one 60 tall (200 of content), then a 200 box.
    fn nested() -> (Ui, NodeId, NodeId) {
        let mut ui = Ui::new(1.0, (400, 400));
        let items: Vec<NodeId> = (0..5).map(|i| sized_box(&mut ui, 100.0, 40.0, 0x300000 * i)).collect();
        let inner_content = column(&mut ui, 0.0, &items);
        let inner = ui.new_scroll(sized(100.0, 60.0), Axes::VERTICAL);
        ui.set_children(inner, &[inner_content]);
        let filler = sized_box(&mut ui, 100.0, 200.0, 0x00ff00);
        let outer_content = column(&mut ui, 0.0, &[inner, filler]);
        let outer = ui.new_scroll(sized(200.0, 150.0), Axes::VERTICAL);
        ui.set_children(outer, &[outer_content]);
        let col = column(&mut ui, 0.0, &[outer]);
        ui.set_root(col);
        ui.layout();
        (ui, outer, inner)
    }

    #[test]
    fn a_gesture_moves_the_inner_area_while_it_can() {
        let (mut ui, outer, inner) = nested();
        ui.scroll_finger(50.0, 30.0, 0.0, 20.0, 0);
        assert_eq!((ui.scroll_offset(inner), ui.scroll_offset(outer)), (20.0, 0.0));
    }

    #[test]
    fn an_inner_area_at_its_end_hands_the_next_gesture_to_the_outer() {
        let (mut ui, outer, inner) = nested();
        ui.scroll_by(inner, 1000.0);
        ui.layout();
        ui.scroll_finger(50.0, 30.0, 0.0, 20.0, 0);
        assert_eq!(ui.scroll_offset(outer), 20.0);
        assert_eq!(ui.scroll_offset(inner), 140.0, "the inner one stays at its end");
        // Back the other way, the inner one can move again, but this gesture stays with the outer.
        ui.scroll_finger(50.0, 30.0, 0.0, -10.0, 10);
        assert_eq!((ui.scroll_offset(inner), ui.scroll_offset(outer)), (140.0, 10.0));
        ui.scroll_finger_end(20, Instant::now());
        // A new gesture upward goes to the inner one.
        ui.layout();
        ui.scroll_finger(50.0, 20.0, 0.0, -10.0, 300);
        assert_eq!(ui.scroll_offset(inner), 130.0);
    }

    #[test]
    fn a_gesture_attached_to_the_inner_area_stretches_it_rather_than_moving_on() {
        let (mut ui, outer, inner) = nested();
        ui.scroll_finger(50.0, 30.0, 0.0, 100.0, 0);
        ui.scroll_finger(50.0, 30.0, 0.0, 100.0, 10);
        assert!(ui.scroll_offset(inner) > 140.0, "past its end: {}", ui.scroll_offset(inner));
        assert_eq!(ui.scroll_offset(outer), 0.0);
    }

    #[test]
    fn the_wheel_moves_the_outer_area_once_the_inner_is_at_its_end() {
        let (mut ui, outer, inner) = nested();
        ui.scroll_by(inner, 1000.0);
        let now = Instant::now();
        assert!(ui.scroll_wheel(50.0, 30.0, 0.0, 48.0, now));
        ui.tick(now + std::time::Duration::from_secs(2));
        assert_eq!((ui.scroll_offset(inner), ui.scroll_offset(outer)), (140.0, 48.0));
    }

    #[test]
    fn across_a_sideways_strip_vertical_swipes_move_the_page() {
        let mut ui = Ui::new(1.0, (400, 400));
        let cells: Vec<NodeId> = (0..10).map(|i| sized_box(&mut ui, 50.0, 40.0, 0x101010 * i)).collect();
        let cells_row = row(&mut ui, 0.0, &cells);
        let strip = ui.new_scroll(sized(200.0, 40.0), Axes::HORIZONTAL);
        ui.set_children(strip, &[cells_row]);
        let filler = sized_box(&mut ui, 100.0, 400.0, 0x00ff00);
        let page_content = column(&mut ui, 0.0, &[strip, filler]);
        let page = ui.new_scroll(sized(300.0, 200.0), Axes::VERTICAL);
        ui.set_children(page, &[page_content]);
        let col = column(&mut ui, 0.0, &[page]);
        ui.set_root(col);
        ui.layout();
        // The page moves 10 up: the strip (0..40) is still under the pointer, at -10..30.
        ui.scroll_finger(50.0, 20.0, 0.0, 10.0, 0);
        ui.scroll_finger(50.0, 20.0, 25.0, 0.0, 10);
        assert_eq!((ui.scroll_offset(page), ui.scroll_offset_x(strip)), (10.0, 25.0));
    }

    #[test]
    fn dragging_the_thumb_scrolls_in_proportion() {
        let s = reactive::root().child();
        s.run(|| {
            let (mut ui, _, area, boxes) = scrolling();
            let clicked = Rc::new(std::cell::Cell::new(false));
            let c = clicked.clone();
            ui.set_on_click(boxes[0], Rc::new(RefCell::new(move || c.set(true))), Scope::current());
            ui.layout();
            // The area is 200 × 100 at y 30, with 400 of content: a thumb 25 long, 75 to travel.
            ui.press(195.0, 40.0);
            ui.pointer_move(195.0, 40.0 + 37.5);
            assert_eq!(ui.scroll_offset(area), 150.0);
            ui.pointer_move(195.0, 1000.0);
            assert_eq!(ui.scroll_offset(area), 300.0, "it stops at the end");
            assert!(ui.release(195.0, 1000.0).is_none());
            assert!(!clicked.get());
        });
        s.dispose();
    }

    #[test]
    fn a_click_on_the_track_glides_a_page_toward_it() {
        let (mut ui, _, area, _) = scrolling();
        ui.press(195.0, 120.0);
        ui.release(195.0, 120.0);
        assert!(ui.animating());
        ui.tick(Instant::now() + std::time::Duration::from_secs(2));
        assert_eq!(ui.scroll_offset(area), 87.5);
    }

    #[test]
    fn hovering_the_scrollbar_widens_it_and_damages_only_the_area() {
        let (mut ui, title, area, _) = scrolling();
        let everything = Region::from_rect(Rect::new(0, 0, 400, 400));
        let width = |ui: &Ui| {
            let b = ui.batches(&everything);
            let t = b[0].instances.last().unwrap();
            t.rect[2] - t.rect[0]
        };
        let narrow = width(&ui);
        ui.pointer_move(195.0, 40.0);
        assert!(width(&ui) > narrow);
        let d = ui.take_damage();
        assert!(!d.is_empty() && !touches(&d, ui.extent(title)));
        ui.pointer_move(50.0, 40.0);
        assert_eq!(width(&ui), narrow);
        let _ = area;
    }

    #[test]
    fn text_can_have_a_background() {
        let mut ui = ui();
        let t = ui.new_text("Chip", 15.0, rgb(0xffffff));
        let col = column(&mut ui, 0.0, &[t]);
        ui.set_root(col);
        ui.layout();
        let glyphs = ui.batches(&Region::from_rect(Rect::new(0, 0, 1000, 800)))[0].instances.len();
        ui.take_damage();
        ui.set_background(t, Some(rgb(0x343844)));
        assert!(ui.has_damage());
        let batch = &ui.batches(&Region::from_rect(Rect::new(0, 0, 1000, 800)))[0];
        assert_eq!(batch.instances.len(), glyphs + 1);
        assert_eq!(batch.instances[0].params[2], 0.0, "the background first, under the glyphs");
    }

    #[test]
    fn text_is_drawn_inside_its_padding() {
        let mut ui = Ui::new(1.0, (400, 400));
        let plain = ui.new_text("Chip", 15.0, rgb(0xffffff));
        let padded = ui.new_text("Chip", 15.0, rgb(0xffffff));
        ui.update_style(padded, |s| s.padding = taffy::Rect { left: LengthPercentage::length(14.0), right: LengthPercentage::length(14.0), top: LengthPercentage::length(8.0), bottom: LengthPercentage::length(8.0) });
        let r = row(&mut ui, 0.0, &[plain]);
        let r2 = row(&mut ui, 0.0, &[padded]);
        let col = column(&mut ui, 0.0, &[r, r2]);
        ui.set_root(col);
        ui.layout();
        let (a, b) = (ui.extent(plain), ui.extent(padded));
        let (pa, pb) = (ui.bounds(plain), ui.bounds(padded));
        assert_eq!(b.x0 - pb.x as i32, a.x0 - pa.x as i32 + 14, "the glyphs start 14 in");
        assert_eq!(b.y0 - pb.y as i32, a.y0 - pa.y as i32 + 8, "and 8 down");
        assert_eq!(pb.w, pa.w + 28.0);
    }

    #[test]
    fn padded_text_wraps_at_its_content_width() {
        let mut ui = Ui::new(1.0, (400, 400));
        let t = ui.new_text("one two three four five six seven", 15.0, rgb(0xffffff));
        // 160 wide with 40 of padding on each side: 80 for the text, which is wider than that.
        ui.update_style(t, |s| {
            s.size.width = Dimension::length(160.0);
            s.padding = taffy::Rect { left: LengthPercentage::length(40.0), right: LengthPercentage::length(40.0), top: LengthPercentage::length(0.0), bottom: LengthPercentage::length(0.0) };
        });
        let col = column(&mut ui, 0.0, &[t]);
        ui.set_root(col);
        ui.layout();
        let ink = ui.extent(t);
        assert!(ink.x0 >= 40 && ink.x1 <= 120, "the text stays within the padding: {ink:?}");
    }

    /// A title, then a 200×100 layer at (0, 30) holding a label and a box, then a footer.
    fn layered() -> (Ui, NodeId, NodeId, NodeId) {
        let mut ui = Ui::new(1.25, (500, 500));
        let title = sized_box(&mut ui, 200.0, 30.0, 0xffffff);
        let label = ui.new_text("In a layer", 15.0, rgb(0xffffff));
        let inner = sized_box(&mut ui, 50.0, 20.0, 0xff0000);
        let panel = ui.new_box(BoxStyle { background: Some(rgb(0x343844)), ..BoxStyle::default() }, sized(200.0, 100.0));
        ui.set_children(panel, &[label, inner]);
        ui.set_layer(panel, true);
        let footer = sized_box(&mut ui, 200.0, 30.0, 0x00ff00);
        let col = column(&mut ui, 0.0, &[title, panel, footer]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        ui.take_layer_damage(panel);
        ui.take_layer_changed(panel);
        (ui, panel, label, inner)
    }

    #[test]
    fn a_layer_paints_in_its_own_surface_at_its_own_origin() {
        let (ui, panel, _, _) = layered();
        let info = ui.layer_info(panel).unwrap();
        assert_eq!((info.position, info.size, info.buffer), ((0, 30), (200, 100), (250, 125)));
        let everything = Region::from_rect(Rect::new(0, 0, 1000, 1000));
        let in_layer = &ui.batches_for(Some(panel), &everything)[0].instances;
        assert!(in_layer.len() > 2, "its background, its label's glyphs and its box");
        assert_eq!(in_layer[0].rect[..2], [0.0, 0.0], "its background starts at its own origin");
        let in_window = &ui.batches(&everything)[0].instances;
        assert_eq!(in_window.len(), 2, "the window has only the title and the footer");
    }

    #[test]
    fn a_change_inside_a_layer_damages_the_layer_not_the_window() {
        let (mut ui, panel, _, inner) = layered();
        ui.set_background(inner, Some(rgb(0x0000ff)));
        assert!(ui.take_damage().is_empty());
        assert!(!ui.take_layer_damage(panel).is_empty());
        assert!(!ui.take_layer_changed(panel), "where it is didn't change");
    }

    #[test]
    fn moving_a_layer_repaints_nothing() {
        let (mut ui, panel, label, _) = layered();
        ui.set_offset(panel, (40.4, 7.6));
        ui.layout();
        assert!(ui.take_damage().is_empty(), "nothing in the window");
        assert!(ui.take_layer_damage(panel).is_empty(), "nothing in the layer");
        assert!(ui.take_layer_changed(panel));
        assert_eq!(ui.layer_info(panel).unwrap().position, (40, 38), "whole logical pixels");
        assert_eq!(ui.bounds(label).x, 40.0, "and the pointer finds things where they now are");
    }

    #[test]
    fn fading_a_layer_repaints_nothing() {
        let (mut ui, panel, _, _) = layered();
        ui.set_opacity(panel, 0.5);
        ui.layout();
        assert!(ui.take_damage().is_empty() && ui.take_layer_damage(panel).is_empty());
        assert!(ui.take_layer_changed(panel));
        assert_eq!(ui.layer_info(panel).unwrap().alpha, 0.5);
    }

    #[test]
    fn a_scroll_area_crops_a_layer_inside_it() {
        let mut ui = Ui::new(1.0, (400, 400));
        let panel = sized_box(&mut ui, 200.0, 100.0, 0x343844);
        ui.set_layer(panel, true);
        let filler = sized_box(&mut ui, 200.0, 400.0, 0x00ff00);
        let content = column(&mut ui, 0.0, &[panel, filler]);
        let area = ui.new_scroll(sized(200.0, 150.0), Axes::VERTICAL);
        ui.set_children(area, &[content]);
        let col = column(&mut ui, 0.0, &[area]);
        ui.set_root(col);
        ui.layout();
        assert_eq!(ui.layer_info(panel).unwrap().source, None, "all of it shows");
        ui.scroll_by(area, 40.0);
        ui.layout();
        let info = ui.layer_info(panel).unwrap();
        assert_eq!((info.position, info.size), ((0, 0), (200, 60)), "its top 40 are scrolled away");
        assert_eq!(info.source, Some((0.0, 40.0, 200.0, 60.0)));
        ui.scroll_by(area, 200.0);
        ui.layout();
        assert_eq!(ui.layer_info(panel).unwrap().alpha, 0.0, "scrolled out of view, it is hidden");
    }

    #[test]
    fn the_pointer_doesnt_reach_what_a_layers_crop_hides() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = Ui::new(1.0, (400, 400));
            let button = sized_box(&mut ui, 50.0, 20.0, 0xff0000);
            let panel = ui.new_box(BoxStyle::default(), sized(200.0, 100.0));
            ui.set_children(panel, &[button]);
            ui.set_layer(panel, true);
            ui.set_on_click(button, Rc::new(RefCell::new(|| {})), Scope::current());
            let filler = sized_box(&mut ui, 200.0, 400.0, 0x00ff00);
            let content = column(&mut ui, 0.0, &[panel, filler]);
            let area = ui.new_scroll(sized(200.0, 150.0), Axes::VERTICAL);
            ui.set_children(area, &[content]);
            let title = sized_box(&mut ui, 200.0, 30.0, 0xffffff);
            let col = column(&mut ui, 0.0, &[title, area]);
            ui.set_root(col);
            ui.layout();
            assert_eq!(ui.hit(10.0, 40.0), Some(button));
            ui.scroll_by(area, 15.0);
            ui.layout();
            // The button now spans 15..35 in the window, but the area starts at 30.
            assert_eq!(ui.hit(10.0, 20.0), None);
            assert_eq!(ui.hit(10.0, 32.0), Some(button));
        });
        s.dispose();
    }

    #[test]
    fn removing_a_layer_says_so() {
        let (mut ui, panel, _, _) = layered();
        ui.remove(panel);
        ui.layout();
        assert_eq!(ui.take_removed_layers(), vec![panel]);
        assert!(ui.layers().is_empty());
    }

    /// A column of `n` rows, each a row box holding a 20×20 box and a 100×20 one, 20 tall in all;
    /// the last row's second child is a text instead. Returns the column and the rows.
    fn long_list(ui: &mut Ui, n: usize) -> (NodeId, Vec<NodeId>) {
        let rows: Vec<NodeId> = (0..n)
            .map(|i| {
                let a = sized_box(ui, 20.0, 20.0, 0x202020);
                let b = if i == n - 1 { ui.new_text("streaming", 15.0, rgb(0xffffff)) } else { sized_box(ui, 100.0, 20.0, 0x404040) };
                row(ui, 0.0, &[a, b])
            })
            .collect();
        let list = column(ui, 0.0, &rows);
        (list, rows)
    }

    #[test]
    fn scrolling_places_nothing() {
        let (mut ui, _, area, _) = scrolling();
        ui.take_visits();
        ui.scroll_by(area, 25.0);
        ui.layout();
        let v = ui.take_visits();
        assert_eq!((v.placed, v.moved), (0, 0), "{v:?}");
        assert_eq!(ui.take_damage().rects(), &[ui.bounds(area).snap(1.0)], "exactly the viewport");
    }

    #[test]
    fn painting_skips_what_is_outside_the_damage() {
        let mut ui = ui();
        let (list, rows) = long_list(&mut ui, 1000);
        ui.set_root(list);
        ui.layout();
        ui.take_damage();
        let first = ui.node(rows[10]).children[0];
        ui.set_background(first, Some(rgb(0xff0000)));
        let d = ui.take_damage();
        ui.take_visits();
        let batches = ui.batches(&d);
        assert_eq!(batches[0].instances.len(), 1, "the one box");
        let v = ui.take_visits();
        assert!(v.painted <= 4, "the root, the row and the box, not the other 999 rows: {v:?}");
    }

    #[test]
    fn hit_testing_skips_what_is_away_from_the_pointer() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = ui();
            let (list, rows) = long_list(&mut ui, 1000);
            for &r in &rows {
                ui.set_on_click(r, Rc::new(RefCell::new(|| {})), Scope::current());
            }
            ui.set_root(list);
            ui.layout();
            ui.take_visits();
            assert_eq!(ui.hit(50.0, 10.0 * 20.0 + 5.0), Some(rows[10]));
            let v = ui.take_visits();
            assert!(v.hit <= 4, "the root, the row and its box under the point: {v:?}");
        });
        s.dispose();
    }

    #[test]
    fn streaming_into_the_last_row_places_only_its_path() {
        let mut ui = ui();
        let (list, rows) = long_list(&mut ui, 1000);
        ui.set_root(list);
        ui.layout();
        ui.take_damage();
        let label = ui.node(rows[999]).children[1];
        ui.take_visits();
        ui.set_text(label, "streaming a longer text");
        ui.layout();
        let v = ui.take_visits();
        assert!(v.placed <= 3 && v.moved == 0, "the list, the row and the label: {v:?}");
    }

    #[test]
    fn an_inserted_row_moves_the_rows_after_it_without_entering_them() {
        let mut ui = ui();
        let (list, mut rows) = long_list(&mut ui, 100);
        ui.set_root(list);
        ui.layout();
        ui.take_damage();
        let (before_2, before_10) = (ui.extent(ui.node(rows[2]).children[0]), ui.extent(ui.node(rows[10]).children[0]));
        let (a, b) = (sized_box(&mut ui, 20.0, 20.0, 0x00ff00), sized_box(&mut ui, 50.0, 20.0, 0x00ff00));
        let new = row(&mut ui, 0.0, &[a, b]);
        rows.insert(5, new);
        ui.set_children(list, &rows);
        ui.take_visits();
        ui.layout();
        let v = ui.take_visits();
        assert_eq!(v.moved, 95, "the 95 rows after it, each moved whole: {v:?}");
        assert!(v.placed <= 4, "the list, the new row and its two boxes: {v:?}");
        let d = ui.take_damage();
        let after_10 = ui.extent(ui.node(rows[11]).children[0]);
        assert_eq!(after_10.y0, before_10.y0 + 25, "a row lower: 20 logical at 1.25");
        assert!(touches(&d, before_10) && touches(&d, after_10) && touches(&d, ui.extent(b)), "{d:?}");
        assert!(!touches(&d, before_2), "what is above it stays: {d:?}");
        let everything = Region::from_rect(Rect::new(0, 0, 1000, 800));
        let drawn = &ui.batches(&everything)[0].instances;
        assert!(drawn.iter().any(|i| i.bounds() == after_10), "and paints at its new place");
    }

    #[test]
    fn nested_areas_clip_by_both_viewports() {
        let mut ui = Ui::new(1.0, (400, 400));
        let items: Vec<NodeId> = (0..5).map(|i| sized_box(&mut ui, 100.0, 40.0, 0x300000 * i)).collect();
        let inner_content = column(&mut ui, 0.0, &items);
        let inner = ui.new_scroll(sized(100.0, 60.0), Axes::VERTICAL);
        ui.set_children(inner, &[inner_content]);
        let filler = sized_box(&mut ui, 100.0, 300.0, 0x00ff00);
        let outer_content = column(&mut ui, 0.0, &[inner, filler]);
        let outer = ui.new_scroll(sized(200.0, 150.0), Axes::VERTICAL);
        ui.set_children(outer, &[outer_content]);
        let title = sized_box(&mut ui, 200.0, 50.0, 0xffffff);
        let col = column(&mut ui, 0.0, &[title, outer]);
        ui.set_root(col);
        ui.layout();
        // The outer area starts at 50; scrolled 30, the inner one spans 20..80, its first item
        // 20..60, of which the outer viewport shows 50..60.
        ui.scroll_by(outer, 30.0);
        ui.layout();
        assert_eq!(ui.extent(items[0]), Rect::new(0, 50, 100, 10));
        // Scrolled 10 more inside, the second item (40..80 in the inner content) is at 50..90:
        // the inner viewport (20..80) shows 50..80 of it.
        ui.scroll_by(inner, 10.0);
        assert_eq!(ui.extent(items[1]), Rect::new(0, 50, 100, 30));
        assert_eq!(ui.bounds(items[1]).y, 50.0);
    }

    #[test]
    fn a_transparent_subtree_paints_nothing_and_is_not_entered() {
        let mut ui = ui();
        let (list, _) = long_list(&mut ui, 100);
        let col = column(&mut ui, 0.0, &[list]);
        ui.set_root(col);
        ui.layout();
        ui.set_opacity(list, 0.0);
        let everything = Region::from_rect(Rect::new(0, 0, 1000, 800));
        ui.take_visits();
        assert!(ui.batches(&everything)[0].instances.is_empty());
        assert_eq!(ui.take_visits().painted, 1, "only the root");
    }

    #[test]
    fn a_resize_rewraps_text_though_no_node_was_marked() {
        let mut ui = Ui::new(1.0, (400, 400));
        let t = ui.new_text("one two three four five six seven eight nine ten eleven twelve", 15.0, rgb(0xffffff));
        let col = column(&mut ui, 0.0, &[t]);
        ui.set_root(col);
        ui.layout();
        let tall = ui.bounds(t).h;
        ui.resize(1.0, (150, 400));
        ui.layout();
        assert!(ui.bounds(t).h > tall, "wrapped onto more lines: {} then {}", tall, ui.bounds(t).h);
    }

    #[test]
    fn scrolled_out_content_is_not_entered_to_paint() {
        let (ui, _, _, _) = scrolling();
        let everything = Region::from_rect(Rect::new(0, 0, 400, 400));
        ui.take_visits();
        ui.batches(&everything);
        assert_eq!(ui.take_visits().painted, 7, "the column, the title, the area, its content and the three boxes in view");
    }

    #[test]
    fn beside_a_layer_the_pointer_still_reaches_only_what_is_in_view() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = Ui::new(1.0, (400, 400));
            let panel = sized_box(&mut ui, 200.0, 40.0, 0x343844);
            ui.set_layer(panel, true);
            let tall = sized_box(&mut ui, 200.0, 400.0, 0x00ff00);
            ui.set_on_click(tall, Rc::new(RefCell::new(|| {})), Scope::current());
            let content = column(&mut ui, 0.0, &[panel, tall]);
            let area = ui.new_scroll(sized(200.0, 150.0), Axes::VERTICAL);
            ui.set_children(area, &[content]);
            let col = column(&mut ui, 0.0, &[area]);
            ui.set_root(col);
            ui.layout();
            assert_eq!(ui.hit(10.0, 100.0), Some(tall));
            assert_eq!(ui.hit(10.0, 200.0), None, "below the area, though the box goes on");
        });
        s.dispose();
    }

    #[test]
    fn a_sibling_stretched_by_wider_text_repaints_at_its_new_width() {
        let mut ui = Ui::new(1.0, (400, 400));
        let label = ui.new_text("Spin", 15.0, rgb(0xffffff));
        let bar = ui.new_box(BoxStyle { background: Some(rgb(0xff0000)), ..BoxStyle::default() }, sized_h(10.0));
        // A column that stretches its children: the bar is as wide as the label.
        let col = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Column, align_self: Some(taffy::AlignItems::START), ..Style::default() });
        ui.set_children(col, &[label, bar]);
        let root = column(&mut ui, 0.0, &[col]);
        ui.set_root(root);
        ui.layout();
        ui.take_damage();
        let narrow = ui.extent(bar);
        ui.set_text(label, "Spinning around and around");
        ui.layout();
        let wide = ui.extent(bar);
        assert!(wide.x1 > narrow.x1 + 50, "{narrow:?} {wide:?}");
        assert!(touches(&ui.take_damage(), Rect { x0: narrow.x1, ..wide }), "the part it grew into repaints");
    }

    fn sized_h(h: f32) -> Style {
        Style { size: taffy::Size { width: Dimension::auto(), height: Dimension::length(h) }, ..Style::default() }
    }

    #[test]
    fn text_painting_past_its_box_is_damaged_whole_when_it_moves() {
        let mut ui = Ui::new(1.0, (400, 400));
        let spacer = sized_box(&mut ui, 50.0, 10.0, 0x202020);
        // A box far smaller than its text: the glyphs spill out of it.
        let t = ui.new_text("Overflowing", 30.0, rgb(0xffffff));
        ui.update_style(t, |s| s.size = taffy::Size { width: Dimension::length(10.0), height: Dimension::length(5.0) });
        let col = column(&mut ui, 0.0, &[spacer, t]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        let before = ui.extent(t);
        assert!(before.x1 > 30 && before.y1 > 20, "it spills: {before:?}");
        ui.update_style(spacer, |s| s.size.height = Dimension::length(60.0));
        ui.layout();
        let d = ui.take_damage();
        for e in [before, ui.extent(t)] {
            let covered: i64 = d.rects().iter().map(|r| r.intersect(&e).area()).sum();
            assert!(covered >= e.area(), "all of {e:?} in {d:?}");
        }
    }

    #[test]
    fn a_node_moved_to_another_parent_paints_there() {
        let mut ui = Ui::new(1.0, (400, 400));
        let x = sized_box(&mut ui, 40.0, 20.0, 0xff0000);
        let a = column(&mut ui, 0.0, &[x]);
        // Its height kept, so that the other parent doesn't move when it empties.
        ui.update_style(a, |s| s.size.height = Dimension::length(20.0));
        let b = column(&mut ui, 0.0, &[]);
        ui.update_style(b, |s| s.margin.top = taffy::LengthPercentageAuto::length(100.0));
        let col = column(&mut ui, 0.0, &[a, b]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        let before = ui.extent(x);
        ui.set_children(a, &[]);
        ui.set_children(b, &[x]);
        ui.layout();
        let d = ui.take_damage();
        let after = ui.extent(x);
        assert!(after.y0 > before.y0, "{before:?} {after:?}");
        assert!(touches(&d, before) && touches(&d, after), "{d:?}");
    }

    #[test]
    fn a_list_row_moved_out_of_its_place_is_still_painted_and_reached_there() {
        let s = reactive::root().child();
        s.run(|| {
            let mut ui = Ui::new(1.0, (400, 400));
            let boxes: Vec<NodeId> = (0..10).map(|i| sized_box(&mut ui, 100.0, 20.0, 0x101010 * (i + 1))).collect();
            let list = ui.new_list(Style::default());
            ui.set_children(list, &boxes);
            let col = column(&mut ui, 0.0, &[list]);
            ui.set_root(col);
            ui.set_on_click(boxes[2], Rc::new(RefCell::new(|| {})), Scope::current());
            // Row 2 (40..60) drawn 100 lower, over rows 7 and 8.
            ui.set_offset(boxes[2], (0.0, 100.0));
            ui.layout();
            assert_eq!(ui.bounds(boxes[2]).y, 140.0);
            let strip = Region::from_rect(Rect::new(0, 145, 400, 150));
            let drawn = &ui.batches(&strip)[0].instances;
            assert!(drawn.iter().any(|i| i.color == rgb(0x303030)), "row 2 is drawn where it moved");
            assert_eq!(ui.hit(10.0, 147.0), Some(boxes[2]));
            assert_eq!(ui.hit(10.0, 47.0), None, "and not where it was");
        });
        s.dispose();
    }

    #[test]
    fn a_row_moved_then_removed_before_layout_is_no_trouble() {
        let mut ui = Ui::new(1.0, (400, 400));
        let boxes: Vec<NodeId> = (0..3).map(|_| sized_box(&mut ui, 100.0, 20.0, 0x202020)).collect();
        let list = ui.new_list(Style::default());
        ui.set_children(list, &boxes);
        let col = column(&mut ui, 0.0, &[list]);
        ui.set_root(col);
        ui.layout();
        ui.set_offset(boxes[1], (0.0, 5.0));
        ui.remove(boxes[1]);
        ui.layout();
        assert_eq!(ui.bounds(boxes[2]).y, 20.0);
    }

    #[test]
    fn a_lists_new_padding_moves_its_rows() {
        let mut ui = Ui::new(1.0, (400, 400));
        let boxes: Vec<NodeId> = (0..3).map(|_| sized_box(&mut ui, 100.0, 20.0, 0x202020)).collect();
        let list = ui.new_list(Style::default());
        ui.set_children(list, &boxes);
        let col = column(&mut ui, 0.0, &[list]);
        ui.set_root(col);
        ui.layout();
        let y2 = ui.bounds(boxes[2]).y;
        // Only from the top: its width, and so its rows' layout, stays.
        ui.update_style(list, |s| s.padding.top = LengthPercentage::length(30.0));
        ui.layout();
        assert_eq!(ui.bounds(boxes[2]).y, y2 + 30.0);
    }

    #[test]
    fn splicing_children_replaces_only_that_range() {
        let mut ui = Ui::new(1.0, (400, 400));
        let boxes: Vec<NodeId> = (0..5).map(|i| sized_box(&mut ui, 100.0, 20.0, 0x101010 * (i + 1))).collect();
        let col = column(&mut ui, 0.0, &boxes);
        ui.set_root(col);
        ui.layout();
        let tall = sized_box(&mut ui, 100.0, 50.0, 0xff0000);
        ui.splice_children(col, 1..3, &[tall]);
        ui.layout();
        assert!(!ui.is_alive(boxes[1]) || ui.node(boxes[1]).parent.is_none(), "replaced: detached");
        assert_eq!(ui.bounds(tall).y, 20.0);
        assert_eq!(ui.bounds(boxes[3]).y, 70.0, "after the 20 of box 0 and the 50 of the new one");
        assert_eq!(ui.node(col).children, vec![boxes[0], tall, boxes[3], boxes[4]]);
    }

    #[test]
    fn content_growing_below_the_view_repaints_only_the_scrollbar() {
        let (mut ui, _, area, boxes) = scrolling();
        let content = ui.node(area).children[0];
        let more = sized_box(&mut ui, 200.0, 40.0, 0x00ff00);
        let mut all = boxes.clone();
        all.push(more);
        ui.set_children(content, &all);
        ui.layout();
        let d = ui.take_damage();
        let bar = Rect::new(200 - 12, 30, 12, 100);
        assert!(!d.is_empty());
        for r in d.rects() {
            assert_eq!(r.intersect(&bar), *r, "{r:?} is outside the scrollbar {bar:?}");
        }
    }

    /// A text per row in a list of 200 rows, 20 tall each, in a 100-tall scroll area at the top
    /// of the window (logical 400 × 400): rows 0 to 4 show.
    fn text_rows() -> (Ui, NodeId, Vec<NodeId>) {
        let mut ui = Ui::new(1.0, (400, 400));
        let texts: Vec<NodeId> = (0..200)
            .map(|i| {
                let t = ui.new_text(&format!("row {i}"), 15.0, rgb(0xffffff));
                ui.update_style(t, |s| s.size.height = Dimension::length(20.0));
                t
            })
            .collect();
        let list = ui.new_list(Style::default());
        ui.set_children(list, &texts);
        let area = ui.new_scroll(sized(300.0, 100.0), Axes::VERTICAL);
        ui.set_children(area, &[list]);
        let col = column(&mut ui, 0.0, &[area]);
        ui.set_root(col);
        ui.layout();
        ui.take_damage();
        (ui, area, texts)
    }

    fn glyphs(ui: &Ui, id: NodeId) -> usize {
        match &ui.node(id).kind {
            Kind::Text(t) => t.block.as_ref().filter(|b| b.rasterized).map_or(0, |b| b.paras.iter().map(|p| p.glyphs.len()).sum()),
            _ => 0,
        }
    }

    #[test]
    fn only_texts_in_view_get_glyph_quads() {
        let (mut ui, area, texts) = text_rows();
        assert!(glyphs(&ui, texts[0]) > 0 && glyphs(&ui, texts[4]) > 0, "in view");
        assert_eq!(glyphs(&ui, texts[10]), 0, "below the area");
        assert_eq!(glyphs(&ui, texts[199]), 0);
        // Rows 5 to 9 are laid out (near the view) but never drawn: scrolled into view, they get
        // their glyphs.
        assert_eq!(glyphs(&ui, texts[7]), 0);
        ui.scroll_by(area, 60.0);
        ui.layout();
        assert!(glyphs(&ui, texts[5]) > 0 && glyphs(&ui, texts[7]) > 0, "scrolled into view");
        let everything = Region::from_rect(Rect::new(0, 0, 400, 400));
        let drawn = ui.batches(&everything)[0].instances.len();
        assert!(drawn > 5 * 4, "their glyphs are drawn: {drawn}");
    }

    #[test]
    fn rows_never_laid_out_stand_at_the_average_of_those_that_were() {
        // 200 rows of 20, opened at the end (rows above it were stacked before any was laid
        // out): laid out or estimated, the list measures 4,000, and the scrollbar is right.
        let mut ui = Ui::new(1.0, (400, 400));
        let texts: Vec<NodeId> = (0..200)
            .map(|i| {
                let t = ui.new_text(&format!("row {i}"), 15.0, rgb(0xffffff));
                ui.update_style(t, |s| s.size.height = Dimension::length(20.0));
                t
            })
            .collect();
        let list = ui.new_list(Style::default());
        ui.set_children(list, &texts);
        let area = ui.new_scroll(sized(300.0, 100.0), Axes::VERTICAL);
        ui.set_follow_end(area, true);
        ui.set_children(area, &[list]);
        let col = column(&mut ui, 0.0, &[area]);
        ui.set_root(col);
        ui.layout();
        assert_eq!(ui.scroll_offset(area), 4000.0 - 100.0);
        assert!(ui.bounds(texts[0]).h == 0.0, "the first rows were never laid out");
    }

    #[test]
    fn rows_never_laid_out_follow_the_average_as_it_changes() {
        // Rows 20 tall, then rows 60 tall: scrolled from the top to the end, the average rises, and
        // every row never laid out stands at it.
        let (mut ui, area, texts) = text_rows();
        for &t in &texts[100..] {
            ui.update_style(t, |s| s.size.height = Dimension::length(60.0));
        }
        ui.layout();
        ui.scroll_by(area, 1e7);
        ui.layout();
        ui.scroll_by(area, 1e7);
        ui.layout();
        let list = ui.node(texts[0]).parent.unwrap();
        let estimate = ui.node(list).list.as_deref().unwrap().estimate();
        assert!(estimate > 21.0, "rows of 60 were laid out: {estimate}");
        let never: Vec<_> = texts.iter().filter(|&&t| !ui.node(t).row_known).collect();
        assert!(!never.is_empty());
        for &&t in &never {
            assert_eq!(ui.node(t).row_h, estimate);
        }
    }

    #[test]
    fn a_scroll_alone_gives_glyphs_to_what_it_brings_into_view() {
        // Eight rows (160 tall) in a 100-tall area: all near the view, all laid out at once; rows
        // 5 to 7, below the view, never drawn. Scrolling lays out nothing new.
        let mut ui = Ui::new(1.0, (400, 400));
        let texts: Vec<NodeId> = (0..8)
            .map(|i| {
                let t = ui.new_text(&format!("row {i}"), 15.0, rgb(0xffffff));
                ui.update_style(t, |s| s.size.height = Dimension::length(20.0));
                t
            })
            .collect();
        let list = ui.new_list(Style::default());
        ui.set_children(list, &texts);
        let area = ui.new_scroll(sized(300.0, 100.0), Axes::VERTICAL);
        ui.set_children(area, &[list]);
        let col = column(&mut ui, 0.0, &[area]);
        ui.set_root(col);
        ui.layout();
        assert_eq!(glyphs(&ui, texts[6]), 0);
        ui.take_visits();
        ui.scroll_by(area, 60.0);
        ui.layout();
        assert_eq!(ui.take_visits().rows, 0, "nothing new laid out");
        assert!(glyphs(&ui, texts[6]) > 0, "scrolled into view");
    }

    #[test]
    fn a_text_brought_into_view_without_being_laid_out_gets_its_glyphs() {
        let (mut ui, _, texts) = text_rows();
        // Laid out (near the view) but below it, then moved into view by an offset (its row's
        // place is the same: it is moved whole).
        assert_eq!(glyphs(&ui, texts[8]), 0);
        ui.set_offset(texts[8], (0.0, -140.0));
        ui.layout();
        assert!(glyphs(&ui, texts[8]) > 0, "moved into view");
        // Placed in view fully transparent: no glyphs until it fades in.
        let faded = ui.new_text("faded", 15.0, rgb(0xffffff));
        ui.set_opacity(faded, 0.0);
        let list = ui.node(texts[0]).parent.unwrap();
        ui.splice_children(list, 1..1, &[faded]);
        ui.layout();
        assert_eq!(glyphs(&ui, faded), 0, "transparent: nothing to draw");
        ui.set_opacity(faded, 1.0);
        ui.layout();
        assert!(glyphs(&ui, faded) > 0, "faded in");
        // Hidden while placed in view, then shown.
        let hidden = ui.new_text("hidden", 15.0, rgb(0xffffff));
        ui.set_visible(hidden, false);
        ui.splice_children(list, 1..1, &[hidden]);
        ui.layout();
        assert_eq!(glyphs(&ui, hidden), 0);
        ui.set_visible(hidden, true);
        ui.layout();
        assert!(glyphs(&ui, hidden) > 0, "shown");
    }

    #[test]
    fn recoloring_a_text_in_view_damages_its_ink_not_an_estimate() {
        let (mut ui, _, texts) = text_rows();
        ui.set_text_color(texts[2], rgb(0xff0000));
        let d = ui.take_damage();
        assert_eq!(d.rects(), &[ui.extent(texts[2])]);
        assert!(!touches(&d, ui.extent(texts[1])) && !touches(&d, ui.extent(texts[3])), "{d:?}");
    }

    #[test]
    fn damage_of_text_never_drawn_still_covers_its_ink() {
        // A text out of view has no glyph quads: what it may paint is estimated, generously.
        let (mut ui, _, texts) = text_rows();
        // Below the view, near enough to be laid out: shaped, never drawn.
        let t = texts[8];
        // Marks stacked above a capital reach far over the line: the estimate must still hold them.
        ui.set_text(t, "A\u{30a}\u{301}\u{308}\u{30a}\u{301} q\u{323}\u{324}\u{325}");
        ui.layout();
        let Kind::Text(tn) = &ui.node(t).kind else { unreachable!() };
        let estimate = text_ink(tn, 1.0);
        let mut copy = TextSystem::new();
        let mut block = copy.shape(&tn.text, &tn.style, &tn.spans, 1.0);
        TextSystem::break_lines(&mut block, tn.block.as_ref().unwrap().broken_at);
        copy.rasterize(&mut block);
        assert_eq!(block.ink.intersect(&estimate), block.ink, "{:?} within {estimate:?}", block.ink);
    }

    #[test]
    fn a_layer_is_cropped_to_the_window_and_hidden_outside_it() {
        let (mut ui, panel, _, _) = layered();
        // The window is 400 logical wide (500 at 1.25); the panel 200, moved 300 right: half out.
        ui.set_offset(panel, (300.0, 0.0));
        ui.layout();
        let info = ui.layer_info(panel).unwrap();
        assert_eq!((info.position, info.size), ((300, 30), (100, 100)));
        assert_eq!(info.source, Some((0.0, 0.0, 125.0, 125.0)));
        // Entirely to the left of the window: not shown at all.
        ui.set_offset(panel, (-260.0, 0.0));
        ui.layout();
        assert_eq!(ui.layer_info(panel).unwrap().alpha, 0.0);
    }
}
