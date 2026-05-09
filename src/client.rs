//! HTTP client wrapper around `reqwest`.
//!
//! Responsibilities:
//!   * Attach the session cookie and a stable `User-Agent`.
//!   * Short, explicit timeouts.
//!   * Classify errors into retryable vs. fatal (auth) for the supervisor.
//!   * Do light retries on *connect*-level failures so transient DNS/TCP
//!     blips don't bubble up as full backoff cycles.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, CONTENT_TYPE, COOKIE, USER_AGENT};
use reqwest::{Client, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;
use tracing::{debug, warn};

use crate::config::Config;
use crate::protocol::{ChallengeResponse, MintRequest, MintResponse};

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("unauthorized (session cookie missing or expired)")]
    Unauthorized,
    #[error("rate limited (retry after ~{0}s)")]
    RateLimited(u64),
    #[error("server returned {status}: {body}")]
    Server { status: u16, body: String },
    #[error("transport error: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("decode error: {0}")]
    Decode(String),
}

impl ApiError {
    /// Is this error worth retrying with backoff?
    #[allow(dead_code)] // exposed for future use by callers wiring custom retry policy
    pub fn is_retryable(&self) -> bool {
        match self {
            ApiError::Unauthorized => false, // human must re-auth
            ApiError::RateLimited(_) => true,
            ApiError::Transport(_) => true,
            ApiError::Decode(_) => true, // transient JSON truncation etc.
            ApiError::Server { status, .. } => {
                // 5xx, 408, 425, 429 are retryable; other 4xx are not.
                let s = *status;
                s >= 500 || s == 408 || s == 425 || s == 429
            }
        }
    }
}

pub struct ApiClient {
    http: Client,
    base: String,
    cookie: HeaderValue,
    user_agent: HeaderValue,
    worker_name: String,
}

impl ApiClient {
    pub fn new(cfg: &Arc<Config>) -> Result<Self> {
        // rustls, no system cert bundle needed beyond webpki-roots embedded by reqwest.
        // Connection pooling keeps keep-alive alive across request bursts.
        let http = Client::builder()
            .use_rustls_tls()
            .https_only(true)
            .timeout(cfg.http_timeout)
            .connect_timeout(Duration::from_secs(10))
            .tcp_keepalive(Some(Duration::from_secs(60)))
            .pool_idle_timeout(Some(Duration::from_secs(90)))
            .pool_max_idle_per_host(2)
            .gzip(true)
            .build()?;

        let ua = format!(
            "rpow-miner/{} ({})",
            env!("CARGO_PKG_VERSION"),
            cfg.worker_name
        );
        let user_agent = HeaderValue::from_str(&ua)
            .map_err(|_| anyhow!("RPOW_WORKER_NAME contains characters invalid for User-Agent"))?;
        let cookie = HeaderValue::from_str(&cfg.session_cookie)
            .map_err(|_| anyhow!("RPOW_SESSION_COOKIE contains invalid header characters"))?;

        Ok(Self {
            http,
            base: cfg.api_base.clone(),
            cookie,
            user_agent,
            worker_name: cfg.worker_name.clone(),
        })
    }

    fn headers(&self) -> HeaderMap {
        let mut h = HeaderMap::with_capacity(4);
        h.insert(USER_AGENT, self.user_agent.clone());
        h.insert(COOKIE, self.cookie.clone());
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));
        h
    }

    async fn send_json<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Req>,
    ) -> Result<Resp, ApiError> {
        let url = format!("{}{}", self.base, path);
        let mut req = self.http.request(method, &url).headers(self.headers());
        if let Some(b) = body {
            req = req.header(CONTENT_TYPE, "application/json").json(b);
        } else {
            // Fastify accepts empty body on POST; explicitly set no content.
            req = req.header(CONTENT_TYPE, "application/json");
        }

        let resp = req.send().await?;
        let status = resp.status();

        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ApiError::Unauthorized);
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            // Respect Retry-After if present; cap to a sane value.
            let retry = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(5)
                .clamp(1, 120);
            return Err(ApiError::RateLimited(retry));
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            let truncated: String = body.chars().take(512).collect();
            return Err(ApiError::Server {
                status: status.as_u16(),
                body: truncated,
            });
        }

        let bytes = resp.bytes().await?;
        serde_json::from_slice::<Resp>(&bytes).map_err(|e| {
            let preview: String = String::from_utf8_lossy(&bytes).chars().take(200).collect();
            ApiError::Decode(format!("{e}; body preview: {preview}"))
        })
    }

    /// `POST /challenge` — ask the server for a new PoW task.
    pub async fn challenge(&self) -> Result<ChallengeResponse, ApiError> {
        // send_json needs a Serialize type for `body`, so we use a phantom
        // `Option::<()>::None` via a helper to avoid allocating for GET-like POSTs.
        self.send_json::<(), ChallengeResponse>(
            reqwest::Method::POST,
            "/challenge",
            None,
        )
        .await
    }

    /// `POST /mint` — submit a solved nonce.
    pub async fn mint(
        &self,
        challenge_id: &str,
        solution_nonce: u64,
    ) -> Result<MintResponse, ApiError> {
        let body = MintRequest {
            challenge_id,
            solution_nonce: solution_nonce.to_string(),
            worker: Some(&self.worker_name),
        };
        self.send_json::<MintRequest, MintResponse>(reqwest::Method::POST, "/mint", Some(&body))
            .await
    }

    /// `GET /me` — cheap way to sanity-check the session cookie on startup.
    pub async fn me(&self) -> Result<serde_json::Value, ApiError> {
        let url = format!("{}/me", self.base);
        let resp = self
            .http
            .get(&url)
            .headers(self.headers())
            .send()
            .await?;
        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ApiError::Unauthorized);
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(ApiError::Server {
                status: status.as_u16(),
                body: body.chars().take(256).collect(),
            });
        }
        let v = resp
            .json::<serde_json::Value>()
            .await
            .map_err(|e| ApiError::Decode(e.to_string()))?;
        debug!(?v, "/me response");
        Ok(v)
    }
}

/// Quick best-effort one-shot retry wrapper for *connect*-level glitches.
/// The supervisor does full exponential backoff on top of this.
pub async fn call_with_micro_retry<F, Fut, T>(mut f: F) -> Result<T, ApiError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, ApiError>>,
{
    match f().await {
        Ok(v) => Ok(v),
        Err(e) if matches!(&e, ApiError::Transport(te) if te.is_connect() || te.is_timeout()) => {
            warn!(error = %e, "transient transport failure, one quick retry");
            tokio::time::sleep(Duration::from_millis(250)).await;
            f().await
        }
        Err(e) => Err(e),
    }
}
