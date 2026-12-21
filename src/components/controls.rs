//! Controls that hold a value: a toggle (a pill whose knob slides between off and on) and a
//! segmented choice (a row of choices on a sunken track, a raised pill sliding to the chosen one).
//! Both move by offset, so a change lays nothing out again.

use std::cell::RefCell;
use std::rc::Rc;

use taffy::{AlignItems, Dimension, FlexDirection, JustifyContent, LengthPercentage, LengthPercentageAuto, Position, Style};

use super::buttons::DISABLED;
use crate::motion;
use crate::reactive::{self, Signal};
use crate::theme::{over, radius, space};
use crate::ui::{BoxStyle, CursorShape, NodeId};
use crate::view::{Cx, IntoProp, Prop, View};
use crate::widgets::text;

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

/// Binds `enabled` to `id`: disabled, it takes no input and fades. Returns whether it is enabled,
/// as a signal.
fn bind_enabled(cx: &Cx, id: NodeId, enabled: Prop<bool>) -> Signal<bool> {
    let on = reactive::signal(true);
    let ui = cx.ui.clone();
    enabled.bind(move |e| {
        ui.borrow_mut().set_enabled(id, e);
        on.set(e);
    });
    let fade = motion::animated(Prop::Dyn(Rc::new(move || if on.get() { 1.0 } else { DISABLED })), cx.theme.motion.quick);
    let ui = cx.ui.clone();
    reactive::effect(move || ui.borrow_mut().set_opacity(id, fade.get()));
    on
}

// Toggles.

pub struct Toggle {
    on: Signal<bool>,
    enabled: Prop<bool>,
}

/// A switch for `on` (two-way): a click flips it; its knob slides (`standard`) and its track
/// turns the accent (`quick`).
pub fn toggle(on: Signal<bool>) -> Toggle {
    Toggle { on, enabled: Prop::Const(true) }
}

impl Toggle {
    pub fn enabled(mut self, on: impl IntoProp<bool>) -> Toggle {
        self.enabled = on.into_prop();
        self
    }
}

impl View for Toggle {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let ts = theme.toggle;
        let on = self.on;
        let track_style = Style {
            size: taffy::Size { width: Dimension::length(ts.width), height: Dimension::length(ts.height) },
            flex_shrink: 0.0,
            ..Style::default()
        };
        let inset = LengthPercentageAuto::length(ts.inset);
        let knob_style = Style {
            position: Position::Absolute,
            inset: taffy::Rect { left: inset, top: inset, right: LengthPercentageAuto::auto(), bottom: LengthPercentageAuto::auto() },
            size: taffy::Size { width: Dimension::length(ts.knob), height: Dimension::length(ts.knob) },
            ..Style::default()
        };
        let off = ts.off_track.unwrap_or(if ts.border > 0.0 { theme.sunken } else { theme.border_strong });
        let knob_on = if ts.border > 0.0 { theme.on_accent } else if theme.dark { theme.text } else { theme.raised };
        let knob_off = if ts.border > 0.0 { theme.text_dim } else { knob_on };
        let (track, knob) = {
            let mut ui = cx.ui.borrow_mut();
            let track = ui.new_box(BoxStyle { background: Some(off), border: ts.border, border_color: theme.border_strong, radius: ts.track_radius, ..BoxStyle::default() }, track_style);
            let knob_color = if on.get_untracked() { knob_on } else { knob_off };
            let shadow = ts.knob_shadow.then_some(theme.shadow_rest);
            let knob = ui.new_box(BoxStyle { background: Some(knob_color), radius: ts.knob_radius, shadow, ..BoxStyle::default() }, knob_style);
            ui.set_children(track, &[knob]);
            ui.set_cursor(track, CursorShape::Pointer);
            ui.set_on_click(track, Rc::new(RefCell::new(move || on.update(|o| *o = !*o))), reactive::Scope::current());
            (track, knob)
        };
        let hover = reactive::signal(false);
        cx.ui.borrow_mut().set_hover_signal(track, hover);
        let enabled = bind_enabled(cx, track, self.enabled);
        let (border_off, accent, tint) = (theme.border_strong, theme.accent, theme.hover);
        let fill = motion::animated(
            Prop::Dyn(Rc::new(move || {
                let base = if on.get() { accent } else { off };
                if hover.get() && enabled.get() { over(base, tint) } else { base }
            })),
            theme.motion.quick,
        );
        let travel = (ts.width - ts.knob - 2.0 * ts.inset).max(0.0);
        let slide = motion::animated(Prop::Dyn(Rc::new(move || if on.get() { travel } else { 0.0 })), theme.motion.standard);
        let ui = cx.ui.clone();
        reactive::effect(move || ui.borrow_mut().set_background(track, Some(fill.get())));
        if ts.border > 0.0 {
            let border = motion::animated(
                Prop::Dyn(Rc::new(move || if on.get() { accent } else { border_off })),
                theme.motion.quick,
            );
            let bw = ts.border;
            let ui = cx.ui.clone();
            reactive::effect(move || ui.borrow_mut().set_border(track, bw, border.get()));
        }
        if knob_on != knob_off {
            let thumb = motion::animated(
                Prop::Dyn(Rc::new(move || if on.get() { knob_on } else { knob_off })),
                theme.motion.quick,
            );
            let ui = cx.ui.clone();
            reactive::effect(move || ui.borrow_mut().set_background(knob, Some(thumb.get())));
        }
        let ui = cx.ui.clone();
        reactive::effect(move || ui.borrow_mut().set_offset(knob, (slide.get(), 0.0)));
        track
    }
}

// Segmented choices.

pub struct Segmented {
    options: Vec<String>,
    selected: Signal<usize>,
    enabled: Prop<bool>,
}

/// One of `options`, chosen by a click: `selected` (two-way) is its index. Every choice is as
/// wide as the widest; the pill under the chosen one slides to a new one (`standard`).
pub fn segmented(options: impl IntoIterator<Item = impl Into<String>>, selected: Signal<usize>) -> Segmented {
    Segmented { options: options.into_iter().map(Into::into).collect(), selected, enabled: Prop::Const(true) }
}

impl Segmented {
    pub fn enabled(mut self, on: impl IntoProp<bool>) -> Segmented {
        self.enabled = on.into_prop();
        self
    }
}

/// A choice's height; the track's padding.
const CHOICE: f32 = 28.0;
const PAD: f32 = space::XS;

impl View for Segmented {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let n = self.options.len();
        let selected = self.selected;
        let outer_radius = theme.radii.medium;
        let inner_radius = radius::inside(outer_radius, PAD);
        let track = cx.ui.borrow_mut().new_box(
            BoxStyle { background: Some(theme.sunken), border: theme.controls.border, border_color: theme.border, radius: outer_radius, ..BoxStyle::default() },
            Style { padding: taffy::Rect { left: lp(PAD), right: lp(PAD), top: lp(PAD), bottom: lp(PAD) }, flex_shrink: 0.0, ..Style::default() },
        );
        // The choices' row: what the pill is placed in, and a share of whose measured width it is.
        let inner = cx.ui.borrow_mut().new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Row, ..Style::default() });
        let share = 1.0 / n.max(1) as f32;
        let pill = cx.ui.borrow_mut().new_box(
            BoxStyle { background: Some(theme.raised), radius: inner_radius, shadow: Some(theme.shadow_rest), ..BoxStyle::default() },
            Style {
                position: Position::Absolute,
                inset: taffy::Rect { left: LengthPercentageAuto::length(0.0), top: LengthPercentageAuto::length(0.0), right: LengthPercentageAuto::auto(), bottom: LengthPercentageAuto::auto() },
                size: taffy::Size { width: Dimension::length(0.0), height: Dimension::length(CHOICE) },
                ..Style::default()
            },
        );
        let mut nodes = vec![pill];
        // The widest label sets every choice's width.
        let widths: Vec<Signal<(f32, f32)>> = (0..n).map(|_| reactive::signal((0.0, 0.0))).collect();
        let mut choices = Vec::with_capacity(n);
        for (i, label) in self.options.into_iter().enumerate() {
            let chosen = move || selected.get() == i;
            let color = motion::animated(Prop::Dyn(Rc::new({
                let (t, dim) = (theme.text, theme.text_dim);
                move || if chosen() { t } else { dim }
            })), theme.motion.quick);
            let label = text(label).size(theme.type_scale.small.size).color(move || color.get()).build(cx);
            let choice = cx.ui.borrow_mut().new_box(
                BoxStyle { radius: inner_radius, ..BoxStyle::default() },
                Style {
                    flex_grow: 1.0,
                    flex_basis: Dimension::length(0.0),
                    size: taffy::Size { width: Dimension::auto(), height: Dimension::length(CHOICE) },
                    padding: taffy::Rect { left: lp(space::M), right: lp(space::M), top: lp(0.0), bottom: lp(0.0) },
                    align_items: AlignItems::CENTER,
                    justify_content: JustifyContent::CENTER,
                    ..Style::default()
                },
            );
            let mut ui = cx.ui.borrow_mut();
            ui.set_children(choice, &[label]);
            ui.set_measure(label, widths[i]);
            ui.set_cursor(choice, CursorShape::Pointer);
            ui.set_on_click(choice, Rc::new(RefCell::new(move || selected.set(i))), reactive::Scope::current());
            nodes.push(choice);
            choices.push(choice);
        }
        {
            let mut ui = cx.ui.borrow_mut();
            ui.set_children(inner, &nodes);
            ui.set_children(track, &[inner]);
        }
        // Every choice as wide as the widest label and its padding: one more layout pass once the
        // labels are measured, none after.
        let ui = cx.ui.clone();
        reactive::effect(move || {
            let widest = widths.iter().map(|w| w.get().0).fold(0.0f32, f32::max);
            let w = ((widest + 2.0 * space::M) / 4.0).ceil() * 4.0;
            let mut ui = ui.borrow_mut();
            for &c in &choices {
                ui.update_style(c, |s| s.min_size.width = LengthPercentageAuto::length(w));
            }
        });
        // The pill: under the chosen choice, sliding by offset; none while nothing valid is chosen.
        let row_size = reactive::signal((0.0f32, 0.0f32));
        cx.ui.borrow_mut().set_measure(inner, row_size);
        let at = motion::animated(Prop::Dyn(Rc::new(move || selected.get().min(n.saturating_sub(1)) as f32)), theme.motion.standard);
        // Its width once the row is measured (a pass more then, none after).
        let ui = cx.ui.clone();
        reactive::effect(move || {
            let w = row_size.get().0 * share;
            ui.borrow_mut().update_style(pill, |s| s.size.width = Dimension::length(w));
        });
        let ui = cx.ui.clone();
        reactive::effect(move || {
            let x = at.get() * row_size.get().0 * share;
            let mut ui = ui.borrow_mut();
            ui.set_offset(pill, (x, 0.0));
            ui.set_visible(pill, selected.get() < n);
        });
        bind_enabled(cx, track, self.enabled);
        track
    }
}
