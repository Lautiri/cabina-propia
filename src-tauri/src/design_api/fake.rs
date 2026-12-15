//! In-memory [`DesignApi`] for tests: scripted designs, failure injection and call recording.

use std::sync::Mutex;

use async_trait::async_trait;

use super::{ApiError, CancelToken, DesignApi, DesignDetail, DesignSummary, GenerateParams, Generated, Progress, ProgressSink};

#[derive(Default)]
struct State {
    designs: Vec<(DesignSummary, Vec<u8>)>,
    offline: bool,
    fail_with: Option<ApiError>,
    calls: Vec<String>,
    next_id: u32,
    /// When set, `generate_design` blocks until cancelled (cancellation tests).
    hang_generation: bool,
}

#[derive(Default)]
pub struct FakeDesignApi {
    state: Mutex<State>,
}

pub fn summary(id: &str, version: u32) -> DesignSummary {
    DesignSummary {
        id: id.into(),
        name: format!("Design {id}"),
        age: "15".into(),
        date: "2026-05-01".into(),
        theme: "flores".into(),
        category: None,
        created_at: "2026-01-01T00:00:00Z".into(),
        version,
    }
}

/// Valid PNG signature plus a tag so tests can tell versions apart.
pub fn fake_png(tag: &str) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
    v.extend_from_slice(tag.as_bytes());
    v
}

impl FakeDesignApi {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_design(self, id: &str, version: u32, png: Vec<u8>) -> Self {
        self.put_design(id, version, png);
        self
    }
    pub fn put_design(&self, id: &str, version: u32, png: Vec<u8>) {
        let mut s = self.lock();
        s.designs.retain(|(d, _)| d.id != id);
        s.designs.push((summary(id, version), png));
    }
    pub fn set_offline(&self, offline: bool) {
        self.lock().offline = offline;
    }
    pub fn fail_with(&self, e: Option<ApiError>) {
        self.lock().fail_with = e;
    }
    pub fn hang_generation(&self) {
        self.lock().hang_generation = true;
    }
    pub fn calls(&self) -> Vec<String> {
        self.lock().calls.clone()
    }
    pub fn count(&self, prefix: &str) -> usize {
        self.lock().calls.iter().filter(|c| c.starts_with(prefix)).count()
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn gate(&self, call: String) -> Result<(), ApiError> {
        let mut s = self.lock();
        s.calls.push(call);
        if s.offline {
            return Err(ApiError::Network("offline".into()));
        }
        s.fail_with.clone().map_or(Ok(()), Err)
    }
}

#[async_trait]
impl DesignApi for FakeDesignApi {
    async fn list_designs(&self, _: &CancelToken) -> Result<Vec<DesignSummary>, ApiError> {
        self.gate("list".into())?;
        Ok(self.lock().designs.iter().map(|(d, _)| d.clone()).collect())
    }

    async fn get_design(&self, id: &str, _version: Option<u32>, _: &CancelToken) -> Result<DesignDetail, ApiError> {
        self.gate(format!("get:{id}"))?;
        let s = self.lock();
        let (d, png) = s.designs.iter().find(|(d, _)| d.id == id).ok_or_else(|| ApiError::NotFound(id.into()))?;
        Ok(DesignDetail { summary: d.clone(), version: d.version, png: png.clone() })
    }

    async fn download_thumb(&self, id: &str, _: &CancelToken) -> Result<Vec<u8>, ApiError> {
        self.gate(format!("thumb:{id}"))?;
        let s = self.lock();
        s.designs.iter().find(|(d, _)| d.id == id).map(|(_, p)| p.clone()).ok_or_else(|| ApiError::NotFound(id.into()))
    }

    async fn generate_design(&self, params: &GenerateParams, progress: ProgressSink, cancel: &CancelToken) -> Result<Generated, ApiError> {
        params.validate()?;
        self.gate("generate".into())?;
        progress(Progress::Submitting);
        if self.lock().hang_generation {
            cancel.cancelled().await;
            return Err(ApiError::Cancelled);
        }
        let mut s = self.lock();
        s.next_id += 1;
        let id = format!("gen-{}", s.next_id);
        let png = fake_png(&format!("generated:{}", params.name));
        let mut sm = summary(&id, 1);
        sm.name = params.name.clone();
        s.designs.push((sm, png.clone()));
        Ok(Generated { id, png })
    }
}

