//! reqwest-backed [`DesignApi`]: bearer auth, timeouts, retry with exponential backoff + jitter,
//! `Retry-After` handling and Spanish error bodies mapped to typed errors.

use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine;
use reqwest::{Method, StatusCode};
use serde::Deserialize;

use super::{redact, ApiError, ApiKey, CancelToken, DesignApi, DesignDetail, DesignSummary, GenerateParams, Generated, Progress, ProgressSink};

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Clone)]
pub struct HttpOptions {
    pub request_timeout: Duration,
    /// Generation is synchronous on the server and slow (image model + post-processing).
    pub generate_timeout: Duration,
    /// Total tries for one logical request (1 = no retry).
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    /// A `Retry-After` longer than this is surfaced to the caller instead of blocking on it.
    pub max_retry_after: Duration,
    pub heartbeat: Duration,
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(20),
            generate_timeout: Duration::from_secs(180),
            max_attempts: 4,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(8),
            max_retry_after: Duration::from_secs(30),
            heartbeat: Duration::from_secs(2),
        }
    }
}

pub struct HttpDesignApi {
    client: reqwest::Client,
    base_url: String,
    key: ApiKey,
    opts: HttpOptions,
}

impl std::fmt::Debug for HttpDesignApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpDesignApi").field("base_url", &self.base_url).field("key", &self.key).finish()
    }
}

struct Raw {
    body: Vec<u8>,
}

impl HttpDesignApi {
    pub fn new(base_url: &str, key: ApiKey, opts: HttpOptions) -> Result<Self, ApiError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| ApiError::Network(redact(&e.to_string(), key.expose())))?;
        Ok(Self { client, base_url: base_url.trim_end_matches('/').to_string(), key, opts })
    }

    /// POSTs a JSON body (idempotent endpoints only: 5xx and network failures are retried) and returns the raw response body.
    pub(crate) async fn post_json(&self, path: &str, body: String, cancel: &CancelToken) -> Result<Vec<u8>, ApiError> {
        Ok(self.send(Method::POST, path, Some(body), self.opts.request_timeout, true, cancel).await?.body)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    fn safe_id(id: &str) -> Result<&str, ApiError> {
        if !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            Ok(id)
        } else {
            Err(ApiError::BadRequest("invalid design id".into()))
        }
    }

    fn backoff(&self, attempt: u32) -> Duration {
        let exp = self.opts.base_delay.saturating_mul(1u32 << attempt.saturating_sub(1).min(16));
        let capped = exp.min(self.opts.max_delay);
        // Jitter in [50%, 100%] so simultaneous booths do not retry in lockstep.
        let mut b = [0u8; 1];
        let _ = getrandom::fill(&mut b);
        capped.mul_f64(0.5 + f64::from(b[0]) / 510.0)
    }

    async fn sleep(&self, d: Duration, cancel: &CancelToken) -> Result<(), ApiError> {
        tokio::select! {
            () = tokio::time::sleep(d) => Ok(()),
            () = cancel.cancelled() => Err(ApiError::Cancelled),
        }
    }

    fn message(&self, body: &[u8]) -> String {
        #[derive(Deserialize)]
        struct E {
            error: String,
        }
        let text = serde_json::from_slice::<E>(body).map(|e| e.error).unwrap_or_else(|_| String::from_utf8_lossy(body).chars().take(200).collect());
        redact(&text, self.key.expose())
    }

    /// One logical request with retries. `idempotent` allows retrying 5xx and network failures;
    /// a non-idempotent request (generation) only ever retries a 429, which the server rejects before doing work.
    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
        timeout: Duration,
        idempotent: bool,
        cancel: &CancelToken,
    ) -> Result<Raw, ApiError> {
        let url = self.url(path);
        let mut attempt = 0;
        loop {
            attempt += 1;
            if cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
            let mut req = self.client.request(method.clone(), &url).bearer_auth(self.key.expose()).timeout(timeout);
            if let Some(b) = &body {
                req = req.header("content-type", "application/json").body(b.clone());
            }
            let outcome = tokio::select! {
                r = async {
                    let resp = req.send().await?;
                    let status = resp.status();
                    let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
                    let bytes = resp.bytes().await?;
                    Ok::<_, reqwest::Error>((status, retry_after, bytes))
                } => r,
                () = cancel.cancelled() => return Err(ApiError::Cancelled),
            };
            let more = attempt < self.opts.max_attempts;
            match outcome {
                Err(e) => {
                    let err = if e.is_timeout() { ApiError::Timeout } else { ApiError::Network(redact(&e.without_url().to_string(), self.key.expose())) };
                    if idempotent && more {
                        self.sleep(self.backoff(attempt), cancel).await?;
                        continue;
                    }
                    return Err(err);
                }
                Ok((status, retry_after, bytes)) => match status {
                    s if s.is_success() => return Ok(Raw { body: bytes.to_vec() }),
                    StatusCode::UNAUTHORIZED => return Err(ApiError::Unauthorized(self.message(&bytes))),
                    StatusCode::TOO_MANY_REQUESTS => {
                        let wait = Duration::from_secs(retry_after.unwrap_or(1));
                        if wait > self.opts.max_retry_after || !more {
                            return Err(ApiError::RateLimited { retry_after: wait, message: self.message(&bytes) });
                        }
                        self.sleep(wait, cancel).await?;
                    }
                    StatusCode::FORBIDDEN => return Err(ApiError::Forbidden(self.message(&bytes))),
                    StatusCode::NOT_FOUND => return Err(ApiError::NotFound(self.message(&bytes))),
                    s if s.is_server_error() => {
                        if idempotent && more {
                            self.sleep(self.backoff(attempt), cancel).await?;
                            continue;
                        }
                        return Err(ApiError::Server { status: s.as_u16(), message: self.message(&bytes) });
                    }
                    s => return Err(ApiError::BadRequest(format!("{} ({})", self.message(&bytes), s.as_u16()))),
                },
            }
        }
    }
}

fn decode_png_data_url(url: &str) -> Result<Vec<u8>, ApiError> {
    let b64 = url.strip_prefix("data:image/png;base64,").ok_or_else(|| ApiError::Malformed("pngDataUrl is not a PNG data URL".into()))?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|_| ApiError::Malformed("invalid base64 image".into()))?;
    check_png(&bytes)?;
    Ok(bytes)
}

fn check_png(bytes: &[u8]) -> Result<(), ApiError> {
    if bytes.starts_with(PNG_MAGIC) {
        Ok(())
    } else {
        Err(ApiError::Malformed("response is not a PNG image".into()))
    }
}

fn parse<T: for<'de> Deserialize<'de>>(raw: &Raw) -> Result<T, ApiError> {
    serde_json::from_slice(&raw.body).map_err(|e| ApiError::Malformed(e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailBody {
    #[serde(flatten)]
    summary: DesignSummary,
    #[serde(default)]
    current_version: Option<u32>,
    png_data_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeneratedBody {
    id: String,
    png_data_url: String,
}

#[async_trait]
impl DesignApi for HttpDesignApi {
    async fn list_designs(&self, cancel: &CancelToken) -> Result<Vec<DesignSummary>, ApiError> {
        #[derive(Deserialize)]
        struct L {
            designs: Vec<DesignSummary>,
        }
        let raw = self.send(Method::GET, "/api/platform/design", None, self.opts.request_timeout, true, cancel).await?;
        Ok(parse::<L>(&raw)?.designs)
    }

    async fn get_design(&self, id: &str, version: Option<u32>, cancel: &CancelToken) -> Result<DesignDetail, ApiError> {
        let id = Self::safe_id(id)?;
        let q = version.map(|v| format!("?version={v}")).unwrap_or_default();
        let raw = self.send(Method::GET, &format!("/api/platform/design/{id}{q}"), None, self.opts.request_timeout * 3, true, cancel).await?;
        let body: DetailBody = parse(&raw)?;
        let png = decode_png_data_url(&body.png_data_url)?;
        let mut summary = body.summary;
        // `version` in the detail body is the returned one; `currentVersion` is the latest.
        let returned = summary.version;
        if let Some(cur) = body.current_version {
            summary.version = cur;
        }
        Ok(DesignDetail { summary, version: returned, png })
    }

    async fn download_thumb(&self, id: &str, cancel: &CancelToken) -> Result<Vec<u8>, ApiError> {
        let id = Self::safe_id(id)?;
        let raw = self.send(Method::GET, &format!("/api/platform/design/{id}/thumb"), None, self.opts.request_timeout * 3, true, cancel).await?;
        check_png(&raw.body)?;
        Ok(raw.body)
    }

    async fn generate_design(&self, params: &GenerateParams, progress: ProgressSink, cancel: &CancelToken) -> Result<Generated, ApiError> {
        params.validate()?;
        let body = serde_json::json!({
            "name": params.name.trim(), "age": params.age.trim(), "date": params.date.trim(),
            "theme": params.theme.trim(), "category": params.category.as_deref().unwrap_or(""),
        })
        .to_string();
        progress(Progress::Submitting);
        let started = Instant::now();
        let fut = self.send(Method::POST, "/api/platform/design", Some(body), self.opts.generate_timeout, false, cancel);
        tokio::pin!(fut);
        let mut ticker = tokio::time::interval(self.opts.heartbeat);
        ticker.tick().await;
        let raw = loop {
            tokio::select! {
                r = &mut fut => break r?,
                _ = ticker.tick() => progress(Progress::Waiting { elapsed_secs: started.elapsed().as_secs() }),
            }
        };
        let g: GeneratedBody = parse(&raw)?;
        Ok(Generated { png: decode_png_data_url(&g.png_data_url)?, id: g.id })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::design_api::testserver::{Reply, TestServer};

    fn png() -> Vec<u8> {
        let mut v = PNG_MAGIC.to_vec();
        v.extend_from_slice(b"fake-body");
        v
    }
    fn data_url(bytes: &[u8]) -> String {
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
    }
    fn fast() -> HttpOptions {
        HttpOptions {
            request_timeout: Duration::from_millis(400),
            generate_timeout: Duration::from_millis(600),
            max_attempts: 3,
            base_delay: Duration::from_millis(5),
            max_delay: Duration::from_millis(20),
            max_retry_after: Duration::from_secs(5),
            heartbeat: Duration::from_millis(50),
        }
    }
    fn api(server: &TestServer, opts: HttpOptions) -> HttpDesignApi {
        HttpDesignApi::new(&server.base_url, ApiKey::new("K-secret-123"), opts).unwrap()
    }
    const LIST: &str = r#"{"designs":[{"id":"d1","name":"Ana","age":"15","date":"2026-05-01","theme":"flores","category":"quinceanos","createdAt":"2026-01-01T00:00:00Z","version":3}]}"#;

    #[tokio::test]
    async fn sends_bearer_key_and_parses_list() {
        let s = TestServer::start(vec![Reply::json(200, LIST)]);
        let designs = api(&s, fast()).list_designs(&CancelToken::new()).await.unwrap();
        assert_eq!(designs.len(), 1);
        assert_eq!((designs[0].id.as_str(), designs[0].version), ("d1", 3));
        let r = &s.requests()[0];
        assert_eq!((r.method.as_str(), r.path.as_str()), ("GET", "/api/platform/design"));
        assert_eq!(r.header("authorization"), Some("Bearer K-secret-123"));
    }

    #[tokio::test]
    async fn unauthorized_maps_spanish_body_without_retry() {
        let s = TestServer::start(vec![Reply::json(401, r#"{"error":"Clave de servicio inválida o revocada."}"#)]);
        let e = api(&s, fast()).list_designs(&CancelToken::new()).await.unwrap_err();
        assert_eq!(e, ApiError::Unauthorized("Clave de servicio inválida o revocada.".into()));
        assert_eq!(s.requests().len(), 1);
    }

    #[tokio::test]
    async fn rate_limit_waits_retry_after_then_succeeds() {
        let s = TestServer::start(vec![Reply::json(429, r#"{"error":"Demasiados pedidos."}"#).header("retry-after", "1"), Reply::json(200, LIST)]);
        let t = Instant::now();
        api(&s, fast()).list_designs(&CancelToken::new()).await.unwrap();
        assert!(t.elapsed() >= Duration::from_millis(950), "must honor Retry-After");
        assert_eq!(s.requests().len(), 2);
    }

    #[tokio::test]
    async fn rate_limit_longer_than_cap_is_surfaced() {
        let s = TestServer::start(vec![Reply::json(429, r#"{"error":"Demasiados pedidos. Esperá."}"#).header("retry-after", "120")]);
        let e = api(&s, fast()).list_designs(&CancelToken::new()).await.unwrap_err();
        assert_eq!(e, ApiError::RateLimited { retry_after: Duration::from_secs(120), message: "Demasiados pedidos. Esperá.".into() });
        assert_eq!(s.requests().len(), 1);
    }

    #[tokio::test]
    async fn retries_5xx_with_backoff_then_succeeds() {
        let s = TestServer::start(vec![Reply::json(503, r#"{"error":"x"}"#), Reply::json(500, "{}"), Reply::json(200, LIST)]);
        assert_eq!(api(&s, fast()).list_designs(&CancelToken::new()).await.unwrap().len(), 1);
        assert_eq!(s.requests().len(), 3);
    }

    #[tokio::test]
    async fn gives_up_after_max_attempts_with_server_error() {
        let s = TestServer::start(vec![Reply::json(502, r#"{"error":"Bad gateway"}"#)]);
        let e = api(&s, fast()).list_designs(&CancelToken::new()).await.unwrap_err();
        assert_eq!(e, ApiError::Server { status: 502, message: "Bad gateway".into() });
        assert_eq!(s.requests().len(), 3);
    }

    #[tokio::test]
    async fn malformed_json_is_a_typed_error() {
        let s = TestServer::start(vec![Reply::json(200, "<html>oops</html>")]);
        let e = api(&s, fast()).list_designs(&CancelToken::new()).await.unwrap_err();
        assert!(matches!(e, ApiError::Malformed(_)), "{e:?}");
    }

    #[tokio::test]
    async fn non_png_thumb_is_rejected() {
        let s = TestServer::start(vec![Reply::bytes(200, b"not a png".to_vec())]);
        let e = api(&s, fast()).download_thumb("d1", &CancelToken::new()).await.unwrap_err();
        assert!(matches!(e, ApiError::Malformed(_)));
    }

    #[tokio::test]
    async fn slow_server_times_out() {
        let s = TestServer::start(vec![Reply::json(200, LIST).delayed(Duration::from_millis(900))]);
        let mut o = fast();
        o.max_attempts = 1;
        let e = api(&s, o).list_designs(&CancelToken::new()).await.unwrap_err();
        assert_eq!(e, ApiError::Timeout);
        assert!(e.is_offline());
    }

    #[tokio::test]
    async fn connection_refused_is_offline_and_hides_the_url() {
        // Reserve a free port, then close it so nothing listens there.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let a = HttpDesignApi::new(&base, ApiKey::new("K"), HttpOptions { max_attempts: 2, ..fast() }).unwrap();
        let e = a.list_designs(&CancelToken::new()).await.unwrap_err();
        // On Windows a refused localhost connect is retried by the OS for ~1-2 s, so the
        // short test timeout may win and report Timeout instead of Network. Both mean "offline".
        assert!(matches!(e, ApiError::Network(_) | ApiError::Timeout), "{e:?}");
        assert!(e.is_offline());
        assert!(!e.to_string().contains(&base), "URL is stripped from errors");
    }

    #[tokio::test]
    async fn get_design_decodes_overlay_and_versions() {
        let body = format!(
            r#"{{"id":"d1","name":"Ana","age":"15","date":"x","theme":"t","createdAt":"c","version":2,"currentVersion":4,"pngDataUrl":"{}"}}"#,
            data_url(&png())
        );
        let s = TestServer::start(vec![Reply::json(200, &body)]);
        let d = api(&s, fast()).get_design("d1", Some(2), &CancelToken::new()).await.unwrap();
        assert_eq!(d.png, png());
        assert_eq!(d.version, 2);
        assert_eq!(d.summary.version, 4, "summary carries the latest version");
        assert_eq!(s.requests()[0].path, "/api/platform/design/d1?version=2");
    }

    #[tokio::test]
    async fn rejects_path_injection_ids_before_any_request() {
        let s = TestServer::start(vec![Reply::json(200, "{}")]);
        let e = api(&s, fast()).download_thumb("../secrets", &CancelToken::new()).await.unwrap_err();
        assert!(matches!(e, ApiError::BadRequest(_)));
        assert!(s.requests().is_empty());
    }

    #[tokio::test]
    async fn generate_posts_fields_reports_progress_and_never_retries_5xx() {
        let s = TestServer::start(vec![Reply::json(502, r#"{"error":"No se pudo generar el diseño con la IA."}"#)]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink: ProgressSink = {
            let e = events.clone();
            Arc::new(move |p| e.lock().unwrap().push(p))
        };
        let p = GenerateParams { name: "Ana".into(), age: "15".into(), date: "2026-05-01".into(), theme: "flores".into(), category: Some("quinceanos".into()) };
        let e = api(&s, fast()).generate_design(&p, sink, &CancelToken::new()).await.unwrap_err();
        assert!(matches!(e, ApiError::Server { status: 502, .. }));
        assert_eq!(s.requests().len(), 1, "POST must not be retried: it spends model quota");
        let r = &s.requests()[0];
        assert_eq!(r.method, "POST");
        assert!(r.body.contains("\"name\":\"Ana\"") && r.body.contains("\"category\":\"quinceanos\""));
        assert_eq!(events.lock().unwrap()[0], Progress::Submitting);
    }

    #[tokio::test]
    async fn generate_success_with_heartbeats() {
        let body = format!(r#"{{"id":"new1","pngDataUrl":"{}"}}"#, data_url(&png()));
        let s = TestServer::start(vec![Reply::json(200, &body).delayed(Duration::from_millis(200))]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink: ProgressSink = {
            let e = events.clone();
            Arc::new(move |p| e.lock().unwrap().push(p))
        };
        let p = GenerateParams { name: "A".into(), age: "1".into(), date: "d".into(), theme: "t".into(), category: None };
        let g = api(&s, fast()).generate_design(&p, sink, &CancelToken::new()).await.unwrap();
        assert_eq!((g.id.as_str(), g.png), ("new1", png()));
        assert!(events.lock().unwrap().iter().any(|e| matches!(e, Progress::Waiting { .. })));
    }

    #[tokio::test]
    async fn generate_times_out() {
        let s = TestServer::start(vec![Reply::json(200, "{}").delayed(Duration::from_millis(1500))]);
        let p = GenerateParams { name: "A".into(), age: "1".into(), date: "d".into(), theme: "t".into(), category: None };
        let e = api(&s, fast()).generate_design(&p, Arc::new(|_| {}), &CancelToken::new()).await.unwrap_err();
        assert_eq!(e, ApiError::Timeout);
    }

    #[tokio::test]
    async fn cancel_aborts_in_flight_generation() {
        let s = TestServer::start(vec![Reply::json(200, "{}").delayed(Duration::from_millis(1500))]);
        let cancel = CancelToken::new();
        let c2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            c2.cancel();
        });
        let mut o = fast();
        o.generate_timeout = Duration::from_secs(10);
        let p = GenerateParams { name: "A".into(), age: "1".into(), date: "d".into(), theme: "t".into(), category: None };
        let t = Instant::now();
        let e = api(&s, o).generate_design(&p, Arc::new(|_| {}), &cancel).await.unwrap_err();
        assert_eq!(e, ApiError::Cancelled);
        assert!(t.elapsed() < Duration::from_millis(1000));
    }

    #[tokio::test]
    async fn error_text_and_debug_never_contain_the_key() {
        let s = TestServer::start(vec![Reply::json(500, r#"{"error":"boom K-secret-123 boom"}"#)]);
        let a = api(&s, HttpOptions { max_attempts: 1, ..fast() });
        let e = a.list_designs(&CancelToken::new()).await.unwrap_err();
        assert!(!format!("{e} {e:?} {a:?}").contains("K-secret-123"));
    }
}
