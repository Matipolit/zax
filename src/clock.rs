//! When a frame drawn now will reach the screen. Animations are worked out for that moment, not
//! for when they are drawn, so motion is evenly spaced as seen rather than as drawn.
//!
//! The compositor reports each frame's presentation (`wp_presentation`): when it was shown, and
//! the output's refresh period. From those this keeps the typical lag from commit to screen, and
//! the refresh grid that presentations fall on. A prediction is now plus that lag, snapped to
//! the nearest point of the grid. Without reports yet (or with none coming, as for a hidden
//! window), it predicts now, as if the frame showed at once.

use std::time::{Duration, Instant};

/// A refresh period to assume until the compositor reports one: 60 Hz.
const DEFAULT_REFRESH: Duration = Duration::from_nanos(16_666_667);
/// How much each new lag counts in the running average.
const LAG_WEIGHT: f32 = 0.2;
/// Lags longer than this are outliers (a frame held back while the window was hidden).
const MAX_LAG: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Default)]
pub struct FrameClock {
    refresh: Option<Duration>,
    /// The last presentation: a point of the refresh grid.
    last: Option<Instant>,
    lag: Option<Duration>,
}

impl FrameClock {
    /// A frame committed at `committed` was shown at `presented`, on an output refreshing every
    /// `refresh` (`None`: unknown, or not refreshing at a fixed rate).
    pub fn presented(&mut self, committed: Instant, presented: Instant, refresh: Option<Duration>) {
        if let Some(r) = refresh.filter(|r| !r.is_zero()) {
            self.refresh = Some(r);
        }
        self.last = Some(self.last.map_or(presented, |l| l.max(presented)));
        let lag = presented.saturating_duration_since(committed);
        if lag > MAX_LAG {
            return;
        }
        self.lag = Some(match self.lag {
            Some(old) => old.mul_f32(1.0 - LAG_WEIGHT) + lag.mul_f32(LAG_WEIGHT),
            None => lag,
        });
    }

    /// The output's refresh period, as reported or assumed.
    pub fn refresh(&self) -> Duration {
        self.refresh.unwrap_or(DEFAULT_REFRESH)
    }

    /// The typical lag from commit to screen, once known.
    pub fn lag(&self) -> Option<Duration> {
        self.lag
    }

    /// When a frame committed at `now` will be shown.
    pub fn predict(&self, now: Instant) -> Instant {
        let Some(lag) = self.lag else { return now };
        let target = now + lag;
        let (Some(last), Some(refresh)) = (self.last, self.refresh) else { return target };
        // The grid point nearest the target.
        let periods = if target >= last {
            ((target - last).as_secs_f64() / refresh.as_secs_f64()).round()
        } else {
            -((last - target).as_secs_f64() / refresh.as_secs_f64()).round()
        };
        let on_grid = if periods >= 0.0 { last + refresh.mul_f64(periods) } else { last.checked_sub(refresh.mul_f64(-periods)).unwrap_or(target) };
        on_grid.max(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: f64) -> Duration {
        Duration::from_secs_f64(n / 1000.0)
    }

    #[test]
    fn without_reports_it_predicts_now() {
        let clock = FrameClock::default();
        let now = Instant::now();
        assert_eq!(clock.predict(now), now);
        assert_eq!(clock.refresh(), DEFAULT_REFRESH);
    }

    #[test]
    fn it_learns_the_lag_and_the_refresh() {
        let mut clock = FrameClock::default();
        let t0 = Instant::now();
        clock.presented(t0, t0 + ms(12.0), Some(ms(10.0)));
        assert_eq!(clock.lag(), Some(ms(12.0)));
        assert_eq!(clock.refresh(), ms(10.0));
    }

    #[test]
    fn a_prediction_lands_on_the_refresh_grid() {
        let mut clock = FrameClock::default();
        let t0 = Instant::now();
        // 100 Hz, frames shown 12 ms after their commit, on a grid through t0 + 12 ms.
        for i in 0..5 {
            let c = t0 + ms(10.0 * i as f64);
            clock.presented(c, c + ms(12.0), Some(ms(10.0)));
        }
        let now = t0 + ms(53.0);
        let p = clock.predict(now);
        // Now + 12 ms is t0 + 65 ms; the nearest grid point is t0 + 62 ms.
        assert_eq!(p, t0 + ms(62.0));
    }

    #[test]
    fn the_lag_is_a_running_average_that_ignores_outliers() {
        let mut clock = FrameClock::default();
        let t0 = Instant::now();
        clock.presented(t0, t0 + ms(10.0), None);
        clock.presented(t0, t0 + ms(20.0), None);
        let lag = clock.lag().unwrap().as_secs_f64() * 1000.0;
        assert!((lag - 12.0).abs() < 0.01, "{lag}");
        clock.presented(t0, t0 + ms(500.0), None);
        let after = clock.lag().unwrap().as_secs_f64() * 1000.0;
        assert!((after - 12.0).abs() < 0.01, "an outlier changed it to {after}");
    }

    #[test]
    fn a_prediction_is_never_in_the_past() {
        let mut clock = FrameClock::default();
        let t0 = Instant::now();
        clock.presented(t0, t0 + ms(1.0), Some(ms(16.0)));
        // Now + 1 ms is nearest the grid point at t0 + 1 ms, which has passed.
        let now = t0 + ms(5.0);
        assert!(clock.predict(now) >= now);
    }
}
