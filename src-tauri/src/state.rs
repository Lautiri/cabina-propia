//! Shared application state managed by Tauri.

use std::path::PathBuf;
use std::sync::Arc;

use crate::capture::service::{CameraFactory, CaptureService};
use crate::db::Db;

pub struct AppState {
    pub db: Db,
    pub capture: Arc<CaptureService>,
}

impl AppState {
    pub fn new(db: Db, factory: CameraFactory, captures_dir: PathBuf) -> Self {
        let capture = Arc::new(CaptureService::new(factory, db.clone(), captures_dir));
        Self { db, capture }
    }
}

/// Factory for the real hardware backend (Windows Media Foundation).
#[cfg(windows)]
pub fn hardware_camera_factory() -> CameraFactory {
    Arc::new(|| Box::new(crate::capture::nokhwa_camera::NokhwaCamera::new()))
}
