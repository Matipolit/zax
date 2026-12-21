//! Small things set among others: chips (a pill with a label, perhaps removable), badges (a tiny
//! status pill or a dot) and separators (a hairline across a column or down a row).

use std::cell::RefCell;
use std::rc::Rc;

use taffy::{AlignItems, AlignSelf, Dimension, FlexDirection, LengthPercentage, LengthPercentageAuto, Style};

use super::Tone;
use super::buttons::remove_button;
use crate::icons::Glyph;
use crate::motion;
use crate::reactive;
use crate::theme::{radius, space};
use crate::ui::{BoxStyle, NodeId};
use crate::view::{Cx, IntoProp, Prop, View};
use crate::widgets::{icon, text};

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

fn text_of(content: Prop<String>) -> crate::widgets::Text {
    match content {
        Prop::Const(s) => text(s),
        Prop::Dyn(f) => text(move || f()),
    }
}

// Chips.

pub struct Chip {
    label: Prop<String>,
    icon: Option<Glyph>,
    on_remove: Option<crate::ui::Handler>,
}

/// A pill holding a label (an attached file, a filter). It grows in from 0.9 and fades in when
/// built (`gentle`).
pub fn chip(label: impl IntoProp<String>) -> Chip {
    Chip { label: label.into_prop(), icon: None, on_remove: None }
}

impl Chip {
    /// An icon before the label.
    pub fn icon(mut self, icon: impl Into<Glyph>) -> Chip {
        let icon = icon.into();
        self.icon = Some(icon);
        self
    }

    /// An `X` at its end that calls `f`.
    pub fn on_remove(mut self, f: impl FnMut() + 'static) -> Chip {
        self.on_remove = Some(Rc::new(RefCell::new(f)));
        self
    }
}

impl View for Chip {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let h = 28.0;
        // With a remove button, its end is the button's: 4 px from the pill's edge, concentric.
        let right = if self.on_remove.is_some() { space::XS } else { space::M };
        let style = Style {
            flex_direction: FlexDirection::Row,
            size: taffy::Size { width: Dimension::auto(), height: Dimension::length(h) },
            padding: taffy::Rect { left: lp(space::M), right: lp(right), top: lp(0.0), bottom: lp(0.0) },
            gap: taffy::Size { width: lp(space::XS), height: lp(0.0) },
            align_items: AlignItems::CENTER,
            flex_shrink: 0.0,
            ..Style::default()
        };
        let chip_radius = theme.controls.chip_radius.unwrap_or(theme.radii.small);
        let id = cx.ui.borrow_mut().new_box(BoxStyle { background: Some(theme.surface), border: theme.controls.border, border_color: theme.border, radius: chip_radius, ..BoxStyle::default() }, style);
        let mut children = Vec::new();
        if let Some(glyph) = self.icon {
            children.push(icon(glyph).size(16.0).color(theme.text_dim).build(cx));
        }
        children.push(text_of(self.label).size(theme.type_scale.small.size).color(theme.text).build(cx));
        if let Some(f) = self.on_remove {
            children.push(remove_button(cx, f));
        }
        cx.ui.borrow_mut().set_children(id, &children);
        appear(cx, id, theme.motion.gentle, 0.9);
        id
    }
}

/// Grows `id` in from `from` of its size and fades it in, starting now.
pub(crate) fn appear(cx: &Cx, id: NodeId, transition: motion::Transition, from: f32) {
    let shown = reactive::signal(false);
    let g = motion::animated(Prop::Dyn(Rc::new(move || if shown.get() { 1.0f32 } else { 0.0 })), transition);
    let ui = cx.ui.clone();
    reactive::effect(move || {
        let g = g.get();
        let mut ui = ui.borrow_mut();
        ui.set_scale(id, from + (1.0 - from) * g);
        ui.set_opacity(id, g);
    });
    shown.set(true);
}

// Badges.

pub struct Badge {
    text: Prop<String>,
    tone: Tone,
    dot: bool,
}

/// A tiny pill of status text (`3 new`, `failed`), in its tone's colour on its soft colour.
pub fn badge(text: impl IntoProp<String>) -> Badge {
    Badge { text: text.into_prop(), tone: Tone::Neutral, dot: false }
}

impl Badge {
    pub fn tone(mut self, tone: Tone) -> Badge {
        self.tone = tone;
        self
    }

    /// An 8 px dot in its tone's colour instead: the status without words.
    pub fn dot(mut self) -> Badge {
        self.dot = true;
        self
    }
}

impl View for Badge {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        if self.dot {
            let side = Dimension::length(8.0);
            let style = Style { size: taffy::Size { width: side, height: side }, flex_shrink: 0.0, align_self: Some(AlignSelf::CENTER), ..Style::default() };
            return cx.ui.borrow_mut().new_box(BoxStyle { background: Some(self.tone.color(&theme)), radius: radius::FULL, ..BoxStyle::default() }, style);
        }
        let style = Style {
            size: taffy::Size { width: Dimension::auto(), height: Dimension::length(20.0) },
            padding: taffy::Rect { left: lp(space::S), right: lp(space::S), top: lp(0.0), bottom: lp(0.0) },
            align_items: AlignItems::CENTER,
            flex_shrink: 0.0,
            ..Style::default()
        };
        let id = cx.ui.borrow_mut().new_box(BoxStyle { background: Some(self.tone.soft(&theme)), radius: radius::FULL, ..BoxStyle::default() }, style);
        let label = text_of(self.text).size(theme.type_scale.caption.size).color(self.tone.color(&theme)).build(cx);
        cx.ui.borrow_mut().set_children(id, &[label]);
        id
    }
}

// Separators.

pub struct Separator {
    vertical: bool,
}

/// A hairline in `border` across the column it is in.
pub fn separator() -> Separator {
    Separator { vertical: false }
}

impl Separator {
    /// Down the row it is in instead.
    pub fn vertical(mut self) -> Separator {
        self.vertical = true;
        self
    }
}

impl View for Separator {
    fn build(self, cx: &mut Cx) -> NodeId {
        let one = Dimension::length(1.0);
        let size = if self.vertical { taffy::Size { width: one, height: Dimension::auto() } } else { taffy::Size { width: Dimension::auto(), height: one } };
        let style = Style { size, min_size: taffy::Size { width: LengthPercentageAuto::length(0.0), height: LengthPercentageAuto::length(0.0) }, align_self: Some(AlignSelf::STRETCH), flex_shrink: 0.0, ..Style::default() };
        cx.ui.borrow_mut().new_box(BoxStyle { background: Some(cx.theme.border), ..BoxStyle::default() }, style)
    }
}
