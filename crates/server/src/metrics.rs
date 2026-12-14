//! How long ticks take, logged once a minute.
//!
//! A tick has 500 ms. If the slowest ticks creep towards that, the world
//! starts to lag, so the log line shows the median, the 99th percentile and
//! the worst tick of the last minute, with the player count and outgoing
//! bandwidth alongside.

use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickReport {
    pub ticks: usize,
    pub p50: Duration,
    pub p99: Duration,
    pub max: Duration,
}

impl TickReport {
    fn from_samples(samples: &mut [Duration]) -> Option<Self> {
        if samples.is_empty() {
            return None;
        }
        samples.sort_unstable();
        let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
        Some(Self {
            ticks: samples.len(),
            p50: at(0.5),
            p99: at(0.99),
            max: *samples.last().expect("not empty"),
        })
    }
}

#[derive(Debug, Default)]
pub struct TickTimer {
    samples: Vec<Duration>,
    /// The last full window, kept for tests and tools.
    pub last: Option<TickReport>,
}

impl TickTimer {
    /// Records one tick. Returns a report when the window of `window` ticks
    /// fills up.
    pub fn record(&mut self, took: Duration, window: usize) -> Option<TickReport> {
        self.samples.push(took);
        if self.samples.len() < window.max(1) {
            return None;
        }
        let report = TickReport::from_samples(&mut self.samples);
        self.samples.clear();
        self.last = report;
        report
    }
}

pub fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles() {
        let mut t = TickTimer::default();
        let mut report = None;
        for i in 1..=100 {
            report = t.record(Duration::from_millis(i), 100);
        }
        let r = report.unwrap();
        assert_eq!(r.ticks, 100);
        assert_eq!(r.p50, Duration::from_millis(51));
        assert_eq!(r.p99, Duration::from_millis(99));
        assert_eq!(r.max, Duration::from_millis(100));
        assert!(t.record(Duration::ZERO, 100).is_none());
    }
}
