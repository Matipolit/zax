//! Damage: which pixels changed, kept as a few rectangles, and what each swapchain image still
//! lacks of what changed since it was last drawn into (its "buffer age", tracked here instead
//! of asked of the driver).

use crate::geom::Rect;

/// At most this many rectangles in a region: each is one scissor, one draw pass over the
/// primitives under it, and one `VkRectLayerKHR`. Past it, the two whose union grows least are
/// merged.
pub const MAX_RECTS: usize = 4;

/// How many frames back an image's missing damage is known. An image older than that is drawn
/// whole (as Firefox learned: ages beyond what was planned for happen).
pub const MAX_AGE: usize = 8;

/// A set of non-overlapping-ish rectangles; overlapping ones are merged as they come.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region {
    rects: Vec<Rect>,
}

impl Region {
    pub fn new() -> Region {
        Region { rects: Vec::new() }
    }

    pub fn from_rect(r: Rect) -> Region {
        let mut region = Region::new();
        region.add(r);
        region
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn clear(&mut self) {
        self.rects.clear();
    }

    pub fn bbox(&self) -> Rect {
        self.rects.iter().fold(Rect::EMPTY, |acc, r| acc.union(r))
    }

    /// Pixels covered, counting overlaps once only when merged (they are, on `add`).
    pub fn area(&self) -> i64 {
        self.rects.iter().map(Rect::area).sum()
    }

    pub fn add(&mut self, r: Rect) {
        if r.is_empty() {
            return;
        }
        let mut r = r;
        // Swallow every rectangle it touches, repeatedly: the union may reach further ones.
        loop {
            let before = self.rects.len();
            self.rects.retain(|o| {
                if o.intersects(&r) {
                    r = r.union(o);
                    false
                } else {
                    true
                }
            });
            if self.rects.len() == before {
                break;
            }
        }
        self.rects.push(r);
        while self.rects.len() > MAX_RECTS {
            self.merge_cheapest();
        }
    }

    pub fn add_region(&mut self, other: &Region) {
        for r in &other.rects {
            self.add(*r);
        }
    }

    /// Only what lies within `bounds`.
    pub fn clip(&mut self, bounds: Rect) {
        let rects = std::mem::take(&mut self.rects);
        for r in rects {
            self.add(r.intersect(&bounds));
        }
    }

    fn merge_cheapest(&mut self) {
        let mut best = (0, 1, i64::MAX);
        for i in 0..self.rects.len() {
            for j in i + 1..self.rects.len() {
                let (a, b) = (self.rects[i], self.rects[j]);
                let growth = a.union(&b).area() - a.area() - b.area();
                if growth < best.2 {
                    best = (i, j, growth);
                }
            }
        }
        let b = self.rects.swap_remove(best.1);
        let a = self.rects.swap_remove(best.0);
        self.add(a.union(&b));
    }
}

/// The damage of the last frames, and which frame each swapchain image last received.
#[derive(Debug)]
pub struct DamageHistory {
    /// Frame `frame` (the latest) first: `frames[k]` is the damage of frame `frame - k`.
    frames: Vec<Region>,
    /// The frame each image was last drawn for; `None`: never, or lost (after a resize).
    image_frame: Vec<Option<u64>>,
    frame: u64,
}

impl DamageHistory {
    pub fn new(image_count: usize) -> DamageHistory {
        DamageHistory { frames: Vec::new(), image_frame: vec![None; image_count], frame: 0 }
    }

    /// Every image's content is lost: after the swapchain is made again.
    pub fn reset(&mut self, image_count: usize) {
        self.frames.clear();
        self.image_frame = vec![None; image_count];
    }

    /// How many frames old `image` is: 0 when its content can't be used.
    pub fn age(&self, image: usize) -> u64 {
        match self.image_frame.get(image).copied().flatten() {
            Some(f) => self.frame + 1 - f,
            None => 0,
        }
    }

    /// What must be drawn into `image` for the next frame, whose own damage is `damage`;
    /// `None`: all of it. Then records the frame.
    pub fn begin(&mut self, image: usize, damage: &Region) -> Option<Region> {
        let age = self.age(image) as usize;
        let mut repaint = Some(damage.clone());
        // Age 1: the image holds the frame just before, so only this frame's damage is missing.
        // Age n: it also lacks the damage of the n-1 frames since.
        if age == 0 || age - 1 > self.frames.len() || age > MAX_AGE {
            repaint = None;
        } else if let Some(r) = repaint.as_mut() {
            for older in &self.frames[..age - 1] {
                r.add_region(older);
            }
        }
        self.frame += 1;
        self.frames.insert(0, damage.clone());
        self.frames.truncate(MAX_AGE);
        if let Some(slot) = self.image_frame.get_mut(image) {
            *slot = Some(self.frame);
        }
        repaint
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn overlapping_rects_merge() {
        let mut region = Region::new();
        region.add(r(0, 0, 10, 10));
        region.add(r(5, 5, 10, 10));
        assert_eq!(region.rects(), &[r(0, 0, 15, 15)]);
    }

    #[test]
    fn a_union_that_reaches_a_third_rect_takes_it_too() {
        let mut region = Region::new();
        region.add(r(0, 0, 10, 10));
        region.add(r(20, 0, 10, 10));
        region.add(r(5, 0, 20, 2));
        assert_eq!(region.rects(), &[r(0, 0, 30, 10)]);
    }

    #[test]
    fn distant_rects_stay_apart_up_to_the_cap() {
        let mut region = Region::new();
        for i in 0..MAX_RECTS as i32 {
            region.add(r(i * 100, 0, 10, 10));
        }
        assert_eq!(region.rects().len(), MAX_RECTS);
        region.add(r(1000, 1000, 10, 10));
        assert_eq!(region.rects().len(), MAX_RECTS);
        // Everything is still covered.
        for i in 0..MAX_RECTS as i32 {
            assert!(region.rects().iter().any(|o| o.intersect(&r(i * 100, 0, 10, 10)) == r(i * 100, 0, 10, 10)));
        }
    }

    #[test]
    fn clip_drops_what_is_outside() {
        let mut region = Region::from_rect(r(-5, -5, 10, 10));
        region.add(r(100, 100, 5, 5));
        region.clip(r(0, 0, 50, 50));
        assert_eq!(region.rects(), &[r(0, 0, 5, 5)]);
    }

    #[test]
    fn a_new_image_is_drawn_whole() {
        let mut history = DamageHistory::new(3);
        assert_eq!(history.begin(0, &Region::from_rect(r(0, 0, 1, 1))), None);
    }

    #[test]
    fn an_image_one_frame_old_needs_only_this_frames_damage() {
        let mut history = DamageHistory::new(1);
        history.begin(0, &Region::from_rect(r(0, 0, 100, 100)));
        let caret = Region::from_rect(r(50, 50, 2, 20));
        assert_eq!(history.begin(0, &caret), Some(caret));
    }

    #[test]
    fn an_older_image_also_needs_what_changed_since() {
        // Three images in turn: image 0 is drawn at frames 1 and 4, missing frames 2 and 3.
        let mut history = DamageHistory::new(3);
        for i in 0..3 {
            history.begin(i, &Region::new());
        }
        // Frames 4 and 5 go to images 0 and 1 with their own damage.
        let a = r(0, 0, 5, 5);
        let b = r(100, 100, 5, 5);
        let c = r(200, 0, 5, 5);
        history.begin(0, &Region::from_rect(a));
        history.begin(1, &Region::from_rect(b));
        // Image 2 last got frame 3: it lacks frames 4 and 5, then needs frame 6's.
        assert_eq!(history.age(2), 3);
        let repaint = history.begin(2, &Region::from_rect(c)).unwrap();
        for x in [a, b, c] {
            assert!(repaint.rects().contains(&x), "{x:?} missing from {repaint:?}");
        }
    }

    #[test]
    fn after_a_reset_everything_is_drawn_whole() {
        let mut history = DamageHistory::new(2);
        history.begin(0, &Region::new());
        history.begin(1, &Region::new());
        history.reset(2);
        assert_eq!(history.begin(0, &Region::new()), None);
    }

    #[test]
    fn an_image_older_than_the_history_is_drawn_whole() {
        let mut history = DamageHistory::new(2);
        history.begin(0, &Region::new());
        for _ in 0..MAX_AGE + 1 {
            history.begin(1, &Region::from_rect(r(0, 0, 1, 1)));
        }
        assert_eq!(history.begin(0, &Region::new()), None);
    }
}
