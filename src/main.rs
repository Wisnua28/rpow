//! rpow-miner entry point.
//!
//! Sets up logging, loads configuration, spawns the supervisor worker, and
//! handles SIGINT/SIGTERM for graceful shutdown.

mod backoff;
mod client;
mod config;
mod logging;
mod metrics;
mod miner;
mod protocol;
mod worker;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use tokio::signal::unix::{SignalKind, signal};
use tracing::{error, info};

use crate::config::Config;

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<()> {
    // Load .env file if present (ignored if missing).
    let _ = dotenvy::dotenv();

    logging::init();

    let cfg = match Config::from_env() {
        Ok(c) => Arc::new(c),
        Err(e) => {
            eprintln!("configuration error: {e:#}");
            std::process::exit(2);
        }
    };

    info!(
        worker = %cfg.worker_name,
        api = %cfg.api_base,
        threads = cfg.threads,
        wallet = %cfg.wallet_label(),
        "rpow-miner starting"
    );

    // Shared shutdown flag read by the hashing threads and the supervisor.
    let shutdown = Arc::new(AtomicBool::new(false));

    // Signal handlers. Two SIGINTs = hard abort (handled by the second ctrl-c
    // causing the process to fall through to normal interrupt behavior).
    let shutdown_sig = shutdown.clone();
    tokio::spawn(async move {
        let mut sigint = signal(SignalKind::interrupt()).expect("install SIGINT handler");
        let mut sigterm = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! {
            _ = sigint.recv()  => info!("received SIGINT, shutting down..."),
            _ = sigterm.recv() => info!("received SIGTERM, shutting down..."),
        }
        shutdown_sig.store(true, Ordering::SeqCst);
    });

    // Run the supervisor. It only returns on shutdown or unrecoverable error.
    if let Err(e) = worker::run(cfg, shutdown.clone()).await {
        error!("supervisor exited with error: {e:#}");
        return Err(e);
    }

    info!("rpow-miner exited cleanly");
    Ok(())
}
