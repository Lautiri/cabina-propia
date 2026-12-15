//! Shared application state managed by Tauri.

use std::path::PathBuf;
use std::sync::Arc;

use crate::capture::service::{CameraFactory, CaptureService};
use crate::compositor::service::CompositionService;
use crate::db::Db;

pub struct AppState {
    pub db: Db,
    pub capture: Arc<CaptureService>,
    pub compositions: Arc<CompositionService>,
    pub layouts_dir: Option<PathBuf>,
}

impl AppState {
    pub fn new(db: Db, factory: CameraFactory, captures_dir: PathBuf, compositions_dir: PathBuf, layouts_dir: PathBuf) -> Self {
        let capture = Arc::new(CaptureService::new(factory, db.clone(), captures_dir));
        let compositions = Arc::new(CompositionService::new(db.clone(), compositions_dir, Some(layouts_dir.clone())));
        Self { db, capture, compositions, layouts_dir: Some(layouts_dir) }
    }
}

/// Factory for the real hardware backend (Windows Media Foundation).
#[cfg(windows)]
pub fn hardware_camera_factory() -> CameraFactory {
    Arc::new(|| Box::new(crate::capture::nokhwa_camera::NokhwaCamera::new()))
}
