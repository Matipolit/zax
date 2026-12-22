//! Fields: a one-line text input, a text area that grows with its lines up to a limit and then
//! scrolls, and read-only text the user can select and copy. A field's border eases to the accent
//! while it has the focus (`quick`); a press anywhere in it puts the caret there.

use std::rc::Rc;

use taffy::{AlignItems, Dimension, FlexDirection, LengthPercentage, LengthPercentageAuto, Style};

use super::buttons::DISABLED;
use super::suggest::{self, Source, Suggestions};
use crate::motion;
use crate::reactive::{self, Signal};
use crate::style::StyleRun;
use crate::theme::{TypeSize, space};
use crate::ui::{Axes, BoxStyle, CursorShape, NodeId, Side};
use crate::view::{Cx, IntoProp, Prop, View};
use crate::widgets::{Editor, StyleHook, Text, text};

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

/// A field's box, on `sunken` with a hairline.
fn field_box(cx: &Cx, style: Style) -> NodeId {
    let theme = &cx.theme;
    cx.ui.borrow_mut().new_box(BoxStyle { background: Some(theme.sunken), border: theme.controls.border, border_color: theme.border_strong, radius: theme.radii.medium, ..BoxStyle::default() }, style)
}

/// Drives a field from outside, and says whether it has the keyboard: made with
/// `FieldControl::new()`, given to `text_input().control(c)` or `text_area().control(c)`, then
/// used from handlers and effects (a composer taking the keyboard back after a page, putting the
/// caret at the end of a draft, a quote appended).
#[derive(Clone)]
pub struct FieldControl {
    text: Rc<std::cell::RefCell<Option<(NodeId, std::rc::Weak<std::cell::RefCell<crate::ui::Ui>>)>>>,
    focused: Signal<bool>,
}

impl FieldControl {
    /// One for a field not built yet; its signal is owned by the current scope.
    pub fn new() -> FieldControl {
        FieldControl { text: Rc::default(), focused: reactive::signal(false) }
    }

    fn with<R>(&self, f: impl FnOnce(&mut crate::ui::Ui, NodeId) -> R) -> Option<R> {
        let (id, ui) = self.text.borrow().as_ref().and_then(|(id, ui)| Some((*id, ui.upgrade()?)))?;
        let mut ui = ui.borrow_mut();
        ui.is_alive(id).then(|| f(&mut ui, id))
    }

    /// Whether it has the keyboard.
    pub fn focused(&self) -> Signal<bool> {
        self.focused
    }

    /// Gives it the keyboard (unless it is disabled).
    pub fn focus(&self) {
        self.with(|ui, id| {
            if ui.is_enabled(id) {
                ui.set_focus(Some(id));
            }
        });
    }

    /// Selects all of its text.
    pub fn select_all(&self) {
        self.with(|ui, id| ui.edit_select_all(id));
    }

    /// Puts the caret at the end of its text.
    pub fn caret_to_end(&self) {
        self.with(|ui, id| {
            let len = ui.text_of(id).map_or(0, |t| t.len());
            ui.edit_select(id, len..len);
        });
    }

    /// Selects `range` of its text (bytes); an empty one puts the caret there.
    pub fn select(&self, range: std::ops::Range<usize>) {
        self.with(|ui, id| ui.edit_select(id, range));
    }

    /// Puts `text` in place of its selection, as a paste, the caret after it (Ctrl+Z takes it
    /// back).
    pub fn insert(&self, text: &str) {
        self.with(|ui, id| ui.edit_insert(id, text));
    }

    /// What is selected of its text (bytes); empty: where the caret is. `None` until it is built.
    pub fn selection(&self) -> Option<std::ops::Range<usize>> {
        self.with(|ui, id| ui.selection(id)).flatten()
    }

    /// Puts `text` in place of `range` of its text (bytes), the caret after it (Ctrl+Z takes it
    /// back).
    pub fn replace(&self, range: std::ops::Range<usize>, text: &str) {
        self.with(|ui, id| ui.edit_replace(id, range, text));
    }
}

impl Default for FieldControl {
    fn default() -> FieldControl {
        FieldControl::new()
    }
}

pub(super) type FocusFn = Box<dyn FnMut()>;

/// What both kinds of field take besides their own.
#[derive(Default)]
pub(super) struct FieldExtras {
    pub(super) control: Option<FieldControl>,
    pub(super) on_focus: Option<FocusFn>,
    pub(super) on_blur: Option<FocusFn>,
    pub(super) select_on_focus: bool,
    pub(super) size: Option<TypeSize>,
}

/// Ties `extras` to a field's text node: its control, its focus handlers (run when the focus
/// comes or goes, not at first), selecting all on focus.
pub(super) fn extras(cx: &Cx, text: NodeId, focus: Signal<bool>, extras: FieldExtras) {
    if extras.select_on_focus {
        cx.ui.borrow_mut().set_select_on_focus(text, true);
    }
    if let Some(c) = &extras.control {
        *c.text.borrow_mut() = Some((text, Rc::downgrade(&cx.ui)));
        let into = c.focused;
        reactive::effect(move || {
            let on = focus.get();
            if into.is_alive() && into.get_untracked() != on {
                into.set(on);
            }
        });
    }
    let (mut on_focus, mut on_blur) = (extras.on_focus, extras.on_blur);
    if on_focus.is_some() || on_blur.is_some() {
        let mut was = focus.get_untracked();
        reactive::effect(move || {
            let now = focus.get();
            if now == was {
                return;
            }
            was = now;
            let f = if now { on_focus.as_mut() } else { on_blur.as_mut() };
            if let Some(f) = f {
                reactive::untrack(|| f());
            }
        });
    }
}

/// The builder methods both fields share.
macro_rules! field_extras {
    ($t:ty) => {
        impl $t {
            /// Lets `control` drive it (focus it, select, put the caret, insert) and say whether
            /// it has the keyboard.
            pub fn control(mut self, control: FieldControl) -> $t {
                self.extras.control = Some(control);
                self
            }

            /// Runs `f` when it gains the keyboard.
            pub fn on_focus(mut self, f: impl FnMut() + 'static) -> $t {
                self.extras.on_focus = Some(Box::new(f));
                self
            }

            /// Runs `f` when it loses the keyboard (a rename saved, or dropped, on clicking
            /// away).
            pub fn on_blur(mut self, f: impl FnMut() + 'static) -> $t {
                self.extras.on_blur = Some(Box::new(f));
                self
            }

            /// Selects all of its text whenever it takes the keyboard (a rename field).
            pub fn select_on_focus(mut self) -> $t {
                self.extras.select_on_focus = true;
                self
            }

            /// Its text in one of the type sizes (body otherwise), or any size (`TypeSize`
            /// with its line).
            pub fn size(mut self, size: TypeSize) -> $t {
                self.extras.size = Some(size);
                self
            }
        }
    };
}

field_extras!(TextInput);
field_extras!(TextArea);

/// What every field does around its editor: a press anywhere in it focuses the text, its
/// border eases to the accent with the focus (unless `bare`), and disabled it fades and takes no
/// focus.
pub(super) fn dress(cx: &Cx, field: NodeId, text: NodeId, focus: Signal<bool>, enabled: Prop<bool>, autofocus: Prop<bool>, bare: bool) {
    let theme = cx.theme.clone();
    // A right press: the editing menu (Undo, Redo, Cut, Copy, Paste, Select all), as Qt's fields
    // have it; the press gives the field the keyboard, and leaves its selection.
    {
        let ui = Rc::downgrade(&cx.ui);
        let items = Rc::new(move || {
            let Some(ui) = ui.upgrade() else { return Vec::new() };
            ui.borrow_mut().set_focus(Some(text));
            let (selected, can_undo, can_redo) = {
                let u = ui.borrow();
                (u.selected_text(text).is_some(), u.can_undo(text, false), u.can_undo(text, true))
            };
            let act = |f: fn(&mut crate::ui::Ui, NodeId)| {
                let ui = Rc::downgrade(&ui);
                move || {
                    if let Some(ui) = ui.upgrade() {
                        f(&mut ui.borrow_mut(), text);
                    }
                }
            };
            use super::menus::{MenuItem, item};
            vec![
                item("Undo").enabled(can_undo).on_select(act(|ui, id| { ui.undo(id, false); })),
                item("Redo").enabled(can_redo).on_select(act(|ui, id| { ui.undo(id, true); })),
                MenuItem::separator(),
                item("Cut").enabled(selected).on_select(act(crate::ui::Ui::edit_cut)),
                item("Copy").icon(crate::icons::Icon::Copy).enabled(selected).on_select(act(crate::ui::Ui::edit_copy)),
                item("Paste").icon(crate::icons::Icon::ClipboardPaste).on_select(act(crate::ui::Ui::edit_paste)),
                MenuItem::separator(),
                item("Select all").on_select(act(crate::ui::Ui::edit_select_all)),
            ]
        });
        super::menus::attach_context(cx, field, items);
    }
    {
        let mut ui = cx.ui.borrow_mut();
        ui.set_focus_target(field, text);
        ui.set_cursor(field, CursorShape::Text);
    }
    if !bare {
        let (accent, rest, bw) = (theme.accent, theme.border_strong, theme.controls.border);
        let color = motion::animated(Prop::Dyn(Rc::new(move || if focus.get() { accent } else { rest })), theme.motion.quick);
        let ui = cx.ui.clone();
        reactive::effect(move || ui.borrow_mut().set_border(field, bw, color.get()));
    }
    let on = reactive::signal(true);
    let ui = cx.ui.clone();
    enabled.bind(move |e| {
        ui.borrow_mut().set_enabled(field, e);
        on.set(e);
    });
    let fade = motion::animated(Prop::Dyn(Rc::new(move || if on.get() { 1.0 } else { DISABLED })), theme.motion.quick);
    let ui = cx.ui.clone();
    reactive::effect(move || ui.borrow_mut().set_opacity(field, fade.get()));
    let ui = cx.ui.clone();
    autofocus.bind(move |a| {
        if a && on.get_untracked() {
            ui.borrow_mut().set_focus(Some(text));
        }
    });
}

// Text inputs.

pub struct TextInput {
    value: Option<Signal<String>>,
    placeholder: Prop<String>,
    autofocus: Prop<bool>,
    enabled: Prop<bool>,
    suggest: Option<Source>,
    password: bool,
    extras: FieldExtras,
}

/// A one-line field: its text is `value` (two-way).
pub fn text_input() -> TextInput {
    TextInput { value: None, placeholder: Prop::Const(String::new()), autofocus: Prop::Const(false), enabled: Prop::Const(true), suggest: None, password: false, extras: FieldExtras::default() }
}

impl TextInput {
    /// A password: a dot shows for each character, and nothing of it is copied or cut.
    pub fn password(mut self) -> TextInput {
        self.password = true;
        self
    }

    /// Its text, two-way: typing sets it, setting it replaces the text.
    pub fn value(mut self, value: Signal<String>) -> TextInput {
        self.value = Some(value);
        self
    }

    pub fn placeholder(mut self, text: impl IntoProp<String>) -> TextInput {
        self.placeholder = text.into_prop();
        self
    }

    /// Takes the focus when built, if true.
    pub fn autofocus(mut self, on: impl IntoProp<bool>) -> TextInput {
        self.autofocus = on.into_prop();
        self
    }

    /// Disabled, it fades and takes no focus.
    pub fn enabled(mut self, on: impl IntoProp<bool>) -> TextInput {
        self.enabled = on.into_prop();
        self
    }

    /// Offers what `source` gives for its text and caret in a popup below the word it replaces
    /// (see `components::suggest`).
    pub fn suggest(mut self, source: impl Fn(&str, usize) -> Option<Suggestions> + 'static) -> TextInput {
        self.suggest = Some(Rc::new(source));
        self
    }
}

impl View for TextInput {
    fn build(self, cx: &mut Cx) -> NodeId {
        let style = Style {
            min_size: taffy::Size { width: LengthPercentageAuto::length(300.0), height: LengthPercentageAuto::length(cx.theme.controls.field_height) },
            padding: taffy::Rect { left: lp(space::M), right: lp(space::M), top: lp(0.0), bottom: lp(0.0) },
            align_items: AlignItems::CENTER,
            ..Style::default()
        };
        let field = field_box(cx, style);
        let value = self.value.unwrap_or_else(|| reactive::signal(String::new()));
        let editor = Editor { value, multiline: false, placeholder: self.placeholder, size: self.extras.size, styling: None, code: None };
        let (holder, text, focus) = editor.build_parts(cx);
        {
            let mut ui = cx.ui.borrow_mut();
            if self.password {
                ui.set_password(text);
            }
            ui.update_style(holder, |s| s.flex_grow = 1.0);
            ui.set_children(field, &[holder]);
        }
        extras(cx, text, focus, self.extras);
        dress(cx, field, text, focus, self.enabled, self.autofocus, false);
        if let Some(source) = self.suggest {
            suggest::attach(cx, field, text, value, focus, source, Side::Below);
        }
        field
    }
}

// Text areas.

pub struct TextArea {
    value: Option<Signal<String>>,
    placeholder: Prop<String>,
    autofocus: Prop<bool>,
    enabled: Prop<bool>,
    max_lines: usize,
    styling: Option<StyleHook>,
    suggest: Option<Source>,
    bare: bool,
    extras: FieldExtras,
}

/// A field of several lines: as tall as its text (one line at least) up to `max_lines`, its
/// height following its lines (`standard`); past that it scrolls, keeping the caret in view.
pub fn text_area() -> TextArea {
    TextArea { value: None, placeholder: Prop::Const(String::new()), autofocus: Prop::Const(false), enabled: Prop::Const(true), max_lines: 8, styling: None, suggest: None, bare: false, extras: FieldExtras::default() }
}

impl TextArea {
    pub fn value(mut self, value: Signal<String>) -> TextArea {
        self.value = Some(value);
        self
    }

    pub fn placeholder(mut self, text: impl IntoProp<String>) -> TextArea {
        self.placeholder = text.into_prop();
        self
    }

    pub fn autofocus(mut self, on: impl IntoProp<bool>) -> TextArea {
        self.autofocus = on.into_prop();
        self
    }

    pub fn enabled(mut self, on: impl IntoProp<bool>) -> TextArea {
        self.enabled = on.into_prop();
        self
    }

    /// The most lines it grows to before it scrolls (8 unless told).
    pub fn max_lines(mut self, n: usize) -> TextArea {
        self.max_lines = n.max(1);
        self
    }

    /// Offers what `source` gives for its text and caret in a popup above the word it replaces
    /// (a composer's commands: see `components::suggest`).
    pub fn suggest(mut self, source: impl Fn(&str, usize) -> Option<Suggestions> + 'static) -> TextArea {
        self.suggest = Some(Rc::new(source));
        self
    }

    /// Styles its text as it is typed: see `Editor::styling`.
    pub fn styling(mut self, hook: impl Fn(&str) -> Vec<StyleRun> + 'static) -> TextArea {
        self.styling = Some(Rc::new(hook));
        self
    }

    /// Without its own box background or border, for embedding inside a single outer hairline
    /// container (a unified composer).
    pub fn bare(mut self) -> TextArea {
        self.bare = true;
        self
    }
}

impl View for TextArea {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let line = self.extras.size.unwrap_or(theme.type_scale.body).line;
        let pad = space::S;
        let height = move |lines: f32| lines * line + 2.0 * pad;
        let field_style = Style {
            flex_direction: FlexDirection::Column,
            size: taffy::Size { width: Dimension::auto(), height: Dimension::length(height(1.0)) },
            min_size: taffy::Size { width: LengthPercentageAuto::length(if self.bare { 0.0 } else { 300.0 }), height: LengthPercentageAuto::auto() },
            padding: taffy::Rect { left: lp(space::M), right: lp(space::M), top: lp(pad), bottom: lp(pad) },
            flex_shrink: 0.0,
            ..Style::default()
        };
        let field = if self.bare { cx.ui.borrow_mut().new_box(BoxStyle::default(), field_style) } else { field_box(cx, field_style) };
        let value = self.value.unwrap_or_else(|| reactive::signal(String::new()));
        let editor = Editor { value, multiline: true, placeholder: self.placeholder, size: self.extras.size, styling: self.styling, code: None };
        let (holder, text, focus) = editor.build_parts(cx);
        let zero = LengthPercentageAuto::length(0.0);
        let area = cx.ui.borrow_mut().new_scroll(Style { flex_grow: 1.0, min_size: taffy::Size { width: zero, height: zero }, ..Style::default() }, Axes::VERTICAL);
        let measured = reactive::signal((0.0f32, 0.0f32));
        {
            let mut ui = cx.ui.borrow_mut();
            ui.update_style(holder, |s| s.flex_shrink = 0.0);
            ui.set_children(area, &[holder]);
            ui.set_children(field, &[area]);
            ui.set_measure(holder, measured);
        }
        // Its height: its text's, between one line and `max_lines`, following it.
        let most = self.max_lines as f32 * line;
        let target = move || height(0.0) + measured.get().1.clamp(line, most);
        // Its first measured height at once (built with a draft, it opens at its height); every
        // change after, eased.
        let measured_once = Rc::new(std::cell::Cell::new(false));
        let eased = measured_once.clone();
        let standard = theme.motion.standard;
        let h = motion::animated_by(Prop::Dyn(Rc::new(target)), move |_| if eased.get() { standard } else { motion::Transition::None });
        // Made after the height's effect, so it runs after it: the first measurement jumps.
        reactive::effect(move || {
            if measured.get().1 > 0.0 {
                measured_once.set(true);
            }
        });
        let ui = cx.ui.clone();
        reactive::effect(move || {
            let h = h.get();
            ui.borrow_mut().update_style(field, |s| s.size.height = Dimension::length(h));
        });
        extras(cx, text, focus, self.extras);
        dress(cx, field, text, focus, self.enabled, self.autofocus, self.bare);
        if let Some(source) = self.suggest {
            suggest::attach(cx, field, text, value, focus, source, Side::Above);
        }
        field
    }
}

// Selectable text.

/// Read-only text the user can select (drag, double- and triple-click, Ctrl+A) and copy.
pub fn selectable(content: impl IntoProp<String>) -> Text {
    text(content).selectable()
}
