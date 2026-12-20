//! Motion: how a value goes to a new target. Springs (any damping), tweens with easing, and
//! glides, each a closed form of time, so motion looks the same at any frame rate, can be
//! retargeted mid-way keeping its position (and, for springs and glides, its velocity), and
//! knows when it is done.
//!
//! `animated` makes a signal follow another value smoothly; values are `Animatable`: numbers,
//! pairs, and colors (blended in linear light, so a fade between two colors doesn't sag through
//! a darker middle).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::reactive::{self, Signal};
use crate::ui::Color;
use crate::view::Prop;

/// How a value goes to a new target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transition {
    /// At once.
    None,
    /// A spring: `response` seconds for one period of its undamped swing, `damping` 1 for no
    /// overshoot, below 1 to bounce (SwiftUI's parameters).
    Spring { response: f32, damping: f32 },
    /// From where it is to the target over `duration`, along `ease`.
    Tween { duration: Duration, ease: Ease },
    /// An exponential approach at `rate` per second: fastest at once, then slowing.
    Glide { rate: f32 },
}

impl Transition {
    /// A spring that settles without overshooting in about a third of a second.
    pub fn spring() -> Transition {
        Transition::Spring { response: 0.35, damping: 1.0 }
    }

    /// A spring that overshoots a little and settles back.
    pub fn bouncy() -> Transition {
        Transition::Spring { response: 0.45, damping: 0.7 }
    }

    pub fn tween(ms: u64, ease: Ease) -> Transition {
        Transition::Tween { duration: Duration::from_millis(ms), ease }
    }
}

/// Easing for tweens: progress (0..1) to share of the way (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease {
    Linear,
    /// Fast, then slowing: cubic.
    Out,
    /// Slow, fast, slow: cubic.
    InOut,
    /// CSS's `cubic-bezier(x1, y1, x2, y2)`.
    Bezier(f32, f32, f32, f32),
}

impl Ease {
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Ease::Linear => t,
            Ease::Out => 1.0 - (1.0 - t).powi(3),
            Ease::InOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            Ease::Bezier(x1, y1, x2, y2) => {
                // Find the curve's parameter whose x is t (Newton, then bisection), and take its y.
                let bez = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s).powi(2) + 3.0 * b * s * s * (1.0 - s) + s * s * s;
                let dbez = |a: f32, b: f32, s: f32| 3.0 * a * (1.0 - s).powi(2) + 6.0 * (b - a) * s * (1.0 - s) + 3.0 * (1.0 - b) * s * s;
                let mut s = t;
                for _ in 0..8 {
                    let d = dbez(x1, x2, s);
                    if d.abs() < 1e-6 {
                        break;
                    }
                    s = (s - (bez(x1, x2, s) - t) / d).clamp(0.0, 1.0);
                }
                if (bez(x1, x2, s) - t).abs() > 1e-4 {
                    let (mut lo, mut hi) = (0.0f32, 1.0f32);
                    for _ in 0..30 {
                        s = (lo + hi) / 2.0;
                        if bez(x1, x2, s) < t { lo = s } else { hi = s }
                    }
                }
                bez(y1, y2, s)
            }
        }
    }
}

/// One number in motion: `x0` from `target` at `start`, moving at `v0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Channel {
    target: f32,
    x0: f32,
    v0: f32,
    start: Instant,
    transition: Transition,
}

impl Channel {
    /// At rest at `value`.
    pub fn still(value: f32, now: Instant) -> Channel {
        Channel { target: value, x0: 0.0, v0: 0.0, start: now, transition: Transition::None }
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    /// Off to `target` from where it is at `now`, keeping its velocity (which a tween drops).
    pub fn retarget(&self, now: Instant, target: f32, transition: Transition) -> Channel {
        let (p, v) = self.at(now);
        Channel { target, x0: p - target, v0: v, start: now, transition }
    }

    /// Its value and velocity (per second) at `now`.
    pub fn at(&self, now: Instant) -> (f32, f32) {
        let t = now.saturating_duration_since(self.start).as_secs_f32();
        let (x, v) = match self.transition {
            Transition::None => (0.0, 0.0),
            Transition::Spring { response, damping } => spring(self.x0, self.v0, response, damping, t),
            Transition::Tween { duration, ease } => {
                let d = duration.as_secs_f32().max(1e-6);
                let p = t / d;
                if p >= 1.0 {
                    (0.0, 0.0)
                } else {
                    let h = 1e-3;
                    let slope = (ease.at(p + h) - ease.at((p - h).max(0.0))) / (p + h - (p - h).max(0.0));
                    (self.x0 * (1.0 - ease.at(p)), -self.x0 * slope / d)
                }
            }
            Transition::Glide { rate } => {
                let x = self.x0 * (-rate * t).exp();
                (x, -rate * x)
            }
        };
        (self.target + x, v)
    }

    /// Whether it has come to rest at `now`: within `eps` of its target, and slower than `eps`
    /// a tenth of a second.
    pub fn done(&self, now: Instant, eps: f32) -> bool {
        match self.transition {
            Transition::None => true,
            Transition::Tween { duration, .. } => now.saturating_duration_since(self.start) >= duration,
            _ => {
                let (p, v) = self.at(now);
                (p - self.target).abs() < eps && v.abs() < eps * 10.0
            }
        }
    }
}

/// A damped spring's displacement and velocity at `t`, from `x0` moving at `v0`: closed form for
/// under-, critical and over-damping.
fn spring(x0: f32, v0: f32, response: f32, damping: f32, t: f32) -> (f32, f32) {
    let w = std::f32::consts::TAU / response.max(1e-3);
    let z = damping.max(0.0);
    if (z - 1.0).abs() < 1e-3 {
        let b = v0 + w * x0;
        let e = (-w * t).exp();
        ((x0 + b * t) * e, (v0 - w * b * t) * e)
    } else if z < 1.0 {
        let wd = w * (1.0 - z * z).sqrt();
        let a = z * w;
        let e = (-a * t).exp();
        let (s, c) = (wd * t).sin_cos();
        let b = (v0 + a * x0) / wd;
        (e * (x0 * c + b * s), e * (v0 * c - (a * v0 + w * w * x0) / wd * s))
    } else {
        let r = w * (z * z - 1.0).sqrt();
        let (r1, r2) = (-z * w + r, -z * w - r);
        let c2 = (v0 - r1 * x0) / (r2 - r1);
        let c1 = x0 - c2;
        let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
        (c1 * e1 + c2 * e2, r1 * c1 * e1 + r2 * c2 * e2)
    }
}

/// A value that can be animated: split into numbers, and put back together.
pub trait Animatable: Clone + PartialEq + 'static {
    fn channels(&self) -> Vec<f32>;
    fn from_channels(c: &[f32]) -> Self;
}

impl Animatable for f32 {
    fn channels(&self) -> Vec<f32> {
        vec![*self]
    }
    fn from_channels(c: &[f32]) -> Self {
        c[0]
    }
}

impl Animatable for (f32, f32) {
    fn channels(&self) -> Vec<f32> {
        vec![self.0, self.1]
    }
    fn from_channels(c: &[f32]) -> Self {
        (c[0], c[1])
    }
}

/// Colors move in linear light; alpha as it is.
impl Animatable for Color {
    fn channels(&self) -> Vec<f32> {
        vec![to_linear(self[0]), to_linear(self[1]), to_linear(self[2]), self[3]]
    }
    fn from_channels(c: &[f32]) -> Self {
        [to_srgb(c[0]), to_srgb(c[1]), to_srgb(c[2]), c[3].clamp(0.0, 1.0)]
    }
}

pub(crate) fn to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub(crate) fn to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// How close is close enough to rest, in a value's own units: a hundredth (a hundredth of a
/// pixel, of an opacity, of a color channel).
const REST: f32 = 0.01;

/// A signal that follows `target` by `transition`: when the target changes it moves there over
/// the next frames (from where it is, keeping its velocity), and is the target exactly once
/// done. It asks for frames only while moving. It starts at the target's value.
pub fn animated<T: Animatable>(target: Prop<T>, transition: Transition) -> Signal<T> {
    animated_with(target, Rc::new(move |_: &T| transition))
}

/// As `animated`, with the transition for each change chosen as it comes, from the new target:
/// `Transition::None` puts it there at once, in the same update (a press shown with no frame's
/// wait, the release eased).
pub fn animated_by<T: Animatable>(target: Prop<T>, transition: impl Fn(&T) -> Transition + 'static) -> Signal<T> {
    animated_with(target, Rc::new(transition))
}

thread_local! {
    static REDUCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether motion is reduced on this thread (the window's theme says so, `Theme::reduced_motion`):
/// animated values go to their targets at once, and spinners stand still.
pub fn reduced() -> bool {
    REDUCED.with(|r| r.get())
}

/// Reduces motion, or not, on this thread: the driver sets it from the theme before building.
pub fn set_reduced(on: bool) {
    REDUCED.with(|r| r.set(on));
}

fn animated_with<T: Animatable>(target: Prop<T>, transition: Rc<dyn Fn(&T) -> Transition>) -> Signal<T> {
    let initial = target.get_untracked();
    let out = reactive::signal(initial.clone());
    let now = reactive::now();
    // The channels, and the target as given: once done, the value is exactly that (a trip
    // through the channels, such as a color's through linear light, can be a rounding off).
    let state: Rc<RefCell<(Vec<Channel>, T)>> = Rc::new(RefCell::new((initial.channels().into_iter().map(|c| Channel::still(c, now)).collect(), initial)));
    let task = {
        let state = state.clone();
        reactive::frame_task(move |now| {
            let state = state.borrow();
            let (channels, goal) = &*state;
            if channels.iter().all(|c| c.done(now, REST)) {
                out.set(goal.clone());
                return false;
            }
            let values: Vec<f32> = channels.iter().map(|c| c.at(now).0).collect();
            out.set(T::from_channels(&values));
            true
        })
    };
    match target {
        Prop::Const(_) => {}
        Prop::Dyn(f) => reactive::effect(move || {
            let value = f();
            let now = reactive::now();
            let mut state = state.borrow_mut();
            if value == state.1 {
                return;
            }
            let transition = if reduced() { Transition::None } else { transition(&value) };
            if transition == Transition::None {
                for (c, g) in state.0.iter_mut().zip(value.channels()) {
                    *c = Channel::still(g, now);
                }
                state.1 = value.clone();
                drop(state);
                out.set(value);
                return;
            }
            for (c, g) in state.0.iter_mut().zip(value.channels()) {
                *c = c.retarget(now, g, transition);
            }
            state.1 = value;
            task.wake();
        }),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// The spring's closed form against small-step integration of x'' = −w²x − 2zwx'.
    fn integrated(x0: f32, v0: f32, response: f32, damping: f32, t: f32) -> (f32, f32) {
        let w = std::f32::consts::TAU / response;
        let (mut x, mut v) = (x0 as f64, v0 as f64);
        let dt = 1e-5f64;
        for _ in 0..(t as f64 / dt) as usize {
            let a = -(w as f64).powi(2) * x - 2.0 * damping as f64 * w as f64 * v;
            v += a * dt;
            x += v * dt;
        }
        (x as f32, v as f32)
    }

    #[test]
    fn the_spring_closed_form_matches_integration_at_any_damping() {
        for damping in [0.3f32, 0.7, 1.0, 1.6] {
            for t in [0.05f32, 0.2, 0.5] {
                let (x, v) = spring(100.0, -300.0, 0.4, damping, t);
                let (xi, vi) = integrated(100.0, -300.0, 0.4, damping, t);
                assert!((x - xi).abs() < 0.5 && (v - vi).abs() < 5.0, "damping {damping} at {t}: {x},{v} vs {xi},{vi}");
            }
        }
    }

    #[test]
    fn a_critically_damped_spring_never_overshoots_and_a_bouncy_one_does() {
        let now = Instant::now();
        let calm = Channel::still(0.0, now).retarget(now, 100.0, Transition::spring());
        let bouncy = Channel::still(0.0, now).retarget(now, 100.0, Transition::bouncy());
        let peak = |c: &Channel| (0..200).map(|i| c.at(now + ms(i * 5)).0).fold(f32::MIN, f32::max);
        assert!(peak(&calm) <= 100.0 + 1e-3);
        assert!(peak(&bouncy) > 101.0, "{}", peak(&bouncy));
    }

    #[test]
    fn a_spring_settles_and_says_so() {
        let now = Instant::now();
        let c = Channel::still(0.0, now).retarget(now, 100.0, Transition::spring());
        assert!(!c.done(now + ms(50), REST));
        assert!(c.done(now + ms(1500), REST));
    }

    #[test]
    fn a_retarget_keeps_position_and_velocity() {
        let now = Instant::now();
        let c = Channel::still(0.0, now).retarget(now, 100.0, Transition::spring());
        let mid = now + ms(80);
        let (p, v) = c.at(mid);
        let c2 = c.retarget(mid, -50.0, Transition::spring());
        let (p2, v2) = c2.at(mid);
        assert!((p - p2).abs() < 1e-3 && (v - v2).abs() < 1e-2, "{p},{v} → {p2},{v2}");
    }

    #[test]
    fn a_tween_arrives_exactly_on_time() {
        let now = Instant::now();
        let c = Channel::still(0.0, now).retarget(now, 100.0, Transition::tween(200, Ease::InOut));
        assert!((c.at(now + ms(100)).0 - 50.0).abs() < 0.5, "halfway at half time");
        assert!(!c.done(now + ms(199), REST));
        assert!(c.done(now + ms(200), REST));
        assert_eq!(c.at(now + ms(250)).0, 100.0);
    }

    #[test]
    fn eases_start_at_zero_end_at_one_and_rise() {
        for ease in [Ease::Linear, Ease::Out, Ease::InOut, Ease::Bezier(0.25, 0.1, 0.25, 1.0)] {
            assert!(ease.at(0.0).abs() < 1e-3 && (ease.at(1.0) - 1.0).abs() < 1e-3, "{ease:?}");
            let mut last = -1.0;
            for i in 0..=100 {
                let y = ease.at(i as f32 / 100.0);
                assert!(y >= last - 1e-4, "{ease:?} falls at {i}");
                last = y;
            }
        }
        // CSS's `ease` at half time is about 0.80.
        assert!((Ease::Bezier(0.25, 0.1, 0.25, 1.0).at(0.5) - 0.8024).abs() < 0.01);
    }

    #[test]
    fn colors_blend_in_linear_light() {
        let black = [0.0, 0.0, 0.0, 1.0];
        let white = [1.0, 1.0, 1.0, 1.0];
        let (b, w) = (black.channels(), white.channels());
        let mid: Vec<f32> = b.iter().zip(&w).map(|(x, y)| (x + y) / 2.0).collect();
        let grey = Color::from_channels(&mid);
        // Half the light is sRGB 0.735, not 0.5.
        assert!((grey[0] - 0.735).abs() < 0.01, "{grey:?}");
        let back = Color::from_channels(&white.channels());
        assert!(back.iter().zip(white).all(|(a, b)| (a - b).abs() < 1e-5));
    }

    #[test]
    fn an_animated_value_follows_its_target_and_then_rests() {
        let s = reactive::root().child();
        s.run(|| {
            let goal = reactive::signal(0.0f32);
            let x = animated(Prop::Dyn(Rc::new(move || goal.get())), Transition::spring());
            assert_eq!(x.get_untracked(), 0.0);
            assert!(!reactive::frames_wanted());
            goal.set(100.0);
            reactive::flush();
            assert!(reactive::frames_wanted());
            let start = Instant::now();
            reactive::run_frame_tasks(start + ms(60));
            let partway = x.get_untracked();
            assert!(partway > 0.0 && partway < 100.0, "{partway}");
            reactive::run_frame_tasks(start + ms(3000));
            assert_eq!(x.get_untracked(), 100.0);
            assert!(!reactive::frames_wanted(), "at rest, no frames");
        });
        s.dispose();
    }

    #[test]
    fn an_animated_color_lands_exactly_on_its_target() {
        let s = reactive::root().child();
        s.run(|| {
            let white: Color = [1.0, 1.0, 1.0, 1.0];
            let goal = reactive::signal([0.0f32, 0.0, 0.0, 1.0]);
            let c = animated(Prop::Dyn(Rc::new(move || goal.get())), Transition::spring());
            goal.set(white);
            reactive::flush();
            reactive::run_frame_tasks(Instant::now() + ms(3000));
            assert_eq!(c.get_untracked(), white);
        });
        s.dispose();
    }

    #[test]
    fn an_animated_value_dies_with_its_scope() {
        let outer = reactive::root().child();
        outer.run(|| {
            let goal = reactive::signal(0.0f32);
            let s = reactive::Scope::current().child();
            s.run(|| {
                let _ = animated(Prop::Dyn(Rc::new(move || goal.get())), Transition::spring());
            });
            goal.set(50.0);
            reactive::flush();
            assert!(reactive::frames_wanted());
            s.dispose();
            assert!(!reactive::frames_wanted());
        });
        outer.dispose();
    }
}
