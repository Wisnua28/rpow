//! Lightweight performance metrics.
//!
//! A single `AtomicU64` counter is incremented in bulk (every ~64k hashes) by
//! each worker thread, and a background tokio task prints the hashrate at
//! `RPOW_METRICS_INTERVAL_SECS`. Keeping updates coarse avoids cache-line
//! contention between threads — critical on small VPS CPUs where a few extra
//! atomic ops per hash cost real throughput.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::Notify;
use tracing::info;

#[derive(Debug, Default)]
pub struct Metrics {
    pub hashes: AtomicU64,
    pub solutions: AtomicU64,
    pub mints_ok: AtomicU64,
    pub mints_err: AtomicU64,
    pub challenges_ok: AtomicU64,
    pub http_errors: AtomicU64,
}

impl Metrics {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn add_hashes(&self, n: u64) {
        self.hashes.fetch_add(n, Ordering::Relaxed);
    }

    pub fn solution_found(&self) {
        self.solutions.fetch_add(1, Ordering::Relaxed);
    }

    pub fn mint_ok(&self) {
        self.mints_ok.fetch_add(1, Ordering::Relaxed);
    }

    pub fn mint_err(&self) {
        self.mints_err.fetch_add(1, Ordering::Relaxed);
    }

    pub fn challenge_ok(&self) {
        self.challenges_ok.fetch_add(1, Ordering::Relaxed);
    }

    pub fn http_err(&self) {
        self.http_errors.fetch_add(1, Ordering::Relaxed);
    }
}

/// Spawn a background reporter. Returns a `Notify` whose `notify_one()` will
/// wake the reporter for immediate emission (e.g. right before shutdown).
pub fn spawn_reporter(
    metrics: Arc<Metrics>,
    interval: Duration,
) -> (tokio::task::JoinHandle<()>, Arc<Notify>) {
    let wake = Arc::new(Notify::new());
    let wake_clone = wake.clone();

    let handle = tokio::spawn(async move {
        let start = Instant::now();
        let mut last = start;
        let mut last_hashes: u64 = 0;

        loop {
            tokio::select! {
                _ = tokio::time::sleep(interval) => {}
                _ = wake_clone.notified() => {}
            }

            let now = Instant::now();
            let hashes = metrics.hashes.load(Ordering::Relaxed);
            let dt = now.duration_since(last).as_secs_f64().max(0.001);
            let hr = (hashes - last_hashes) as f64 / dt;
            last = now;
            last_hashes = hashes;

            info!(
                hashrate_hps = format_args!("{:.1}", hr),
                total_hashes = hashes,
                solutions = metrics.solutions.load(Ordering::Relaxed),
                mints_ok = metrics.mints_ok.load(Ordering::Relaxed),
                mints_err = metrics.mints_err.load(Ordering::Relaxed),
                challenges_ok = metrics.challenges_ok.load(Ordering::Relaxed),
                http_errors = metrics.http_errors.load(Ordering::Relaxed),
                uptime_s = now.duration_since(start).as_secs(),
                "metrics"
            );
        }
    });

    (handle, wake)
}
