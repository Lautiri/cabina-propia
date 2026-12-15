//! Fleet sync agent: heartbeat, incremental outbox sync, remote config and remote commands.
//!
//! Offline-first by construction: everything runs on its own worker thread against local SQLite, the
//! network is only touched through [`FleetApi`], and nothing here is ever awaited by the guest flow, the
//! print queue or the capture path. The wire contract is documented in `docs/fleet-contract.md`.

pub mod actions;
pub mod commands;
pub mod config;
pub mod fake;
pub mod http;
pub mod outbox;
pub mod payload;
pub mod producers;
pub mod schedule;
pub mod service;
pub mod store;
pub mod time;

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::design_api::{ApiError, CancelToken};

/// Largest batch the server accepts per `/api/fleet/sync` request.
pub const MAX_BATCH: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    Booth,
    Mirror,
    Manual,
    Idle,
}

impl RunMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "booth" => Some(Self::Booth),
            "mirror" => Some(Self::Mirror),
            "manual" => Some(Self::Manual),
            "idle" => Some(Self::Idle),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CameraStatus {
    Ok,
    Missing,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrinterState {
    Ready,
    Offline,
    PaperOut,
    Error,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub state: PrinterState,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueDepths {
    pub print: u32,
    pub uploads: u32,
    pub media: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReport {
    pub camera: CameraStatus,
    pub printer: PrinterReport,
    pub disk_free_mb: u64,
    pub queues: QueueDepths,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatRequest {
    pub machine_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub app_version: String,
    pub mode: RunMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_event_id: Option<String>,
    pub uptime_sec: u64,
    pub status: StatusReport,
    pub config_version: u64,
    pub acked_commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteConfig {
    pub version: u64,
    pub settings: serde_json::Value,
}

/// `type` stays a string on purpose: an unknown type must deserialize (and be acked as unsupported), not fail the whole response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCommand {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatResponse {
    pub server_time: String,
    #[serde(default)]
    pub config: Option<RemoteConfig>,
    #[serde(default)]
    pub commands: Vec<RemoteCommand>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncKind {
    EventUpsert,
    EventSummary,
    SessionCounts,
}

impl SyncKind {
    pub const ALL: [SyncKind; 3] = [SyncKind::EventUpsert, SyncKind::EventSummary, SyncKind::SessionCounts];

    pub fn as_str(self) -> &'static str {
        match self {
            SyncKind::EventUpsert => "event_upsert",
            SyncKind::EventSummary => "event_summary",
            SyncKind::SessionCounts => "session_counts",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncItem {
    pub key: String,
    pub kind: SyncKind,
    pub payload: serde_json::Value,
    pub occurred_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRequest {
    pub machine_id: String,
    pub batch_id: String,
    pub items: Vec<SyncItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    pub key: String,
    pub code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncResponse {
    #[serde(default)]
    pub accepted: Vec<String>,
    #[serde(default)]
    pub rejected: Vec<Rejection>,
}

/// The server side of the fleet agent. HTTP in production, [`fake::FakeFleetApi`] in tests.
#[async_trait]
pub trait FleetApi: Send + Sync {
    async fn heartbeat(&self, req: &HeartbeatRequest, cancel: &CancelToken) -> Result<HeartbeatResponse, ApiError>;
    /// Replays are safe: the server dedupes by item key.
    async fn sync(&self, req: &SyncRequest, cancel: &CancelToken) -> Result<SyncResponse, ApiError>;
}

/// Hands out the current API client (it follows the operator's base URL / key without a restart).
pub trait FleetProvider: Send + Sync {
    fn api(&self) -> Result<Arc<dyn FleetApi>, ApiError>;
}
