//! Picture nodes: an `ImageData` fitted in the node's box (`images::Fit`), its rounded corners
//! the node's radius. A picture paints only inside its box: its damage is the part of the box it
//! covers, and its subtree bounds are its box.
//!
//! Its box, unless given a size, is its natural size (a device pixel per image pixel) shrunk to
//! the width it is given and to its `max_width` and `max_height`, keeping its shape. A new
//! picture of the same size repaints it; of another size, lays it out again.

use super::{Kind, NodeId, Placed, Ui};
use crate::geom::Rect;
use crate::images::{Fit, ImageData, natural_box, place};
use crate::render::Instance;

/// A picture: its pixels and how it fills its box.
pub(super) struct ImageNode {
    pub(super) data: ImageData,
    pub(super) fit: Fit,
}

impl Ui {
    /// A picture, as large as its pixels unless shrunk (see the module's comment).
    pub fn new_image(&mut self, data: ImageData) -> NodeId {
        self.images.get_mut().hold(&data);
        // Kept at the start across its row or column, not stretched: its box is the picture's.
        let style = taffy::Style { align_self: Some(taffy::AlignSelf::START), ..taffy::Style::default() };
        self.insert(Kind::Image(ImageNode { data, fit: Fit::Contain }), style)
    }

    /// Another picture in it: repainted, or laid out again if its size differs.
    pub fn set_image(&mut self, id: NodeId, data: ImageData) {
        let Kind::Image(i) = &self.node(id).kind else { return };
        if i.data == data {
            return;
        }
        let resized = i.data.size() != data.size();
        let old = i.data.clone();
        let images = self.images.get_mut();
        images.hold(&data);
        images.unhold(&old);
        if resized {
            let before = self.own_damage(id);
            self.damage_own(before);
            if let Kind::Image(i) = &mut self.node_mut(id).kind {
                i.data = data;
            }
            self.layout_changed(id);
        } else {
            self.repaint(id, |ui| {
                if let Kind::Image(i) = &mut ui.node_mut(id).kind {
                    i.data = data;
                }
            });
        }
    }

    /// How it fills its box: a paint change (a viewer's zoom repaints its box, nothing more).
    pub fn set_fit(&mut self, id: NodeId, fit: Fit) {
        if matches!(&self.node(id).kind, Kind::Image(i) if i.fit != fit) {
            self.repaint(id, |ui| {
                if let Kind::Image(i) = &mut ui.node_mut(id).kind {
                    i.fit = fit;
                }
            });
        }
    }

    /// A picture's pixels, if it is one.
    pub fn image_of(&self, id: NodeId) -> Option<ImageData> {
        match &self.node(id).kind {
            Kind::Image(i) => Some(i.data.clone()),
            _ => None,
        }
    }

    /// Where its picture is drawn, placed as `p` says: its rectangle and the part of the picture
    /// it shows (see `images::place`), and its box, which cuts it (device pixels in its surface).
    ///
    /// Width and height are rounded from `p.local`'s size rather than independent edge snapping so
    /// the box's pixel dimensions stay invariant while scrolling (otherwise a 1 px oscillation in
    /// height under `Fit::Contain` makes wide images jump horizontally and vibrate every frame).
    pub(super) fn image_quad(&self, i: &ImageNode, p: &Placed) -> ([f32; 4], [f32; 4], Rect) {
        let x0 = (p.local.x * self.scale).round() as i32;
        let y0 = (p.local.y * self.scale).round() as i32;
        let w = (p.local.w * self.scale).round().max(0.0) as i32;
        let h = (p.local.h * self.scale).round().max(0.0) as i32;
        let b = Rect::new(x0, y0, w, h);
        let (rect, uv) = place(i.fit, i.data.size(), [b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32], p.zoom);
        (rect, uv, b)
    }

    /// The pixels its picture covers, placed as `p` says.
    pub(super) fn image_extent(&self, i: &ImageNode, p: &Placed) -> Rect {
        let (r, _, b) = self.image_quad(i, p);
        Rect { x0: r[0].floor() as i32, y0: r[1].floor() as i32, x1: r[2].ceil() as i32, y1: r[3].ceil() as i32 }.intersect(&b)
    }

    /// Its picture's quad, cut to its box, with `radius` (device pixels) at its corners.
    pub(super) fn image_instance(&self, i: &ImageNode, p: &Placed, radius: f32) -> Option<Instance> {
        let (rect, uv, b) = self.image_quad(i, p);
        if b.is_empty() || rect[2] <= rect[0] || rect[3] <= rect[1] {
            return None;
        }
        let slot = self.images.borrow_mut().slot_for(&i.data);
        let clip = match p.clip {
            Some(c) => c.intersect(&b),
            None => b,
        };
        Some(Instance::image(rect, uv, slot, radius).clipped(clip))
    }
}

/// Its box's size, logical, when Taffy asks: its natural size shrunk to what is known or given
/// of the box, and to its maximum sizes, keeping its shape.
pub(super) fn measure_image(i: &ImageNode, scale: f32, style: &taffy::Style, known: taffy::Size<Option<f32>>, available: taffy::Size<taffy::AvailableSpace>) -> taffy::Size<f32> {
    if let (Some(width), Some(height)) = (known.width, known.height) {
        return taffy::Size { width, height };
    }
    let length = |d: taffy::LengthPercentageAuto| (d.into_raw().tag() == taffy::CompactLength::LENGTH_TAG).then(|| d.into_raw().value());
    let given = match available.width {
        taffy::AvailableSpace::Definite(w) => Some(w),
        // At its narrowest it gives way to what is beside it.
        taffy::AvailableSpace::MinContent => Some(0.0),
        taffy::AvailableSpace::MaxContent => None,
    };
    let max_w = [known.width, given, length(style.max_size.width)].into_iter().flatten().reduce(f32::min);
    let max_h = [known.height, length(style.max_size.height)].into_iter().flatten().reduce(f32::min);
    let (w, h) = natural_box(i.data.size(), scale, (max_w, max_h));
    taffy::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) }
}
