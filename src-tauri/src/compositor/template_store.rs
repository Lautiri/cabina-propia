//! Saved templates and imported images of each event, plus the bitmaps the renderer needs (cached).

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::{imageops, DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbImage, RgbaImage};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::grading::Grading;
use super::render::{resize_rgba, ComposeError, ComposeResult, Photo};
use super::template::{default_template, LayerKind, TemplateDoc, TemplateIssue};
use super::template_render::{contain, render_sheet, TemplateAssets, MAX_BITMAP};
use crate::db::{Db, DbError};

pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_IMAGE_PIXELS: u64 = 40_000_000;
/// Decoded and resized bitmaps kept in memory.
const CACHE_BYTES: usize = 96 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    #[error("event {0} not found")]
    UnknownEvent(i64),
    #[error("image {0} not found")]
    UnknownAsset(String),
    #[error("invalid template: {}", .0.iter().map(|i| format!("{} {}", i.field, i.message)).collect::<Vec<_>>().join(", "))]
    Invalid(Vec<TemplateIssue>),
    #[error("unsupported image: use PNG or JPEG")]
    Unsupported,
    #[error("the image is too large")]
    TooLarge,
    #[error("image error: {0}")]
    Image(String),
    #[error(transparent)]
    Compose(#[from] ComposeError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("db error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTemplate {
    pub doc: TemplateDoc,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetInfo {
    pub asset_id: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    path: PathBuf,
    /// Modification time and length: a replaced file is a different key.
    stamp: (Option<SystemTime>, u64),
    /// `None` is the decoded source.
    size: Option<(u32, u32)>,
}

/// Least recently used bitmaps, bounded by their total size.
#[derive(Default)]
struct BitmapCache {
    entries: HashMap<CacheKey, (Arc<RgbaImage>, u64)>,
    bytes: usize,
    tick: u64,
}

impl BitmapCache {
    fn get(&mut self, key: &CacheKey) -> Option<Arc<RgbaImage>> {
        self.tick += 1;
        let tick = self.tick;
        self.entries.get_mut(key).map(|e| {
            e.1 = tick;
            e.0.clone()
        })
    }

    fn put(&mut self, key: CacheKey, img: Arc<RgbaImage>) {
        let size = img.as_raw().len();
        if size > CACHE_BYTES {
            return;
        }
        self.tick += 1;
        self.bytes += size;
        if let Some(old) = self.entries.insert(key, (img, self.tick)) {
            self.bytes -= old.0.as_raw().len();
        }
        while self.bytes > CACHE_BYTES {
            let Some(oldest) = self.entries.iter().min_by_key(|(_, e)| e.1).map(|(k, _)| k.clone()) else { break };
            if let Some(old) = self.entries.remove(&oldest) {
                self.bytes -= old.0.as_raw().len();
            }
        }
    }
}

pub struct TemplateStore {
    db: Db,
    dir: PathBuf,
    /// Serializes writes, so the orphan sweep never removes a file that is still being registered.
    files: Mutex<()>,
    cache: Mutex<BitmapCache>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn image_error(e: impl std::fmt::Display) -> TemplateError {
    TemplateError::Image(e.to_string())
}

/// Decodes a PNG or JPEG honouring its EXIF orientation (as the editor's `<img>` does), refusing oversized canvases
/// from the header alone.
fn decode(bytes: &[u8]) -> Result<(RgbaImage, ImageFormat), TemplateError> {
    let format = match image::guess_format(bytes) {
        Ok(f @ (ImageFormat::Png | ImageFormat::Jpeg)) => f,
        _ => return Err(TemplateError::Unsupported),
    };
    let mut decoder = ImageReader::with_format(Cursor::new(bytes), format).into_decoder().map_err(image_error)?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
        return Err(TemplateError::TooLarge);
    }
    let orientation = decoder.orientation().map_err(image_error)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(image_error)?;
    img.apply_orientation(orientation);
    Ok((img.into_rgba8(), format))
}

/// Downscales a picture no layer could use at full size, so every stored asset decodes within the bitmap cache.
/// `None` when it already fits. Keeps the format (and so the alpha of a PNG).
fn fit_for_rendering(img: &RgbaImage, format: ImageFormat) -> Result<Option<(Vec<u8>, (u32, u32))>, TemplateError> {
    let max = MAX_BITMAP as u32;
    if img.width() <= max && img.height() <= max {
        return Ok(None);
    }
    let (w, h) = contain(img.dimensions(), (max, max));
    let small = DynamicImage::ImageRgba8(resize_rgba(img, w, h)?);
    let mut out = Vec::new();
    if format == ImageFormat::Jpeg {
        small.into_rgb8().write_with_encoder(JpegEncoder::new_with_quality(&mut out, 95)).map_err(image_error)?;
    } else {
        small.write_to(&mut Cursor::new(&mut out), format).map_err(image_error)?;
    }
    Ok(Some((out, (w, h))))
}

/// A design drawn for the whole two-strip sheet (aspect nearer 2:3 than 1:3) contributes its left half, which
/// is what the built-in layouts print on the left strip.
fn is_sheet_shaped(w: u32, h: u32) -> bool {
    u64::from(w) * 2 >= u64::from(h) && w > 1
}

impl TemplateStore {
    pub fn new(db: Db, dir: PathBuf) -> Self {
        Self { db, dir, files: Mutex::default(), cache: Mutex::default() }
    }

    fn require_event(&self, event_id: i64) -> Result<(), TemplateError> {
        self.db
            .conn()
            .query_row("SELECT 1 FROM events WHERE id = ?1", [event_id], |_| Ok(()))
            .optional()?
            .ok_or(TemplateError::UnknownEvent(event_id))
    }

    /// The template the operator saved, if any.
    pub fn saved(&self, event_id: i64) -> Result<Option<TemplateDoc>, TemplateError> {
        let json: Option<String> = self
            .db
            .conn()
            .query_row("SELECT doc FROM event_templates WHERE event_id = ?1", [event_id], |r| r.get(0))
            .optional()?;
        json.map(|j| TemplateDoc::from_value(serde_json::from_str(&j)?).map_err(TemplateError::Invalid)).transpose()
    }

    pub fn get(&self, event_id: i64) -> Result<EventTemplate, TemplateError> {
        self.require_event(event_id)?;
        Ok(match self.saved(event_id)? {
            Some(doc) => EventTemplate { doc, saved: true },
            None => EventTemplate { doc: default_template(), saved: false },
        })
    }

    pub fn save(&self, event_id: i64, doc: &TemplateDoc) -> Result<TemplateDoc, TemplateError> {
        doc.validate().map_err(TemplateError::Invalid)?;
        let _files = lock(&self.files);
        self.require_event(event_id)?;
        let used: HashSet<&str> = doc
            .layers
            .iter()
            .filter_map(|l| match &l.kind {
                LayerKind::Image { asset_id } => Some(asset_id.as_str()),
                _ => None,
            })
            .collect();
        {
            let mut conn = self.db.conn();
            let tx = conn.transaction()?;
            let owned: Vec<String> = tx
                .prepare("SELECT id FROM template_assets WHERE event_id = ?1")?
                .query_map([event_id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            if let Some(missing) = used.iter().find(|id| !owned.iter().any(|o| o == *id)) {
                return Err(TemplateError::UnknownAsset((*missing).to_string()));
            }
            tx.execute(
                "INSERT INTO event_templates (event_id, doc) VALUES (?1, ?2)
                 ON CONFLICT(event_id) DO UPDATE SET doc = excluded.doc, updated_at = datetime('now')",
                params![event_id, serde_json::to_string(doc)?],
            )?;
            tx.commit()?;
        }
        Ok(doc.clone())
    }

    /// Drops the assets no saved template references, then their files. Saving never does this: the editor can
    /// still undo back to a removed image. Call only when no editor history exists, such as at app start.
    pub fn purge_unused(&self) -> Result<(), TemplateError> {
        let _files = lock(&self.files);
        // One statement: a document that cannot be read fails it and nothing is deleted.
        self.db.conn().execute(
            "DELETE FROM template_assets WHERE id NOT IN (
                 SELECT json_extract(layer.value, '$.assetId')
                 FROM event_templates t, json_each(t.doc, '$.layers') layer
                 WHERE t.event_id = template_assets.event_id
                   AND json_extract(layer.value, '$.assetId') IS NOT NULL)",
            [],
        )?;
        self.sweep()
    }

    /// Removes the files of rows that are gone, such as those of a deleted event.
    pub fn sweep_files(&self) -> Result<(), TemplateError> {
        let _files = lock(&self.files);
        self.sweep()
    }

    /// Back to the default template; the event's imported images go with the saved one.
    pub fn reset(&self, event_id: i64) -> Result<(), TemplateError> {
        let _files = lock(&self.files);
        self.require_event(event_id)?;
        {
            let mut conn = self.db.conn();
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM event_templates WHERE event_id = ?1", [event_id])?;
            tx.execute("DELETE FROM template_assets WHERE event_id = ?1", [event_id])?;
            tx.commit()?;
        }
        self.sweep()
    }

    /// Removes the files no row points at (purged images, deleted events, interrupted writes). Needs `files`.
    fn sweep(&self) -> Result<(), TemplateError> {
        let used: HashSet<String> = self
            .db
            .conn()
            .prepare("SELECT path FROM template_assets")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return Ok(()) };
        for entry in entries.flatten() {
            if !entry.file_name().to_str().is_some_and(|n| used.contains(n)) {
                // A file in use by another process (Windows) is retried on the next sweep.
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    /// Stores an image under a generated name; the same content is stored once. `name` is only a label.
    pub fn import_image(&self, event_id: i64, name: &str, bytes: &[u8]) -> Result<AssetInfo, TemplateError> {
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(TemplateError::TooLarge);
        }
        let (img, format) = decode(bytes)?;
        // Content identity is the file the operator picked, whatever gets stored.
        let sha = hex(&Sha256::digest(bytes));
        let fitted = fit_for_rendering(&img, format)?;
        let (width, height) = fitted.as_ref().map_or_else(|| img.dimensions(), |f| f.1);
        drop(img);
        let stored = fitted.as_ref().map_or(bytes, |f| f.0.as_slice());
        let _files = lock(&self.files);
        self.require_event(event_id)?;
        // The row of this event first, else any row already holding the same content.
        let same: Option<(String, i64, String)> = self
            .db
            .conn()
            .query_row(
                "SELECT id, event_id, path FROM template_assets WHERE sha256 = ?1 ORDER BY event_id != ?2 LIMIT 1",
                params![sha, event_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(image_error)?;
        let new_id = hex(&random);
        let ext = if format == ImageFormat::Png { "png" } else { "jpg" };
        let file = same.as_ref().map_or_else(|| format!("{new_id}.{ext}"), |s| s.2.clone());
        let path = self.dir.join(&file);
        if !path.is_file() {
            std::fs::create_dir_all(&self.dir)?;
            let tmp = path.with_extension("part");
            std::fs::write(&tmp, stored)?;
            std::fs::rename(&tmp, &path)?;
        }
        if let Some((id, owner, _)) = same
            && owner == event_id
        {
            return Ok(AssetInfo { asset_id: id, width, height });
        }
        let label: String = name.chars().take(80).collect();
        self.db.conn().execute(
            "INSERT INTO template_assets (id, event_id, name, path, width, height, sha256) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![new_id, event_id, label, file, width, height, sha],
        )?;
        Ok(AssetInfo { asset_id: new_id, width, height })
    }

    fn asset_path(&self, asset_id: &str, event_id: Option<i64>) -> Result<PathBuf, TemplateError> {
        let file: Option<String> = self
            .db
            .conn()
            .query_row(
                "SELECT path FROM template_assets WHERE id = ?1 AND (?2 IS NULL OR event_id = ?2)",
                params![asset_id, event_id],
                |r| r.get(0),
            )
            .optional()?;
        file.map(|f| self.dir.join(f)).ok_or_else(|| TemplateError::UnknownAsset(asset_id.to_string()))
    }

    /// File and pixel size of an asset of this event.
    fn sized_asset(&self, asset_id: &str, event_id: i64) -> Result<(PathBuf, (u32, u32)), TemplateError> {
        let row: Option<(String, u32, u32)> = self
            .db
            .conn()
            .query_row(
                "SELECT path, width, height FROM template_assets WHERE id = ?1 AND event_id = ?2",
                params![asset_id, event_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        row.map(|(f, w, h)| (self.dir.join(f), (w, h))).ok_or_else(|| TemplateError::UnknownAsset(asset_id.to_string()))
    }

    pub fn asset_data_url(&self, asset_id: &str) -> Result<String, TemplateError> {
        let path = self.asset_path(asset_id, None)?;
        let mime = if path.extension().is_some_and(|e| e == "png") { "image/png" } else { "image/jpeg" };
        Ok(data_url(mime, &std::fs::read(path)?))
    }

    fn event_overlay(&self, event_id: i64) -> Result<Option<PathBuf>, TemplateError> {
        let path: Option<String> = self
            .db
            .conn()
            .query_row("SELECT design_overlay_path FROM events WHERE id = ?1", [event_id], |r| r.get(0))
            .optional()?
            .ok_or(TemplateError::UnknownEvent(event_id))?;
        Ok(path.map(PathBuf::from).filter(|p| p.is_file()))
    }

    /// The design as one strip shows it, for the editor. `None` without a cached design.
    pub fn overlay_data_url(&self, event_id: i64) -> Result<Option<String>, TemplateError> {
        let Some(path) = self.event_overlay(event_id)? else { return Ok(None) };
        let bytes = std::fs::read(&path)?;
        let (w, h) = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png).into_dimensions().map_err(image_error)?;
        if !is_sheet_shaped(w, h) {
            return Ok(Some(data_url("image/png", &bytes)));
        }
        let strip = self.strip_overlay(&path, None)?;
        let mut png = Vec::new();
        strip.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).map_err(image_error)?;
        Ok(Some(data_url("image/png", &png)))
    }

    /// Decoded (`size` = None) or resized bitmap of a file, cached. `load` turns the file into the source bitmap.
    fn cached(
        &self,
        path: &Path,
        size: Option<(u32, u32)>,
        load: &dyn Fn(Vec<u8>) -> Result<RgbaImage, TemplateError>,
    ) -> Result<Arc<RgbaImage>, TemplateError> {
        let meta = std::fs::metadata(path)?;
        let key = CacheKey { path: path.to_path_buf(), stamp: (meta.modified().ok(), meta.len()), size };
        if let Some(hit) = lock(&self.cache).get(&key) {
            return Ok(hit);
        }
        let img = match size {
            None => Arc::new(load(std::fs::read(path)?)?),
            Some((w, h)) => {
                let source = self.cached(path, None, load)?;
                if source.dimensions() == (w, h) { source } else { Arc::new(resize_rgba(&source, w, h)?) }
            }
        };
        lock(&self.cache).put(key, img.clone());
        Ok(img)
    }

    fn strip_overlay(&self, path: &Path, size: Option<(u32, u32)>) -> Result<Arc<RgbaImage>, TemplateError> {
        self.cached(path, size, &|bytes| {
            let img = decode(&bytes)?.0;
            let (w, h) = img.dimensions();
            Ok(if is_sheet_shaped(w, h) { imageops::crop_imm(&img, 0, 0, w / 2, h).to_image() } else { img })
        })
    }

    /// The print sheet of `doc`. `overlay` is the design chosen for this strip; without it the event's cached one
    /// is used. Blocking.
    pub fn render(
        &self,
        event_id: i64,
        doc: &TemplateDoc,
        photos: &[Photo],
        grading: &Grading,
        overlay: Option<&str>,
    ) -> Result<RgbImage, TemplateError> {
        let overlay = match overlay {
            Some(p) => Some(PathBuf::from(p)),
            None => self.event_overlay(event_id)?,
        };
        let assets = EventAssets { store: self, event_id, overlay };
        Ok(render_sheet(doc, photos, grading, &assets)?)
    }
}

struct EventAssets<'a> {
    store: &'a TemplateStore,
    event_id: i64,
    overlay: Option<PathBuf>,
}

impl TemplateAssets for EventAssets<'_> {
    fn design(&self, w: u32, h: u32) -> ComposeResult<Option<Arc<RgbaImage>>> {
        let Some(path) = &self.overlay else { return Ok(None) };
        self.store.strip_overlay(path, Some((w, h))).map(Some).map_err(|e| ComposeError::Overlay(e.to_string()))
    }

    fn image(&self, asset_id: &str, max_w: u32, max_h: u32) -> ComposeResult<Arc<RgbaImage>> {
        let failed = |e: TemplateError| ComposeError::Image(e.to_string());
        let (path, dimensions) = self.store.sized_asset(asset_id, self.event_id).map_err(failed)?;
        let load = |bytes: Vec<u8>| decode(&bytes).map(|d| d.0);
        // Known from the row, so a cached resize never needs its source decoded.
        let size = contain(dimensions, (max_w, max_h));
        self.store.cached(&path, Some(size), &load).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::template::{Layer, LayerKind, TemplateFont};
    use image::{Rgb, Rgba};

    fn setup() -> (tempfile::TempDir, Db, TemplateStore) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        db.conn().execute_batch("INSERT INTO events (id, name) VALUES (1, 'a'); INSERT INTO events (id, name) VALUES (2, 'b');").unwrap();
        let store = TemplateStore::new(db.clone(), dir.path().join("assets"));
        (dir, db, store)
    }

    fn encode(img: DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), format).unwrap();
        out
    }

    fn png(w: u32, h: u32, c: [u8; 4]) -> Vec<u8> {
        encode(RgbaImage::from_pixel(w, h, Rgba(c)).into(), ImageFormat::Png)
    }

    fn files(dir: &tempfile::TempDir) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir.path().join("assets"))
            .map(|d| d.map(|e| e.unwrap().file_name().into_string().unwrap()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    fn with_image(asset_id: &str) -> TemplateDoc {
        let mut doc = default_template();
        doc.layers.push(Layer { id: "img".into(), name: "img".into(), x: 0.0, y: 0.0, w: 100.0, h: 100.0, rotation: 0.0, opacity: 1.0, visible: true, locked: false, kind: LayerKind::Image { asset_id: asset_id.into() } });
        doc
    }

    #[test]
    fn the_default_is_returned_until_one_is_saved_and_after_reset() {
        let (_d, _db, store) = setup();
        assert_eq!(store.get(1).unwrap(), EventTemplate { doc: default_template(), saved: false });
        assert_eq!(store.saved(1).unwrap(), None);
        let mut doc = default_template();
        doc.layers[1].x = 10.0;
        assert_eq!(store.save(1, &doc).unwrap(), doc);
        assert_eq!(store.get(1).unwrap(), EventTemplate { doc: doc.clone(), saved: true });
        assert!(!store.get(2).unwrap().saved, "per event");
        store.save(1, &default_template()).unwrap();
        assert_eq!(store.saved(1).unwrap(), Some(default_template()));
        store.reset(1).unwrap();
        assert!(!store.get(1).unwrap().saved);
    }

    #[test]
    fn invalid_documents_unknown_events_and_foreign_images_are_refused() {
        let (_d, _db, store) = setup();
        let mut bad = default_template();
        bad.layers.clear();
        assert!(matches!(store.save(1, &bad), Err(TemplateError::Invalid(_))));
        assert!(matches!(store.save(9, &default_template()), Err(TemplateError::UnknownEvent(9))));
        assert!(matches!(store.get(9), Err(TemplateError::UnknownEvent(9))));
        assert!(matches!(store.import_image(9, "a", &png(2, 2, [1, 2, 3, 255])), Err(TemplateError::UnknownEvent(9))));
        let other = store.import_image(2, "a", &png(2, 2, [1, 2, 3, 255])).unwrap();
        assert!(matches!(store.save(1, &with_image(&other.asset_id)), Err(TemplateError::UnknownAsset(_))));
        assert!(!store.get(1).unwrap().saved);
    }

    #[test]
    fn imports_png_and_jpeg_under_generated_names_and_dedupes_by_content() {
        let (dir, _db, store) = setup();
        let bytes = png(30, 20, [9, 9, 9, 255]);
        let a = store.import_image(1, "../../evil name.png", &bytes).unwrap();
        assert_eq!((a.width, a.height), (30, 20));
        assert_eq!(store.import_image(1, "again.png", &bytes).unwrap(), a);
        let jpeg = encode(RgbImage::from_pixel(8, 4, Rgb([200, 0, 0])).into(), ImageFormat::Jpeg);
        let b = store.import_image(1, "b.png", &jpeg).unwrap();
        assert_ne!(a.asset_id, b.asset_id);
        let f = files(&dir);
        assert_eq!(f.len(), 2);
        assert!(f.iter().all(|n| !n.contains("evil") && !n.contains("name")), "{f:?}");
        assert!(store.asset_data_url(&a.asset_id).unwrap().starts_with("data:image/png;base64,"));
        assert!(store.asset_data_url(&b.asset_id).unwrap().starts_with("data:image/jpeg;base64,"));
        assert!(matches!(store.asset_data_url("../x"), Err(TemplateError::UnknownAsset(_))));
    }

    #[test]
    fn oversized_sides_are_downscaled_at_import_keeping_alpha_and_format() {
        let (_d, _db, store) = setup();
        let wide = png(5000, 100, [0, 255, 0, 128]);
        let a = store.import_image(1, "w", &wide).unwrap();
        assert_eq!((a.width, a.height), (4096, 82));
        let path = store.asset_path(&a.asset_id, Some(1)).unwrap();
        let stored = image::open(&path).unwrap().to_rgba8();
        assert_eq!(stored.dimensions(), (4096, 82));
        assert_eq!(stored.get_pixel(2000, 40).0, [0, 255, 0, 128]);
        assert_eq!(store.import_image(1, "again", &wide).unwrap(), a, "still deduped by the original content");
        let tall = encode(RgbImage::from_pixel(10, 8192, Rgb([200, 0, 0])).into(), ImageFormat::Jpeg);
        let b = store.import_image(1, "t", &tall).unwrap();
        assert_eq!((b.width, b.height), (5, 4096));
        let path = store.asset_path(&b.asset_id, Some(1)).unwrap();
        assert_eq!(image::guess_format(&std::fs::read(path).unwrap()).unwrap(), ImageFormat::Jpeg);
    }

    #[test]
    fn a_cached_layer_bitmap_is_served_without_decoding_its_source() {
        let (_d, _db, store) = setup();
        let a = store.import_image(1, "a", &png(400, 400, [1, 2, 3, 255])).unwrap();
        let assets = EventAssets { store: &store, event_id: 1, overlay: None };
        let first = assets.image(&a.asset_id, 100, 100).unwrap();
        // As when the source is too large for the cache: only the resized copy stays.
        lock(&store.cache).entries.retain(|k, _| k.size.is_some());
        assert_eq!(assets.image(&a.asset_id, 100, 100).unwrap(), first);
        assert!(lock(&store.cache).entries.keys().all(|k| k.size.is_some()), "the source was decoded again");
    }

    #[test]
    fn rejects_other_formats_and_oversized_images() {
        let (dir, _db, store) = setup();
        let gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec();
        for bytes in [b"hello".to_vec(), gif, b"RIFF\0\0\0\0WEBPVP8 ".to_vec()] {
            assert!(matches!(store.import_image(1, "x", &bytes), Err(TemplateError::Unsupported)));
        }
        assert!(matches!(store.import_image(1, "x", &vec![0; MAX_IMAGE_BYTES + 1]), Err(TemplateError::TooLarge)));
        // A tiny file declaring a huge canvas is refused from its header, before decoding.
        let bomb = encode(image::GrayImage::new(8000, 5001).into(), ImageFormat::Png);
        assert!(matches!(store.import_image(1, "x", &bomb), Err(TemplateError::TooLarge)));
        assert!(files(&dir).is_empty());
    }

    #[test]
    fn saving_keeps_unused_images_so_the_editor_can_undo() {
        let (dir, _db, store) = setup();
        let logo = store.import_image(1, "l", &png(2, 2, [2, 2, 2, 255])).unwrap();
        store.save(1, &with_image(&logo.asset_id)).unwrap();
        store.save(1, &default_template()).unwrap();
        assert_eq!(files(&dir).len(), 1);
        // Undo, then save again.
        store.save(1, &with_image(&logo.asset_id)).unwrap();
        assert!(store.asset_data_url(&logo.asset_id).is_ok());
    }

    #[test]
    fn the_startup_purge_drops_what_no_saved_template_references() {
        let (dir, _db, store) = setup();
        let shared = png(2, 2, [1, 1, 1, 255]);
        let used = store.import_image(1, "u", &png(2, 2, [2, 2, 2, 255])).unwrap();
        let unused = store.import_image(1, "n", &png(2, 2, [3, 3, 3, 255])).unwrap();
        let mine = store.import_image(1, "s", &shared).unwrap();
        let theirs = store.import_image(2, "s", &shared).unwrap();
        assert_eq!(files(&dir).len(), 3, "one file per content");
        store.save(1, &with_image(&used.asset_id)).unwrap();
        store.save(2, &with_image(&theirs.asset_id)).unwrap();
        store.purge_unused().unwrap();
        assert!(store.asset_data_url(&used.asset_id).is_ok());
        assert!(store.asset_data_url(&theirs.asset_id).is_ok(), "shared content stays for its user");
        assert!(store.asset_data_url(&unused.asset_id).is_err());
        assert!(store.asset_data_url(&mine.asset_id).is_err());
        assert_eq!(files(&dir).len(), 2);
    }

    #[test]
    fn reset_and_event_deletion_free_the_files() {
        let (dir, db, store) = setup();
        let shared = png(2, 2, [1, 1, 1, 255]);
        store.import_image(1, "a", &png(2, 2, [2, 2, 2, 255])).unwrap();
        store.import_image(1, "s", &shared).unwrap();
        store.import_image(2, "s", &shared).unwrap();
        store.reset(1).unwrap();
        assert_eq!(files(&dir).len(), 1, "the shared file stays");
        db.conn().execute("DELETE FROM events WHERE id = 2", []).unwrap();
        store.sweep_files().unwrap();
        assert!(files(&dir).is_empty());
    }

    fn set_overlay(db: &Db, dir: &tempfile::TempDir, w: u32, h: u32) -> (PathBuf, Vec<u8>) {
        // Left half red, right half blue.
        let img = RgbaImage::from_fn(w, h, |x, _| Rgba(if x < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }));
        let bytes = encode(img.into(), ImageFormat::Png);
        let path = dir.path().join(format!("overlay-{w}x{h}.png"));
        std::fs::write(&path, &bytes).unwrap();
        db.conn().execute("UPDATE events SET design_overlay_path = ?1 WHERE id = 1", [path.to_string_lossy().as_ref()]).unwrap();
        (path, bytes)
    }

    fn decode_data_url(url: &str) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD.decode(url.strip_prefix("data:image/png;base64,").unwrap()).unwrap()
    }

    #[test]
    fn the_strip_overlay_is_the_left_half_of_a_sheet_design_or_the_whole_strip_design() {
        let (dir, db, store) = setup();
        assert_eq!(store.overlay_data_url(1).unwrap(), None);
        set_overlay(&db, &dir, 120, 180);
        let half = image::load_from_memory(&decode_data_url(&store.overlay_data_url(1).unwrap().unwrap())).unwrap().to_rgba8();
        assert_eq!(half.dimensions(), (60, 180));
        assert!(half.pixels().all(|p| p.0 == [255, 0, 0, 255]));
        let (_, bytes) = set_overlay(&db, &dir, 60, 180);
        assert_eq!(decode_data_url(&store.overlay_data_url(1).unwrap().unwrap()), bytes);
    }

    #[test]
    fn renders_the_sheet_with_the_event_design_and_images() {
        let (dir, db, store) = setup();
        let green = store.import_image(1, "g", &png(10, 10, [0, 255, 0, 255])).unwrap();
        let photos: Vec<Photo> = (0..3).map(|_| Photo::new(RgbImage::from_pixel(8, 6, Rgb([9, 9, 9])))).collect();
        let (path, _) = set_overlay(&db, &dir, 120, 180);
        let doc = with_image(&green.asset_id);
        // No explicit overlay: the event's own design is used.
        let sheet = store.render(1, &doc, &photos, &Grading::default(), None).unwrap();
        assert_eq!(sheet.dimensions(), (1200, 1800));
        assert_eq!(sheet.get_pixel(300, 1700).0, [255, 0, 0]);
        assert_eq!(sheet.get_pixel(900, 1700).0, [255, 0, 0]);
        assert_eq!(sheet.get_pixel(50, 50).0, [0, 255, 0]);
        let again = store.render(1, &doc, &photos, &Grading::default(), Some(path.to_str().unwrap())).unwrap();
        assert_eq!(again, sheet);
        assert!(store.render(1, &doc, &photos, &Grading::default(), Some("/nope.png")).is_err());
        assert!(matches!(store.render(2, &doc, &photos, &Grading::default(), None), Err(TemplateError::Compose(_))), "another event's image");
    }

    #[test]
    fn perf_template_sheet_under_500ms_in_release() {
        let (dir, db, store) = setup();
        set_overlay(&db, &dir, 1200, 1800);
        let logo = store.import_image(1, "l", &png(800, 800, [0, 255, 0, 160])).unwrap();
        let mut doc = with_image(&logo.asset_id);
        doc.layers[2].rotation = 7.0;
        for (i, font) in [TemplateFont::Anton, TemplateFont::Jakarta].into_iter().enumerate() {
            doc.layers.push(Layer { id: format!("t{i}"), name: "t".into(), x: 0.0, y: 1500.0 + 100.0 * i as f64, w: 600.0, h: 90.0, rotation: 0.0, opacity: 1.0, visible: true, locked: false,
                kind: LayerKind::Text { text: "¡Feliz cumpleaños, Ñandú!".into(), font, font_size: 44.0, color: "#ffffff".into() } });
        }
        let photos: Vec<Photo> = (0..3)
            .map(|i| Photo::new(RgbImage::from_fn(1920, 1080, |x, y| Rgb([(x % 251) as u8, (y % 241) as u8, i * 80]))))
            .collect();
        for run in ["cold", "warm"] {
            let start = std::time::Instant::now();
            let sheet = store.render(1, &doc, &photos, &Grading::default(), None).unwrap();
            let rendered = crate::compositor::render::encode(&sheet).unwrap();
            let ms = start.elapsed().as_millis();
            eprintln!("template sheet {run}: {ms} ms ({} KB)", rendered.jpeg.len() / 1024);
            if let Ok(path) = std::env::var("TEMPLATE_DUMP") {
                std::fs::write(path, &rendered.jpeg).unwrap();
            }
            if !cfg!(debug_assertions) {
                assert!(ms < 500, "compose took {ms} ms");
            }
        }
    }

    #[test]
    fn a_replaced_overlay_file_is_not_served_from_the_cache() {
        let (dir, db, store) = setup();
        let (path, _) = set_overlay(&db, &dir, 60, 180);
        let photos: Vec<Photo> = (0..3).map(|_| Photo::new(RgbImage::from_pixel(8, 6, Rgb([9, 9, 9])))).collect();
        let first = store.render(1, &default_template(), &photos, &Grading::default(), None).unwrap();
        std::fs::write(&path, png(61, 180, [0, 255, 0, 255])).unwrap();
        let second = store.render(1, &default_template(), &photos, &Grading::default(), None).unwrap();
        assert_ne!(first.get_pixel(100, 1700), second.get_pixel(100, 1700));
    }
}
