//! Buttons: a label (with an icon before it, if given) in four kinds and two sizes, and square
//! icon buttons. Hover and press tint the button's colour with the theme's overlays: a press
//! shows at once, everything else eases (`quick`). Disabled, a button fades and takes no click.

use std::rc::Rc;

use taffy::{AlignItems, Dimension, FlexDirection, JustifyContent, LengthPercentage, LengthPercentageAuto, Style};

use crate::icons::{Glyph, Icon};
use crate::motion::{self, Transition};
use crate::reactive;
use crate::theme::{Theme, contrast, over, radius, space};
use crate::ui::{BoxStyle, Color, CursorShape, NodeId};
use crate::view::{Cx, IntoProp, Prop, View};
use crate::widgets::{icon, text};

/// Opacity of a disabled control.
pub(crate) const DISABLED: f32 = 0.45;

/// What a button looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// On `surface`, with a hairline.
    Neutral,
    /// On the accent: the one thing to do.
    Primary,
    /// No background until hovered: beside other content.
    Ghost,
    /// On `negative`: something that can't be taken back.
    Danger,
}

pub struct Button {
    label: Prop<String>,
    icon: Option<Glyph>,
    icon_end: Option<Glyph>,
    kind: Kind,
    small: bool,
    enabled: Prop<bool>,
    elide: bool,
}

/// A button with a label: neutral unless told `.primary()`, `.ghost()` or `.danger()`. Give it
/// `.on_click(…)`.
pub fn button(label: impl IntoProp<String>) -> Button {
    Button { label: label.into_prop(), icon: None, icon_end: None, kind: Kind::Neutral, small: false, enabled: Prop::Const(true), elide: false }
}

impl Button {
    /// On the accent: the one thing to do here.
    pub fn primary(mut self) -> Button {
        self.kind = Kind::Primary;
        self
    }

    /// No background until hovered.
    pub fn ghost(mut self) -> Button {
        self.kind = Kind::Ghost;
        self
    }

    /// On the negative colour: something that can't be taken back.
    pub fn danger(mut self) -> Button {
        self.kind = Kind::Danger;
        self
    }

    /// 28 px tall instead of 36, with smaller text.
    pub fn small(mut self) -> Button {
        self.small = true;
        self
    }

    /// An icon before the label.
    pub fn icon(mut self, icon: impl Into<Glyph>) -> Button {
        self.icon = Some(icon.into());
        self
    }

    /// An icon after the label (a select's chevron).
    pub fn icon_end(mut self, icon: impl Into<Glyph>) -> Button {
        self.icon_end = Some(icon.into());
        self
    }

    /// Whether it can be clicked: a value, signal or closure. Disabled, it fades.
    pub fn enabled(mut self, on: impl IntoProp<bool>) -> Button {
        self.enabled = on.into_prop();
        self
    }

    /// Short of room in its row, it gives way (down to its icons), its label cut short with an
    /// ellipsis; otherwise a button keeps its size.
    pub fn elide(mut self) -> Button {
        self.elide = true;
        self
    }
}

impl View for Button {
    fn build(self, cx: &mut Cx) -> NodeId {
        let id = build_button(cx, Look::labelled(&cx.theme, self.kind, self.small), self.icon, Some(self.label), self.icon_end, self.enabled);
        if self.elide {
            let mut ui = cx.ui.borrow_mut();
            ui.update_style(id, |s| {
                s.flex_shrink = 1.0;
                s.min_size.width = LengthPercentageAuto::length(0.0);
            });
            // Its label, between its icons, is what gives way.
            let label = ui.children(id).iter().copied().find(|&c| ui.is_text(c));
            if let Some(label) = label {
                ui.set_elide(label, true);
                ui.update_style(label, |s| {
                    s.flex_shrink = 1.0;
                    s.min_size.width = LengthPercentageAuto::length(0.0);
                });
            }
        }
        id
    }
}

pub struct IconButton {
    icon: Glyph,
    small: bool,
    enabled: Prop<bool>,
}

/// A square button showing an icon, with no background until hovered. Give it `.on_click(…)`
/// and, since it has no words, a `.tooltip(…)`.
pub fn icon_button(icon: impl Into<Glyph>) -> IconButton {
    IconButton { icon: icon.into(), small: false, enabled: Prop::Const(true) }
}

impl IconButton {
    /// 28 px instead of 36.
    pub fn small(mut self) -> IconButton {
        self.small = true;
        self
    }

    /// Whether it can be clicked. Disabled, it fades.
    pub fn enabled(mut self, on: impl IntoProp<bool>) -> IconButton {
        self.enabled = on.into_prop();
        self
    }
}

impl View for IconButton {
    fn build(self, cx: &mut Cx) -> NodeId {
        build_button(cx, Look::square(&cx.theme, self.small), Some(self.icon), None, None, self.enabled)
    }
}

#[derive(Clone, Copy)]
struct Look {
    kind: Kind,
    height: f32,
    square: bool,
    small_text: bool,
    icon: f32,
    radius: f32,
}

impl Look {
    fn labelled(theme: &Theme, kind: Kind, small: bool) -> Look {
        let height = if small { theme.controls.button_small_height } else { theme.controls.button_height };
        let r = if small { theme.radii.small } else { theme.radii.medium };
        Look { kind, height, square: false, small_text: small, icon: if small { 14.0 } else { 16.0 }, radius: r }
    }

    fn square(theme: &Theme, small: bool) -> Look {
        let height = if small { theme.controls.button_small_height } else { theme.controls.icon_button_height };
        let r = if small { theme.radii.small } else { theme.radii.medium };
        Look { kind: Kind::Ghost, height, square: true, small_text: false, icon: if small { 15.0 } else { 18.0 }, radius: r }
    }
}

/// A 20 px round ghost button with an `X`: a chip's remove.
pub(crate) fn remove_button(cx: &mut Cx, on_remove: crate::ui::Handler) -> NodeId {
    let look = Look { kind: Kind::Ghost, height: 20.0, square: true, small_text: false, icon: 12.0, radius: radius::FULL };
    let id = build_button(cx, look, Some(Icon::X.into()), None, None, Prop::Const(true));
    cx.ui.borrow_mut().set_on_click(id, on_remove, reactive::Scope::current());
    id
}

/// Its background, its label's colour, and whether it has a hairline. A ghost's background is
/// its label's colour, transparent: a tint eases in alpha alone.
fn colours(theme: &Theme, kind: Kind) -> (Color, Color, bool) {
    match kind {
        Kind::Neutral => (theme.surface, theme.text, true),
        Kind::Primary => (theme.accent, theme.on_accent, false),
        Kind::Ghost => {
            let [r, g, b, _] = theme.text;
            ([r, g, b, 0.0], theme.text, false)
        }
        Kind::Danger => {
            let on = if contrast(theme.negative, theme.canvas) >= contrast(theme.negative, theme.text) { theme.canvas } else { theme.text };
            (theme.negative, on, false)
        }
    }
}

fn build_button(cx: &mut Cx, look: Look, glyph: Option<Glyph>, label: Option<Prop<String>>, end: Option<Glyph>, enabled: Prop<bool>) -> NodeId {
    let theme = cx.theme.clone();
    let (base, fg, hairline) = colours(&theme, look.kind);
    let h = look.height;
    let pad = if look.square { 0.0 } else if look.small_text { space::M } else { space::L };
    let side = LengthPercentageAuto::length(h);
    let style = Style {
        flex_direction: FlexDirection::Row,
        min_size: taffy::Size { width: side, height: side },
        size: if look.square { taffy::Size { width: Dimension::length(h), height: Dimension::length(h) } } else { taffy::Size::auto() },
        padding: taffy::Rect { left: LengthPercentage::length(pad), right: LengthPercentage::length(pad), top: LengthPercentage::length(0.0), bottom: LengthPercentage::length(0.0) },
        gap: taffy::Size { width: LengthPercentage::length(space::S), height: LengthPercentage::length(0.0) },
        align_items: AlignItems::CENTER,
        justify_content: JustifyContent::CENTER,
        flex_shrink: 0.0,
        ..Style::default()
    };
    let border = if hairline { theme.controls.border } else { 0.0 };
    let id = cx.ui.borrow_mut().new_box(BoxStyle { background: Some(base), border, border_color: theme.border, radius: look.radius, ..BoxStyle::default() }, style);
    let mut children = Vec::new();
    if let Some(glyph) = glyph {
        children.push(icon(glyph).size(look.icon).color(fg).build(cx));
    }
    if let Some(label) = label {
        let size = if look.small_text { theme.type_scale.small.size } else { theme.type_scale.body.size };
        children.push(text_of(label).size(size).color(fg).build(cx));
    }
    if let Some(glyph) = end {
        children.push(icon(glyph).size(look.icon).color(fg).build(cx));
    }
    let (hover, pressed, on) = (reactive::signal(false), reactive::signal(false), reactive::signal(true));
    {
        let mut ui = cx.ui.borrow_mut();
        ui.set_children(id, &children);
        ui.set_hover_signal(id, hover);
        ui.set_pressed_signal(id, pressed);
        ui.set_cursor(id, CursorShape::Pointer);
    }
    let ui = cx.ui.clone();
    enabled.bind(move |e| {
        ui.borrow_mut().set_enabled(id, e);
        on.set(e);
    });
    let (hover_tint, press_tint, quick) = (theme.hover, theme.pressed, theme.motion.quick);
    let target = move || {
        if !on.get() {
            base
        } else if pressed.get() {
            over(base, press_tint)
        } else if hover.get() {
            over(base, hover_tint)
        } else {
            base
        }
    };
    // A press shows at once; the release, hover and enabling ease.
    let fill = motion::animated_by(Prop::Dyn(Rc::new(target)), move |_| if pressed.get_untracked() && on.get_untracked() { Transition::None } else { quick });
    let ui = cx.ui.clone();
    reactive::effect(move || ui.borrow_mut().set_background(id, Some(fill.get())));
    let fade = motion::animated(Prop::Dyn(Rc::new(move || if on.get() { 1.0 } else { DISABLED })), quick);
    let ui = cx.ui.clone();
    reactive::effect(move || ui.borrow_mut().set_opacity(id, fade.get()));
    id
}

/// A text view of a property.
fn text_of(label: Prop<String>) -> crate::widgets::Text {
    match label {
        Prop::Const(s) => text(s),
        Prop::Dyn(f) => text(move || f()),
    }
}
