//! Shared HTTP plumbing: a polite client (user agent, timeouts), retries with Retry-After
//! handling, and optional per-service throttling.

use std::sync::Arc;
use std::time::Duration;

use reqwest::{RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;

use crate::throttle::Throttle;
use crate::{Error, Result, VERSION};

/// User agent sent to all upstream services. MusicBrainz asks for contact information; the
/// operator may supply it via `JAMMIE_HTTP_CONTACT`, otherwise none is sent.
pub fn user_agent(contact: Option<&str>) -> String {
    match contact {
        Some(c) if !c.trim().is_empty() => format!("Jammie/{VERSION} ( {} )", c.trim()),
        _ => format!("Jammie/{VERSION} ( self-hosted music server )"),
    }
}

/// Browser-like user agent for sites that serve degraded pages to unknown clients.
pub const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";

/// reqwest is built with `rustls-no-provider`: select ring as the process-wide rustls
/// provider. Must run before any reqwest client is built (object_store builds its own).
/// Idempotent.
pub fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub fn build_client(ua: &str) -> reqwest::Client {
    install_crypto_provider();
    reqwest::Client::builder()
        .user_agent(ua)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .pool_idle_timeout(Duration::from_secs(60))
        .build()
        .expect("failed to build HTTP client")
}

/// A service-scoped HTTP helper.
#[derive(Clone)]
pub struct Http {
    pub client: reqwest::Client,
    pub service: &'static str,
    throttle: Option<Arc<Throttle>>,
    max_retries: u32,
}

impl Http {
    pub fn new(client: reqwest::Client, service: &'static str) -> Self {
        Self { client, service, throttle: None, max_retries: 3 }
    }

    pub fn with_throttle(mut self, t: Arc<Throttle>) -> Self {
        self.throttle = Some(t);
        self
    }

    pub fn with_retries(mut self, n: u32) -> Self {
        self.max_retries = n;
        self
    }

    pub fn throttle(&self) -> Option<&Arc<Throttle>> {
        self.throttle.as_ref()
    }

    /// Send a request built by `build` (called again for each retry). Returns the response only
    /// if it has a success status; maps 404 to `NotFound`, 401/403 to `Unauthorized`, 429 to
    /// `RateLimited` (after retries), other failures to `Upstream`.
    pub async fn send(&self, build: impl Fn() -> RequestBuilder) -> Result<Response> {
        let mut attempt = 0;
        loop {
            if let Some(t) = &self.throttle {
                t.wait().await;
            }
            let res = build().send().await;
            let resp = match res {
                Ok(r) => r,
                Err(e) => {
                    if attempt < self.max_retries && (e.is_timeout() || e.is_connect() || e.is_request()) {
                        attempt += 1;
                        tokio::time::sleep(backoff(attempt)).await;
                        continue;
                    }
                    return Err(Error::Http(e));
                }
            };
            let status = resp.status();
            if status.is_success() {
                return Ok(resp);
            }
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .map(Duration::from_secs);
            let retryable = matches!(
                status,
                StatusCode::TOO_MANY_REQUESTS
                    | StatusCode::SERVICE_UNAVAILABLE
                    | StatusCode::BAD_GATEWAY
                    | StatusCode::GATEWAY_TIMEOUT
                    | StatusCode::INTERNAL_SERVER_ERROR
            );
            if retryable && attempt < self.max_retries {
                attempt += 1;
                let wait = retry_after.unwrap_or_else(|| backoff(attempt)).min(Duration::from_secs(60));
                if let Some(t) = &self.throttle {
                    t.back_off(wait).await;
                } else {
                    tokio::time::sleep(wait).await;
                }
                continue;
            }
            let body = resp.text().await.unwrap_or_default();
            let snippet: String = body.chars().take(300).collect();
            return Err(match status {
                StatusCode::NOT_FOUND => Error::NotFound(format!("{}: {}", self.service, snippet)),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                    Error::Unauthorized(format!("{} returned {status}: {snippet}", self.service))
                }
                StatusCode::TOO_MANY_REQUESTS => Error::RateLimited(self.service.to_string()),
                _ => Error::upstream(self.service, format!("HTTP {status}: {snippet}")),
            });
        }
    }

    pub async fn json<T: DeserializeOwned>(&self, build: impl Fn() -> RequestBuilder) -> Result<T> {
        let resp = self.send(build).await?;
        let bytes = resp.bytes().await?;
        serde_json::from_slice(&bytes).map_err(|e| {
            let snippet: String = String::from_utf8_lossy(&bytes).chars().take(200).collect();
            Error::upstream(self.service, format!("unexpected response ({e}): {snippet}"))
        })
    }

    pub async fn text(&self, build: impl Fn() -> RequestBuilder) -> Result<String> {
        Ok(self.send(build).await?.text().await?)
    }
}

fn backoff(attempt: u32) -> Duration {
    let base = 500u64 * 2u64.pow(attempt.min(6));
    Duration::from_millis(base + fastrand::u64(0..250))
}
