//! Tauri command layer. Thin: argument mapping, error mapping, and the
//! channel-backed preview sink. Behaviour lives in `capture` and `db`.

use serde::{Deserialize, Serialize};

use crate::capture::service::PreviewOptions;
use crate::capture::{CaptureError, Resolution};
use crate::db::{Db, DbError};

pub mod booth;
pub mod camera;
pub mod compositor;
pub mod design;
pub mod events;
pub mod fleet;
pub mod manual;
pub mod media;
pub mod print;
pub mod settings;
pub mod template;
pub mod trigger;
pub mod uploads;

pub const SETTING_PREVIEW_MIRROR: &str = "preview.mirror";
pub const DEFAULT_PREVIEW_RESOLUTION: Resolution = Resolution { width: 1280, height: 720 };
pub const DEFAULT_PREVIEW_FPS: u32 = 30;

/// Error type sent to the frontend as a plain string.
#[derive(Debug)]
pub struct CommandError(pub String);

impl Serialize for CommandError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl From<CaptureError> for CommandError {
    fn from(e: CaptureError) -> Self {
        Self(e.to_string())
    }
}

impl From<crate::printing::queue::QueueError> for CommandError {
    fn from(e: crate::printing::queue::QueueError) -> Self {
        Self(e.to_string())
    }
}

impl From<DbError> for CommandError {
    fn from(e: DbError) -> Self {
        Self(e.to_string())
    }
}

/// Latest captures, newest first.
pub fn recent_captures(db: &Db, limit: u32) -> Result<Vec<crate::capture::service::CaptureRecord>, DbError> {
    let conn = db.conn();
    let mut stmt = conn.prepare("SELECT id, event_id, path, width, height, kind FROM captures ORDER BY id DESC LIMIT ?1")?;
    let rows = stmt.query_map([limit], |r| {
        Ok(crate::capture::service::CaptureRecord {
            id: r.get(0)?,
            event_id: r.get(1)?,
            path: r.get(2)?,
            width: r.get(3)?,
            height: r.get(4)?,
            kind: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartPreviewArgs {
    pub device_id: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    /// `None` falls back to the persisted `preview.mirror` setting.
    pub mirror: Option<bool>,
}

pub fn resolve_preview_options(db: &Db, args: StartPreviewArgs) -> Result<PreviewOptions, CommandError> {
    let width = args.width.unwrap_or(DEFAULT_PREVIEW_RESOLUTION.width);
    let height = args.height.unwrap_or(DEFAULT_PREVIEW_RESOLUTION.height);
    let fps = args.fps.unwrap_or(DEFAULT_PREVIEW_FPS);
    if args.device_id.trim().is_empty() {
        return Err(CommandError("deviceId is required".into()));
    }
    if width == 0 || height == 0 || fps == 0 {
        return Err(CommandError("width, height and fps must be positive".into()));
    }
    let mirror = match args.mirror {
        Some(m) => m,
        None => db.get_setting::<bool>(SETTING_PREVIEW_MIRROR)?.unwrap_or(false),
    };
    Ok(PreviewOptions { device_id: args.device_id, resolution: Resolution { width, height }, fps, mirror })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> StartPreviewArgs {
        StartPreviewArgs { device_id: "0".into(), ..Default::default() }
    }

    #[test]
    fn defaults_to_720p_30fps_no_mirror() {
        let db = Db::open_in_memory().unwrap();
        let o = resolve_preview_options(&db, args()).unwrap();
        assert_eq!(o.resolution, DEFAULT_PREVIEW_RESOLUTION);
        assert_eq!(o.fps, 30);
        assert!(!o.mirror);
        assert_eq!(o.device_id, "0");
    }

    #[test]
    fn mirror_falls_back_to_persisted_setting() {
        let db = Db::open_in_memory().unwrap();
        db.set_setting(SETTING_PREVIEW_MIRROR, &true).unwrap();
        assert!(resolve_preview_options(&db, args()).unwrap().mirror);
    }

    #[test]
    fn explicit_arguments_win() {
        let db = Db::open_in_memory().unwrap();
        db.set_setting(SETTING_PREVIEW_MIRROR, &true).unwrap();
        let a = StartPreviewArgs { mirror: Some(false), width: Some(640), height: Some(480), fps: Some(15), ..args() };
        let o = resolve_preview_options(&db, a).unwrap();
        assert!(!o.mirror);
        assert_eq!((o.resolution.width, o.resolution.height, o.fps), (640, 480, 15));
    }

    #[test]
    fn rejects_empty_device_and_zero_dimensions() {
        let db = Db::open_in_memory().unwrap();
        let empty = StartPreviewArgs { device_id: String::new(), ..Default::default() };
        assert!(resolve_preview_options(&db, empty).is_err());
        let zero = StartPreviewArgs { width: Some(0), ..args() };
        assert!(resolve_preview_options(&db, zero).is_err());
        let zero_fps = StartPreviewArgs { fps: Some(0), ..args() };
        assert!(resolve_preview_options(&db, zero_fps).is_err());
    }
}
