//! Scroll areas in the tree: an axis or two of `Scroller` physics each, the scrollbars, and the
//! input that moves them.
//!
//! Nesting follows the browsers. A touchpad gesture attaches each axis, at its first push that
//! way, to the innermost area under the pointer that scrolls that axis and can still move in the
//! push's direction (else the innermost that scrolls it, which then meets its rubber band). It
//! stays attached until the fingers lift: an inner list at its end hands the next gesture to the
//! outer one, never the middle of one. The wheel chooses per notch.
//!
//! A scrollbar's thumb can be dragged; a click on its track glides a page toward the click. It
//! widens while the pointer is over it or drags it.

use std::time::Instant;

use super::{NodeId, Ui};
use crate::geom::LRect;
use crate::render::Instance;
use crate::scroll::Scroller;
use crate::ui::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    X,
    Y,
}

impl Axis {
    const BOTH: [Axis; 2] = [Axis::X, Axis::Y];

    fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
        }
    }
}

/// Which way a scroll area scrolls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Axes {
    pub x: bool,
    pub y: bool,
}

impl Axes {
    pub const VERTICAL: Axes = Axes { x: false, y: true };
    pub const HORIZONTAL: Axes = Axes { x: true, y: false };
    pub const BOTH: Axes = Axes { x: true, y: true };

    pub fn has(self, axis: Axis) -> bool {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
        }
    }
}

/// A scroll area's state, logical pixels.
#[derive(Clone, Debug, Default)]
pub(super) struct ScrollState {
    pub(super) axes: Axes,
    scrollers: [Scroller; 2],
    /// The size of what it holds, from the last layout pass.
    pub(super) content: (f32, f32),
    /// Scrollbars under the pointer or being dragged: drawn wider.
    hot: [bool; 2],
    /// Kept at its end as its content grows, while it rests there (a chat being written).
    pub(super) follow: bool,
    /// It is at its end: growing content keeps it there. Scrolling away stops that; coming back
    /// starts it again.
    pinned: bool,
    /// The offsets its content was last placed or painted at: where what it holds was on screen.
    pub(super) shown: (f32, f32),
    /// Told whether it is within half its height of its end (`ScrollControl::near_end`).
    pub(super) near_end: Option<crate::reactive::Signal<bool>>,
    /// Its own height, from the last layout pass; 0 until it was laid out.
    viewport: f32,
    /// Where its content was asked to show from before it was laid out (`scroll_to_y`).
    pending_y: Option<f32>,
    /// What it was asked to bring into view (`scroll_to_view`), and where: 0 its top at the
    /// view's top, 1 its bottom at the view's bottom, 0.5 centred. Kept until it is laid out where
    /// it was aimed at: a row far away had only an estimated place.
    pub(super) aim: Option<(NodeId, f32)>,
    /// Its scrollbars always as wide as when hot, over a faint track (`Scroll::tracked`).
    pub(super) tracked: bool,
}

impl ScrollState {
    pub(super) fn new(axes: Axes) -> ScrollState {
        ScrollState { axes, ..ScrollState::default() }
    }

    pub(super) fn scroller(&self, axis: Axis) -> &Scroller {
        &self.scrollers[axis.index()]
    }

    fn scroller_mut(&mut self, axis: Axis) -> &mut Scroller {
        &mut self.scrollers[axis.index()]
    }

    /// Where its content is shown from: the offsets of both axes.
    pub(super) fn offset(&self) -> (f32, f32) {
        (self.scrollers[0].position(), self.scrollers[1].position())
    }

    pub(super) fn animating(&self) -> bool {
        self.scrollers.iter().any(Scroller::animating)
    }

    /// After layout: its content's size and its own.
    pub(super) fn set_bounds(&mut self, content: (f32, f32), size: (f32, f32), scale: f32) {
        self.content = content;
        for axis in Axis::BOTH {
            let (c, s) = along(axis, content, size);
            let max = if self.axes.has(axis) { c - s } else { 0.0 };
            self.scroller_mut(axis).set_bounds(max, s, scale);
        }
        // Following: at the end, whatever the content did, unless the user is moving it (a
        // spring back from content that shrank is no reason to stop following).
        let follow = self.follow && self.pinned;
        let s = self.scroller_mut(Axis::Y);
        if follow && s.unattended() {
            let to_end = s.max() - s.position();
            s.jump(to_end);
        }
        self.viewport = size.1;
        if let Some(y) = self.pending_y.take() {
            let s = self.scroller_mut(Axis::Y);
            let d = y.clamp(0.0, s.max().max(0.0)) - s.position();
            s.jump(d);
            self.update_pinned();
        }
        self.tell_near_end();
    }

    /// Tells its `near_end` signal, if it has one, whether it is within half its height of its end:
    /// set only when that changes.
    fn tell_near_end(&self) {
        if let Some(near) = self.near_end {
            let s = self.scroller(Axis::Y);
            let now = s.max() - s.position() <= self.viewport / 2.0;
            if near.is_alive() && near.get_untracked() != now {
                near.set(now);
            }
        }
    }

    /// What it holds above what shows changed height by `dy`: its offset moves by as much, and
    /// what shows stays where it is.
    pub(super) fn shift(&mut self, dy: f32) {
        self.scroller_mut(Axis::Y).shift(dy);
    }

    /// Whether it is following its end now: growing content keeps it there.
    pub(super) fn following(&self) -> bool {
        self.follow && self.pinned
    }

    /// Whether it is at its end, for following it, after its motion changed.
    fn update_pinned(&mut self) {
        if self.follow {
            let s = self.scroller(Axis::Y);
            self.pinned = s.position() >= s.max() - 0.5;
        }
    }

    /// Its scrollbars, for an area at `b` (logical, in its surface) scaled by `zoom`, physical, in
    /// `colors` (at rest, and hovered or dragged): each one's track if it shows one, then its
    /// thumb.
    pub(super) fn thumbs(&self, b: LRect, zoom: f32, scale: f32, colors: (Color, Color)) -> Vec<Instance> {
        let mut out = Vec::new();
        for axis in Axis::BOTH {
            let Some((_, t)) = bar(b, zoom, self, axis) else { continue };
            let color = if self.hot[axis.index()] { colors.1 } else { colors.0 };
            let radius = t.w.min(t.h) * scale / 2.0;
            if self.tracked {
                // The track: the thumb's strip the whole way along, faint.
                let track = match axis {
                    Axis::Y => LRect::new(t.x, b.y, t.w, b.h - if overflows(self, LRect::new(0.0, 0.0, b.w / zoom, b.h / zoom), Axis::X) { BAR_ZONE * zoom } else { 0.0 }),
                    Axis::X => LRect::new(b.x, t.y, b.w - if overflows(self, LRect::new(0.0, 0.0, b.w / zoom, b.h / zoom), Axis::Y) { BAR_ZONE * zoom } else { 0.0 }, t.h),
                };
                let [r, g, bl, a] = colors.0;
                out.push(Instance::quad(track.snap(scale), [r, g, bl, a * 0.3], radius, 0.0));
            }
            out.push(Instance::quad(t.snap(scale), color, radius, 0.0));
        }
        out
    }
}

/// The scrollbars: thickness at rest and when hot, the gap from the edge, the shortest thumb,
/// the width of the strip that takes the pointer, and the colors.
const THUMB_WIDTH: f32 = 4.0;
const THUMB_WIDE: f32 = 8.0;
const THUMB_INSET: f32 = 2.0;
const THUMB_MIN: f32 = 24.0;
const BAR_ZONE: f32 = 12.0;
/// A click on the track glides this much of the viewport toward it; so does a notch of the wheel
/// with Ctrl or Shift.
const PAGE: f32 = 0.875;

/// The content's and the box's size along `axis`.
fn along(axis: Axis, content: (f32, f32), size: (f32, f32)) -> (f32, f32) {
    match axis {
        Axis::X => (content.0, size.0),
        Axis::Y => (content.1, size.1),
    }
}

fn overflows(state: &ScrollState, b: LRect, axis: Axis) -> bool {
    let (c, s) = along(axis, state.content, (b.w, b.h));
    state.axes.has(axis) && c - s > 0.5
}

/// The track (the strip that takes the pointer) and the thumb of `axis`, in box `b` (logical)
/// of an area scaled by `zoom`; `None` when it has nothing to scroll that way. Worked out at the
/// area's own size, where its content is measured, and drawn scaled.
fn bar(b: LRect, zoom: f32, state: &ScrollState, axis: Axis) -> Option<(LRect, LRect)> {
    let own = LRect::new(0.0, 0.0, b.w / zoom, b.h / zoom);
    let (track, thumb) = own_bar(own, state, axis)?;
    let place = |r: LRect| LRect::new(b.x + r.x * zoom, b.y + r.y * zoom, r.w * zoom, r.h * zoom);
    Some((place(track), place(thumb)))
}

fn own_bar(b: LRect, state: &ScrollState, axis: Axis) -> Option<(LRect, LRect)> {
    if !overflows(state, b, axis) {
        return None;
    }
    let (content, len) = along(axis, state.content, (b.w, b.h));
    let other = match axis {
        Axis::X => Axis::Y,
        Axis::Y => Axis::X,
    };
    // With both bars, each stops short of the corner the other runs into.
    let track_len = len - if overflows(state, b, other) { BAR_ZONE } else { 0.0 };
    let s = state.scroller(axis);
    let overflow = content - len;
    let thickness = if state.hot[axis.index()] || state.tracked { THUMB_WIDE } else { THUMB_WIDTH };
    // A tracked bar's thumb may be as short as a twentieth of its track, as Qt's.
    let shortest = if state.tracked { (track_len * 0.05).max(thickness * 2.0) } else { THUMB_MIN };
    // Stretched past an edge, the thumb shortens against it, as on iOS.
    let thumb_len = ((track_len * len / content).max(shortest) - s.overscroll().abs()).clamp(thickness * 2.0, track_len);
    let at = (track_len - thumb_len) * s.position().clamp(0.0, overflow) / overflow;
    Some(match axis {
        Axis::Y => (
            LRect::new(b.x + b.w - BAR_ZONE, b.y, BAR_ZONE, track_len),
            LRect::new(b.x + b.w - thickness - THUMB_INSET, b.y + at, thickness, thumb_len),
        ),
        Axis::X => (
            LRect::new(b.x, b.y + b.h - BAR_ZONE, track_len, BAR_ZONE),
            LRect::new(b.x + at, b.y + b.h - thickness - THUMB_INSET, thumb_len, thickness),
        ),
    })
}

fn coord(axis: Axis, x: f32, y: f32) -> f32 {
    match axis {
        Axis::X => x,
        Axis::Y => y,
    }
}

/// A scrollbar thumb being dragged: where along the thumb it was grabbed.
#[derive(Clone, Copy, Debug)]
pub(super) struct BarDrag {
    id: NodeId,
    axis: Axis,
    grab: f32,
}

/// A touchpad gesture: the area each axis is attached to, from its first push that way until
/// the fingers lift.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Gesture {
    on: [Option<NodeId>; 2],
}

/// Lays an area's content out for the axes it scrolls.
fn flow(layout: &mut taffy::Style, axes: Axes) {
    let overflow = |on: bool| if on { taffy::Overflow::Scroll } else { taffy::Overflow::Visible };
    layout.overflow = taffy::Point { x: overflow(axes.x), y: overflow(axes.y) };
    (layout.flex_direction, layout.align_items) = if axes.x {
        // Its content keeps its own width, as wide as it needs to be: along a row it takes its
        // max-content width (a column would fit it to the area's, wrapping its text).
        (taffy::FlexDirection::Row, taffy::AlignItems::START)
    } else {
        (taffy::FlexDirection::Column, <taffy::Style>::default().align_items)
    };
}

impl Ui {
    /// A scroll area: it shows its children clipped to its box, moved by its offsets along
    /// `axes`. Give it a size (or let it grow); its content keeps its own.
    pub fn new_scroll(&mut self, mut layout: taffy::Style, axes: Axes) -> NodeId {
        flow(&mut layout, axes);
        let id = self.insert(super::Kind::Box, layout);
        self.node_mut(id).scroll = Some(Box::new(ScrollState::new(axes)));
        id
    }

    /// Changes which way it scrolls: an axis given up goes back to its start.
    pub fn set_scroll_axes(&mut self, id: NodeId, axes: Axes) {
        let Some(state) = self.state_mut(id) else { return };
        for axis in Axis::BOTH {
            if !axes.has(axis) {
                let s = state.scroller_mut(axis);
                s.jump(-s.position());
            }
        }
        state.axes = axes;
        self.update_style(id, |s| flow(s, axes));
    }

    /// The nearest scroll area `id` is in that scrolls `axis`.
    pub(super) fn area_of(&self, id: NodeId, axis: Axis) -> Option<NodeId> {
        let mut at = self.node(id).parent;
        while let Some(a) = at {
            if self.node(a).scroll.as_deref().is_some_and(|s| s.axes.has(axis)) {
                return Some(a);
            }
            at = self.node(a).parent;
        }
        None
    }

    /// The area `id` scrolls up and down in, and how much of it shows at a time (logical), if not
    /// all of it does.
    pub(super) fn paged_in(&self, id: NodeId) -> Option<(NodeId, f32)> {
        let area = self.area_of(id, Axis::Y)?;
        let s = self.state(area)?;
        (s.content.1 - s.viewport > 0.5).then_some((area, s.viewport))
    }

    /// Tells `into` whether it is within half its height of its end.
    pub fn set_near_end_signal(&mut self, id: NodeId, into: crate::reactive::Signal<bool>) {
        if let Some(state) = self.state_mut(id) {
            state.near_end = Some(into);
            state.tell_near_end();
        }
    }

    /// Jumps to its end (and, following its end, follows it again); a motion under way stops.
    pub fn scroll_to_end(&mut self, id: NodeId) -> bool {
        let Some(state) = self.state(id) else { return false };
        let s = state.scroller(Axis::Y);
        let d = s.max() - s.position();
        self.scroll_axis_by(id, Axis::Y, d)
    }

    /// Jumps to its start.
    pub fn scroll_to_start(&mut self, id: NodeId) -> bool {
        let Some(state) = self.state(id) else { return false };
        let d = -state.scroller(Axis::Y).position();
        self.scroll_axis_by(id, Axis::Y, d)
    }

    /// Jumps so that its content's `y` (logical, from the content's top) is at the top of what
    /// shows, as far as the content goes. Asked before it was laid out, it goes there once it is.
    pub fn scroll_to_y(&mut self, id: NodeId, y: f32) -> bool {
        let Some(state) = self.state_mut(id) else { return false };
        if state.viewport <= 0.0 {
            state.pending_y = Some(y);
            self.mark_dirty(id);
            return false;
        }
        let s = state.scroller(Axis::Y);
        let d = y.clamp(0.0, s.max().max(0.0)) - s.position();
        self.scroll_axis_by(id, Axis::Y, d)
    }

    /// Brings `target` (inside it) into view, `align` saying where: 0 its top at the top of what
    /// shows, 1 its bottom at the bottom, 0.5 centred, as far as the content goes. A row of a list
    /// far from the view has only an estimated place: the next layout passes lay out the rows
    /// around it and aim again until it lands where asked. It stops following its end.
    pub fn scroll_to_view(&mut self, id: NodeId, target: NodeId, align: f32) -> bool {
        let Some(state) = self.state_mut(id) else { return false };
        state.aim = Some((target, align.clamp(0.0, 1.0)));
        state.pinned = false;
        if !self.aiming.contains(&id) {
            self.aiming.push(id);
        }
        self.mark_dirty(id);
        true
    }

    /// Scrolls area `id` the least that shows all of `target` (a highlighted row moved off the
    /// view); nothing if it shows already.
    pub fn scroll_into_view(&mut self, id: NodeId, target: NodeId) -> bool {
        let Some((y, h)) = self.place_in_area(id, target) else { return false };
        let Some(state) = self.state(id) else { return false };
        let (top, view) = (state.scroller(Axis::Y).position(), state.viewport);
        if view <= 0.0 {
            return false;
        }
        if y < top {
            self.scroll_to_view(id, target, 0.0)
        } else if y + h > top + view {
            self.scroll_to_view(id, target, 1.0)
        } else {
            false
        }
    }

    /// The `i`th row of the first list in scroll area `id` (searched depth first).
    pub fn list_row_in(&self, id: NodeId, i: usize) -> Option<NodeId> {
        let n = self.get(id)?;
        if n.list.is_some() {
            return n.children.get(i).copied();
        }
        n.children.iter().find_map(|&c| self.list_row_in(c, i))
    }

    /// Where `target` is in scroll area `area`'s content (logical), and how tall, from the last
    /// Taffy pass (a list's row by its place in the stack); `None` if it isn't inside it.
    fn place_in_area(&self, area: NodeId, target: NodeId) -> Option<(f32, f32)> {
        let t = self.get(target)?;
        let h = if t.wrapper.is_some() { t.row_h } else { self.taffy.layout(t.taffy).ok()?.size.height };
        let (mut y, mut cur) = (0.0, target);
        loop {
            let n = self.get(cur)?;
            let parent = n.parent?;
            y += self.taffy_loc(cur, self.taffy.layout(n.taffy).ok()?).1;
            if parent == area {
                return Some((y, h));
            }
            cur = parent;
        }
    }

    /// Takes the scroll areas aiming at something (`scroll_to_view`) to where it now is, after a
    /// Taffy pass: returns whether one moved, which may bring rows near the view that need laying
    /// out. One whose target is laid out where it aims is done.
    pub(super) fn apply_aims(&mut self) -> bool {
        let mut moved = false;
        for area in self.aiming.clone() {
            let aim = self.get(area).and_then(|n| n.scroll.as_deref()).and_then(|s| s.aim);
            let Some((target, align)) = aim else {
                self.aiming.retain(|&a| a != area);
                continue;
            };
            let Some((y, h)) = self.place_in_area(area, target) else {
                self.state_mut(area).unwrap().aim = None;
                self.aiming.retain(|&a| a != area);
                continue;
            };
            let layout = *self.taffy.layout(self.node(area).taffy).unwrap();
            let content = self.node(area).children.iter().fold(0.0f32, |acc, c| {
                let l = self.taffy.layout(self.node(*c).taffy).unwrap();
                acc.max(l.location.y + l.size.height)
            });
            let view = layout.size.height;
            let laid = self.get(target).is_some_and(|t| t.wrapper.is_none() || t.row_laid);
            let state = self.state_mut(area).unwrap();
            let s = state.scroller_mut(Axis::Y);
            s.set_bounds(content - view, view, 1.0);
            let want = (y - align * (view - h)).clamp(0.0, (content - view).max(0.0));
            let d = want - s.position();
            if d.abs() > 0.25 {
                s.jump(d);
                moved = true;
            } else if laid && view > 0.0 {
                state.aim = None;
                self.aiming.retain(|&a| a != area);
            }
        }
        moved
    }

    /// Its scrollbars always wide, over a faint track (`Scroll::tracked`).
    pub fn set_scroll_tracked(&mut self, id: NodeId, on: bool) {
        if let Some(state) = self.state_mut(id) {
            state.tracked = on;
        }
        self.mark_dirty(id);
    }

    /// Keeps it at its end as its content grows, while it is there; it starts there.
    pub fn set_follow_end(&mut self, id: NodeId, on: bool) {
        if let Some(state) = self.state_mut(id) {
            state.follow = on;
            state.pinned = on;
        }
    }

    fn state(&self, id: NodeId) -> Option<&ScrollState> {
        self.get(id)?.scroll.as_deref()
    }

    fn state_mut(&mut self, id: NodeId) -> Option<&mut ScrollState> {
        self.get(id)?;
        self.node_mut(id).scroll.as_deref_mut()
    }

    fn scroller_mut(&mut self, id: NodeId, axis: Axis) -> Option<&mut Scroller> {
        self.state_mut(id).filter(|s| s.axes.has(axis)).map(|s| s.scroller_mut(axis))
    }

    /// Jumps by `d` logical pixels along `axis` (down or right when positive), within its
    /// content, stopping any motion. Returns whether it moved. Nothing is laid out again.
    pub fn scroll_axis_by(&mut self, id: NodeId, axis: Axis, d: f32) -> bool {
        let Some(s) = self.scroller_mut(id, axis) else { return false };
        let moved = s.jump(d);
        self.track(id);
        if moved {
            self.scrolled(id);
        }
        moved
    }

    pub fn scroll_by(&mut self, id: NodeId, dy: f32) -> bool {
        self.scroll_axis_by(id, Axis::Y, dy)
    }

    pub fn scroll_offset(&self, id: NodeId) -> f32 {
        self.state(id).map_or(0.0, |s| s.scroller(Axis::Y).position())
    }

    pub fn scroll_offset_x(&self, id: NodeId) -> f32 {
        self.state(id).map_or(0.0, |s| s.scroller(Axis::X).position())
    }

    /// Jumps, along each axis, the innermost scroll area under a logical point that can move
    /// that way.
    pub fn scroll_at(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        let mut moved = false;
        for (axis, d) in [(Axis::X, dx), (Axis::Y, dy)] {
            if d != 0.0 {
                let areas = self.scroll_areas_at(x, y, axis);
                moved |= areas.into_iter().any(|id| self.scroll_axis_by(id, axis, d));
            }
        }
        moved
    }

    /// The scroll areas under a logical point that scroll `axis`, innermost first.
    fn scroll_areas_at(&self, x: f32, y: f32, axis: Axis) -> Vec<NodeId> {
        self.hits(x, y).into_iter().map(|(id, _)| id).filter(|&id| self.node(id).scroll.as_ref().is_some_and(|s| s.axes.has(axis))).collect()
    }

    /// Whether it can still move by `d` along `axis`.
    fn can_move(&self, id: NodeId, axis: Axis, d: f32) -> bool {
        let Some(s) = self.state(id).map(|s| s.scroller(axis)) else { return false };
        if d > 0.0 { s.position() < s.max() - 0.01 } else { s.position() > 0.01 }
    }

    /// Its content moved: what it shows is repainted, its scrollbars with it. Nothing is placed
    /// again: painting places its content from its offsets.
    pub(super) fn scrolled(&mut self, id: NodeId) {
        if let Some(state) = self.state_mut(id) {
            state.update_pinned();
            state.shown = state.offset();
            state.tell_near_end();
        }
        // Rows of a list in it may come near the view.
        self.bands_dirty = !self.lists.is_empty();
        if let Some(p) = self.placed_of(id) {
            self.damage_viewport(id, &p);
        }
        self.views_dirty = !self.watched.is_empty();
        // What comes into view may never have been drawn.
        self.raster_pending = true;
        if self.node(id).has_layers {
            self.layers_dirty = true;
        }
    }

    pub(super) fn track(&mut self, id: NodeId) {
        if let Some(state) = self.state_mut(id) {
            state.update_pinned();
        }
        let animating = self.state(id).is_some_and(ScrollState::animating);
        if animating && !self.animating.contains(&id) {
            self.animating.push(id);
        } else if !animating {
            self.animating.retain(|a| *a != id);
        }
    }

    /// Touchpad fingers push by `dx`, `dy` at `time` (the compositor's ms). Each axis attaches
    /// to an area at its first push that way (see the module's doc); past that area's edges the
    /// push meets the rubber band.
    pub fn scroll_finger(&mut self, x: f32, y: f32, dx: f32, dy: f32, time: u32) {
        for (axis, d) in [(Axis::X, dx), (Axis::Y, dy)] {
            if d == 0.0 {
                continue;
            }
            let attached = self.gesture.on[axis.index()].filter(|&id| self.is_alive(id));
            let target = attached.or_else(|| {
                let areas = self.scroll_areas_at(x, y, axis);
                areas.iter().copied().find(|&id| self.can_move(id, axis, d)).or(areas.first().copied())
            });
            let Some(id) = target else { continue };
            self.gesture.on[axis.index()] = Some(id);
            if let Some(s) = self.scroller_mut(id, axis) {
                s.drag(d, time);
                self.track(id);
                self.scrolled(id);
            }
        }
    }

    /// The fingers lift: what the gesture moved flings, or springs back if stretched.
    pub fn scroll_finger_end(&mut self, time: u32, now: Instant) {
        let gesture = std::mem::take(&mut self.gesture);
        for axis in Axis::BOTH {
            if let Some(id) = gesture.on[axis.index()]
                && let Some(s) = self.scroller_mut(id, axis)
            {
                s.release(time, now);
                self.track(id);
            }
        }
    }

    /// A wheel's `dx`, `dy`: along each axis, the innermost scroll area under the point that can
    /// move that way glides.
    pub fn scroll_wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32, now: Instant) -> bool {
        self.wheel_by(x, y, dx, dy, false, now)
    }

    /// A wheel's notches turned with Ctrl or Shift held: a page each (of the area it moves,
    /// as a click on its track glides), as Qt's scroll areas do.
    pub fn scroll_wheel_pages(&mut self, x: f32, y: f32, nx: f32, ny: f32, now: Instant) -> bool {
        self.wheel_by(x, y, nx, ny, true, now)
    }

    fn wheel_by(&mut self, x: f32, y: f32, dx: f32, dy: f32, pages: bool, now: Instant) -> bool {
        let mut moved = false;
        for (axis, d) in [(Axis::X, dx), (Axis::Y, dy)] {
            if d == 0.0 {
                continue;
            }
            for id in self.scroll_areas_at(x, y, axis) {
                let d = if pages {
                    let b = self.bounds(id);
                    d * coord(axis, b.w, b.h) / self.zoom_of(id, b) * PAGE
                } else {
                    d
                };
                if self.scroller_mut(id, axis).is_some_and(|s| s.wheel(d, now)) {
                    self.track(id);
                    moved = true;
                    break;
                }
            }
        }
        moved
    }

    /// Fingers touch the touchpad: whatever coasts or bounces stops where it shows.
    pub fn scroll_hold(&mut self, now: Instant) {
        for id in std::mem::take(&mut self.animating) {
            if let Some(state) = self.state_mut(id) {
                for axis in Axis::BOTH {
                    state.scroller_mut(axis).hold(now);
                }
                self.held.push(id);
                self.scrolled(id);
            }
        }
    }

    /// The fingers lift without having scrolled: what was caught stretched springs back.
    pub fn scroll_hold_end(&mut self, now: Instant) {
        for id in std::mem::take(&mut self.held) {
            if self.gesture.on.contains(&Some(id)) {
                continue;
            }
            if let Some(state) = self.state_mut(id) {
                for axis in Axis::BOTH {
                    state.scroller_mut(axis).hold_end(now);
                }
                self.track(id);
            }
        }
    }

    /// Whether any scroll area moves on its own: frames are wanted until none does.
    pub fn animating(&self) -> bool {
        !self.animating.is_empty() || self.edge_scrolling()
    }

    /// Moves what animates to where it is at `now`; those that come to rest stop asking.
    pub fn tick(&mut self, now: Instant) {
        for id in self.animating.clone() {
            let Some(state) = self.state_mut(id) else {
                self.animating.retain(|a| *a != id);
                continue;
            };
            let mut moved = false;
            for axis in Axis::BOTH {
                moved |= state.scroller_mut(axis).tick(now);
            }
            if moved {
                self.scrolled(id);
            }
            self.track(id);
        }
        self.tick_edge(now);
    }

    pub(super) fn forget_scroll_area(&mut self, id: NodeId) {
        self.animating.retain(|a| *a != id);
        self.held.retain(|a| *a != id);
        for on in &mut self.gesture.on {
            if *on == Some(id) {
                *on = None;
            }
        }
        if self.bar_drag.is_some_and(|d| d.id == id) {
            self.bar_drag = None;
        }
        if self.bar_hover.is_some_and(|(h, _)| h == id) {
            self.bar_hover = None;
        }
    }

    // Scrollbars.

    /// How much an area placed at `b` is scaled: its box against its own size.
    fn zoom_of(&self, id: NodeId, b: LRect) -> f32 {
        let w = self.node(id).size.0;
        if w > 0.0 { b.w / w } else { 1.0 }
    }

    /// The scrollbar under a logical point: its area, its axis, and whether the point is on the
    /// thumb (rather than the rest of the track).
    fn bar_at(&self, x: f32, y: f32) -> Option<(NodeId, Axis, bool)> {
        for (id, bounds) in self.hits(x, y) {
            let Some(state) = self.node(id).scroll.as_deref() else { continue };
            let zoom = self.zoom_of(id, bounds);
            for axis in Axis::BOTH {
                if let Some((track, thumb)) = bar(bounds, zoom, state, axis)
                    && track.contains(x, y)
                {
                    let p = coord(axis, x, y);
                    let (start, len) = match axis {
                        Axis::X => (thumb.x, thumb.w),
                        Axis::Y => (thumb.y, thumb.h),
                    };
                    return Some((id, axis, p >= start && p < start + len));
                }
            }
        }
        None
    }

    fn set_bar_hot(&mut self, id: NodeId, axis: Axis, hot: bool) {
        if self.state(id).is_some_and(|s| s.hot[axis.index()] != hot) {
            self.repaint(id, |ui| {
                if let Some(state) = ui.state_mut(id) {
                    state.hot[axis.index()] = hot;
                }
            });
        }
    }

    /// A press on a scrollbar: the thumb is grabbed, or the track glides a page toward the
    /// press. Returns whether it was on one (and so goes to nothing under it).
    pub(super) fn press_bar(&mut self, x: f32, y: f32, now: Instant) -> bool {
        let Some((id, axis, on_thumb)) = self.bar_at(x, y) else { return false };
        let b = self.bounds(id);
        let zoom = self.zoom_of(id, b);
        let Some((_, thumb)) = self.state(id).and_then(|s| bar(b, zoom, s, axis)) else { return false };
        let thumb_start = coord(axis, thumb.x, thumb.y);
        if on_thumb {
            if let Some(s) = self.scroller_mut(id, axis) {
                let at = s.position().clamp(0.0, s.max());
                s.jump(at - s.position());
            }
            self.track(id);
            self.bar_drag = Some(BarDrag { id, axis, grab: coord(axis, x, y) - thumb_start });
            self.set_bar_hot(id, axis, true);
        } else {
            let viewport = coord(axis, b.w, b.h) / zoom;
            let toward = if coord(axis, x, y) < thumb_start { -1.0 } else { 1.0 };
            if self.scroller_mut(id, axis).is_some_and(|s| s.wheel(toward * viewport * PAGE, now)) {
                self.track(id);
            }
        }
        true
    }

    /// The pointer moved: a grabbed thumb follows it; a scrollbar under it widens.
    pub(super) fn move_bar(&mut self, x: f32, y: f32) -> bool {
        if let Some(BarDrag { id, axis, grab }) = self.bar_drag {
            let b = self.bounds(id);
            let zoom = self.zoom_of(id, b);
            let Some(state) = self.state(id) else { return true };
            let Some((track, thumb)) = bar(b, zoom, state, axis) else { return true };
            let (track_start, track_len) = match axis {
                Axis::X => (track.x, track.w),
                Axis::Y => (track.y, track.h),
            };
            let thumb_len = coord(axis, thumb.w, thumb.h);
            let (content, len) = along(axis, state.content, (b.w / zoom, b.h / zoom));
            let room = (track_len - thumb_len).max(1.0);
            let target = (coord(axis, x, y) - grab - track_start) / room * (content - len);
            if let Some(s) = self.scroller_mut(id, axis) {
                let target = target.clamp(0.0, s.max());
                if s.jump(target - s.position()) {
                    self.scrolled(id);
                }
            }
            return true;
        }
        let over = self.bar_at(x, y).map(|(id, axis, _)| (id, axis));
        if over != self.bar_hover {
            if let Some((id, axis)) = self.bar_hover.take() {
                self.set_bar_hot(id, axis, false);
            }
            if let Some((id, axis)) = over {
                self.set_bar_hot(id, axis, true);
            }
            self.bar_hover = over;
        }
        over.is_some()
    }

    /// The button released: a grabbed thumb is let go. Returns whether one was.
    pub(super) fn release_bar(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = self.bar_drag.take() else { return false };
        let still_over = self.bar_at(x, y).is_some_and(|(id, axis, _)| (id, axis) == (drag.id, drag.axis));
        if !still_over {
            self.set_bar_hot(drag.id, drag.axis, false);
            self.bar_hover = None;
        } else {
            self.bar_hover = Some((drag.id, drag.axis));
        }
        true
    }

    pub(super) fn leave_bar(&mut self) {
        if self.bar_drag.is_none()
            && let Some((id, axis)) = self.bar_hover.take()
        {
            self.set_bar_hot(id, axis, false);
        }
    }
}

/// A selection being dragged past its scroll area's top or bottom: the area scrolls toward the
/// pointer, faster the further out (half the distance a frame, 40 px at most, as Kapelle's),
/// and the selection follows. It wants frames only while the area can move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct EdgeScroll {
    area: NodeId,
    /// The pointer, logical, in the window; and how far past the area's edge (negative: above).
    pointer: (f32, f32),
    out: f32,
    last: Option<Instant>,
    /// The area can't move further that way: nothing to wait for until the pointer moves.
    stalled: bool,
}

/// At most this far a frame (of 16 ms), logical pixels.
const EDGE_STEP: f32 = 40.0;

impl Ui {
    /// The nearest scroll area around `id` that scrolls vertically, and what of it shows.
    fn vertical_area(&self, id: NodeId) -> Option<(NodeId, LRect)> {
        let mut at = self.node(id).parent;
        while let Some(a) = at {
            let n = self.node(a);
            if n.scroll.as_deref().is_some_and(|s| s.axes.y) {
                let p = self.placed_of(a)?;
                let shows = p.reach.map_or(p.bounds, |r| p.bounds.intersect(&r));
                return Some((a, shows));
            }
            at = n.parent;
        }
        None
    }

    /// The pointer is at `x`, `y` with a selection in `id` held: past its area's top or bottom,
    /// the area is to scroll; inside, it stops.
    pub(super) fn edge_scroll_at(&mut self, id: NodeId, x: f32, y: f32) {
        // A one-line field has no lines to bring into view: the area around it stays.
        let one_line = self.edit_state(id).is_some_and(|e| e.mode == super::EditMode::Edit { multiline: false });
        let Some((area, shows)) = self.vertical_area(id).filter(|_| !one_line) else {
            self.edge = None;
            return;
        };
        let out = if y < shows.y { y - shows.y } else if y > shows.y + shows.h { y - (shows.y + shows.h) } else { 0.0 };
        if out == 0.0 {
            self.edge = None;
            return;
        }
        let last = self.edge.filter(|e| e.area == area).and_then(|e| e.last);
        self.edge = Some(EdgeScroll { area, pointer: (x, y), out, last, stalled: false });
    }

    /// Whether a held selection is scrolling its area.
    pub(super) fn edge_scrolling(&self) -> bool {
        self.edge.is_some_and(|e| !e.stalled)
    }

    /// The area under a held selection moves on by `now`, and the selection follows the pointer
    /// over what came into view.
    pub(super) fn tick_edge(&mut self, now: Instant) {
        let Some(e) = self.edge.filter(|e| !e.stalled) else { return };
        let held = self.pressed.is_some_and(|p| self.is_alive(p) && self.edit_state(p).is_some_and(|s| s.dragging));
        if !self.is_alive(e.area) || !held {
            self.edge = None;
            return;
        }
        let ms = e.last.map_or(16.0, |l| now.saturating_duration_since(l).as_secs_f32() * 1000.0).min(100.0);
        let step = (e.out / 2.0).clamp(-EDGE_STEP, EDGE_STEP) * ms / 16.0;
        let moved = self.scroll_axis_by(e.area, Axis::Y, step);
        if let Some(edge) = self.edge.as_mut() {
            // Stalled, it starts again a frame at a time, not by all the time it waited.
            edge.last = moved.then_some(now);
            edge.stalled = !moved;
        }
        if moved {
            let (x, y) = e.pointer;
            self.edit_drag(x, y);
        }
    }
}
