//! Exponential backoff with full jitter.
//!
//! Strategy: on each failure, the delay is a uniformly-random value in
//! `[0, current_cap)` where `current_cap` doubles up to `max`. On success, the
//! cap is reset. This is the "full jitter" variant recommended by AWS
//! (Marc Brooker) and is friendlier to rate-limited backends than pure
//! exponential or decorrelated jitter.

use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Backoff {
    min: Duration,
    max: Duration,
    cap: Duration,
}

impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Self {
        Self { min, max, cap: min }
    }

    /// Compute the next delay and advance the cap.
    pub fn next_delay(&mut self) -> Duration {
        let cap_ms = self.cap.as_millis().min(self.max.as_millis()) as u64;
        let min_ms = self.min.as_millis() as u64;
        // Full-jitter: uniform in [min, cap].
        let span = cap_ms.saturating_sub(min_ms).max(1);
        let jitter = fastrand::u64(0..span);
        let delay = Duration::from_millis(min_ms + jitter);
        // Double the cap for next time, saturating at `max`.
        self.cap = (self.cap * 2).min(self.max);
        delay
    }

    /// Reset after a successful operation.
    pub fn reset(&mut self) {
        self.cap = self.min;
    }
}
