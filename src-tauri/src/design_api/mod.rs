//! Client for the design platform API (service-key authenticated).
//!
//! The real contract is documented in `docs/design-api-contract.md`. Everything the rest of the app
//! needs goes through [`DesignApi`], so tests (and offline operation) can swap in [`fake::FakeDesignApi`].

pub mod cache;
pub mod config;
pub mod fake;
pub mod http;
pub mod precheck;
pub mod secret;
pub mod service;

#[cfg(test)]
pub(crate) mod testserver;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

/// Remote design metadata, as listed by `GET /api/platform/design`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub age: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub created_at: String,
    /// Current version; bumps whenever the design is iterated. Used as the cache validator.
    #[serde(default = "one")]
    pub version: u32,
}

fn one() -> u32 {
    1
}

/// One design with its overlay PNG (the platform returns both in a single response).
#[derive(Debug, Clone, PartialEq)]
pub struct DesignDetail {
    pub summary: DesignSummary,
    /// Version of the returned image.
    pub version: u32,
    pub png: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateParams {
    pub name: String,
    pub age: String,
    pub date: String,
    pub theme: String,
    /// One of the platform's category ids (e.g. `quinceanos`); optional.
    #[serde(default)]
    pub category: Option<String>,
}

impl GenerateParams {
    /// Mirrors the platform's validation (name, age, date and theme are required).
    pub fn validate(&self) -> Result<(), ApiError> {
        let missing = [("name", &self.name), ("age", &self.age), ("date", &self.date), ("theme", &self.theme)]
            .iter()
            .filter(|(_, v)| v.trim().is_empty())
            .map(|(k, _)| *k)
            .collect::<Vec<_>>();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(ApiError::BadRequest(format!("missing fields: {}", missing.join(", "))))
        }
    }
}

/// Result of a generation: the new design id plus its overlay PNG.
#[derive(Debug, Clone, PartialEq)]
pub struct Generated {
    pub id: String,
    pub png: Vec<u8>,
}

/// An API key that never prints itself.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey(***)")
    }
}

impl std::fmt::Display for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

/// Replaces every occurrence of `secret` in `text`.
pub fn redact(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        text.to_string()
    } else {
        text.replace(secret, "***")
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ApiError {
    #[error("the design API is not configured")]
    NotConfigured,
    /// 401. The message is the server's Spanish body.
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    /// 429 after the allowed waits. `retry_after` is what the server asked for.
    #[error("rate limited, retry in {retry_after:?}: {message}")]
    RateLimited { retry_after: Duration, message: String },
    /// 403: the key is valid but not allowed (e.g. a fleet machine id bound to another key).
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("server error {status}: {message}")]
    Server { status: u16, message: String },
    #[error("network error: {0}")]
    Network(String),
    #[error("request timed out")]
    Timeout,
    #[error("malformed response: {0}")]
    Malformed(String),
    #[error("cancelled")]
    Cancelled,
}

impl ApiError {
    /// True when the failure means "no usable connection" (cache fallback applies).
    pub fn is_offline(&self) -> bool {
        matches!(self, ApiError::Network(_) | ApiError::Timeout)
    }

    /// Stable code for the UI.
    pub fn code(&self) -> &'static str {
        match self {
            ApiError::NotConfigured => "not_configured",
            ApiError::Unauthorized(_) => "unauthorized",
            ApiError::RateLimited { .. } => "rate_limited",
            ApiError::Forbidden(_) => "forbidden",
            ApiError::NotFound(_) => "not_found",
            ApiError::BadRequest(_) => "bad_request",
            ApiError::Server { .. } => "server",
            ApiError::Network(_) => "network",
            ApiError::Timeout => "timeout",
            ApiError::Malformed(_) => "malformed",
            ApiError::Cancelled => "cancelled",
        }
    }
}

/// Cooperative cancellation shared between a command and the request it started.
#[derive(Clone, Default)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

#[derive(Default)]
struct CancelInner {
    cancelled: AtomicBool,
    notify: Notify,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }
    /// Resolves once cancelled (immediately if it already was).
    pub async fn cancelled(&self) {
        loop {
            let waiter = self.inner.notify.notified();
            if self.is_cancelled() {
                return;
            }
            waiter.await;
        }
    }
}

/// Progress reported while a generation request is in flight.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub enum Progress {
    Submitting,
    /// The platform renders synchronously; this heartbeat keeps the UI alive.
    Waiting { elapsed_secs: u64 },
    Saving,
}

pub type ProgressSink = Arc<dyn Fn(Progress) + Send + Sync>;

#[async_trait]
pub trait DesignApi: Send + Sync {
    /// Lightweight connectivity + auth check.
    async fn ping(&self, cancel: &CancelToken) -> Result<(), ApiError> {
        self.list_designs(cancel).await.map(|_| ())
    }
    async fn list_designs(&self, cancel: &CancelToken) -> Result<Vec<DesignSummary>, ApiError>;
    /// Metadata plus overlay of one design (`version` pins an older one).
    async fn get_design(&self, id: &str, version: Option<u32>, cancel: &CancelToken) -> Result<DesignDetail, ApiError>;
    /// Overlay PNG bytes with the version they belong to.
    async fn download_overlay(&self, id: &str, cancel: &CancelToken) -> Result<(u32, Vec<u8>), ApiError> {
        let d = self.get_design(id, None, cancel).await?;
        Ok((d.version, d.png))
    }
    /// Raw PNG for gallery tiles.
    async fn download_thumb(&self, id: &str, cancel: &CancelToken) -> Result<Vec<u8>, ApiError>;
    /// Generates a new design. Long-running (tens of seconds); honors `cancel` and the client timeout.
    async fn generate_design(
        &self,
        params: &GenerateParams,
        progress: ProgressSink,
        cancel: &CancelToken,
    ) -> Result<Generated, ApiError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_never_prints() {
        let k = ApiKey::new("sekret-123");
        assert!(!format!("{k:?}").contains("sekret"));
        assert!(!format!("{k}").contains("sekret"));
        assert_eq!(k.expose(), "sekret-123");
    }

    #[test]
    fn redact_replaces_every_occurrence() {
        assert_eq!(redact("a sekret b sekret", "sekret"), "a *** b ***");
        assert_eq!(redact("nothing", ""), "nothing");
    }

    #[test]
    fn generate_params_require_core_fields() {
        let mut p = GenerateParams { name: "Ana".into(), age: "15".into(), date: "2026-01-01".into(), theme: "flores".into(), category: None };
        assert!(p.validate().is_ok());
        p.theme = "  ".into();
        p.name.clear();
        let e = p.validate().unwrap_err().to_string();
        assert!(e.contains("name") && e.contains("theme") && !e.contains("age"));
    }

    #[tokio::test]
    async fn cancel_token_wakes_waiters_and_is_sticky() {
        let t = CancelToken::new();
        let t2 = t.clone();
        let h = tokio::spawn(async move { t2.cancelled().await });
        tokio::task::yield_now().await;
        t.cancel();
        h.await.unwrap();
        t.cancelled().await; // already cancelled: returns immediately
        assert!(t.is_cancelled());
    }
}
