//! Delivery of finished photos to Google Drive through the platform API.
//!
//! The wire contract is documented in `docs/booth-drive-contract.md`. Everything the rest of the app
//! needs goes through [`UploadApi`] (platform calls plus the resumable PUTs to Google), so tests swap in
//! [`fake::FakeDrive`] and no test needs a network.

pub mod fake;
pub mod http;
pub mod qr;
pub mod queue;
pub mod reader;
pub mod resumable;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum UploadError {
    #[error("the upload API is not configured")]
    NotConfigured,
    /// 401: needs the operator (bad key); retrying is pointless until it changes.
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    /// No usable connection (network error or timeout). Never consumes an attempt.
    #[error("offline: {0}")]
    Offline(String),
    /// 429. `retry_after` is what the server asked for.
    #[error("rate limited, retry in {retry_after:?}: {message}")]
    RateLimited { retry_after: Duration, message: String },
    /// The resumable session is gone (404/410); a new one must be requested.
    #[error("upload session expired")]
    SessionExpired,
    /// Worth retrying with backoff (5xx, malformed progress, ...).
    #[error("{0}")]
    Transient(String),
    /// Retrying cannot help (missing file, rejected request).
    #[error("{0}")]
    Permanent(String),
    /// The job was cancelled while a transfer was running.
    #[error("cancelled")]
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UploadKind {
    Photo,
    Strip,
    Video,
    Gif,
}

impl UploadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            UploadKind::Photo => "photo",
            UploadKind::Strip => "strip",
            UploadKind::Video => "video",
            UploadKind::Gif => "gif",
        }
    }

    pub fn parse(s: &str) -> UploadKind {
        match s {
            "photo" => UploadKind::Photo,
            "video" => UploadKind::Video,
            "gif" => UploadKind::Gif,
            _ => UploadKind::Strip,
        }
    }
}

/// `POST /api/booth/events`
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventFolderRequest {
    pub event_id: String,
    pub name: String,
    pub client_name: String,
    pub date: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderRef {
    pub folder_id: String,
    pub folder_url: String,
}

/// `POST /api/booth/uploads`
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateUploadRequest {
    pub event_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub kind: UploadKind,
    /// Same value for every file of one guest session; servers that do not group files ignore it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadSession {
    pub upload_id: String,
    pub session_uri: String,
    #[serde(default)]
    pub expires_at: Option<String>,
}

/// `POST /api/booth/uploads/{uploadId}/complete`
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareInfo {
    pub share_id: String,
    pub share_url: String,
    #[serde(default)]
    pub drive_file_id: Option<String>,
    /// One link for every file of the session; absent on servers without session pages.
    #[serde(default)]
    pub session_share_url: Option<String>,
}

/// Inclusive byte range of one chunk plus the total size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkRange {
    pub start: u64,
    pub end: u64,
    pub total: u64,
}

impl ChunkRange {
    pub fn len(&self) -> u64 {
        self.end - self.start + 1
    }
    pub fn is_empty(&self) -> bool {
        false
    }
}

/// What Google answered to a chunk or to a progress query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkOutcome {
    /// 308: `next_offset` bytes are persisted server-side.
    Continue { next_offset: u64 },
    /// 200/201: the file is complete.
    Done { file_id: String },
}

#[async_trait]
pub trait UploadApi: Send + Sync {
    async fn ensure_event_folder(&self, req: &EventFolderRequest) -> Result<FolderRef, UploadError>;
    async fn create_upload(&self, req: &CreateUploadRequest) -> Result<UploadSession, UploadError>;
    /// One resumable `PUT` straight to Google (no platform credentials).
    async fn put_chunk(&self, session_uri: &str, range: &ChunkRange, data: Vec<u8>) -> Result<ChunkOutcome, UploadError>;
    /// Empty `PUT` with `Content-Range: bytes */total`: asks how much Google has.
    async fn query_progress(&self, session_uri: &str, total: u64) -> Result<ChunkOutcome, UploadError>;
    async fn complete(&self, upload_id: &str, drive_file_id: &str) -> Result<ShareInfo, UploadError>;
}

/// Source of a ready-to-use client (re-reads settings so config changes apply immediately).
pub trait UploadApiProvider: Send + Sync {
    fn api(&self) -> Result<Arc<dyn UploadApi>, UploadError>;
}

pub struct StaticUploadProvider(pub Arc<dyn UploadApi>);

impl UploadApiProvider for StaticUploadProvider {
    fn api(&self) -> Result<Arc<dyn UploadApi>, UploadError> {
        Ok(self.0.clone())
    }
}
