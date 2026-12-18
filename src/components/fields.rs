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
use crate::theme::{radius, space};
use crate::ui::{Axes, BoxStyle, CursorShape, NodeId, Side};
use crate::view::{Cx, IntoProp, Prop, View};
use crate::widgets::{Editor, StyleHook, Text, text};

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

/// A field's box, on `sunken` with a hairline.
fn field_box(cx: &Cx, style: Style) -> NodeId {
    let theme = &cx.theme;
    cx.ui.borrow_mut().new_box(BoxStyle { background: Some(theme.sunken), border: 1.0, border_color: theme.border_strong, radius: radius::MEDIUM, ..BoxStyle::default() }, style)
}

/// What every field does around its editor: a press anywhere in it focuses the text, its
/// border eases to the accent with the focus, and disabled it fades and takes no focus.
fn dress(cx: &Cx, field: NodeId, text: NodeId, focus: Signal<bool>, enabled: Prop<bool>, autofocus: Prop<bool>) {
    let theme = cx.theme.clone();
    {
        let mut ui = cx.ui.borrow_mut();
        ui.set_focus_target(field, text);
        ui.set_cursor(field, CursorShape::Text);
    }
    let (accent, rest) = (theme.accent, theme.border_strong);
    let color = motion::animated(Prop::Dyn(Rc::new(move || if focus.get() { accent } else { rest })), theme.motion.quick);
    let ui = cx.ui.clone();
    reactive::effect(move || ui.borrow_mut().set_border(field, 1.0, color.get()));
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
}

/// A one-line field: its text is `value` (two-way).
pub fn text_input() -> TextInput {
    TextInput { value: None, placeholder: Prop::Const(String::new()), autofocus: Prop::Const(false), enabled: Prop::Const(true), suggest: None, password: false }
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
            min_size: taffy::Size { width: LengthPercentageAuto::length(300.0), height: LengthPercentageAuto::length(36.0) },
            padding: taffy::Rect { left: lp(space::M), right: lp(space::M), top: lp(0.0), bottom: lp(0.0) },
            align_items: AlignItems::CENTER,
            ..Style::default()
        };
        let field = field_box(cx, style);
        let value = self.value.unwrap_or_else(|| reactive::signal(String::new()));
        let editor = Editor { value, multiline: false, placeholder: self.placeholder, size: None, styling: None };
        let (holder, text, focus) = editor.build_parts(cx);
        {
            let mut ui = cx.ui.borrow_mut();
            if self.password {
                ui.set_password(text);
            }
            ui.update_style(holder, |s| s.flex_grow = 1.0);
            ui.set_children(field, &[holder]);
        }
        dress(cx, field, text, focus, self.enabled, self.autofocus);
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
}

/// A field of several lines: as tall as its text (one line at least) up to `max_lines`, its
/// height following its lines (`standard`); past that it scrolls, keeping the caret in view.
pub fn text_area() -> TextArea {
    TextArea { value: None, placeholder: Prop::Const(String::new()), autofocus: Prop::Const(false), enabled: Prop::Const(true), max_lines: 8, styling: None, suggest: None }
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
}

impl View for TextArea {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let line = theme.type_scale.body.line;
        let pad = space::S;
        let height = move |lines: f32| lines * line + 2.0 * pad;
        let field = field_box(
            cx,
            Style {
                flex_direction: FlexDirection::Column,
                size: taffy::Size { width: Dimension::auto(), height: Dimension::length(height(1.0)) },
                min_size: taffy::Size { width: LengthPercentageAuto::length(300.0), height: LengthPercentageAuto::auto() },
                padding: taffy::Rect { left: lp(space::M), right: lp(space::M), top: lp(pad), bottom: lp(pad) },
                flex_shrink: 0.0,
                ..Style::default()
            },
        );
        let value = self.value.unwrap_or_else(|| reactive::signal(String::new()));
        let editor = Editor { value, multiline: true, placeholder: self.placeholder, size: None, styling: self.styling };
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
        dress(cx, field, text, focus, self.enabled, self.autofocus);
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
