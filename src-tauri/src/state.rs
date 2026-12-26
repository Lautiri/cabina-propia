//! Shared application state managed by Tauri.

use std::path::PathBuf;
use std::sync::Arc;

use crate::capture::service::{CameraFactory, CaptureService};
use crate::compositor::service::CompositionService;
use crate::compositor::template_store::TemplateStore;
use crate::db::Db;
use crate::design_api::cache::DesignCache;
use crate::design_api::http::HttpOptions;
use crate::design_api::secret::SecretStore;
use crate::design_api::service::{DesignService, HttpProvider};
use crate::events::service::EventService;
use crate::media::process::{FfmpegEncoder, SystemDisk, SystemKiller};
use crate::media::queue::{MediaConfig, MediaQueue, MediaWorker};
use crate::media::source::{CaptureClipSource, QueueUploader};
use crate::printing::queue::{PrintQueue, PrintWorker, QueueConfig, SystemClock};
use crate::printing::PrinterBackend;
use crate::uploads::http::{HttpOptions as UploadHttpOptions, HttpUploadProvider};
use crate::uploads::queue::{UploadConfig, UploadQueue, UploadWorker};
use crate::uploads::reader::FsReader;
use crate::trigger::serial::SystemSerialOpener;
use crate::trigger::service::TriggerService;

/// Optional per-event copies cap; absent means unlimited.
pub const SETTING_COPIES_LIMIT: &str = "print.copies_limit_per_event";

pub struct AppState {
    pub db: Db,
    pub capture: Arc<CaptureService>,
    pub compositions: Arc<CompositionService>,
    pub templates: Arc<TemplateStore>,
    pub layouts_dir: Option<PathBuf>,
    pub printing: Arc<PrintQueue>,
    pub events: Arc<EventService>,
    pub design: Arc<DesignService>,
    pub secrets: Arc<dyn SecretStore>,
    pub uploads: Arc<UploadQueue>,
    pub triggers: Arc<TriggerService>,
    pub media: Arc<MediaQueue>,
    pub thumbs: Arc<crate::manual::thumbs::ThumbPool>,
    pub fleet: Arc<crate::fleet::service::FleetAgent>,
    /// Camera health as reported by the UI (heartbeat input).
    pub fleet_camera: Arc<std::sync::Mutex<Option<bool>>>,
    printing_backend: Arc<dyn PrinterBackend>,
    _print_worker: PrintWorker,
    _upload_worker: UploadWorker,
    _media_worker: MediaWorker,
    _fleet_worker: crate::fleet::service::FleetWorker,
}

impl AppState {
    pub fn new(
        db: Db,
        factory: CameraFactory,
        printer_backend: Arc<dyn PrinterBackend>,
        captures_dir: PathBuf,
        compositions_dir: PathBuf,
        layouts_dir: PathBuf,
        design_cache_dir: PathBuf,
        media_dir: PathBuf,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        let capture = Arc::new(CaptureService::new(factory, db.clone(), captures_dir));
        let assets_dir = compositions_dir.parent().map(|p| p.join("template_assets")).unwrap_or_else(|| PathBuf::from("template_assets"));
        let templates = Arc::new(TemplateStore::new(db.clone(), assets_dir));
        // No editor is open yet, so nothing can undo back to an image that no saved template uses.
        if let Err(e) = templates.purge_unused() {
            eprintln!("template asset sweep failed: {e}");
        }
        let compositions = Arc::new(CompositionService::new(db.clone(), compositions_dir.clone(), Some(layouts_dir.clone())).with_templates(templates.clone()));
        let mut config = QueueConfig::default();
        if let Ok(Some(limit)) = db.get_setting::<u32>(SETTING_COPIES_LIMIT) {
            config.copies_limit_per_event = Some(limit);
        }
        let printing = Arc::new(PrintQueue::new(db.clone(), printer_backend.clone(), Arc::new(SystemClock), config));
        if let Err(e) = printing.recover() {
            eprintln!("print queue recovery failed: {e}");
        }
        let events = Arc::new(EventService::new(db.clone(), Arc::new(SystemClock)));
        // Sessions left open by a crash can never finish.
        if let Err(e) = events.abandon_open_sessions() {
            eprintln!("session recovery failed: {e}");
        }
        let cache = DesignCache::new(db.clone(), design_cache_dir, Arc::new(SystemClock));
        cache.cleanup_partials();
        let provider = Arc::new(HttpProvider::new(db.clone(), secrets.clone(), HttpOptions::default()));
        let design = Arc::new(DesignService::new(db.clone(), cache, provider, events.clone(), Arc::new(SystemClock)));
        let _print_worker = PrintWorker::spawn(printing.clone());
        let upload_provider = Arc::new(HttpUploadProvider::new(db.clone(), secrets.clone(), UploadHttpOptions::default()));
        let uploads = Arc::new(UploadQueue::new(db.clone(), events.clone(), upload_provider, Arc::new(FsReader), Arc::new(SystemClock), UploadConfig::default()));
        // Transfers interrupted by a crash resume where they stopped.
        if let Err(e) = uploads.recover() {
            eprintln!("upload queue recovery failed: {e}");
        }
        let _upload_worker = UploadWorker::spawn(uploads.clone());
        let triggers = Arc::new(TriggerService::new(capture.clone(), Arc::new(SystemSerialOpener)));
        // ffmpeg is resolved on every spawn, so the operator can fix the path in settings without a restart.
        let resolver_db = db.clone();
        let encoder = Arc::new(FfmpegEncoder::new(Arc::new(move || {
            let setting = crate::media::settings::load(&resolver_db).ffmpeg_path;
            crate::media::locate::locate_system(Some(setting.as_str())).map(|l| l.path)
        })));
        let media = Arc::new(MediaQueue::new(
            db.clone(),
            encoder,
            Arc::new(CaptureClipSource(capture.clone())),
            Arc::new(QueueUploader(uploads.clone())),
            Arc::new(SystemDisk),
            Arc::new(SystemKiller),
            Arc::new(SystemClock),
            MediaConfig::new(media_dir),
        ));
        // Jobs interrupted by a crash can never finish: kill orphan ffmpeg processes and clear scratch files.
        if let Err(e) = media.recover() {
            eprintln!("media queue recovery failed: {e}");
        }
        if let Err(e) = media.purge_expired() {
            eprintln!("media retention sweep failed: {e}");
        }
        let _media_worker = MediaWorker::spawn(media.clone());
        let thumbs_dir = compositions_dir.parent().map(|p| p.join("thumbs")).unwrap_or_else(|| PathBuf::from("thumbs"));
        let thumb_cap = db.get_setting::<u64>(crate::manual::thumbs::SETTING_MAX_BYTES).ok().flatten().unwrap_or(crate::manual::thumbs::DEFAULT_MAX_BYTES);
        let thumbs = Arc::new(crate::manual::thumbs::ThumbPool::new(Arc::new(crate::manual::thumbs::ThumbCache::new(thumbs_dir, thumb_cap)), 2, 256));
        let fleet_camera = Arc::new(std::sync::Mutex::new(None));
        let fleet = {
            use crate::fleet::payload::{BackendPrinter, DbQueues, Probes, ReportedCamera, VolumeDisk};
            let preview = capture.clone();
            let probes = Probes {
                camera: Arc::new(ReportedCamera { previewing: Arc::new(move || preview.is_previewing()), reported: fleet_camera.clone() }),
                printer: Arc::new(BackendPrinter { db: db.clone(), backend: printer_backend.clone() }),
                disk: Arc::new(VolumeDisk { dir: compositions_dir.clone(), disk: Arc::new(SystemDisk) }),
                queues: Arc::new(DbQueues(db.clone())),
            };
            let provider = Arc::new(crate::fleet::http::HttpFleetProvider::new(db.clone(), secrets.clone(), HttpOptions::default()));
            let actions = Arc::new(crate::fleet::actions::AppActions { events: events.clone(), design: design.clone(), uploads: uploads.clone() });
            let store = crate::fleet::store::Store::new(db.clone(), Arc::new(SystemClock));
            let lock = crate::fleet::commands::GuestLock::load(db.clone());
            Arc::new(crate::fleet::service::FleetAgent::new(db.clone(), store, provider, probes, actions, events.clone(), lock, env!("CARGO_PKG_VERSION")))
        };
        let _fleet_worker = crate::fleet::service::FleetWorker::spawn(fleet.clone());
        Self { db, capture, compositions, templates, layouts_dir: Some(layouts_dir), printing, events, design, secrets, uploads, triggers, media, thumbs, fleet, fleet_camera, printing_backend: printer_backend, _print_worker, _upload_worker, _media_worker, _fleet_worker }
    }
}

/// Factory for the real hardware backend (AVFoundation).
#[cfg(target_os = "macos")]
pub fn hardware_camera_factory() -> CameraFactory {
    Arc::new(|| Box::new(crate::capture::avfoundation_camera::AvFoundationCamera::new()))
}

/// Factory for the real hardware backend (Windows Media Foundation).
#[cfg(windows)]
pub fn hardware_camera_factory() -> CameraFactory {
    Arc::new(|| Box::new(crate::capture::nokhwa_camera::NokhwaCamera::new()))
}

impl AppState {
    pub fn printer_backend(&self) -> Arc<dyn PrinterBackend> {
        self.printing_backend.clone()
    }
}

/// Real printers on Windows; non-Windows builds use an in-memory fake so the UI stays usable.
#[cfg(windows)]
pub fn default_printer_backend() -> Arc<dyn PrinterBackend> {
    Arc::new(crate::printing::windows_gdi::WindowsGdiBackend)
}

#[cfg(not(windows))]
pub fn default_printer_backend() -> Arc<dyn PrinterBackend> {
    Arc::new(crate::printing::fake::FakePrinter::with_default("Impresora de prueba"))
}
