//! Orchestration: resolve captures, run the CPU-heavy compose, persist files and the DB row.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use super::layout::{load_layouts, LayoutError};
use super::render::{compose, ComposeError, ComposeOptions, Photo, TextItem};
use crate::db::{Db, DbError};

#[derive(Debug, thiserror::Error)]
pub enum CompositionError {
    #[error(transparent)]
    Compose(#[from] ComposeError),
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("layout '{0}' not found")]
    UnknownLayout(String),
    #[error("capture {0} not found")]
    UnknownCapture(i64),
    #[error("io error on {path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ComposeRequest {
    pub layout_id: String,
    /// Captures in photo-index order.
    pub capture_ids: Vec<i64>,
    pub overlay_path: Option<String>,
    pub texts: Vec<TextItem>,
    pub options: ComposeOptions,
    pub event_id: Option<i64>,
    /// Session the strip belongs to (manual shoots, recomposes).
    pub session_id: Option<i64>,
    /// `guest` (default) or `manual`.
    pub source: Option<String>,
    /// Set when this strip is a new version of an existing one: the original row is kept untouched.
    pub parent_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompositionRecord {
    pub id: i64,
    pub layout_id: String,
    pub path: String,
    pub preview_path: String,
    pub width: u32,
    pub height: u32,
    /// Small preview JPEG bytes, so the UI needs no file access.
    pub preview: Vec<u8>,
}

pub struct CompositionService {
    db: Db,
    out_dir: PathBuf,
    layouts_dir: Option<PathBuf>,
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn io_err(path: &str, source: std::io::Error) -> CompositionError {
    CompositionError::Io { path: path.to_string(), source }
}

fn read(path: &str) -> Result<Vec<u8>, CompositionError> {
    std::fs::read(path).map_err(|e| io_err(path, e))
}

/// Write then rename so a crash never leaves a truncated file under the final name.
fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<(), CompositionError> {
    let tmp = path.with_extension("jpg.part");
    std::fs::write(&tmp, bytes).map_err(|e| io_err(&tmp.to_string_lossy(), e))?;
    std::fs::rename(&tmp, path).map_err(|e| io_err(&path.to_string_lossy(), e))
}

/// Inserts the composition and its version bookkeeping atomically: a child joins its parent's root, takes the next
/// version number and becomes the head; the parent row is only flagged `is_head = 0`, never rewritten.
fn insert_row(
    conn: &mut rusqlite::Connection,
    req: &ComposeRequest,
    layout_id: &str,
    path: &str,
    preview: &str,
    (w, h): (u32, u32),
) -> Result<i64, DbError> {
    let tx = conn.transaction()?;
    let parent: Option<(i64, i64)> = match req.parent_id {
        Some(p) => tx
            .query_row("SELECT COALESCE(root_id, id), id FROM compositions WHERE id = ?1", [p], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?,
        None => None,
    };
    let version: i64 = match parent {
        Some((root, _)) => tx.query_row("SELECT COALESCE(MAX(version), 0) + 1 FROM compositions WHERE root_id = ?1", [root], |r| r.get(0))?,
        None => 1,
    };
    tx.execute(
        "INSERT INTO compositions (event_id, layout_id, capture_ids, options, path, preview_path, width, height,
                                   session_id, source, overlay_path, texts, parent_id, version, root_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        rusqlite::params![
            req.event_id,
            layout_id,
            serde_json::to_string(&req.capture_ids)?,
            serde_json::to_string(&req.options)?,
            path,
            preview,
            w,
            h,
            req.session_id,
            req.source.as_deref().unwrap_or("guest"),
            req.overlay_path,
            serde_json::to_string(&req.texts)?,
            parent.map(|p| p.1),
            version,
            parent.map(|p| p.0),
        ],
    )?;
    let id = tx.last_insert_rowid();
    match parent {
        Some((root, _)) => {
            tx.execute("UPDATE compositions SET is_head = 0 WHERE root_id = ?1 AND id != ?2", [root, id])?;
        }
        None => {
            tx.execute("UPDATE compositions SET root_id = id WHERE id = ?1", [id])?;
        }
    }
    tx.commit()?;
    Ok(id)
}

impl CompositionService {
    pub fn new(db: Db, out_dir: PathBuf, layouts_dir: Option<PathBuf>) -> Self {
        Self { db, out_dir, layouts_dir }
    }

    /// Photos the layout needs (used to validate a layout change before composing).
    pub fn layout_photo_count(&self, layout_id: &str) -> Result<usize, CompositionError> {
        load_layouts(self.layouts_dir.as_deref())?
            .into_iter()
            .find(|l| l.id == layout_id)
            .map(|l| l.photo_count())
            .ok_or_else(|| CompositionError::UnknownLayout(layout_id.to_string()))
    }

    /// Blocking: call from a worker thread, never from the UI/async threads.
    pub fn compose_strip(&self, req: &ComposeRequest) -> Result<CompositionRecord, CompositionError> {
        let layouts = load_layouts(self.layouts_dir.as_deref())?;
        let layout = layouts
            .into_iter()
            .find(|l| l.id == req.layout_id)
            .ok_or_else(|| CompositionError::UnknownLayout(req.layout_id.clone()))?;

        let mut photos = Vec::with_capacity(req.capture_ids.len());
        for id in &req.capture_ids {
            let path: Option<String> = self
                .db
                .conn()
                .query_row("SELECT path FROM captures WHERE id = ?1", [id], |r| r.get(0))
                .optional()
                .map_err(DbError::from)?;
            let path = path.ok_or(CompositionError::UnknownCapture(*id))?;
            photos.push(Photo::decode(&read(&path)?)?);
        }
        let overlay = req.overlay_path.as_deref().map(read).transpose()?;

        let rendered = compose(&layout, photos, overlay.as_deref(), &req.texts, &req.options)?;

        std::fs::create_dir_all(&self.out_dir).map_err(|e| io_err(&self.out_dir.to_string_lossy(), e))?;
        let millis = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let path = self.out_dir.join(format!("{millis}_{seq}.jpg"));
        let preview_path = self.out_dir.join(format!("{millis}_{seq}_preview.jpg"));
        write_atomic(&path, &rendered.jpeg)?;
        write_atomic(&preview_path, &rendered.preview_jpeg)?;

        let (path_s, preview_s) = (path.to_string_lossy().into_owned(), preview_path.to_string_lossy().into_owned());
        let inserted = {
            let mut conn = self.db.conn();
            insert_row(&mut conn, req, &layout.id, &path_s, &preview_s, (rendered.width, rendered.height))
        };
        let id = inserted.map_err(|e| {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(&preview_path);
            DbError::from(e)
        })?;
        Ok(CompositionRecord {
            id,
            layout_id: layout.id,
            path: path_s,
            preview_path: preview_s,
            width: rendered.width,
            height: rendered.height,
            preview: rendered.preview_jpeg,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn jpeg(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        RgbImage::from_pixel(w, h, Rgb(c)).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Jpeg).unwrap();
        out
    }

    fn add_capture(db: &Db, dir: &std::path::Path, name: &str, c: [u8; 3]) -> i64 {
        let p = dir.join(name);
        std::fs::write(&p, jpeg(64, 48, c)).unwrap();
        let conn = db.conn();
        conn.execute(
            "INSERT INTO captures (path, width, height, kind) VALUES (?1, 64, 48, 'still')",
            [p.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn setup() -> (tempfile::TempDir, Db, CompositionService) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let svc = CompositionService::new(db.clone(), dir.path().join("out"), Some(dir.path().join("layouts")));
        (dir, db, svc)
    }

    fn req(ids: Vec<i64>) -> ComposeRequest {
        ComposeRequest { layout_id: "10X15-1".into(), capture_ids: ids, ..Default::default() }
    }

    #[test]
    fn composes_writes_files_and_registers_row() {
        let (dir, db, svc) = setup();
        let ids: Vec<i64> = [[255, 0, 0], [0, 255, 0], [0, 0, 255]]
            .iter()
            .enumerate()
            .map(|(i, c)| add_capture(&db, dir.path(), &format!("{i}.jpg"), *c))
            .collect();
        let rec = svc.compose_strip(&req(ids.clone())).unwrap();
        assert_eq!((rec.width, rec.height), (1200, 1800));
        assert!(std::path::Path::new(&rec.path).exists());
        assert!(std::path::Path::new(&rec.preview_path).exists());
        assert_eq!(std::fs::read(&rec.preview_path).unwrap(), rec.preview);
        let full = image::open(&rec.path).unwrap();
        assert_eq!((full.width(), full.height()), (1200, 1800));
        let (n, layout, caps): (i64, String, String) = db
            .conn()
            .query_row("SELECT COUNT(*), layout_id, capture_ids FROM compositions", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert_eq!((n, layout.as_str()), (1, "10X15-1"));
        assert_eq!(serde_json::from_str::<Vec<i64>>(&caps).unwrap(), ids);
    }

    #[test]
    fn unknown_layout_and_capture_are_errors_and_leave_no_row() {
        let (dir, db, svc) = setup();
        let id = add_capture(&db, dir.path(), "a.jpg", [1, 2, 3]);
        let mut r = req(vec![id, id, id]);
        r.layout_id = "nope".into();
        assert!(matches!(svc.compose_strip(&r), Err(CompositionError::UnknownLayout(_))));
        assert!(matches!(svc.compose_strip(&req(vec![id, id, 9999])), Err(CompositionError::UnknownCapture(9999))));
        let n: i64 = db.conn().query_row("SELECT COUNT(*) FROM compositions", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn custom_layout_from_layouts_dir_is_used() {
        let (dir, db, svc) = setup();
        std::fs::create_dir_all(dir.path().join("layouts")).unwrap();
        std::fs::write(
            dir.path().join("layouts/mini.json"),
            r#"{"id":"mini","width":60,"height":40,"slots":[{"photo":0,"x":0,"y":0,"w":60,"h":40}]}"#,
        )
        .unwrap();
        let id = add_capture(&db, dir.path(), "a.jpg", [9, 9, 9]);
        let rec = svc.compose_strip(&ComposeRequest { layout_id: "mini".into(), capture_ids: vec![id], ..Default::default() }).unwrap();
        assert_eq!((rec.width, rec.height), (60, 40));
    }

    #[test]
    fn missing_overlay_file_is_an_error() {
        let (dir, db, svc) = setup();
        let id = add_capture(&db, dir.path(), "a.jpg", [9, 9, 9]);
        let mut r = req(vec![id, id, id]);
        r.overlay_path = Some(dir.path().join("missing.png").to_string_lossy().into_owned());
        assert!(matches!(svc.compose_strip(&r), Err(CompositionError::Io { .. })));
    }

    #[test]
    fn request_deserializes_from_camel_case_with_defaults() {
        let r: ComposeRequest = serde_json::from_str(r#"{"layoutId":"x","captureIds":[1,2],"options":{"duplicate_2up":true}}"#).unwrap();
        assert!(r.options.duplicate_2up);
        assert_eq!(r.layout_id, "x");
        assert_eq!(r.capture_ids, vec![1, 2]);
    }
}
