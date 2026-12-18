//! Scrolling physics: a touchpad drag with rubber-band edges, a fling that slows exponentially,
//! a critically damped spring back from an edge, and a spring glide for the mouse wheel. Every
//! motion is a closed form of time, so it is the same whatever the frame rate, and knows when it
//! is done: then nothing is evaluated and no frame is asked for.
//!
//! Positions are offsets in logical pixels: 0 is the top, `max` the bottom; outside them is
//! overscroll.
//!
//! The model follows iOS, which the toolkits that feel best reimplement:
//! - deceleration 0.998 per millisecond (UIScrollView's normal rate, Firefox's fling friction);
//! - the rubber band `(1 − 1/(x·c/d + 1))·d` with c = 0.55, d the viewport;
//! - a fling that reaches an edge hands its velocity at that moment to a spring with
//!   stiffness 100, critically damped (as GTK 4 and Lobanov's UIScrollView reimplementation do),
//!   its peak passed through the rubber band so that hard flings don't fly far out;
//! - a fling stops at 20 px/s, where its tail would move under a pixel a frame;
//! - a wheel notch glides by an exponential approach, which moves at once (no ease-in to wait
//!   through) and lands exactly;
//! - the release velocity from the pushes of the last 150 ms, and none at all if the fingers
//!   rested 100 ms before lifting (as Lobanov's reimplementation decides).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Exponential decay of a fling, per second: −1000 · ln 0.998.
pub const FRICTION: f32 = 2.002;
/// The rubber band's stiffness (its slope at the edge).
pub const RUBBER: f32 = 0.55;
/// The bounce back from an edge: critically damped at this angular frequency (rad/s).
pub const BOUNCE: f32 = 10.0;
/// The wheel's glide to its target: an exponential approach at this rate (1/s), fastest at once
/// (a notch shows in its first frame) and settled in about 0.2 s.
pub const GLIDE: f32 = 22.0;
/// A fling stops once slower than this (px/s): its tail moves less than a pixel a frame, and
/// isn't worth frames.
pub const STOP_VELOCITY: f32 = 20.0;
/// How far back release velocity looks.
pub const VELOCITY_WINDOW_MS: u32 = 150;
/// Fingers that rest this long before lifting fling nothing.
pub const PAUSE_MS: u32 = 100;
/// A single push's interval, when there's no earlier one to measure it from.
const MIN_INTERVAL_MS: u32 = 8;
/// The fastest fling, px/s.
pub const MAX_VELOCITY: f32 = 8000.0;

/// The rubber band: how far content shows past an edge when pushed `x` past it, in a viewport
/// `d` tall.
pub fn rubber_band(x: f32, d: f32) -> f32 {
    if x <= 0.0 || d <= 0.0 {
        return x.max(0.0);
    }
    (1.0 - 1.0 / (x * RUBBER / d + 1.0)) * d
}

/// Its inverse: how far past the edge the push is, for content showing `y` past it.
pub fn rubber_band_inverse(y: f32, d: f32) -> f32 {
    if y <= 0.0 || d <= 0.0 {
        return y.max(0.0);
    }
    let y = y.min(d * 0.999);
    y * d / (RUBBER * (d - y))
}

/// A critically damped spring: `x` is the displacement from rest, at `t` seconds from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spring {
    x0: f32,
    v0: f32,
    omega: f32,
}

impl Spring {
    fn at(&self, t: f32) -> (f32, f32) {
        let b = self.v0 + self.omega * self.x0;
        let e = (-self.omega * t).exp();
        ((self.x0 + b * t) * e, (b - self.omega * (self.x0 + b * t)) * e)
    }
}

/// A fling: velocity decays as `e^(−k·t)`, position approaches `x0 + v0/k`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fling {
    x0: f32,
    v0: f32,
}

impl Fling {
    fn at(&self, t: f32) -> (f32, f32) {
        let e = (-FRICTION * t).exp();
        (self.x0 + self.v0 / FRICTION * (1.0 - e), self.v0 * e)
    }

    /// When it slows to `STOP_VELOCITY`.
    fn duration(&self) -> f32 {
        if self.v0.abs() <= STOP_VELOCITY { 0.0 } else { (self.v0.abs() / STOP_VELOCITY).ln() / FRICTION }
    }

    /// When it reaches `edge`, if it does.
    fn reaches(&self, edge: f32) -> Option<f32> {
        let d = edge - self.x0;
        if d * self.v0 <= 0.0 {
            return if d == 0.0 { Some(0.0) } else { None };
        }
        let arg = 1.0 - FRICTION * d / self.v0;
        (arg > 0.0).then(|| -arg.ln() / FRICTION)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Idle,
    /// Fingers on the touchpad: `raw` is where the push would put it without edges.
    Drag { raw: f32 },
    Fling { start: Instant, fling: Fling },
    /// Springing back to `rest`, an edge.
    Spring { start: Instant, rest: f32, spring: Spring },
    /// The wheel's glide to `rest`: `x0` from it at `start`, decaying at `GLIDE`.
    Glide { start: Instant, rest: f32, x0: f32 },
}

/// One scroll area's motion.
#[derive(Clone, Debug)]
pub struct Scroller {
    pos: f32,
    max: f32,
    viewport: f32,
    /// Below this, a motion counts as at rest: half a physical pixel, in logical pixels.
    eps: f32,
    motion: Motion,
    /// Recent touchpad pushes: their event time (ms, the compositor's clock) and how far each
    /// moved the content.
    samples: VecDeque<(u32, f32)>,
}

impl Default for Scroller {
    fn default() -> Self {
        Scroller { pos: 0.0, max: 0.0, viewport: 0.0, eps: 0.5, motion: Motion::Idle, samples: VecDeque::new() }
    }
}

impl Scroller {
    pub fn position(&self) -> f32 {
        self.pos
    }

    /// Its furthest offset: the content's length minus the viewport's.
    pub fn max(&self) -> f32 {
        self.max
    }

    /// Not moved by the user: at rest, or springing back to an edge by itself.
    pub fn unattended(&self) -> bool {
        matches!(self.motion, Motion::Idle | Motion::Spring { .. })
    }

    /// Whether it moves on its own: frames are needed until it stops.
    pub fn animating(&self) -> bool {
        matches!(self.motion, Motion::Fling { .. } | Motion::Spring { .. } | Motion::Glide { .. })
    }

    /// Past an edge: negative above the top, positive below the bottom.
    pub fn overscroll(&self) -> f32 {
        if self.pos < 0.0 {
            self.pos
        } else if self.pos > self.max {
            self.pos - self.max
        } else {
            0.0
        }
    }

    /// The content's height minus the viewport's (`max`), the viewport's, and the scale (for the
    /// rest threshold). Idle content past a new end springs back to it.
    pub fn set_bounds(&mut self, max: f32, viewport: f32, scale: f32) {
        self.max = max.max(0.0);
        self.viewport = viewport;
        self.eps = 0.5 / scale.max(0.01);
        // At rest, new bounds take it within them at once (content that shrank, a viewport that
        // grew): a spring back is for overscroll the user made, not for content that changed.
        if self.motion == Motion::Idle && self.overscroll() != 0.0 {
            self.pos = self.pos.clamp(0.0, self.max);
        }
    }

    /// Jumps by `dy`, within the edges, stopping any motion.
    pub fn jump(&mut self, dy: f32) -> bool {
        let before = self.pos;
        self.motion = Motion::Idle;
        self.pos = (self.pos + dy).clamp(0.0, self.max);
        self.pos != before
    }

    /// The content above what shows changed height by `dy`: moves with it, so that what shows
    /// stays where it is on screen, and so does any motion (a fling goes on from the same place on
    /// screen). Not while springing back to an edge: the edge is where it goes. Returns whether it
    /// moved.
    pub fn shift(&mut self, dy: f32) -> bool {
        if dy == 0.0 {
            return false;
        }
        match &mut self.motion {
            Motion::Spring { .. } => return false,
            Motion::Idle => {}
            Motion::Drag { raw } => *raw += dy,
            Motion::Fling { fling, .. } => fling.x0 += dy,
            Motion::Glide { rest, .. } => *rest += dy,
        }
        self.pos += dy;
        true
    }

    /// The fingers push it by `dy` (the compositor's event time `time`, ms). Past an edge, the
    /// push meets the rubber band.
    pub fn drag(&mut self, dy: f32, time: u32) {
        let raw = match self.motion {
            Motion::Drag { raw } => raw,
            // Caught mid-motion: the push goes on from where the content shows, no jump.
            _ => {
                self.samples.clear();
                self.raw_for(self.pos)
            }
        };
        let raw = raw + dy;
        self.motion = Motion::Drag { raw };
        let before = self.pos;
        self.pos = self.shown_for(raw);
        // How the content moved, not the fingers: past an edge it lags them, and it's the
        // content's velocity a release carries on.
        self.samples.push_back((time, self.pos - before));
        while self.samples.front().is_some_and(|&(t, _)| time.wrapping_sub(t) > VELOCITY_WINDOW_MS) {
            self.samples.pop_front();
        }
    }

    /// The fingers lift (`axis_stop` at `time`): a fling at the velocity of the last pushes, or
    /// a spring back if past an edge.
    pub fn release(&mut self, time: u32, now: Instant) {
        if !matches!(self.motion, Motion::Drag { .. }) {
            return;
        }
        let v = self.release_velocity(time);
        self.samples.clear();
        if self.overscroll() != 0.0 {
            // Released stretched: back toward the content. Velocity pointing further out is
            // dropped (a soft spring would carry it far past where the fingers left it);
            // velocity back in is kept, so a flick back feels quick.
            let inward = if v * self.overscroll() < 0.0 { v } else { 0.0 };
            self.spring_back(inward, now);
            return;
        }
        let fling = Fling { x0: self.pos, v0: v };
        self.motion = if fling.duration() > 0.0 { Motion::Fling { start: now, fling } } else { Motion::Idle };
    }

    /// Px/s of the pushes in the last `VELOCITY_WINDOW_MS` before `time`; nothing if the fingers
    /// rested `PAUSE_MS` before lifting.
    fn release_velocity(&self, time: u32) -> f32 {
        let recent: Vec<(u32, f32)> = self.samples.iter().copied().filter(|&(t, _)| time.wrapping_sub(t) <= VELOCITY_WINDOW_MS).collect();
        let (Some(&(first, first_dy)), Some(&(last, _))) = (recent.first(), recent.last()) else { return 0.0 };
        if time.wrapping_sub(last) > PAUSE_MS {
            return 0.0;
        }
        // Each push moved over the interval before its time: the first one's interval is unknown,
        // so it counts only when it's the only one (over the time to the release).
        let (distance, span) = if recent.len() == 1 {
            (first_dy, time.wrapping_sub(first).max(MIN_INTERVAL_MS))
        } else {
            (recent[1..].iter().map(|&(_, d)| d).sum(), last.wrapping_sub(first))
        };
        if span == 0 {
            return 0.0;
        }
        (distance / (span as f32 / 1000.0)).clamp(-MAX_VELOCITY, MAX_VELOCITY)
    }

    /// Fingers touch the touchpad (a hold gesture begins): any motion stops where it shows.
    pub fn hold(&mut self, now: Instant) {
        if self.animating() {
            self.tick(now);
            self.motion = Motion::Drag { raw: self.raw_for(self.pos) };
            self.samples.clear();
        }
    }

    /// Fingers lift without scrolling: stretched content springs back.
    pub fn hold_end(&mut self, now: Instant) {
        if matches!(self.motion, Motion::Drag { .. }) {
            self.motion = Motion::Idle;
            if self.overscroll() != 0.0 {
                self.spring_back(0.0, now);
            }
        }
    }

    /// A wheel's `dy`: a glide to the target, which further notches move on from where it is.
    pub fn wheel(&mut self, dy: f32, now: Instant) -> bool {
        let (pos, _) = self.sample(now);
        let target = match self.motion {
            Motion::Glide { rest, .. } => rest,
            _ => pos.clamp(0.0, self.max),
        };
        let rest = (target + dy).clamp(0.0, self.max);
        if rest == target && !self.animating() {
            return false;
        }
        self.pos = pos;
        self.motion = Motion::Glide { start: now, rest, x0: pos - rest };
        true
    }

    fn spring_back(&mut self, v: f32, now: Instant) {
        let rest = self.pos.clamp(0.0, self.max);
        self.motion = Motion::Spring { start: now, rest, spring: Spring { x0: self.pos - rest, v0: v, omega: BOUNCE } };
    }

    /// Position and velocity at `now`, without changing anything.
    fn sample(&self, now: Instant) -> (f32, f32) {
        match self.motion {
            Motion::Idle | Motion::Drag { .. } => (self.pos, 0.0),
            Motion::Fling { start, fling } => fling.at(secs(now, start)),
            Motion::Spring { start, rest, spring } => {
                let (x, v) = spring.at(secs(now, start));
                (rest + x, v)
            }
            Motion::Glide { start, rest, x0 } => {
                let x = x0 * (-GLIDE * secs(now, start)).exp();
                (rest + x, -GLIDE * x)
            }
        }
    }

    /// Moves it to where it is at `now`. Returns whether its position changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let before = self.pos;
        match self.motion {
            Motion::Idle | Motion::Drag { .. } => {}
            Motion::Fling { start, fling } => {
                let t = secs(now, start);
                // Reaching an edge, it bounces: the spring takes the velocity it hit with.
                let edge = if fling.v0 < 0.0 { 0.0 } else { self.max };
                let stop = fling.duration();
                match fling.reaches(edge).filter(|&hit| hit <= t && hit < stop) {
                    Some(hit) => {
                        let (_, v) = fling.at(hit);
                        // Unchecked, the bounce would reach v/(e·ω) past the edge; hard flings
                        // meet the rubber band there, like a hard drag.
                        let peak = v.abs() / (std::f32::consts::E * BOUNCE);
                        let v = if peak > 0.0 { v * rubber_band(peak, self.viewport) / peak } else { v };
                        let start = start + Duration::from_secs_f32(hit);
                        self.motion = Motion::Spring { start, rest: edge, spring: Spring { x0: 0.0, v0: v, omega: BOUNCE } };
                        return self.tick(now) || self.pos != before;
                    }
                    None if t >= stop => {
                        self.pos = fling.at(stop).0.clamp(0.0, self.max);
                        self.motion = Motion::Idle;
                    }
                    None => self.pos = fling.at(t).0,
                }
            }
            Motion::Spring { start, rest, spring } => {
                let (x, v) = spring.at(secs(now, start));
                if x.abs() < self.eps && v.abs() < self.eps * spring.omega {
                    self.pos = rest;
                    self.motion = Motion::Idle;
                } else {
                    self.pos = rest + x;
                }
            }
            Motion::Glide { start, rest, x0 } => {
                let x = x0 * (-GLIDE * secs(now, start)).exp();
                if x.abs() < self.eps {
                    self.pos = rest;
                    self.motion = Motion::Idle;
                } else {
                    self.pos = rest + x;
                }
            }
        }
        self.pos != before
    }

    /// Where content shows for a push to `raw`.
    fn shown_for(&self, raw: f32) -> f32 {
        if raw < 0.0 {
            -rubber_band(-raw, self.viewport)
        } else if raw > self.max {
            self.max + rubber_band(raw - self.max, self.viewport)
        } else {
            raw
        }
    }

    /// The push that shows content at `pos`.
    fn raw_for(&self, pos: f32) -> f32 {
        if pos < 0.0 {
            -rubber_band_inverse(-pos, self.viewport)
        } else if pos > self.max {
            self.max + rubber_band_inverse(pos - self.max, self.viewport)
        } else {
            pos
        }
    }
}

fn secs(now: Instant, start: Instant) -> f32 {
    now.saturating_duration_since(start).as_secs_f32()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Content 2000 tall in a 500 viewport: max 1500.
    fn scroller() -> Scroller {
        let mut s = Scroller::default();
        s.set_bounds(1500.0, 500.0, 1.0);
        s
    }

    /// Pushes of `dy` every `every` ms, `n` of them, from time `t0`; returns the last time.
    fn swipe(s: &mut Scroller, dy: f32, every: u32, n: u32, t0: u32) -> u32 {
        for i in 0..n {
            s.drag(dy, t0 + i * every);
        }
        t0 + (n - 1) * every
    }

    /// Ticks every `step` until it stops (or a minute passes); returns the positions seen.
    fn run(s: &mut Scroller, from: Instant, step: Duration) -> Vec<f32> {
        let mut seen = Vec::new();
        let mut t = from;
        while s.animating() && t < from + Duration::from_secs(60) {
            t += step;
            s.tick(t);
            seen.push(s.position());
        }
        seen
    }

    #[test]
    fn the_rubber_band_starts_at_its_slope_and_never_reaches_the_viewport() {
        assert_eq!(rubber_band(0.0, 500.0), 0.0);
        assert!((rubber_band(1.0, 500.0) - 0.55).abs() < 0.01);
        assert!(rubber_band(10_000.0, 500.0) < 500.0);
        let mut last = 0.0;
        for x in 1..2000 {
            let y = rubber_band(x as f32, 500.0);
            assert!(y > last);
            last = y;
        }
    }

    #[test]
    fn the_rubber_bands_inverse_undoes_it() {
        for x in [0.5f32, 10.0, 100.0, 400.0, 1500.0] {
            let back = rubber_band_inverse(rubber_band(x, 500.0), 500.0);
            assert!((back - x).abs() < x * 1e-3, "{x} → {back}");
        }
    }

    #[test]
    fn dragging_moves_one_to_one_between_the_edges() {
        let mut s = scroller();
        s.drag(120.0, 0);
        s.drag(30.0, 10);
        assert_eq!(s.position(), 150.0);
    }

    #[test]
    fn dragging_past_an_edge_meets_the_rubber_band() {
        let mut s = scroller();
        s.drag(-200.0, 0);
        assert!((s.position() + rubber_band(200.0, 500.0)).abs() < 1e-3, "{}", s.position());
        assert!(s.position() > -200.0);
    }

    #[test]
    fn a_swipe_flings_at_its_speed_and_slows_exponentially() {
        let now = Instant::now();
        let mut s = scroller();
        // 10 px every 10 ms: 1000 px/s.
        let last = swipe(&mut s, 10.0, 10, 10, 0);
        s.release(last + 10, now);
        assert!(s.animating());
        let start = s.position();
        s.tick(now + ms(1000));
        let expected = 1000.0 / FRICTION * (1.0 - (-FRICTION).exp());
        assert!((s.position() - start - expected).abs() < 25.0, "moved {} vs {expected}", s.position() - start);
    }

    #[test]
    fn a_fling_stops_on_its_own_at_its_projected_end() {
        let now = Instant::now();
        let mut s = scroller();
        let last = swipe(&mut s, 10.0, 10, 10, 0);
        s.release(last + 10, now);
        let start = s.position();
        run(&mut s, now, ms(16));
        assert!(!s.animating());
        let travel = s.position() - start;
        let to_cutoff = (1000.0 - STOP_VELOCITY) / FRICTION;
        assert!((travel - to_cutoff).abs() < 3.0, "{travel} vs {to_cutoff}");
    }

    #[test]
    fn a_pause_before_lifting_flings_nothing() {
        let now = Instant::now();
        let mut s = scroller();
        let last = swipe(&mut s, 10.0, 10, 10, 0);
        s.release(last + 300, now);
        assert!(!s.animating());
    }

    #[test]
    fn a_short_rest_before_lifting_also_flings_nothing() {
        let now = Instant::now();
        let mut s = scroller();
        let last = swipe(&mut s, 10.0, 10, 10, 0);
        // Within the velocity window, but resting longer than the pause rule allows.
        s.release(last + 120, now);
        assert!(!s.animating());
    }

    #[test]
    fn scrolling_again_mid_bounce_takes_over_without_a_jump() {
        let now = Instant::now();
        let mut s = scroller();
        s.drag(-300.0, 0);
        s.release(500, now);
        s.tick(now + ms(60));
        let shown = s.position();
        // No hold gesture: the fingers' first push arrives as they scroll again.
        s.drag(0.0, 700);
        assert!((s.position() - shown).abs() < 1e-2, "{shown} → {}", s.position());
        assert!(!s.animating());
    }

    #[test]
    fn a_fling_is_the_same_at_any_frame_rate() {
        let now = Instant::now();
        let mut a = scroller();
        let mut b = scroller();
        for s in [&mut a, &mut b] {
            let last = swipe(s, 15.0, 10, 8, 0);
            s.release(last + 10, now);
        }
        // a at 60 Hz, b at 144 Hz, both looked at 700 ms in.
        let mut t = now;
        while t < now + ms(700) {
            t += Duration::from_micros(16_667);
            a.tick(t.min(now + ms(700)));
        }
        let mut t = now;
        while t < now + ms(700) {
            t += Duration::from_micros(6_944);
            b.tick(t.min(now + ms(700)));
        }
        assert!((a.position() - b.position()).abs() < 1e-3, "{} vs {}", a.position(), b.position());
    }

    #[test]
    fn a_fling_into_the_top_bounces_back_without_oscillating() {
        let now = Instant::now();
        let mut s = scroller();
        s.jump(100.0);
        let last = swipe(&mut s, -30.0, 10, 3, 0);
        s.release(last + 10, now);
        let seen = run(&mut s, now, ms(8));
        let deepest = seen.iter().cloned().fold(f32::INFINITY, f32::min);
        assert!(deepest < -1.0, "it went past the top: {deepest}");
        // Critically damped: once past the edge, it comes back without crossing it again.
        let first_out = seen.iter().position(|&p| p < 0.0).unwrap();
        assert!(seen[first_out..].iter().all(|&p| p <= 0.0), "it never crosses back into the content");
        assert_eq!(s.position(), 0.0, "it comes to rest exactly at the edge");
        assert!(!s.animating());
    }

    #[test]
    fn the_fling_hands_its_velocity_to_the_bounce_without_a_jolt() {
        let now = Instant::now();
        let mut s = scroller();
        s.jump(1400.0);
        let last = swipe(&mut s, 20.0, 10, 5, 0);
        s.release(last + 10, now);
        let seen = run(&mut s, now, ms(4));
        // No step between frames is much larger than the fastest the fling moved.
        let steps: Vec<f32> = seen.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
        let biggest = steps.iter().cloned().fold(0.0, f32::max);
        assert!(biggest < 2000.0 * 0.004 + 1.0, "a jolt of {biggest} px in 4 ms");
        assert_eq!(s.position(), 1500.0);
    }

    #[test]
    fn released_while_stretched_it_springs_back_to_the_edge() {
        let now = Instant::now();
        let mut s = scroller();
        s.drag(-150.0, 0);
        s.release(500, now);
        assert!(s.animating());
        run(&mut s, now, ms(16));
        assert_eq!(s.position(), 0.0);
    }

    #[test]
    fn a_hold_catches_a_fling_where_it_shows() {
        let now = Instant::now();
        let mut s = scroller();
        let last = swipe(&mut s, 10.0, 10, 10, 0);
        s.release(last + 10, now);
        s.hold(now + ms(200));
        let caught = s.position();
        assert!(!s.animating());
        s.tick(now + ms(400));
        assert_eq!(s.position(), caught, "it stays caught");
    }

    #[test]
    fn catching_a_bounce_keeps_the_stretch_without_a_jump() {
        let now = Instant::now();
        let mut s = scroller();
        s.drag(-300.0, 0);
        s.release(500, now);
        s.tick(now + ms(50));
        let shown = s.position();
        s.hold(now + ms(50));
        s.drag(0.0, 600);
        assert!((s.position() - shown).abs() < 1e-2, "{shown} → {}", s.position());
    }

    #[test]
    fn the_wheel_glides_to_its_target_and_rests_there() {
        let now = Instant::now();
        let mut s = scroller();
        assert!(s.wheel(48.0, now));
        let seen = run(&mut s, now, ms(8));
        assert!(seen.windows(2).all(|w| w[1] >= w[0]), "it only moves forward");
        assert!(seen.iter().all(|&p| p <= 48.0 + 1e-3), "it doesn't overshoot");
        assert_eq!(s.position(), 48.0);
        assert!(seen.len() as f32 * 8.0 < 500.0, "settled in {} ms", seen.len() * 8);
    }

    #[test]
    fn quick_wheel_notches_extend_the_glide_without_a_jump() {
        let now = Instant::now();
        let mut s = scroller();
        s.wheel(48.0, now);
        s.tick(now + ms(40));
        let p = s.position();
        s.wheel(48.0, now + ms(40));
        let p2 = s.sample(now + ms(40)).0;
        assert!((p2 - p).abs() < 1e-3, "no jump: {p} → {p2}");
        let seen = run(&mut s, now + ms(40), ms(8));
        assert!(seen.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(s.position(), 96.0);
    }

    #[test]
    fn the_wheel_stops_at_the_edges() {
        let now = Instant::now();
        let mut s = scroller();
        assert!(!s.wheel(-48.0, now), "at the top already");
        s.jump(1480.0);
        s.wheel(48.0, now);
        run(&mut s, now, ms(8));
        assert_eq!(s.position(), 1500.0);
    }

    #[test]
    fn a_hard_fling_stretches_no_further_than_a_hard_drag_would() {
        let now = Instant::now();
        let mut s = scroller();
        s.jump(600.0);
        // As fast as a fling goes, upward, released well inside the content.
        let last = swipe(&mut s, -80.0, 10, 4, 0);
        assert_eq!(s.overscroll(), 0.0);
        s.release(last + 10, now);
        let seen = run(&mut s, now, ms(4));
        let deepest = -seen.iter().cloned().fold(f32::INFINITY, f32::min);
        let naive = MAX_VELOCITY / (std::f32::consts::E * BOUNCE);
        assert!(deepest <= rubber_band(naive, 500.0) + 1.0, "{deepest} past the edge; the rubber band allows {}", rubber_band(naive, 500.0));
        assert!(deepest > 20.0, "but it does visibly bounce: {deepest}");
    }

    #[test]
    fn releasing_a_hard_pull_springs_back_without_flying_further_out() {
        let now = Instant::now();
        let mut s = scroller();
        s.jump(50.0);
        let last = swipe(&mut s, -80.0, 10, 4, 0);
        let stretched = -s.position();
        s.release(last + 10, now);
        let seen = run(&mut s, now, ms(4));
        let deepest = -seen.iter().cloned().fold(0.0, f32::min);
        assert!(deepest < stretched + 15.0, "stretched {stretched}, then flew to {deepest}");
        assert_eq!(s.position(), 0.0);
    }

    #[test]
    fn a_wheel_notch_moves_in_its_first_frame() {
        let now = Instant::now();
        let mut s = scroller();
        s.wheel(48.0, now);
        s.tick(now + Duration::from_micros(16_667));
        assert!(s.position() > 48.0 * 0.2, "after one 60 Hz frame: {}", s.position());
    }

    #[test]
    fn a_fling_stops_once_slower_than_the_eye_follows() {
        let now = Instant::now();
        let mut s = scroller();
        let last = swipe(&mut s, 10.0, 10, 10, 0);
        s.release(last + 10, now);
        let frames = run(&mut s, now, ms(16)).len();
        // 1000 px/s down to the cut-off speed, frames of 16 ms.
        let expected = (1000.0 / STOP_VELOCITY).ln() / FRICTION / 0.016;
        assert!((frames as f32 - expected).abs() <= 2.0, "{frames} frames, expected about {expected}");
    }

    #[test]
    fn content_shrinking_under_it_brings_it_back_at_once() {
        let mut s = scroller();
        s.jump(1500.0);
        s.set_bounds(800.0, 500.0, 1.0);
        assert!(!s.animating(), "at rest, no spring: new bounds take it in at once");
        assert_eq!(s.position(), 800.0);
    }
}
