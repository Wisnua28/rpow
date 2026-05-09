//! Configuration loaded from environment variables.
//!
//! All config lives in env vars (which also works for `.env` files via
//! `dotenvy` and for `systemd`'s `EnvironmentFile=`). Values are validated at
//! startup; any malformed value aborts before a network call is issued.

use std::time::Duration;

use anyhow::{Context, Result, anyhow};

#[derive(Debug, Clone)]
pub struct Config {
    pub api_base: String,
    pub session_cookie: String,
    pub worker_name: String,
    pub wallet_address: String,
    pub threads: usize,
    pub http_timeout: Duration,
    pub metrics_interval: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let api_base = env_or("RPOW_API_BASE", "https://api.rpow2.com");
        let session_cookie = std::env::var("RPOW_SESSION_COOKIE")
            .map_err(|_| anyhow!("RPOW_SESSION_COOKIE is required (see README)"))?
            .trim()
            .to_string();
        if session_cookie.is_empty() {
            return Err(anyhow!("RPOW_SESSION_COOKIE must not be empty"));
        }

        let worker_name = env_or("RPOW_WORKER_NAME", "rpow-miner");
        let wallet_address = env_or("RPOW_WALLET_ADDRESS", "");

        let threads = parse_env::<usize>("RPOW_THREADS", 0)?;
        let threads = if threads == 0 {
            num_cpus::get().max(1)
        } else {
            threads
        };

        let http_timeout =
            Duration::from_secs(parse_env::<u64>("RPOW_HTTP_TIMEOUT_SECS", 20)?.max(1));
        let metrics_interval =
            Duration::from_secs(parse_env::<u64>("RPOW_METRICS_INTERVAL_SECS", 30)?.max(1));
        let backoff_min =
            Duration::from_millis(parse_env::<u64>("RPOW_BACKOFF_MIN_MS", 500)?.max(50));
        let backoff_max =
            Duration::from_millis(parse_env::<u64>("RPOW_BACKOFF_MAX_MS", 60_000)?.max(1_000));
        if backoff_max < backoff_min {
            return Err(anyhow!("RPOW_BACKOFF_MAX_MS must be >= RPOW_BACKOFF_MIN_MS"));
        }

        // api_base must not end with a trailing slash so that `"{base}{/path}"` works.
        let api_base = api_base.trim_end_matches('/').to_string();

        Ok(Self {
            api_base,
            session_cookie,
            worker_name,
            wallet_address,
            threads,
            http_timeout,
            metrics_interval,
            backoff_min,
            backoff_max,
        })
    }

    pub fn wallet_label(&self) -> &str {
        if self.wallet_address.is_empty() {
            "(account-based)"
        } else {
            &self.wallet_address
        }
    }
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn parse_env<T: std::str::FromStr>(name: &str, default: T) -> Result<T>
where
    <T as std::str::FromStr>::Err: std::fmt::Display,
{
    match std::env::var(name) {
        Ok(v) if !v.trim().is_empty() => v
            .trim()
            .parse::<T>()
            .map_err(|e| anyhow!("invalid {name}: {e}"))
            .context("parsing env var"),
        _ => Ok(default),
    }
}
