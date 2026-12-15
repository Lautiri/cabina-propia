//! reqwest-backed [`FleetApi`]. Reuses the design API's HTTP client: same base URL, same bearer key,
//! same retry / `Retry-After` / error mapping.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::{FleetApi, FleetProvider, HeartbeatRequest, HeartbeatResponse, SyncRequest, SyncResponse};
use crate::db::Db;
use crate::design_api::config::ConfigStore;
use crate::design_api::http::{HttpDesignApi, HttpOptions};
use crate::design_api::secret::SecretStore;
use crate::design_api::{ApiError, CancelToken};

pub struct HttpFleetApi {
    http: HttpDesignApi,
}

impl HttpFleetApi {
    pub fn new(http: HttpDesignApi) -> Self {
        Self { http }
    }
}

fn parse<T: for<'de> serde::Deserialize<'de>>(body: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|e| ApiError::Malformed(e.to_string()))
}

#[async_trait]
impl FleetApi for HttpFleetApi {
    async fn heartbeat(&self, req: &HeartbeatRequest, cancel: &CancelToken) -> Result<HeartbeatResponse, ApiError> {
        let body = serde_json::to_string(req).map_err(|e| ApiError::BadRequest(e.to_string()))?;
        parse(&self.http.post_json("/api/fleet/heartbeat", body, cancel).await?)
    }

    async fn sync(&self, req: &SyncRequest, cancel: &CancelToken) -> Result<SyncResponse, ApiError> {
        let body = serde_json::to_string(req).map_err(|e| ApiError::BadRequest(e.to_string()))?;
        parse(&self.http.post_json("/api/fleet/sync", body, cancel).await?)
    }
}

/// Builds the client from the operator's API configuration, rebuilding only when it changes.
pub struct HttpFleetProvider {
    db: Db,
    secrets: Arc<dyn SecretStore>,
    opts: HttpOptions,
    current: Mutex<Option<(String, String, Arc<dyn FleetApi>)>>,
}

impl HttpFleetProvider {
    pub fn new(db: Db, secrets: Arc<dyn SecretStore>, opts: HttpOptions) -> Self {
        Self { db, secrets, opts, current: Mutex::new(None) }
    }
}

impl FleetProvider for HttpFleetProvider {
    fn api(&self) -> Result<Arc<dyn FleetApi>, ApiError> {
        let (url, key) = ConfigStore { db: &self.db, secrets: self.secrets.as_ref() }.load()?;
        let mut cur = self.current.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((u, k, api)) = cur.as_ref() {
            if *u == url && k == key.expose() {
                return Ok(api.clone());
            }
        }
        let api: Arc<dyn FleetApi> = Arc::new(HttpFleetApi::new(HttpDesignApi::new(&url, key.clone(), self.opts.clone())?));
        *cur = Some((url, key.expose().to_string(), api.clone()));
        Ok(api)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::design_api::testserver::{Reply, TestServer};
    use crate::design_api::ApiKey;
    use crate::fleet::{CameraStatus, PrinterReport, PrinterState, QueueDepths, RunMode, StatusReport};

    fn fast() -> HttpOptions {
        HttpOptions { request_timeout: Duration::from_millis(400), max_attempts: 3, base_delay: Duration::from_millis(5), max_delay: Duration::from_millis(20), ..HttpOptions::default() }
    }
    fn api(s: &TestServer) -> HttpFleetApi {
        HttpFleetApi::new(HttpDesignApi::new(&s.base_url, ApiKey::new("K-secret"), fast()).unwrap())
    }
    fn hb() -> HeartbeatRequest {
        HeartbeatRequest {
            machine_id: "m1".into(),
            label: None,
            app_version: "0.1.0".into(),
            mode: RunMode::Booth,
            active_event_id: None,
            uptime_sec: 5,
            status: StatusReport {
                camera: CameraStatus::Ok,
                printer: PrinterReport { name: None, state: PrinterState::Ready },
                disk_free_mb: 100,
                queues: QueueDepths::default(),
                last_error: None,
            },
            config_version: 0,
            acked_commands: vec![],
        }
    }

    #[tokio::test]
    async fn heartbeat_posts_bearer_json_and_parses_unknown_command_types() {
        let s = TestServer::start(vec![Reply::json(
            200,
            r#"{"serverTime":"2026-01-01T00:00:00Z","config":{"version":3,"settings":{"copies":2}},"commands":[{"id":"c1","type":"refresh_config"},{"id":"c2","type":"self_destruct"}]}"#,
        )]);
        let r = api(&s).heartbeat(&hb(), &CancelToken::new()).await.unwrap();
        assert_eq!(r.config.unwrap().version, 3);
        assert_eq!(r.commands.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), ["refresh_config", "self_destruct"]);
        let req = &s.requests()[0];
        assert_eq!((req.method.as_str(), req.path.as_str()), ("POST", "/api/fleet/heartbeat"));
        assert_eq!(req.header("authorization"), Some("Bearer K-secret"));
        assert!(req.body.contains(r#""machineId":"m1""#));
    }

    #[tokio::test]
    async fn sync_machine_bound_to_another_key_is_forbidden() {
        let s = TestServer::start(vec![Reply::json(403, r#"{"error":"Esta máquina pertenece a otra clave."}"#)]);
        let req = SyncRequest { machine_id: "m1".into(), batch_id: "b".into(), items: vec![] };
        let e = api(&s).sync(&req, &CancelToken::new()).await.unwrap_err();
        assert_eq!(e, ApiError::Forbidden("Esta máquina pertenece a otra clave.".into()));
        assert_eq!(s.requests().len(), 1, "403 is not retried");
    }

    #[tokio::test]
    async fn sync_retries_5xx_and_parses_partial_acceptance() {
        let s = TestServer::start(vec![Reply::json(503, "{}"), Reply::json(200, r#"{"accepted":["a"],"rejected":[{"key":"b","code":"invalid"}]}"#)]);
        let req = SyncRequest { machine_id: "m1".into(), batch_id: "b".into(), items: vec![] };
        let r = api(&s).sync(&req, &CancelToken::new()).await.unwrap();
        assert_eq!((r.accepted, r.rejected.len()), (vec!["a".to_string()], 1));
        assert_eq!(s.requests().len(), 2);
    }
}
