//! Orchestration: API + cache + events. Everything the commands need, testable with fakes.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use base64::Engine;
use serde::Serialize;

use super::cache::{CacheError, CachedEntry, DesignCache, Kind};
use super::config::{cache_max_bytes, ConfigStore};
use super::http::{HttpDesignApi, HttpOptions};
use super::secret::SecretStore;
use super::{ApiError, CancelToken, DesignApi, DesignSummary, GenerateParams, ProgressSink};
use crate::db::Db;
use crate::events::model::{Event, EventStatus};
use crate::events::service::{EventError, EventService};
use crate::events::theme_extract::extract_theme;
use crate::printing::queue::Clock;

#[derive(Debug, thiserror::Error)]
pub enum DesignError {
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Cache(#[from] CacheError),
    #[error(transparent)]
    Event(#[from] EventError),
    #[error("a design is already being generated")]
    Busy,
}

/// Source of a ready-to-use API client (re-reads settings so config changes apply immediately).
pub trait ApiProvider: Send + Sync {
    fn api(&self) -> Result<Arc<dyn DesignApi>, ApiError>;
}

pub struct StaticProvider(pub Arc<dyn DesignApi>);

impl ApiProvider for StaticProvider {
    fn api(&self) -> Result<Arc<dyn DesignApi>, ApiError> {
        Ok(self.0.clone())
    }
}

/// Builds [`HttpDesignApi`] from SQLite settings + the secret store, reusing the client while the config is unchanged.
pub struct HttpProvider {
    db: Db,
    secrets: Arc<dyn SecretStore>,
    opts: HttpOptions,
    current: Mutex<Option<(String, String, Arc<dyn DesignApi>)>>,
}

impl HttpProvider {
    pub fn new(db: Db, secrets: Arc<dyn SecretStore>, opts: HttpOptions) -> Self {
        Self { db, secrets, opts, current: Mutex::new(None) }
    }
}

impl ApiProvider for HttpProvider {
    fn api(&self) -> Result<Arc<dyn DesignApi>, ApiError> {
        let (url, key) = ConfigStore { db: &self.db, secrets: self.secrets.as_ref() }.load()?;
        let mut cur = self.current.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((u, k, api)) = cur.as_ref() {
            if *u == url && k == key.expose() {
                return Ok(api.clone());
            }
        }
        let api: Arc<dyn DesignApi> = Arc::new(HttpDesignApi::new(&url, key.clone(), self.opts.clone())?);
        *cur = Some((url, key.expose().to_string(), api.clone()));
        Ok(api)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GalleryItem {
    #[serde(flatten)]
    pub summary: DesignSummary,
    pub cached: bool,
    /// True when the cached overlay is older than the remote version.
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteList {
    pub items: Vec<GalleryItem>,
    /// The list comes from the local cache because the API could not be reached.
    pub offline: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum PrefetchOutcome {
    /// The event has no design assigned.
    NoDesign,
    /// Cache already matched the remote version.
    Fresh { path: String },
    Downloaded { path: String },
    /// The API was unreachable; the cached overlay is used.
    OfflineCache { path: String },
    /// Assigned but neither downloadable nor cached.
    Missing { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedDesign {
    pub id: String,
    pub entry: CachedEntry,
}

pub struct DesignService {
    cache: DesignCache,
    provider: Arc<dyn ApiProvider>,
    events: Arc<EventService>,
    db: Db,
    clock: Arc<dyn Clock>,
    generation: Mutex<Option<CancelToken>>,
}

impl DesignService {
    pub fn new(db: Db, cache: DesignCache, provider: Arc<dyn ApiProvider>, events: Arc<EventService>, clock: Arc<dyn Clock>) -> Self {
        Self { cache, provider, events, db, clock, generation: Mutex::new(None) }
    }

    pub fn cache(&self) -> &DesignCache {
        &self.cache
    }

    fn protected(&self) -> HashSet<String> {
        self.events.protected_design_ids().unwrap_or_default().into_iter().collect()
    }

    /// Evicts down to the size cap; `keep` (the design just stored) is never a victim.
    fn evict(&self, keep: &str) {
        let mut protected = self.protected();
        protected.insert(keep.to_string());
        if let Err(e) = self.cache.evict(cache_max_bytes(&self.db), &protected) {
            eprintln!("design cache eviction failed: {e}");
        }
    }

    pub async fn test_connection(&self, cancel: &CancelToken) -> Result<usize, ApiError> {
        Ok(self.provider.api()?.list_designs(cancel).await?.len())
    }

    /// Remote gallery; falls back to the cache when the API is unreachable or unconfigured.
    pub async fn list_remote(&self, cancel: &CancelToken) -> Result<RemoteList, DesignError> {
        let remote = match self.provider.api() {
            Ok(api) => api.list_designs(cancel).await,
            Err(e) => Err(e),
        };
        match remote {
            Ok(list) => {
                let items = list
                    .into_iter()
                    .map(|summary| {
                        let cached = self.cache.entry(&summary.id, Kind::Overlay).ok().flatten();
                        GalleryItem { cached: cached.is_some(), stale: cached.is_some_and(|c| c.version < summary.version), summary }
                    })
                    .collect();
                Ok(RemoteList { items, offline: false })
            }
            Err(e) if e.is_offline() || e == ApiError::NotConfigured => Ok(RemoteList { items: self.cached_gallery()?, offline: true }),
            Err(e) => Err(e.into()),
        }
    }

    fn cached_gallery(&self) -> Result<Vec<GalleryItem>, DesignError> {
        Ok(self
            .cache
            .list_overlays()?
            .into_iter()
            .map(|e| {
                let mut summary = e.meta.clone().unwrap_or_else(|| DesignSummary {
                    id: e.remote_id.clone(),
                    name: e.remote_id.clone(),
                    age: String::new(),
                    date: String::new(),
                    theme: String::new(),
                    category: None,
                    created_at: String::new(),
                    version: e.version,
                });
                summary.version = e.version;
                GalleryItem { summary, cached: true, stale: false }
            })
            .collect())
    }

    /// Stores the event's theme from its overlay file. Decoding runs off the async runtime threads.
    async fn store_theme(&self, event_id: i64, overlay_path: String) -> Result<(), DesignError> {
        let theme = tokio::task::spawn_blocking(move || std::fs::read(overlay_path).ok().map(|png| extract_theme(&png))).await;
        // A vanished file leaves the theme empty, to be retried once the design is cached again.
        if let Ok(Some(theme)) = theme {
            self.events.set_theme(event_id, Some(&theme))?;
        }
        Ok(())
    }

    /// Points the event at a cached overlay. The theme is derived once per design version: overlay files are
    /// content-addressed, so a different path means different art.
    async fn apply_design(&self, event_id: i64, remote_id: &str, path: &str) -> Result<Event, DesignError> {
        let before = self.events.get(event_id)?;
        let event = self.events.set_design(event_id, Some(remote_id), Some(path))?;
        if event.status == EventStatus::Closed || (event.theme.is_some() && before.design_overlay_path.as_deref() == Some(path)) {
            return Ok(event);
        }
        self.store_theme(event_id, path.to_string()).await?;
        Ok(self.events.get(event_id)?)
    }

    /// Recomputes the theme of an event from its cached overlay.
    pub async fn refresh_theme(&self, event_id: i64) -> Result<Event, DesignError> {
        if let Some(path) = self.events.get(event_id)?.design_overlay_path {
            self.store_theme(event_id, path).await?;
        }
        Ok(self.events.get(event_id)?)
    }

    /// Lazy backfill for events that have a design but no theme yet. Never fails the caller.
    pub async fn ensure_theme(&self, event_id: i64) {
        let Ok(event) = self.events.get(event_id) else { return };
        if event.theme.is_some() || event.status == EventStatus::Closed {
            return;
        }
        if let Some(path) = event.design_overlay_path
            && let Err(e) = self.store_theme(event_id, path).await
        {
            eprintln!("theme extraction for event {event_id} failed: {e}");
        }
    }

    /// Downloads the overlay when missing or older than `known_version`, and stores it. Returns the entry.
    /// A new version is applied right away to the open events that use the design.
    pub async fn cache_design(&self, remote_id: &str, known_version: Option<u32>, cancel: &CancelToken) -> Result<(CachedEntry, bool), DesignError> {
        let (entry, downloaded) = self.download(remote_id, known_version, cancel).await?;
        if downloaded {
            for event in self.events.list()? {
                if event.status != EventStatus::Closed && event.design_remote_id.as_deref() == Some(remote_id) {
                    self.apply_design(event.id, remote_id, &entry.path).await?;
                }
            }
        }
        Ok((entry, downloaded))
    }

    async fn download(&self, remote_id: &str, known_version: Option<u32>, cancel: &CancelToken) -> Result<(CachedEntry, bool), DesignError> {
        if let (Some(v), Some(hit)) = (known_version, self.cache.touch(remote_id, Kind::Overlay)?) {
            if hit.version >= v {
                return Ok((hit, false));
            }
        }
        let detail = self.provider.api()?.get_design(remote_id, None, cancel).await?;
        let entry = self.store_design(&detail.summary, detail.version, &detail.png)?;
        Ok((entry, true))
    }

    /// Stores the overlay and reuses the same bytes as the gallery thumbnail (the platform serves the
    /// overlay itself as the thumb; identical content is de-duplicated on disk).
    fn store_design(&self, summary: &DesignSummary, version: u32, png: &[u8]) -> Result<CachedEntry, DesignError> {
        let entry = self.cache.put(&summary.id, Kind::Overlay, version, png, Some(summary))?;
        self.cache.put(&summary.id, Kind::Thumb, version, png, None)?;
        self.evict(&summary.id);
        Ok(entry)
    }

    /// Gallery tile as a PNG data URL: from cache when possible, else fetched (and cached) when online.
    pub async fn design_thumb(&self, remote_id: &str, cancel: &CancelToken) -> Result<Option<String>, DesignError> {
        let bytes = if let Some(hit) = self.cache.touch(remote_id, Kind::Thumb)? {
            std::fs::read(&hit.path).ok()
        } else {
            match self.provider.api() {
                Ok(api) => match api.download_thumb(remote_id, cancel).await {
                    Ok(b) => {
                        self.cache.put(remote_id, Kind::Thumb, 0, &b, None)?;
                        self.evict(remote_id);
                        Some(b)
                    }
                    Err(e) if e.is_offline() => None,
                    Err(e) => return Err(e.into()),
                },
                Err(_) => None,
            }
        };
        Ok(bytes.map(|b| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b))))
    }

    pub fn cached_design(&self, remote_id: &str) -> Result<Option<CachedEntry>, DesignError> {
        Ok(self.cache.touch(remote_id, Kind::Overlay)?)
    }

    /// Assigns a design to an event (downloading it when needed) or clears the assignment.
    pub async fn assign_design(&self, event_id: i64, remote_id: Option<&str>, cancel: &CancelToken) -> Result<crate::events::model::Event, DesignError> {
        let Some(remote_id) = remote_id else {
            return Ok(self.events.set_design(event_id, None, None)?);
        };
        let entry = match self.download(remote_id, None, cancel).await {
            Ok((entry, _)) => entry,
            // Offline: accept an already cached design.
            Err(DesignError::Api(e)) if e.is_offline() => self.cached_design(remote_id)?.ok_or(DesignError::Api(e))?,
            Err(e) => return Err(e),
        };
        self.apply_design(event_id, remote_id, &entry.path).await
    }

    /// The API did not deliver: keep using the cached overlay, if there is one.
    async fn offline_fallback(&self, event_id: i64, remote_id: &str, cached: Option<CachedEntry>, reason: String) -> Result<PrefetchOutcome, DesignError> {
        let Some(c) = cached else { return Ok(PrefetchOutcome::Missing { reason }) };
        self.cache.touch(remote_id, Kind::Overlay)?;
        self.apply_design(event_id, remote_id, &c.path).await?;
        Ok(PrefetchOutcome::OfflineCache { path: c.path })
    }

    /// Makes sure an event's design is available locally; never fails because the network is down.
    pub async fn prefetch_for_event(&self, event_id: i64, cancel: &CancelToken) -> Result<PrefetchOutcome, DesignError> {
        let event = self.events.get(event_id)?;
        let Some(remote_id) = event.design_remote_id.clone() else { return Ok(PrefetchOutcome::NoDesign) };
        let cached = self.cache.entry(&remote_id, Kind::Overlay)?;

        let remote = match self.provider.api() {
            Ok(api) => api.list_designs(cancel).await,
            Err(e) => Err(e),
        };
        let remote_version = match remote {
            Ok(list) => list.iter().find(|d| d.id == remote_id).map(|d| d.version),
            Err(e) => return self.offline_fallback(event_id, &remote_id, cached, e.code().to_string()).await,
        };
        if let (Some(v), Some(c)) = (remote_version, &cached) {
            if c.version >= v {
                self.cache.touch(&remote_id, Kind::Overlay)?;
                self.apply_design(event_id, &remote_id, &c.path).await?;
                return Ok(PrefetchOutcome::Fresh { path: c.path.clone() });
            }
        }
        match self.download(&remote_id, remote_version, cancel).await {
            Ok((entry, _)) => {
                self.apply_design(event_id, &remote_id, &entry.path).await?;
                Ok(PrefetchOutcome::Downloaded { path: entry.path })
            }
            Err(DesignError::Api(e)) => self.offline_fallback(event_id, &remote_id, cached, e.code().to_string()).await,
            Err(e) => Err(e),
        }
    }

    /// Overlay of the active event when its file is still on disk (what the compositor should use).
    pub fn active_overlay_path(&self) -> Option<String> {
        let event = self.events.active().ok().flatten()?;
        let path = event.design_overlay_path?;
        std::path::Path::new(&path).is_file().then_some(path)
    }

    pub async fn generate(&self, params: &GenerateParams, progress: ProgressSink, cancel: CancelToken) -> Result<GeneratedDesign, DesignError> {
        {
            let mut slot = self.generation.lock().unwrap_or_else(|p| p.into_inner());
            if slot.is_some() {
                return Err(DesignError::Busy);
            }
            *slot = Some(cancel.clone());
        }
        let result = self.run_generation(params, progress, &cancel).await;
        *self.generation.lock().unwrap_or_else(|p| p.into_inner()) = None;
        result
    }

    async fn run_generation(&self, params: &GenerateParams, progress: ProgressSink, cancel: &CancelToken) -> Result<GeneratedDesign, DesignError> {
        let api = self.provider.api()?;
        let generated = api.generate_design(params, progress.clone(), cancel).await?;
        progress(super::Progress::Saving);
        let summary = DesignSummary {
            id: generated.id.clone(),
            name: params.name.trim().into(),
            age: params.age.trim().into(),
            date: params.date.trim().into(),
            theme: params.theme.trim().into(),
            category: params.category.clone().filter(|c| !c.is_empty()),
            created_at: self.clock.now_ms().to_string(),
            version: 1,
        };
        let entry = self.store_design(&summary, 1, &generated.png)?;
        Ok(GeneratedDesign { id: generated.id, entry })
    }

    /// Cancels the generation in flight, if any.
    pub fn cancel_generation(&self) -> bool {
        match self.generation.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            Some(t) => {
                t.cancel();
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicI64;

    use super::*;
    use crate::design_api::cache::tests::TickClock;
    use crate::design_api::fake::{fake_png, FakeDesignApi};
    use crate::events::model::EventInput;

    struct Fx {
        svc: DesignService,
        api: Arc<FakeDesignApi>,
        events: Arc<EventService>,
        db: Db,
        _dir: tempfile::TempDir,
    }

    fn fx() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let clock: Arc<dyn Clock> = Arc::new(TickClock(AtomicI64::new(1000)));
        let events = Arc::new(EventService::new(db.clone(), clock.clone()));
        let api = Arc::new(FakeDesignApi::new());
        let cache = DesignCache::new(db.clone(), dir.path().join("design_cache"), clock.clone());
        let svc = DesignService::new(db.clone(), cache, Arc::new(StaticProvider(api.clone())), events.clone(), clock);
        Fx { svc, api, events, db, _dir: dir }
    }

    fn event(f: &Fx, design: Option<&str>) -> i64 {
        let ev = f.events.create(&EventInput { name: "E".into(), layout_id: "10X15-1".into(), ..Default::default() }).unwrap();
        if let Some(d) = design {
            f.events.set_design(ev.id, Some(d), None).unwrap();
        }
        ev.id
    }

    fn c() -> CancelToken {
        CancelToken::new()
    }

    fn solid_png(rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(40, 40, image::Rgb(rgb));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[tokio::test]
    async fn assigning_a_design_stores_the_theme_derived_from_its_overlay() {
        let f = fx();
        f.api.put_design("navy", 1, solid_png([20, 30, 90]));
        f.api.put_design("red", 1, solid_png([200, 20, 30]));
        let id = event(&f, None);
        let navy = f.svc.assign_design(id, Some("navy"), &c()).await.unwrap().theme.expect("theme");
        assert_eq!(navy.bg, "#141e5a");
        let red = f.svc.assign_design(id, Some("red"), &c()).await.unwrap().theme.expect("theme");
        assert_eq!(red.bg, "#c8141e");
        assert_eq!(f.svc.assign_design(id, None, &c()).await.unwrap().theme, None);
    }

    #[tokio::test]
    async fn a_new_design_version_refreshes_the_theme_of_the_events_that_use_it() {
        let f = fx();
        f.api.put_design("d1", 1, solid_png([20, 30, 90]));
        let id = event(&f, None);
        f.svc.assign_design(id, Some("d1"), &c()).await.unwrap();
        f.api.put_design("d1", 2, solid_png([200, 20, 30]));
        f.svc.cache_design("d1", Some(2), &c()).await.unwrap();
        let ev = f.events.get(id).unwrap();
        assert_eq!(ev.theme.unwrap().bg, "#c8141e");
        assert!(std::path::Path::new(&ev.design_overlay_path.unwrap()).is_file());
        f.api.put_design("d1", 3, solid_png([0, 100, 0]));
        f.svc.prefetch_for_event(id, &c()).await.unwrap();
        assert_eq!(f.events.get(id).unwrap().theme.unwrap().bg, "#006400");
    }

    #[tokio::test]
    async fn an_event_with_a_design_but_no_theme_gets_one_lazily_and_refresh_recomputes_it() {
        let f = fx();
        f.api.put_design("d1", 1, solid_png([20, 30, 90]));
        let (entry, _) = f.svc.cache_design("d1", None, &c()).await.unwrap();
        let id = event(&f, None);
        f.events.set_design(id, Some("d1"), Some(&entry.path)).unwrap();
        assert_eq!(f.events.get(id).unwrap().theme, None);
        f.svc.ensure_theme(id).await;
        assert_eq!(f.events.get(id).unwrap().theme.unwrap().bg, "#141e5a");
        f.events.set_theme(id, Some(&crate::events::theme::EventTheme::veko())).unwrap();
        f.svc.ensure_theme(id).await;
        assert_eq!(f.events.get(id).unwrap().theme, Some(crate::events::theme::EventTheme::veko()), "an existing theme is kept");
        assert_eq!(f.svc.refresh_theme(id).await.unwrap().theme.unwrap().bg, "#141e5a");
        let bare = event(&f, None);
        assert_eq!(f.svc.refresh_theme(bare).await.unwrap().theme, None, "no design, no theme");
    }

    #[tokio::test]
    async fn cache_design_downloads_once_then_hits_cache_for_same_version() {
        let f = fx();
        f.api.put_design("d1", 1, fake_png("v1"));
        let (e1, downloaded) = f.svc.cache_design("d1", Some(1), &c()).await.unwrap();
        assert!(downloaded);
        let (e2, downloaded) = f.svc.cache_design("d1", Some(1), &c()).await.unwrap();
        assert!(!downloaded);
        assert_eq!(e1.path, e2.path);
        assert_eq!(f.api.count("get:"), 1);
    }

    #[tokio::test]
    async fn cache_design_refreshes_when_remote_version_is_newer() {
        let f = fx();
        f.api.put_design("d1", 1, fake_png("v1"));
        f.svc.cache_design("d1", Some(1), &c()).await.unwrap();
        f.api.put_design("d1", 2, fake_png("v2"));
        let (e, downloaded) = f.svc.cache_design("d1", Some(2), &c()).await.unwrap();
        assert!(downloaded);
        assert_eq!(e.version, 2);
        assert_eq!(std::fs::read(&e.path).unwrap(), fake_png("v2"));
    }

    #[tokio::test]
    async fn prefetch_on_activate_downloads_and_points_event_at_cached_overlay() {
        let f = fx();
        f.api.put_design("d1", 1, fake_png("v1"));
        let id = event(&f, Some("d1"));
        let out = f.svc.prefetch_for_event(id, &c()).await.unwrap();
        let PrefetchOutcome::Downloaded { path } = out else { panic!("{out:?}") };
        assert_eq!(f.events.get(id).unwrap().design_overlay_path.as_deref(), Some(path.as_str()));
        f.events.activate(id).unwrap();
        assert_eq!(f.svc.active_overlay_path().as_deref(), Some(path.as_str()), "compositor receives the cached path");
    }

    #[tokio::test]
    async fn prefetch_is_fresh_when_cache_matches_and_downloads_when_remote_moved_on() {
        let f = fx();
        f.api.put_design("d1", 1, fake_png("v1"));
        let id = event(&f, Some("d1"));
        f.svc.prefetch_for_event(id, &c()).await.unwrap();
        assert!(matches!(f.svc.prefetch_for_event(id, &c()).await.unwrap(), PrefetchOutcome::Fresh { .. }));
        assert_eq!(f.api.count("get:"), 1);
        f.api.put_design("d1", 2, fake_png("v2"));
        assert!(matches!(f.svc.prefetch_for_event(id, &c()).await.unwrap(), PrefetchOutcome::Downloaded { .. }));
    }

    #[tokio::test]
    async fn prefetch_offline_uses_cache_and_reports_missing_without_one() {
        let f = fx();
        f.api.put_design("d1", 1, fake_png("v1"));
        let with = event(&f, Some("d1"));
        f.svc.prefetch_for_event(with, &c()).await.unwrap();
        f.api.set_offline(true);
        let out = f.svc.prefetch_for_event(with, &c()).await.unwrap();
        assert!(matches!(out, PrefetchOutcome::OfflineCache { .. }), "{out:?}");
        let without = event(&f, Some("never-cached"));
        assert!(matches!(f.svc.prefetch_for_event(without, &c()).await.unwrap(), PrefetchOutcome::Missing { .. }));
    }

    #[tokio::test]
    async fn prefetch_without_design_is_a_noop() {
        let f = fx();
        let id = event(&f, None);
        assert_eq!(f.svc.prefetch_for_event(id, &c()).await.unwrap(), PrefetchOutcome::NoDesign);
        assert_eq!(f.api.calls().len(), 0);
    }

    #[tokio::test]
    async fn list_remote_falls_back_to_cached_gallery_when_offline() {
        let f = fx();
        f.api.put_design("d1", 1, fake_png("v1"));
        f.api.put_design("d2", 1, fake_png("v2"));
        f.svc.cache_design("d1", None, &c()).await.unwrap();
        let online = f.svc.list_remote(&c()).await.unwrap();
        assert!(!online.offline);
        assert_eq!(online.items.iter().filter(|i| i.cached).count(), 1);
        f.api.set_offline(true);
        let off = f.svc.list_remote(&c()).await.unwrap();
        assert!(off.offline);
        assert_eq!(off.items.len(), 1);
        assert_eq!(off.items[0].summary.id, "d1");
        assert_eq!(off.items[0].summary.name, "Design d1", "metadata survives offline");
    }

    #[tokio::test]
    async fn list_remote_marks_stale_cached_designs() {
        let f = fx();
        f.api.put_design("d1", 1, fake_png("v1"));
        f.svc.cache_design("d1", None, &c()).await.unwrap();
        f.api.put_design("d1", 3, fake_png("v3"));
        let l = f.svc.list_remote(&c()).await.unwrap();
        assert!(l.items[0].cached && l.items[0].stale);
    }

    #[tokio::test]
    async fn auth_errors_are_not_masked_by_the_cache_fallback() {
        let f = fx();
        f.api.fail_with(Some(ApiError::Unauthorized("Clave de servicio inválida o revocada.".into())));
        assert!(matches!(f.svc.list_remote(&c()).await, Err(DesignError::Api(ApiError::Unauthorized(_)))));
    }

    #[tokio::test]
    async fn assign_design_downloads_and_sets_event_fields_and_offline_uses_cache() {
        let f = fx();
        f.api.put_design("d1", 1, fake_png("v1"));
        let id = event(&f, None);
        let ev = f.svc.assign_design(id, Some("d1"), &c()).await.unwrap();
        assert_eq!(ev.design_remote_id.as_deref(), Some("d1"));
        assert!(ev.design_overlay_path.is_some());
        f.api.set_offline(true);
        f.svc.assign_design(id, Some("d1"), &c()).await.unwrap();
        assert!(f.svc.assign_design(id, Some("other"), &c()).await.is_err());
        let cleared = f.svc.assign_design(id, None, &c()).await.unwrap();
        assert_eq!((cleared.design_remote_id, cleared.design_overlay_path), (None, None));
    }

    #[tokio::test]
    async fn generate_caches_result_and_reports_saving() {
        let f = fx();
        let stages = Arc::new(Mutex::new(Vec::new()));
        let sink: ProgressSink = {
            let s = stages.clone();
            Arc::new(move |p| s.lock().unwrap().push(p))
        };
        let p = GenerateParams { name: " Ana ".into(), age: "15".into(), date: "d".into(), theme: "t".into(), category: Some("quinceanos".into()) };
        let g = f.svc.generate(&p, sink, c()).await.unwrap();
        let e = f.svc.cached_design(&g.id).unwrap().unwrap();
        assert_eq!(std::fs::read(&e.path).unwrap(), fake_png("generated: Ana "));
        assert_eq!(e.meta.unwrap().name, "Ana");
        let seen = stages.lock().unwrap().clone();
        assert_eq!(seen.first(), Some(&super::super::Progress::Submitting));
        assert_eq!(seen.last(), Some(&super::super::Progress::Saving));
        assert!(!f.svc.cancel_generation(), "slot is released after completion");
    }

    #[tokio::test]
    async fn cancel_generation_stops_the_running_request_and_frees_the_slot() {
        let f = Arc::new(fx());
        f.api.hang_generation();
        let p = GenerateParams { name: "A".into(), age: "1".into(), date: "d".into(), theme: "t".into(), category: None };
        let f2 = f.clone();
        let p2 = p.clone();
        let h = tokio::spawn(async move { f2.svc.generate(&p2, Arc::new(|_| {}), CancelToken::new()).await });
        while f.api.count("generate") == 0 {
            tokio::task::yield_now().await;
        }
        assert!(matches!(f.svc.generate(&p, Arc::new(|_| {}), c()).await, Err(DesignError::Busy)));
        assert!(f.svc.cancel_generation());
        assert!(matches!(h.await.unwrap(), Err(DesignError::Api(ApiError::Cancelled))));
        assert!(!f.svc.cancel_generation());
    }

    #[tokio::test]
    async fn cache_respects_size_cap_but_keeps_designs_of_open_events() {
        let f = fx();
        f.db.set_setting(super::super::config::SETTING_CACHE_MAX_BYTES, &150_u64).unwrap();
        for id in ["old", "mine", "new"] {
            f.api.put_design(id, 1, fake_png(&id.repeat(40)));
        }
        let ev = event(&f, Some("mine"));
        f.svc.cache_design("old", None, &c()).await.unwrap();
        f.svc.cache_design("mine", None, &c()).await.unwrap();
        f.svc.cache_design("new", None, &c()).await.unwrap();
        assert!(f.svc.cached_design("old").unwrap().is_none(), "LRU victim");
        assert!(f.svc.cached_design("mine").unwrap().is_some(), "assigned to a draft event");
        assert!(f.svc.cached_design("new").unwrap().is_some(), "the design just stored is never its own victim");
        assert!(f.events.get(ev).is_ok());
    }
}
