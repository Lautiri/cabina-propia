//! reqwest-backed [`UploadApi`]. Platform calls carry the bearer key; the resumable `PUT`s go straight to
//! Google's session URI and never see it. One attempt per call: retry, backoff and pausing live in the queue.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Method;
use serde::{Deserialize, Serialize};

use super::resumable::{content_range, interpret_response, status_content_range};
use super::{
    ChunkOutcome, ChunkRange, CreateUploadRequest, EventFolderRequest, FolderRef, ShareInfo, UploadApi, UploadApiProvider, UploadError,
    UploadSession,
};
use crate::db::Db;
use crate::design_api::config::ConfigStore;
use crate::design_api::secret::SecretStore;
use crate::design_api::{redact, ApiError, ApiKey};

#[derive(Debug, Clone)]
pub struct HttpOptions {
    pub request_timeout: Duration,
    /// A chunk can be several MiB on a slow venue connection.
    pub chunk_timeout: Duration,
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self { request_timeout: Duration::from_secs(20), chunk_timeout: Duration::from_secs(120) }
    }
}

pub struct HttpUploadApi {
    client: reqwest::Client,
    base_url: String,
    key: ApiKey,
    opts: HttpOptions,
}

impl std::fmt::Debug for HttpUploadApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpUploadApi").field("base_url", &self.base_url).field("key", &self.key).finish()
    }
}

struct Reply {
    status: u16,
    retry_after: Option<u64>,
    range: Option<String>,
    body: Vec<u8>,
}

impl HttpUploadApi {
    pub fn new(base_url: &str, key: ApiKey, opts: HttpOptions) -> Result<Self, UploadError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| UploadError::Permanent(redact(&e.to_string(), key.expose())))?;
        Ok(Self { client, base_url: base_url.trim_end_matches('/').to_string(), key, opts })
    }

    fn safe_segment(id: &str) -> Result<&str, UploadError> {
        if !id.is_empty() && id.len() <= 120 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            Ok(id)
        } else {
            Err(UploadError::Permanent("invalid upload id".into()))
        }
    }

    fn net_err(&self, e: reqwest::Error) -> UploadError {
        UploadError::Offline(redact(&e.without_url().to_string(), self.key.expose()))
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Reply, UploadError> {
        let resp = req.send().await.map_err(|e| self.net_err(e))?;
        let status = resp.status().as_u16();
        let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let retry_after = header("retry-after").and_then(|v| v.trim().parse::<u64>().ok());
        let range = header("range");
        let body = resp.bytes().await.map_err(|e| self.net_err(e))?.to_vec();
        Ok(Reply { status, retry_after, range, body })
    }

    fn message(&self, body: &[u8]) -> String {
        #[derive(Deserialize)]
        struct E {
            error: String,
        }
        let text = serde_json::from_slice::<E>(body).map(|e| e.error).unwrap_or_else(|_| String::from_utf8_lossy(body).chars().take(200).collect());
        redact(&text, self.key.expose())
    }

    /// Platform call: JSON in, JSON out, Spanish error bodies mapped to typed errors.
    async fn post<B: Serialize, T: for<'de> Deserialize<'de>>(&self, path: &str, body: &B) -> Result<T, UploadError> {
        let payload = serde_json::to_string(body).map_err(|e| UploadError::Permanent(e.to_string()))?;
        let req = self
            .client
            .request(Method::POST, format!("{}{}", self.base_url, path))
            .bearer_auth(self.key.expose())
            .header("content-type", "application/json")
            .timeout(self.opts.request_timeout)
            .body(payload);
        let r = self.send(req).await?;
        match r.status {
            200..=299 => serde_json::from_slice(&r.body).map_err(|e| UploadError::Transient(format!("malformed response: {e}"))),
            401 => Err(UploadError::Unauthorized(self.message(&r.body))),
            429 => Err(UploadError::RateLimited { retry_after: Duration::from_secs(r.retry_after.unwrap_or(30)), message: self.message(&r.body) }),
            408 | 500..=599 => Err(UploadError::Transient(format!("{} ({})", self.message(&r.body), r.status))),
            s => Err(UploadError::Permanent(format!("{} ({s})", self.message(&r.body)))),
        }
    }

    async fn put_to_session(&self, session_uri: &str, content_range: String, data: Vec<u8>, total: u64) -> Result<ChunkOutcome, UploadError> {
        if !(session_uri.starts_with("https://") || session_uri.starts_with("http://")) {
            return Err(UploadError::Permanent("invalid session uri".into()));
        }
        // Deliberately no bearer: the session URI is already authorized.
        let req = self.client.put(session_uri).header("content-range", content_range).timeout(self.opts.chunk_timeout).body(data);
        let r = self.send(req).await?;
        interpret_response(r.status, r.range.as_deref(), r.retry_after, &r.body, total)
    }
}

#[async_trait]
impl UploadApi for HttpUploadApi {
    async fn ensure_event_folder(&self, req: &EventFolderRequest) -> Result<FolderRef, UploadError> {
        self.post("/api/booth/events", req).await
    }

    async fn create_upload(&self, req: &CreateUploadRequest) -> Result<UploadSession, UploadError> {
        self.post("/api/booth/uploads", req).await
    }

    async fn put_chunk(&self, session_uri: &str, range: &ChunkRange, data: Vec<u8>) -> Result<ChunkOutcome, UploadError> {
        self.put_to_session(session_uri, content_range(range), data, range.total).await
    }

    async fn query_progress(&self, session_uri: &str, total: u64) -> Result<ChunkOutcome, UploadError> {
        self.put_to_session(session_uri, status_content_range(total), Vec::new(), total).await
    }

    async fn complete(&self, upload_id: &str, drive_file_id: &str) -> Result<ShareInfo, UploadError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            drive_file_id: &'a str,
        }
        let id = Self::safe_segment(upload_id)?;
        self.post(&format!("/api/booth/uploads/{id}/complete"), &Body { drive_file_id }).await
    }
}

/// Builds [`HttpUploadApi`] from SQLite settings + the secret store (same base URL and key as the design
/// API), reusing the client while the config is unchanged.
pub struct HttpUploadProvider {
    db: Db,
    secrets: Arc<dyn SecretStore>,
    opts: HttpOptions,
    current: Mutex<Option<(String, String, Arc<dyn UploadApi>)>>,
}

impl HttpUploadProvider {
    pub fn new(db: Db, secrets: Arc<dyn SecretStore>, opts: HttpOptions) -> Self {
        Self { db, secrets, opts, current: Mutex::new(None) }
    }
}

impl UploadApiProvider for HttpUploadProvider {
    fn api(&self) -> Result<Arc<dyn UploadApi>, UploadError> {
        let (url, key) = ConfigStore { db: &self.db, secrets: self.secrets.as_ref() }.load().map_err(|e| match e {
            ApiError::NotConfigured => UploadError::NotConfigured,
            other => UploadError::Permanent(other.to_string()),
        })?;
        let mut cur = self.current.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((u, k, api)) = cur.as_ref() {
            if *u == url && k == key.expose() {
                return Ok(api.clone());
            }
        }
        let api: Arc<dyn UploadApi> = Arc::new(HttpUploadApi::new(&url, key.clone(), self.opts.clone())?);
        *cur = Some((url, key.expose().to_string(), api.clone()));
        Ok(api)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design_api::testserver::{Reply as R, TestServer};
    use crate::uploads::UploadKind;

    fn api(server: &TestServer) -> HttpUploadApi {
        HttpUploadApi::new(&server.base_url, ApiKey::new("sekret-key"), HttpOptions { request_timeout: Duration::from_secs(5), chunk_timeout: Duration::from_secs(5) }).unwrap()
    }

    #[tokio::test]
    async fn ensure_folder_posts_json_with_the_bearer_key() {
        let s = TestServer::start(vec![R::json(200, r#"{"folderId":"F1","folderUrl":"https://drive.example/F1"}"#)]);
        let req = EventFolderRequest { event_id: "cab-1".into(), name: "Boda".into(), client_name: "Ana".into(), date: "2026-05-01".into() };
        let f = api(&s).ensure_event_folder(&req).await.unwrap();
        assert_eq!((f.folder_id.as_str(), f.folder_url.as_str()), ("F1", "https://drive.example/F1"));
        let rec = &s.requests()[0];
        assert_eq!((rec.method.as_str(), rec.path.as_str()), ("POST", "/api/booth/events"));
        assert_eq!(rec.header("authorization"), Some("Bearer sekret-key"));
        let body: serde_json::Value = serde_json::from_str(&rec.body).unwrap();
        assert_eq!(body, serde_json::json!({"eventId":"cab-1","name":"Boda","clientName":"Ana","date":"2026-05-01"}));
    }

    #[tokio::test]
    async fn create_upload_sends_the_file_description() {
        let s = TestServer::start(vec![R::json(200, r#"{"uploadId":"up-9","sessionUri":"https://upload.example/s/9","expiresAt":"2026-05-02T00:00:00Z"}"#)]);
        let req = CreateUploadRequest { event_id: "cab-1".into(), file_name: "a.jpg".into(), mime_type: "image/jpeg".into(), size: 1234, sha256: Some("ab".repeat(32)), kind: UploadKind::Strip, session_key: None };
        let sess = api(&s).create_upload(&req).await.unwrap();
        assert_eq!((sess.upload_id.as_str(), sess.session_uri.as_str()), ("up-9", "https://upload.example/s/9"));
        let body: serde_json::Value = serde_json::from_str(&s.requests()[0].body).unwrap();
        assert_eq!((body["kind"].as_str(), body["size"].as_u64(), body["mimeType"].as_str()), (Some("strip"), Some(1234), Some("image/jpeg")));
    }

    #[tokio::test]
    async fn the_session_key_is_sent_only_when_there_is_one_and_the_session_link_is_optional() {
        let session = r#"{"uploadId":"up-1","sessionUri":"https://upload.example/s/1"}"#;
        let s = TestServer::start(vec![
            R::json(200, session),
            R::json(200, session),
            R::json(200, r#"{"shareId":"sh","shareUrl":"https://s.example/f","sessionShareUrl":"https://s.example/all"}"#),
            R::json(200, r#"{"shareId":"sh","shareUrl":"https://s.example/f"}"#),
        ]);
        let a = api(&s);
        let mut req = CreateUploadRequest { event_id: "cab-1".into(), file_name: "a.mp4".into(), mime_type: "video/mp4".into(), size: 1, sha256: None, kind: UploadKind::Video, session_key: Some("cab-1-s7".into()) };
        a.create_upload(&req).await.unwrap();
        req.session_key = None;
        a.create_upload(&req).await.unwrap();
        let body = |i: usize| serde_json::from_str::<serde_json::Value>(&s.requests()[i].body).unwrap();
        assert_eq!(body(0)["sessionKey"].as_str(), Some("cab-1-s7"));
        assert!(body(1).as_object().unwrap().get("sessionKey").is_none());
        assert_eq!(a.complete("up-1", "D").await.unwrap().session_share_url.as_deref(), Some("https://s.example/all"));
        assert_eq!(a.complete("up-1", "D").await.unwrap().session_share_url, None);
    }

    #[tokio::test]
    async fn chunk_put_uses_content_range_and_never_sends_the_platform_key() {
        let s = TestServer::start(vec![R::json(308, "").header("Range", "bytes=0-262143"), R::json(200, r#"{"id":"DRIVE1"}"#)]);
        let a = api(&s);
        let uri = format!("{}/upload/session/abc", s.base_url);
        let first = a.put_chunk(&uri, &ChunkRange { start: 0, end: 262_143, total: 300_000 }, vec![1; 262_144]).await.unwrap();
        assert_eq!(first, ChunkOutcome::Continue { next_offset: 262_144 });
        let last = a.put_chunk(&uri, &ChunkRange { start: 262_144, end: 299_999, total: 300_000 }, vec![2; 37_856]).await.unwrap();
        assert_eq!(last, ChunkOutcome::Done { file_id: "DRIVE1".into() });
        let reqs = s.requests();
        assert_eq!((reqs[0].method.as_str(), reqs[0].path.as_str()), ("PUT", "/upload/session/abc"));
        assert_eq!(reqs[0].header("content-range"), Some("bytes 0-262143/300000"));
        assert_eq!(reqs[1].header("content-range"), Some("bytes 262144-299999/300000"));
        assert!(reqs.iter().all(|r| r.header("authorization").is_none()), "Google never sees the platform key");
    }

    #[tokio::test]
    async fn progress_probe_is_an_empty_put_with_star_range() {
        let s = TestServer::start(vec![R::json(308, "").header("Range", "bytes=0-524287")]);
        let o = api(&s).query_progress(&format!("{}/u", s.base_url), 900_000).await.unwrap();
        assert_eq!(o, ChunkOutcome::Continue { next_offset: 524_288 });
        let rec = &s.requests()[0];
        assert_eq!((rec.method.as_str(), rec.header("content-range"), rec.body.as_str()), ("PUT", Some("bytes */900000"), ""));
    }

    #[tokio::test]
    async fn expired_session_and_server_errors_are_classified() {
        let s = TestServer::start(vec![R::json(404, ""), R::json(503, ""), R::json(400, "bad")]);
        let a = api(&s);
        let uri = format!("{}/u", s.base_url);
        let range = ChunkRange { start: 0, end: 9, total: 10 };
        assert_eq!(a.put_chunk(&uri, &range, vec![0; 10]).await, Err(UploadError::SessionExpired));
        assert!(matches!(a.put_chunk(&uri, &range, vec![0; 10]).await, Err(UploadError::Transient(_))));
        assert!(matches!(a.put_chunk(&uri, &range, vec![0; 10]).await, Err(UploadError::Permanent(_))));
    }

    #[tokio::test]
    async fn complete_posts_the_drive_file_id_and_parses_the_share() {
        let s = TestServer::start(vec![R::json(200, r#"{"shareId":"sh1","shareUrl":"https://s.example/sh1","driveFileId":"D1"}"#)]);
        let share = api(&s).complete("up-9", "D1").await.unwrap();
        assert_eq!((share.share_id.as_str(), share.share_url.as_str()), ("sh1", "https://s.example/sh1"));
        let rec = &s.requests()[0];
        assert_eq!(rec.path, "/api/booth/uploads/up-9/complete");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&rec.body).unwrap(), serde_json::json!({"driveFileId":"D1"}));
        assert!(matches!(api(&s).complete("../etc", "D1").await, Err(UploadError::Permanent(_))), "ids are validated before building the URL");
    }

    #[tokio::test]
    async fn platform_errors_map_to_typed_errors_with_spanish_messages_and_no_key() {
        let s = TestServer::start(vec![
            R::json(401, r#"{"error":"Clave de API inválida: sekret-key"}"#),
            R::json(429, r#"{"error":"Demasiadas solicitudes"}"#).header("Retry-After", "42"),
            R::json(502, r#"{"error":"Error del servidor"}"#),
            R::json(422, r#"{"error":"Evento inexistente"}"#),
        ]);
        let a = api(&s);
        let req = EventFolderRequest { event_id: "e".into(), name: "n".into(), client_name: "c".into(), date: "d".into() };
        match a.ensure_event_folder(&req).await {
            Err(UploadError::Unauthorized(m)) => assert!(m.contains("Clave de API inválida") && !m.contains("sekret-key")),
            other => panic!("{other:?}"),
        }
        match a.ensure_event_folder(&req).await {
            Err(UploadError::RateLimited { retry_after, message }) => assert_eq!((retry_after.as_secs(), message.as_str()), (42, "Demasiadas solicitudes")),
            other => panic!("{other:?}"),
        }
        assert!(matches!(a.ensure_event_folder(&req).await, Err(UploadError::Transient(_))));
        match a.ensure_event_folder(&req).await {
            Err(UploadError::Permanent(m)) => assert!(m.contains("Evento inexistente")),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn an_unreachable_server_is_offline() {
        let a = HttpUploadApi::new("http://127.0.0.1:1", ApiKey::new("k"), HttpOptions { request_timeout: Duration::from_secs(2), chunk_timeout: Duration::from_secs(2) }).unwrap();
        let req = EventFolderRequest { event_id: "e".into(), name: "n".into(), client_name: "c".into(), date: "d".into() };
        assert!(matches!(a.ensure_event_folder(&req).await, Err(UploadError::Offline(_))));
    }

    #[test]
    fn provider_reports_not_configured_until_url_and_key_exist() {
        use crate::design_api::secret::MemorySecretStore;
        let db = Db::open_in_memory().unwrap();
        let secrets: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());
        let p = HttpUploadProvider::new(db.clone(), secrets.clone(), HttpOptions::default());
        assert!(matches!(p.api(), Err(UploadError::NotConfigured)));
        ConfigStore { db: &db, secrets: secrets.as_ref() }.save("https://x.app", "lobby", Some("k")).unwrap();
        assert!(p.api().is_ok());
    }
}
