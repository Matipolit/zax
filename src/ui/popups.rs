//! Popups: subtrees shown above the window in surfaces of their own (`xdg_popup`), placed by the
//! compositor beside a view, their anchor. A popup is a layer that is no part of the window's
//! tree: its root is laid out at its content's size and painted into its own surface, which is
//! its card plus a margin for the card's shadow and slide. Its coordinates are the window's, as a
//! layer's are: where the card is comes from its anchor (or from where the compositor put it).
//!
//! A popup goes when it is dismissed (the compositor's `popup_done`, Escape on one that took the
//! keyboard, its anchor gone): its view is told, and closes it.

use super::{Ctx, NodeId, Placed, Ui};
use super::layers::LayerState;
use crate::damage::Region;
use crate::geom::{LRect, Rect};
use crate::reactive::Signal;

/// Which side of its anchor a popup opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Below,
    Above,
    Right,
    Left,
}

/// How a popup lines up with its anchor along that side: their starts, centres or ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

/// Where and how a popup opens: the side and alignment, the gap from the anchor (logical), whether
/// it takes the keyboard and closes on a click outside (`grab`: a menu), whether it takes the
/// pointer at all (a tooltip doesn't), the margin around its card for the card's shadow, and
/// whether its anchor is a point (a context menu's: flipped either way to stay on screen).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupSpec {
    pub side: Side,
    pub align: Align,
    pub gap: f32,
    pub grab: bool,
    pub input: bool,
    pub margin: f32,
    pub point: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PopupState {
    anchor: NodeId,
    spec: PopupSpec,
    /// Where the card is to be, from its anchor (window, logical, whole pixels); and where the
    /// compositor put it, once it said.
    asked: (i32, i32),
    configured: Option<(i32, i32)>,
    /// Told false when it is dismissed.
    open: Option<Signal<bool>>,
    dismissed: bool,
    /// The anchor's box as last seen (window, logical, whole pixels).
    anchor_rect: [i32; 4],
    /// Placed beside this byte of its anchor's text instead of its box.
    at: Option<Signal<usize>>,
    /// Placed at this point of its anchor (logical, from its top-left) instead.
    point: Option<Signal<(f32, f32)>>,
}

/// What the run loop needs to make a popup's surface and place it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupInfo {
    pub id: NodeId,
    /// The anchor's box, logical, in the window.
    pub anchor: [i32; 4],
    /// The card's size, logical.
    pub size: (i32, i32),
    /// Around the card, logical, on each side: the surface is this much larger.
    pub margin: i32,
    pub spec: PopupSpec,
}

impl Ui {
    /// Shows `root` (a node of no parent) as a popup beside `anchor`; `open` is told false when
    /// it is dismissed.
    pub fn open_popup(&mut self, root: NodeId, anchor: NodeId, spec: PopupSpec, open: Option<Signal<bool>>) {
        let popup = PopupState { anchor, spec, asked: (0, 0), configured: None, open, dismissed: false, anchor_rect: [0; 4], at: None, point: None };
        let n = self.node_mut(root);
        n.layer = Some(Box::new(LayerState { popup: Some(Box::new(popup)), ..LayerState::default() }));
        n.placed = false;
        n.content_dirty = true;
        self.popup_ids.push(root);
        self.update_shown(root, true);
        self.mark_dirty(root);
        self.layout_dirty = true;
    }

    /// Places a popup beside byte `at` of its anchor's text (a caret's box there), not beside its
    /// whole box: a field's suggestions beside the word they complete.
    pub fn set_popup_at(&mut self, root: NodeId, at: Option<Signal<usize>>) {
        if let Some(p) = self.popup_mut(root) {
            p.at = at;
        }
    }

    /// Places a popup at a point of its anchor (logical, from its top-left: where it was
    /// right-clicked), its card's corner there, not beside its box.
    pub fn set_popup_point(&mut self, root: NodeId, point: Option<Signal<(f32, f32)>>) {
        if let Some(p) = self.popup_mut(root) {
            p.point = point;
        }
    }

    /// What a popup is placed beside: its anchor's box, a place in its text, or a point of it;
    /// `None` if that doesn't show.
    fn anchor_place(&self, id: NodeId) -> Option<LRect> {
        let p = self.popup(id).unwrap();
        let shows = self.anchor_shown(p.anchor)?;
        if let Some(point) = p.point.filter(|s| s.is_alive()) {
            let (x, y) = point.get_untracked();
            let b = self.placed_of(p.anchor)?.bounds;
            let r = LRect::new(b.x + x, b.y + y, 1.0, 1.0);
            let inside = r.x >= shows.x && r.x < shows.x + shows.w && r.y >= shows.y && r.y < shows.y + shows.h;
            return inside.then_some(r);
        }
        let Some(at) = p.at.filter(|s| s.is_alive()) else { return Some(shows) };
        let Some(r) = self.position_of(p.anchor, at.get_untracked()) else { return Some(shows) };
        let r = LRect::new(r.x, r.y, r.w.max(1.0), r.h);
        let inside = r.x + r.w >= shows.x && r.x <= shows.x + shows.w && r.y + r.h > shows.y && r.y < shows.y + shows.h;
        inside.then_some(r)
    }

    /// The popups open, in the order they opened (the last on top).
    pub fn popups(&self) -> Vec<NodeId> {
        self.popup_ids.clone()
    }

    fn popup(&self, id: NodeId) -> Option<&PopupState> {
        self.get(id)?.layer.as_deref()?.popup.as_deref()
    }

    fn popup_mut(&mut self, id: NodeId) -> Option<&mut PopupState> {
        self.node_mut(id).layer.as_deref_mut()?.popup.as_deref_mut()
    }

    pub(super) fn is_popup(&self, id: NodeId) -> bool {
        self.popup(id).is_some()
    }

    /// Its card's place: where the compositor put it, else where its anchor asks.
    fn card_origin(&self, id: NodeId) -> (f32, f32) {
        let p = self.popup(id).unwrap();
        let (x, y) = p.configured.unwrap_or(p.asked);
        (x as f32, y as f32)
    }

    /// How a popup's root is placed: at its card's place, in a surface of its own whose origin is
    /// the margin above and left of it.
    pub(super) fn popup_ctx(&self, id: NodeId) -> Ctx {
        let o = self.card_origin(id);
        let m = self.popup(id).unwrap().spec.margin;
        Ctx { origin: o, surface: Some(id), surface_origin: (o.0 - m, o.1 - m), clip: None, alpha: 1.0, reach: None, zoom: 1.0 }
    }

    /// A popup's root where it is: its pixels are its own surface's, and the pointer reaches it
    /// only on its card.
    pub(super) fn placed_popup(&self, id: NodeId, bounds: LRect) -> Placed {
        let m = self.popup(id).unwrap().spec.margin;
        let so = (bounds.x - m, bounds.y - m);
        let reach = if self.node(id).shown { bounds } else { LRect::default() };
        Placed { bounds, local: bounds.translate(-so.0, -so.1), surface: Some(id), surface_origin: so, clip: None, alpha: 1.0, reach: Some(reach), zoom: 1.0 }
    }

    /// Lays out each popup at its content's size, beside its anchor (after the window's tree, so
    /// that anchors are where they are now).
    pub(super) fn lay_out_popups(&mut self) {
        for id in self.popup_ids.clone() {
            let t = self.node(id).taffy;
            let max = taffy::Size { width: taffy::AvailableSpace::MaxContent, height: taffy::AvailableSpace::MaxContent };
            self.compute_from(t, max);
            self.ask_popup_place(id);
            let ctx = self.popup_ctx(id);
            if self.node(id).dirty || self.node(id).content_dirty || !self.node(id).placed {
                self.place(id, ctx, ctx);
            }
        }
        self.update_popups();
    }

    /// Where its card is to be, from its anchor's box and its size.
    fn ask_popup_place(&mut self, id: NodeId) {
        let Some(a) = self.anchor_place(id) else { return };
        let layout = *self.taffy.layout(self.node(id).taffy).unwrap();
        let (w, h) = (layout.size.width.ceil(), layout.size.height.ceil());
        let rect = [a.x.round() as i32, a.y.round() as i32, a.w.round() as i32, a.h.round() as i32];
        let [ax, ay, aw, ah] = rect.map(|v| v as f32);
        let spec = self.popup(id).unwrap().spec;
        let along = |start: f32, len: f32, size: f32| match spec.align {
            Align::Start => start,
            Align::Center => start + ((len - size) / 2.0).round(),
            Align::End => start + len - size,
        };
        let g = spec.gap.round();
        let (x, y) = match spec.side {
            Side::Below => (along(ax, aw, w), ay + ah + g),
            Side::Above => (along(ax, aw, w), ay - g - h),
            Side::Right => (ax + aw + g, along(ay, ah, h)),
            Side::Left => (ax - g - w, along(ay, ah, h)),
        };
        let p = self.popup_mut(id).unwrap();
        p.asked = (x as i32, y as i32);
        p.anchor_rect = rect;
    }

    /// What shows of an anchor (within its scroll areas and the window), logical, in the window;
    /// `None` if nothing does.
    fn anchor_shown(&self, anchor: NodeId) -> Option<LRect> {
        let p = self.get(anchor).filter(|n| n.placed).and_then(|_| self.placed_of(anchor))?;
        let (w, h) = self.logical_size();
        let mut r = p.bounds.intersect(&LRect::new(0.0, 0.0, w, h));
        if let Some(reach) = p.reach {
            r = r.intersect(&reach);
        }
        (r.w > 0.0 && r.h > 0.0).then_some(r)
    }

    /// Each popup's surface state: its rectangle (card and margin), opacity, and whether its
    /// anchor is gone (it is dismissed).
    pub(super) fn update_popups(&mut self) {
        let scale = self.scale;
        for id in self.popup_ids.clone() {
            let anchor = self.popup(id).unwrap().anchor;
            let placed = self.get(anchor).is_some_and(|n| n.shown && n.placed);
            if !self.get(anchor).is_some_and(|n| n.shown) || (placed && self.anchor_place(id).is_none()) {
                // Gone, hidden, or scrolled out of view.
                self.popup_dismissed(id);
            } else if placed {
                self.ask_popup_place(id);
            }
            let layout = *self.taffy.layout(self.node(id).taffy).unwrap();
            let m = self.popup(id).unwrap().spec.margin;
            let (cx, cy) = self.card_origin(id);
            let rect = [(cx - m) as i32, (cy - m) as i32, (layout.size.width.ceil() + 2.0 * m) as i32, (layout.size.height.ceil() + 2.0 * m) as i32];
            let n = self.node_mut(id);
            let (alpha, shown) = (n.opacity, n.visible);
            let state = n.layer.as_deref_mut().unwrap();
            if state.rect != rect || state.alpha != alpha || state.shown != shown {
                if state.rect[2..] != rect[2..] {
                    state.damage.add(Rect::new(0, 0, (rect[2] as f32 * scale).ceil() as i32, (rect[3] as f32 * scale).ceil() as i32));
                }
                state.rect = rect;
                state.alpha = alpha;
                state.shown = shown;
                state.changed = true;
                self.raster_pending = true;
            }
        }
    }

    /// What the run loop needs to make and place a popup's surface.
    pub fn popup_info(&self, id: NodeId) -> Option<PopupInfo> {
        let p = self.popup(id)?;
        let state = self.node(id).layer.as_deref()?;
        let m = p.spec.margin as i32;
        Some(PopupInfo { id, anchor: p.anchor_rect, size: (state.rect[2] - 2 * m, state.rect[3] - 2 * m), margin: m, spec: p.spec })
    }

    /// The compositor put its card at `x`, `y` (window, logical): what's in it keeps its place in
    /// its surface, so nothing repaints.
    pub fn popup_configured(&mut self, id: NodeId, x: i32, y: i32) {
        if let Some(p) = self.get(id).is_some().then(|| self.popup_mut(id)).flatten()
            && p.configured != Some((x, y))
        {
            p.configured = Some((x, y));
            self.layers_dirty = true;
        }
    }

    /// It was dismissed (a click outside it, Escape, its anchor gone): its view is told.
    pub fn popup_dismissed(&mut self, id: NodeId) {
        if let Some(p) = self.get(id).is_some().then(|| self.popup_mut(id)).flatten()
            && !p.dismissed
        {
            p.dismissed = true;
            if let Some(open) = p.open {
                open.set(false);
            }
        }
    }

    /// Whether it was dismissed (and is closing, or to be made anew).
    pub fn popup_is_dismissed(&self, id: NodeId) -> bool {
        self.popup(id).is_none_or(|p| p.dismissed)
    }

    /// While a popup that takes the keyboard (a menu) is open, and the focus isn't in it, keys
    /// go to it alone: the key handlers of what it holds. The focus stays where it was, and so
    /// does a selection there (a context menu's Copy copies it).
    pub(crate) fn grab_keys(&self) -> Option<super::KeyHandlers> {
        let id = self.popup_ids.iter().rev().copied().find(|&id| self.popup(id).is_some_and(|p| p.spec.grab && !p.dismissed))?;
        if self.focused.is_some_and(|f| self.is_alive(f) && self.is_within(f, id)) {
            return None;
        }
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            let node = self.node(n);
            out.extend(node.on_key.iter().filter(|(_, s)| s.is_alive()).cloned());
            stack.extend(node.children.iter().rev());
        }
        Some(out)
    }

    /// A press outside the menus open (in the window, or in another popup): they close, and the
    /// press is theirs. Returns whether any did.
    pub(super) fn press_outside_menus(&mut self) -> bool {
        let inside = self.pointer_popup();
        let menus: Vec<NodeId> = self.popup_ids.iter().copied().filter(|&id| Some(id) != inside && self.popup(id).is_some_and(|p| p.spec.grab && !p.dismissed)).collect();
        for &id in &menus {
            self.popup_dismissed(id);
        }
        !menus.is_empty()
    }

    /// Dismisses the last popup that took the keyboard, if any is open.
    pub fn dismiss_grabbing_popup(&mut self) -> bool {
        let Some(id) = self.popup_ids.iter().rev().copied().find(|&id| self.popup(id).is_some_and(|p| p.spec.grab && !p.dismissed)) else { return false };
        self.popup_dismissed(id);
        true
    }

    /// Where its surface's top-left is, logical, in the window: pointer positions in it are
    /// relative to this.
    pub fn popup_origin(&self, id: NodeId) -> (f32, f32) {
        self.get(id).and_then(|n| n.layer.as_deref()).map_or((0.0, 0.0), |state| (state.rect[0] as f32, state.rect[1] as f32))
    }

    /// The pointer is in this popup's surface (`None`: the window's).
    pub fn set_pointer_surface(&mut self, surface: Option<NodeId>) {
        self.pointer_surface = surface.filter(|&s| self.is_popup(s));
    }

    pub(super) fn pointer_popup(&self) -> Option<NodeId> {
        self.pointer_surface.filter(|&s| self.get(s).is_some() && self.is_popup(s))
    }

    /// Every popup's whole buffer is to be drawn again.
    pub(super) fn damage_all_popups(&mut self) {
        let scale = self.scale;
        for id in self.popup_ids.clone() {
            let state = self.node_mut(id).layer.as_deref_mut().unwrap();
            state.damage = Region::from_rect(Rect::new(0, 0, (state.rect[2] as f32 * scale).ceil() as i32, (state.rect[3] as f32 * scale).ceil() as i32));
            state.changed = true;
        }
    }
}
