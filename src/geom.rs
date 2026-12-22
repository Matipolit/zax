//! Rectangles in physical pixels (what damage, scissors and the swapchain speak) and in
//! logical pixels (what layout speaks).

/// A rectangle in physical pixels, half-open: `x0..x1` × `y0..y1`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub const EMPTY: Rect = Rect { x0: 0, y0: 0, x1: 0, y1: 0 };

    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x0: x, y0: y, x1: x + w, y1: y + h }
    }

    pub fn width(&self) -> i32 {
        (self.x1 - self.x0).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.y1 - self.y0).max(0)
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn area(&self) -> i64 {
        self.width() as i64 * self.height() as i64
    }

    pub fn intersect(&self, o: &Rect) -> Rect {
        let r = Rect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) };
        if r.is_empty() { Rect::EMPTY } else { r }
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        !self.intersect(o).is_empty()
    }

    /// The smallest rectangle holding both; an empty one counts as nothing.
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    pub fn outset(&self, by: i32) -> Rect {
        if self.is_empty() {
            return *self;
        }
        Rect { x0: self.x0 - by, y0: self.y0 - by, x1: self.x1 + by, y1: self.y1 + by }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }

    /// Scaled by `k` about the origin, every edge rounded outward.
    pub fn scaled(&self, k: f32) -> Rect {
        if k == 1.0 || self.is_empty() {
            return *self;
        }
        Rect { x0: (self.x0 as f32 * k).floor() as i32, y0: (self.y0 as f32 * k).floor() as i32, x1: (self.x1 as f32 * k).ceil() as i32, y1: (self.y1 as f32 * k).ceil() as i32 }
    }
}

/// A rectangle in logical pixels, as the app lays things out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl LRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> LRect {
        LRect { x, y, w, h }
    }

    /// Its edges at `scale`, each rounded to the nearest pixel: where it is painted, so that
    /// edges stay sharp at fractional scales. A hairline (1 logical pixel) has one thickness
    /// everywhere: with both edges rounded it would vary with where it is.
    pub fn snap(&self, scale: f32) -> Rect {
        let side = |at: f32, long: f32| {
            let start = (at * scale).round() as i32;
            let end = if long == 1.0 { start + scale.round().max(1.0) as i32 } else { ((at + long) * scale).round() as i32 };
            (start, end)
        };
        let ((x0, x1), (y0, y1)) = (side(self.x, self.w), side(self.y, self.h));
        Rect { x0, y0, x1, y1 }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    /// The smallest rectangle holding both; an empty one counts as nothing.
    pub fn union(&self, o: &LRect) -> LRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let (x0, y0) = (self.x.min(o.x), self.y.min(o.y));
        let (x1, y1) = ((self.x + self.w).max(o.x + o.w), (self.y + self.h).max(o.y + o.h));
        LRect::new(x0, y0, x1 - x0, y1 - y0)
    }

    pub fn intersect(&self, o: &LRect) -> LRect {
        let (x0, y0) = (self.x.max(o.x), self.y.max(o.y));
        let (x1, y1) = ((self.x + self.w).min(o.x + o.w), (self.y + self.h).min(o.y + o.h));
        LRect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    /// Scaled by `k` about the origin.
    pub fn scaled(&self, k: f32) -> LRect {
        LRect::new(self.x * k, self.y * k, self.w * k, self.h * k)
    }

    pub fn translate(&self, dx: f32, dy: f32) -> LRect {
        LRect::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    /// The physical pixels it touches at `scale`, at least: every edge rounded outward.
    pub fn cover(&self, scale: f32) -> Rect {
        if self.is_empty() {
            return Rect::EMPTY;
        }
        let x0 = (self.x * scale).floor() as i32;
        let y0 = (self.y * scale).floor() as i32;
        let x1 = ((self.x + self.w) * scale).ceil() as i32;
        let y1 = ((self.y + self.h) * scale).ceil() as i32;
        Rect { x0, y0, x1, y1 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_ignores_empty() {
        let a = Rect::new(10, 10, 5, 5);
        assert_eq!(a.union(&Rect::EMPTY), a);
        assert_eq!(Rect::EMPTY.union(&a), a);
        assert_eq!(a.union(&Rect::new(20, 0, 2, 2)), Rect { x0: 10, y0: 0, x1: 22, y1: 15 });
    }

    #[test]
    fn intersect_of_disjoint_is_empty() {
        let a = Rect::new(0, 0, 10, 10);
        assert!(a.intersect(&Rect::new(10, 0, 5, 5)).is_empty());
        assert_eq!(a.intersect(&Rect::new(5, 5, 10, 10)), Rect::new(5, 5, 5, 5));
    }

    #[test]
    fn snap_rounds_edges_at_fractional_scale() {
        // 1.25: 10 → 12.5 → 13 (round half away from zero), 10+3=13 → 16.25 → 16.
        assert_eq!(LRect::new(10.0, 10.0, 3.0, 3.0).snap(1.25), Rect { x0: 13, y0: 13, x1: 16, y1: 16 });
        // Neighbours that touch in logical pixels touch in physical ones.
        let a = LRect::new(0.0, 0.0, 7.0, 1.0).snap(1.25);
        let b = LRect::new(7.0, 0.0, 7.0, 1.0).snap(1.25);
        assert_eq!(a.x1, b.x0);
    }

    #[test]
    fn a_hairline_is_as_thick_wherever_it_is() {
        for (scale, thick) in [(1.0, 1), (1.25, 1), (1.5, 2), (1.75, 2), (2.0, 2)] {
            for at in 0..40 {
                let at = at as f32 * 0.25 + 89.0;
                let across = LRect::new(0.0, at, 40.0, 1.0).snap(scale);
                let down = LRect::new(at, 0.0, 1.0, 40.0).snap(scale);
                assert_eq!((across.y1 - across.y0, down.x1 - down.x0), (thick, thick), "at {at}, scale {scale}");
                assert_eq!(across.y0, (at * scale).round() as i32, "it starts where what is over it ends");
            }
        }
    }
}
