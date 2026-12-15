//! In-memory [`FleetApi`] for tests: scripted heartbeat responses, failure injection, a server-side dedupe of
//! sync items (like the real one) and call recording.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::{FleetApi, FleetProvider, HeartbeatRequest, HeartbeatResponse, Rejection, SyncRequest, SyncResponse};
use crate::design_api::{ApiError, CancelToken};

#[derive(Default)]
struct State {
    offline: bool,
    fail_with: Option<ApiError>,
    heartbeats: Vec<HeartbeatRequest>,
    syncs: Vec<SyncRequest>,
    responses: VecDeque<HeartbeatResponse>,
    /// key -> rejection code, applied on sync.
    reject: HashMap<String, String>,
    /// Keys the "server" has stored (idempotency).
    stored: HashSet<String>,
    /// Keys accepted but silently omitted from `accepted` (lost response simulation is done by `lose_sync_response`).
    lose_sync_response: bool,
}

#[derive(Default)]
pub struct FakeFleetApi {
    state: Mutex<State>,
}

impl FakeFleetApi {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn set_offline(&self, offline: bool) {
        self.lock().offline = offline;
    }
    pub fn fail_with(&self, e: Option<ApiError>) {
        self.lock().fail_with = e;
    }
    /// Next heartbeat answers with this (then back to the empty default).
    pub fn push_response(&self, r: HeartbeatResponse) {
        self.lock().responses.push_back(r);
    }
    pub fn reject_key(&self, key: &str, code: &str) {
        self.lock().reject.insert(key.into(), code.into());
    }
    /// The server stores the batch but the response never arrives (network drop after processing).
    pub fn lose_sync_response(&self, lose: bool) {
        self.lock().lose_sync_response = lose;
    }
    pub fn heartbeats(&self) -> Vec<HeartbeatRequest> {
        self.lock().heartbeats.clone()
    }
    pub fn syncs(&self) -> Vec<SyncRequest> {
        self.lock().syncs.clone()
    }
    pub fn stored_keys(&self) -> HashSet<String> {
        self.lock().stored.clone()
    }
    fn gate(&self) -> Result<(), ApiError> {
        let s = self.lock();
        if s.offline {
            return Err(ApiError::Network("offline".into()));
        }
        s.fail_with.clone().map_or(Ok(()), Err)
    }
}

pub fn response(config: Option<super::RemoteConfig>, commands: Vec<(&str, &str)>) -> HeartbeatResponse {
    HeartbeatResponse {
        server_time: "2026-01-01T00:00:00Z".into(),
        config,
        commands: commands.into_iter().map(|(id, kind)| super::RemoteCommand { id: id.into(), kind: kind.into() }).collect(),
    }
}

#[async_trait]
impl FleetApi for FakeFleetApi {
    async fn heartbeat(&self, req: &HeartbeatRequest, _: &CancelToken) -> Result<HeartbeatResponse, ApiError> {
        self.lock().heartbeats.push(req.clone());
        self.gate()?;
        Ok(self.lock().responses.pop_front().unwrap_or_else(|| response(None, vec![])))
    }

    async fn sync(&self, req: &SyncRequest, _: &CancelToken) -> Result<SyncResponse, ApiError> {
        self.lock().syncs.push(req.clone());
        self.gate()?;
        let mut s = self.lock();
        let mut out = SyncResponse::default();
        for item in &req.items {
            if let Some(code) = s.reject.get(&item.key).cloned() {
                out.rejected.push(Rejection { key: item.key.clone(), code });
            } else {
                s.stored.insert(item.key.clone());
                out.accepted.push(item.key.clone());
            }
        }
        if s.lose_sync_response {
            return Err(ApiError::Timeout);
        }
        Ok(out)
    }
}

pub struct FakeProvider(pub Arc<FakeFleetApi>);

impl FleetProvider for FakeProvider {
    fn api(&self) -> Result<Arc<dyn FleetApi>, ApiError> {
        Ok(self.0.clone())
    }
}
