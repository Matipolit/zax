//! Layers: subtrees that paint into a surface of their own (a Wayland subsurface), which the
//! compositor places, fades and crops. Moving or fading a layer's root then changes only its
//! state here (position, alpha, crop), never its pixels: what's inside keeps its place within the
//! layer, so nothing in it is repainted.
//!
//! A layer's rectangle is in whole logical pixels, as Wayland places subsurfaces: its root's
//! offset is rounded to them. Its opacity, combined with that of its ancestors, goes to the
//! compositor; inside it, opacity starts again at 1. A scroll area around it crops it.

use super::{NodeId, Ui};
use crate::damage::Region;
use crate::geom::{LRect, Rect};

/// A layer's state, as the compositor is to apply it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct LayerState {
    /// Logical pixels, in the window: x, y, width, height.
    pub(super) rect: [i32; 4],
    pub(super) alpha: f32,
    /// What of it shows, logical, in the window: its rect within the scroll areas around it.
    pub(super) visible: Option<LRect>,
    pub(super) shown: bool,
    /// Its own damage, physical pixels, in the layer.
    pub(super) damage: Region,
    /// The rect, alpha, crop or visibility changed since the run loop last looked.
    pub(super) changed: bool,
    /// Set when it is a popup's root: its surface is the compositor's to place.
    pub(super) popup: Option<Box<super::popups::PopupState>>,
}

/// What the run loop needs to show a layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerInfo {
    pub id: NodeId,
    /// Its buffer's size, physical pixels.
    pub buffer: (u32, u32),
    /// Where to place it in the window, and how large to show it, logical pixels.
    pub position: (i32, i32),
    pub size: (i32, i32),
    /// The part of its buffer shown, physical pixels (x, y, w, h); `None`: all of it.
    pub source: Option<(f64, f64, f64, f64)>,
    /// 0 when hidden or cropped away entirely.
    pub alpha: f32,
}

impl Ui {
    /// Makes it a layer (before it is first laid out).
    pub fn set_layer(&mut self, id: NodeId, on: bool) {
        let node = self.node_mut(id);
        if node.layer.is_some() == on {
            return;
        }
        node.layer = on.then(Default::default);
        node.content_dirty = true;
        // Placed anew: into its own surface, or back into its parent's.
        node.placed = false;
        if on {
            self.layer_ids.push(id);
        } else {
            self.layer_ids.retain(|l| *l != id);
        }
        self.mark_dirty(id);
        self.layers_dirty = true;
    }

    /// The layers in the window's tree, in the order they stack (bottom first: paint order).
    pub fn layers(&self) -> Vec<NodeId> {
        if self.layer_ids.is_empty() {
            return Vec::new();
        }
        let mut keyed: Vec<(Vec<usize>, NodeId)> = self.layer_ids.iter().filter_map(|&id| self.tree_path(id).map(|p| (p, id))).collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        keyed.into_iter().map(|(_, id)| id).collect()
    }

    /// Its place in the tree: each ancestor's index among its siblings, from the root down;
    /// `None` if it isn't in the window's tree.
    fn tree_path(&self, id: NodeId) -> Option<Vec<usize>> {
        let mut path = Vec::new();
        let mut cur = id;
        while let Some(p) = self.node(cur).parent {
            path.push(self.node(p).children.iter().position(|c| *c == cur)?);
            cur = p;
        }
        (Some(cur) == self.root).then(|| {
            path.reverse();
            path
        })
    }

    /// Works out each layer's rectangle, opacity and crop from where it is now; a layer whose size
    /// changed is drawn whole.
    pub(super) fn update_layers(&mut self) {
        self.layers_dirty = false;
        let scale = self.scale;
        let (ww, wh) = self.logical_size();
        let window = LRect::new(0.0, 0.0, ww, wh);
        for id in self.layer_ids.clone() {
            if !self.node(id).placed {
                continue;
            }
            let Some(ctx) = self.ctx_of(id) else { continue };
            let b = self.placed(id, &ctx).bounds;
            let rect = [b.x.round() as i32, b.y.round() as i32, b.w.ceil() as i32, b.h.ceil() as i32];
            // What shows of it: within the scroll areas around it, and within the window (the
            // compositor doesn't clip a subsurface to its window: outside, it would show on the
            // desktop).
            let around = ctx.clip.map_or(window, |c| LRect::new(c.x0 as f32 / scale + ctx.surface_origin.0, c.y0 as f32 / scale + ctx.surface_origin.1, c.width() as f32 / scale, c.height() as f32 / scale));
            let r = LRect::new(rect[0] as f32, rect[1] as f32, rect[2] as f32, rect[3] as f32);
            let visible = Some(around.intersect(&window).intersect(&r));
            let node = self.node_mut(id);
            let (alpha, shown) = (ctx.alpha * node.opacity, node.shown);
            let state = node.layer.as_deref_mut().unwrap();
            if state.rect != rect || state.alpha != alpha || state.visible != visible || state.shown != shown {
                if state.rect[2..] != rect[2..] {
                    // A new size: a new buffer, drawn whole.
                    state.damage.add(Rect::new(0, 0, (rect[2] as f32 * scale).ceil() as i32, (rect[3] as f32 * scale).ceil() as i32));
                }
                *state = LayerState { rect, alpha, visible, shown, damage: std::mem::take(&mut state.damage), changed: true, popup: None };
                // Moved or shown, it may bring text into view that was never drawn.
                self.raster_pending = true;
            }
        }
    }

    /// Layers removed since the last call: their surfaces are to go.
    pub fn take_removed_layers(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.removed_layers)
    }

    pub fn layer_info(&self, id: NodeId) -> Option<LayerInfo> {
        let state = self.get(id)?.layer.as_deref()?;
        let [x, y, w, h] = state.rect;
        let scale = self.scale;
        let buffer = (((w.max(1) as f32) * scale).round() as u32, ((h.max(1) as f32) * scale).round() as u32);
        let full = LRect::new(x as f32, y as f32, w as f32, h as f32);
        let visible = state.visible.unwrap_or(full);
        // Whole logical pixels: what shows of it, rounded inward.
        let (vx0, vy0) = (visible.x.ceil(), visible.y.ceil());
        let (vx1, vy1) = ((visible.x + visible.w).floor(), (visible.y + visible.h).floor());
        let shown = state.shown && state.alpha > 0.0 && vx1 > vx0 && vy1 > vy0 && w > 0 && h > 0;
        let cropped = (vx0, vy0, vx1, vy1) != (full.x, full.y, full.x + full.w, full.y + full.h);
        Some(LayerInfo {
            id,
            buffer,
            position: if cropped && shown { (vx0 as i32, vy0 as i32) } else { (x, y) },
            size: if cropped && shown { ((vx1 - vx0) as i32, (vy1 - vy0) as i32) } else { (w.max(1), h.max(1)) },
            source: (cropped && shown).then_some((((vx0 - full.x) * scale) as f64, ((vy0 - full.y) * scale) as f64, ((vx1 - vx0) * scale) as f64, ((vy1 - vy0) * scale) as f64)),
            alpha: if shown { state.alpha } else { 0.0 },
        })
    }

    /// Its damage since the last call, within its buffer.
    pub fn take_layer_damage(&mut self, id: NodeId) -> Region {
        let Some(info) = self.layer_info(id) else { return Region::new() };
        let Some(state) = self.node_mut(id).layer.as_deref_mut() else { return Region::new() };
        let mut d = std::mem::take(&mut state.damage);
        d.clip(Rect::new(0, 0, info.buffer.0 as i32, info.buffer.1 as i32));
        d
    }

    /// Whether its rect, alpha, crop or visibility changed since the last call.
    pub fn take_layer_changed(&mut self, id: NodeId) -> bool {
        self.get(id).is_some() && self.node_mut(id).layer.as_deref_mut().is_some_and(|s| std::mem::take(&mut s.changed))
    }

    /// Whether it has damage or a changed state waiting.
    pub fn layer_pending(&self, id: NodeId) -> bool {
        self.get(id).and_then(|n| n.layer.as_deref()).is_some_and(|s| s.changed || !s.damage.is_empty())
    }

    /// Its whole buffer is to be drawn again (a new swapchain).
    pub fn damage_layer_all(&mut self, id: NodeId) {
        let Some(info) = self.layer_info(id) else { return };
        if let Some(state) = self.node_mut(id).layer.as_deref_mut() {
            state.damage.clear();
            state.damage.add(Rect::new(0, 0, info.buffer.0 as i32, info.buffer.1 as i32));
        }
    }

    /// Every layer's whole buffer is to be drawn again (after a new scale or size).
    pub(super) fn damage_all_layers(&mut self) {
        for id in self.layers() {
            let info = self.layer_info(id).unwrap();
            let state = self.node_mut(id).layer.as_deref_mut().unwrap();
            state.damage.clear();
            state.damage.add(Rect::new(0, 0, info.buffer.0 as i32, info.buffer.1 as i32));
            state.changed = true;
        }
    }
}
