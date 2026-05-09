//! Supervisor loop.
//!
//! One iteration = one mined token:
//!   1. `POST /challenge`
//!   2. Run the multi-threaded nonce search until a solution is found or
//!      a shutdown is requested.
//!   3. `POST /mint` with the winning nonce.
//!   4. Back off briefly on any error and continue.
//!
//! Errors are classified via `ApiError::is_retryable`. Unauthorized is fatal
//! — the human must update the cookie and restart the service.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Result, anyhow};
use tracing::{error, info, warn};

use crate::backoff::Backoff;
use crate::client::{ApiClient, ApiError, call_with_micro_retry};
use crate::config::Config;
use crate::metrics::{self, Metrics};
use crate::miner::{self, Found};

pub async fn run(cfg: Arc<Config>, shutdown: Arc<AtomicBool>) -> Result<()> {
    let api = Arc::new(ApiClient::new(&cfg)?);
    let metrics = Metrics::new();
    let (reporter_handle, _wake) = metrics::spawn_reporter(metrics.clone(), cfg.metrics_interval);

    // Sanity-check the session cookie before burning CPU.
    match api.me().await {
        Ok(v) => info!(me = %summarize_me(&v), "session verified"),
        Err(ApiError::Unauthorized) => {
            error!(
                "session cookie is invalid or expired. \
                 Log in at https://rpow2.com and update RPOW_SESSION_COOKIE in .env"
            );
            reporter_handle.abort();
            return Err(anyhow!("unauthorized"));
        }
        Err(e) => {
            // Non-fatal: the network might be temporarily down. Continue and
            // let the mining loop's backoff handle it.
            warn!(error = %e, "initial /me check failed; continuing with backoff");
        }
    }

    let mut backoff = Backoff::new(cfg.backoff_min, cfg.backoff_max);

    loop {
        if shutdown.load(Ordering::Relaxed) {
            break;
        }

        match mine_one(&api, &cfg, metrics.clone(), shutdown.clone()).await {
            Ok(()) => backoff.reset(),
            Err(MineError::Fatal(msg)) => {
                error!("fatal error: {msg}. Exiting.");
                break;
            }
            Err(MineError::Transient(e)) => {
                let delay = backoff.next_delay();
                warn!(error = %e, retry_in_ms = delay.as_millis() as u64, "retrying with backoff");
                // Sleep, but wake early on shutdown.
                let sleep = tokio::time::sleep(delay);
                tokio::pin!(sleep);
                loop {
                    tokio::select! {
                        _ = &mut sleep => break,
                        _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => {
                            if shutdown.load(Ordering::Relaxed) { return Ok(()); }
                        }
                    }
                }
            }
        }
    }

    reporter_handle.abort();
    Ok(())
}

enum MineError {
    /// Unauthorized / misconfiguration — stop the service.
    Fatal(String),
    /// Transient — retry with backoff.
    Transient(anyhow::Error),
}

async fn mine_one(
    api: &Arc<ApiClient>,
    cfg: &Arc<Config>,
    metrics: Arc<Metrics>,
    shutdown: Arc<AtomicBool>,
) -> std::result::Result<(), MineError> {
    // --- 1. Challenge ---
    let challenge = match call_with_micro_retry(|| api.challenge()).await {
        Ok(c) => {
            metrics.challenge_ok();
            c
        }
        Err(ApiError::Unauthorized) => {
            return Err(MineError::Fatal(
                "session cookie expired; update RPOW_SESSION_COOKIE and restart".into(),
            ));
        }
        Err(e) => {
            metrics.http_err();
            return Err(MineError::Transient(anyhow!("challenge failed: {e}")));
        }
    };

    info!(
        challenge_id = %challenge.challenge_id,
        difficulty_bits = challenge.difficulty_bits,
        prefix_len = challenge.nonce_prefix.len() / 2,
        "received challenge"
    );

    // --- 2. Mine ---
    let prefix = match hex::decode(&challenge.nonce_prefix) {
        Ok(p) => p,
        Err(e) => {
            metrics.http_err();
            return Err(MineError::Transient(anyhow!(
                "server returned non-hex nonce_prefix: {e}"
            )));
        }
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let mine_start = Instant::now();

    // Run the CPU search on a blocking thread so we don't starve the tokio
    // runtime. `miner::search` itself spawns `cfg.threads` plain std threads.
    let search_prefix = prefix;
    let difficulty = challenge.difficulty_bits;
    let threads = cfg.threads;
    let metrics_for_search = metrics.clone();
    let shutdown_for_search = shutdown.clone();
    let cancel_for_search = cancel.clone();

    let found: Option<Found> = tokio::task::spawn_blocking(move || {
        miner::search(
            search_prefix,
            difficulty,
            threads,
            metrics_for_search,
            shutdown_for_search,
            cancel_for_search,
        )
    })
    .await
    .map_err(|e| MineError::Transient(anyhow!("hash task join error: {e}")))?;

    if shutdown.load(Ordering::Relaxed) {
        return Ok(());
    }

    let found = match found {
        Some(f) => f,
        None => {
            // Search was cancelled without finding a solution. Either
            // shutdown (handled above) or a future feature (e.g. new
            // challenge preempting old one). Treat as transient no-op.
            return Ok(());
        }
    };

    let elapsed = mine_start.elapsed();
    let hr = found.hashes as f64 / elapsed.as_secs_f64().max(0.001);
    info!(
        nonce = found.nonce,
        hashes = found.hashes,
        elapsed_ms = found.elapsed_ms,
        hashrate_hps = format_args!("{hr:.0}"),
        difficulty_bits = challenge.difficulty_bits,
        "solution found"
    );

    // --- 3. Mint ---
    match call_with_micro_retry(|| api.mint(&challenge.challenge_id, found.nonce)).await {
        Ok(resp) => {
            let token_id = resp
                .token
                .as_ref()
                .and_then(|t| t.id.as_deref())
                .unwrap_or("(no id in response)");
            if let Some(err) = resp.error {
                metrics.mint_err();
                warn!(token_id, error = %err, message = resp.message.unwrap_or_default(),
                      "mint returned an error payload");
                return Err(MineError::Transient(anyhow!("mint error: {err}")));
            }
            metrics.mint_ok();
            info!(token_id, "token minted");
            Ok(())
        }
        Err(ApiError::Unauthorized) => Err(MineError::Fatal(
            "session cookie expired during mint; restart after updating cookie".into(),
        )),
        Err(e) => {
            metrics.mint_err();
            Err(MineError::Transient(anyhow!("mint failed: {e}")))
        }
    }
}

fn summarize_me(v: &serde_json::Value) -> String {
    // Extract a few identifying fields without dumping potentially-sensitive
    // data like emails into the logs.
    let mut parts = Vec::new();
    if let Some(email) = v.get("email").and_then(|x| x.as_str()) {
        parts.push(format!("email={}", redact_email(email)));
    }
    if let Some(bal) = v.get("balance").and_then(|x| x.as_str()) {
        parts.push(format!("balance={bal}"));
    } else if let Some(bal) = v.get("balance").and_then(|x| x.as_u64()) {
        parts.push(format!("balance={bal}"));
    }
    if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
        parts.push(format!("id={id}"));
    }
    if parts.is_empty() {
        "ok".to_string()
    } else {
        parts.join(" ")
    }
}

fn redact_email(e: &str) -> String {
    match e.split_once('@') {
        Some((local, domain)) => {
            let keep = local.chars().take(2).collect::<String>();
            format!("{keep}***@{domain}")
        }
        None => "***".to_string(),
    }
}
