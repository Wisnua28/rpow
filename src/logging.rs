//! Structured logging setup via the `tracing` ecosystem.
//!
//! Uses a compact, human-friendly formatter on stdout so `journalctl` and
//! `tmux`/`screen` render cleanly. Log level is controlled by the `RUST_LOG`
//! env var (tracing env-filter syntax), defaulting to `info`.

use tracing_subscriber::{EnvFilter, fmt};

pub fn init() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,rpow_miner=info"));

    fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_level(true)
        .with_ansi(false) // journalctl-friendly; no color escape sequences
        .compact()
        .init();
}
