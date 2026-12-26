//! Non-destructive recompose: a pure planner turns an operator edit (layout, photo swaps, grading) into a compose
//! request that carries `parent_id`, so the compositor adds a new version and keeps the original untouched.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::audit;
use crate::compositor::grading::Grading;
use crate::compositor::render::{ComposeOptions, TextItem};
use crate::compositor::service::{ComposeRequest, CompositionError, CompositionRecord, CompositionService};
use crate::db::Db;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RecomposeEdit {
    pub layout_id: Option<String>,
    pub swaps: Vec<Swap>,
    pub grading: Option<Grading>,
    pub grayscale: Option<bool>,
    pub duplicate_2up: Option<bool>,
}

/// Replace the photo in `slot` (0-based, photo order of the layout) with another capture.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Swap {
    pub slot: usize,
    pub capture_id: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Original {
    pub id: i64,
    pub root_id: i64,
    pub event_id: Option<i64>,
    pub session_id: Option<i64>,
    pub layout_id: String,
    pub capture_ids: Vec<i64>,
    pub options: ComposeOptions,
    pub overlay_path: Option<String>,
    pub texts: Vec<TextItem>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PlanError {
    #[error("the edit changes nothing")]
    NoChanges,
    #[error("slot {slot} is out of range ({count} photos)")]
    SlotOutOfRange { slot: usize, count: usize },
    #[error("capture {0} does not belong to this session")]
    ForeignCapture(i64),
    #[error("the layout needs {needed} photos but only {have} are available")]
    NotEnoughPhotos { needed: usize, have: usize },
}

/// `allowed` = captures the operator may use besides the original ones (same session).
/// `new_layout_photos` = photo count the new version needs (saved template or target layout); `None` keeps the original's.
pub fn plan(orig: &Original, edit: &RecomposeEdit, allowed: &[i64], new_layout_photos: Option<usize>) -> Result<ComposeRequest, PlanError> {
    let layout_changed = edit.layout_id.as_deref().is_some_and(|l| l != orig.layout_id);
    let options_changed = edit.grading.is_some() || edit.grayscale.is_some() || edit.duplicate_2up.is_some();
    if !layout_changed && edit.swaps.is_empty() && !options_changed {
        return Err(PlanError::NoChanges);
    }
    let mut ids = orig.capture_ids.clone();
    if let Some(n) = new_layout_photos {
        if ids.len() >= n {
            ids.truncate(n);
        } else {
            // Fill the extra slots with unused session captures, in order.
            for a in allowed {
                if ids.len() == n {
                    break;
                }
                if !ids.contains(a) {
                    ids.push(*a);
                }
            }
            if ids.len() < n {
                return Err(PlanError::NotEnoughPhotos { needed: n, have: ids.len() });
            }
        }
    }
    for s in &edit.swaps {
        if s.slot >= ids.len() {
            return Err(PlanError::SlotOutOfRange { slot: s.slot, count: ids.len() });
        }
        if !orig.capture_ids.contains(&s.capture_id) && !allowed.contains(&s.capture_id) {
            return Err(PlanError::ForeignCapture(s.capture_id));
        }
        ids[s.slot] = s.capture_id;
    }
    let mut options = orig.options.clone();
    if let Some(g) = edit.grading {
        options.grading = g;
    }
    if let Some(gray) = edit.grayscale {
        options.grading.grayscale = gray;
    }
    if let Some(d) = edit.duplicate_2up {
        options.duplicate_2up = d;
    }
    Ok(ComposeRequest {
        layout_id: edit.layout_id.clone().unwrap_or_else(|| orig.layout_id.clone()),
        capture_ids: ids,
        overlay_path: orig.overlay_path.clone(),
        texts: orig.texts.clone(),
        options,
        event_id: orig.event_id,
        session_id: orig.session_id,
        source: Some("manual".into()),
        parent_id: Some(orig.id),
    })
}

pub fn load_original(conn: &Connection, id: i64) -> rusqlite::Result<Option<Original>> {
    conn.query_row(
        "SELECT id, COALESCE(root_id, id), event_id, session_id, layout_id, capture_ids, options, overlay_path, texts FROM compositions WHERE id = ?1",
        [id],
        |r| {
            Ok(Original {
                id: r.get(0)?,
                root_id: r.get(1)?,
                event_id: r.get(2)?,
                session_id: r.get(3)?,
                layout_id: r.get(4)?,
                capture_ids: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
                options: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
                overlay_path: r.get(7)?,
                texts: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
            })
        },
    )
    .optional()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureRef {
    pub id: i64,
    pub path: String,
    pub created_at: String,
}

/// Captures the operator may swap in: the whole session when the strip knows it, otherwise the neighbours in
/// capture order within the same event (captures of one session are taken back to back).
pub fn alternatives(conn: &Connection, orig: &Original, limit: u32) -> rusqlite::Result<Vec<CaptureRef>> {
    const NEIGHBOURS: i64 = 12;
    let map = |r: &rusqlite::Row<'_>| Ok(CaptureRef { id: r.get(0)?, path: r.get(1)?, created_at: r.get(2)? });
    if let Some(s) = orig.session_id {
        let mut stmt = conn.prepare("SELECT id, path, created_at FROM captures WHERE session_id = ?1 OR attached_root = ?2 ORDER BY id LIMIT ?3")?;
        return stmt.query_map(params![s, orig.root_id, limit], map)?.collect();
    }
    let (Some(lo), Some(hi)) = (orig.capture_ids.iter().min(), orig.capture_ids.iter().max()) else { return Ok(vec![]) };
    let mut stmt = conn.prepare(
        "SELECT id, path, created_at FROM captures
         WHERE (id BETWEEN ?1 AND ?2 AND event_id IS ?3) OR attached_root = ?4 ORDER BY id LIMIT ?5",
    )?;
    stmt.query_map(params![lo - NEIGHBOURS, hi + NEIGHBOURS, orig.event_id, orig.root_id, limit], map)?.collect()
}

/// Marks a fresh capture as a retake for this strip, so it can be swapped in even when it is unrelated to the
/// strip's session (guest strips have none) and far away in capture order.
pub fn attach_capture(conn: &Connection, composition_id: i64, capture_id: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE captures SET attached_root = (SELECT COALESCE(root_id, id) FROM compositions WHERE id = ?1) WHERE id = ?2",
        params![composition_id, capture_id],
    )?;
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum RecomposeError {
    #[error("composition {0} not found")]
    NotFound(i64),
    #[error(transparent)]
    Plan(#[from] PlanError),
    #[error(transparent)]
    Compose(#[from] CompositionError),
    #[error("db error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

/// Blocking (renders a strip): call from a worker thread.
pub fn recompose(db: &Db, svc: &CompositionService, now_ms: i64, id: i64, edit: &RecomposeEdit) -> Result<CompositionRecord, RecomposeError> {
    let (orig, allowed) = {
        let conn = db.conn();
        let orig = load_original(&conn, id)?.ok_or(RecomposeError::NotFound(id))?;
        let allowed: Vec<i64> = alternatives(&conn, &orig, 500)?.into_iter().map(|c| c.id).collect();
        (orig, allowed)
    };
    // Same count the operator's slot list shows: the saved template's, else the target layout's.
    let photos = svc.photo_count(orig.event_id, edit.layout_id.as_deref().unwrap_or(&orig.layout_id))?;
    let req = plan(&orig, edit, &allowed, Some(photos))?;
    let record = svc.compose_strip(&req)?;
    audit::record(
        &db.conn(),
        now_ms,
        orig.event_id,
        "recompose",
        &[id, record.id],
        &json!({"layoutId": req.layout_id, "captureIds": req.capture_ids, "grayscale": req.options.grading.grayscale}),
    )?;
    Ok(record)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    pub id: i64,
    pub version: i64,
    pub layout_id: String,
    pub preview_path: String,
    pub created_at: String,
    pub is_head: bool,
}

/// All versions of one strip, newest first.
pub fn versions(conn: &Connection, id: i64) -> rusqlite::Result<Vec<VersionInfo>> {
    let mut stmt = conn.prepare(
        "SELECT id, version, layout_id, preview_path, created_at, is_head FROM compositions
         WHERE root_id = (SELECT COALESCE(root_id, id) FROM compositions WHERE id = ?1) ORDER BY version DESC, id DESC",
    )?;
    stmt.query_map([id], |r| {
        Ok(VersionInfo { id: r.get(0)?, version: r.get(1)?, layout_id: r.get(2)?, preview_path: r.get(3)?, created_at: r.get(4)?, is_head: r.get::<_, i64>(5)? != 0 })
    })?
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::template::{default_template, LayerKind};
    use crate::compositor::template_store::TemplateStore;
    use std::sync::Arc;
    use image::{Rgb, RgbImage};

    fn orig() -> Original {
        Original {
            id: 10,
            root_id: 10,
            event_id: Some(1),
            session_id: Some(4),
            layout_id: "10X15-1".into(),
            capture_ids: vec![1, 2, 3],
            options: ComposeOptions::default(),
            overlay_path: Some("o.png".into()),
            texts: vec![],
        }
    }

    #[test]
    fn empty_edit_is_rejected() {
        assert_eq!(plan(&orig(), &RecomposeEdit::default(), &[], None).unwrap_err(), PlanError::NoChanges);
        let same_layout = RecomposeEdit { layout_id: Some("10X15-1".into()), ..Default::default() };
        assert_eq!(plan(&orig(), &same_layout, &[], Some(3)).unwrap_err(), PlanError::NoChanges);
    }

    #[test]
    fn swap_replaces_one_slot_and_links_the_parent() {
        let e = RecomposeEdit { swaps: vec![Swap { slot: 1, capture_id: 9 }], grayscale: Some(true), ..Default::default() };
        let r = plan(&orig(), &e, &[9], None).unwrap();
        assert_eq!(r.capture_ids, vec![1, 9, 3]);
        assert_eq!((r.parent_id, r.session_id, r.source.as_deref()), (Some(10), Some(4), Some("manual")));
        assert!(r.options.grading.grayscale);
        assert_eq!(r.overlay_path.as_deref(), Some("o.png"), "the overlay is kept");
    }

    #[test]
    fn swaps_are_validated() {
        let bad_slot = RecomposeEdit { swaps: vec![Swap { slot: 3, capture_id: 1 }], ..Default::default() };
        assert_eq!(plan(&orig(), &bad_slot, &[], None).unwrap_err(), PlanError::SlotOutOfRange { slot: 3, count: 3 });
        let foreign = RecomposeEdit { swaps: vec![Swap { slot: 0, capture_id: 77 }], ..Default::default() };
        assert_eq!(plan(&orig(), &foreign, &[9], None).unwrap_err(), PlanError::ForeignCapture(77));
        let own = RecomposeEdit { swaps: vec![Swap { slot: 0, capture_id: 3 }], ..Default::default() };
        assert_eq!(plan(&orig(), &own, &[], None).unwrap().capture_ids, vec![3, 2, 3], "an original photo may be reused");
    }

    #[test]
    fn layout_change_truncates_or_pads_from_the_session() {
        let to4 = RecomposeEdit { layout_id: Some("10X15-7".into()), ..Default::default() };
        assert_eq!(plan(&orig(), &to4, &[2, 3, 8, 9], Some(4)).unwrap().capture_ids, vec![1, 2, 3, 8], "pads with unused captures");
        assert_eq!(plan(&orig(), &to4, &[1, 2, 3], Some(4)).unwrap_err(), PlanError::NotEnoughPhotos { needed: 4, have: 3 });
        let to2 = RecomposeEdit { layout_id: Some("mini".into()), ..Default::default() };
        assert_eq!(plan(&orig(), &to2, &[], Some(2)).unwrap().capture_ids, vec![1, 2]);
    }

    #[test]
    fn grading_replaces_and_grayscale_toggle_wins() {
        let g = Grading { brightness: 0.2, contrast: 1.1, saturation: 0.9, grayscale: false };
        let e = RecomposeEdit { grading: Some(g), grayscale: Some(true), ..Default::default() };
        let o = plan(&orig(), &e, &[], None).unwrap().options.grading;
        assert_eq!((o.brightness, o.contrast, o.saturation, o.grayscale), (0.2, 1.1, 0.9, true));
    }

    #[test]
    fn a_retaken_capture_is_offered_only_for_its_own_strip() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        for i in 0..40 {
            conn.execute("INSERT INTO captures (path, width, height, kind) VALUES (?1, 1, 1, 'still')", [format!("{i}.jpg")]).unwrap();
        }
        for _ in 0..2 {
            conn.execute("INSERT INTO compositions (layout_id, capture_ids, options, path, preview_path, width, height) VALUES ('L', '[1,2,3]', '{}', 'p', 'pp', 1, 1)", []).unwrap();
        }
        conn.execute("UPDATE compositions SET root_id = id", []).unwrap();
        attach_capture(&conn, 1, 40).unwrap();
        let ids = |c: i64| -> Vec<i64> { alternatives(&conn, &load_original(&conn, c).unwrap().unwrap(), 100).unwrap().into_iter().map(|a| a.id).collect() };
        assert!(ids(1).contains(&40), "far away in capture order, but attached to strip 1");
        assert!(!ids(2).contains(&40));
        assert!(!ids(1).contains(&30), "unrelated captures stay out");
    }

    fn jpeg(c: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        RgbImage::from_pixel(64, 48, Rgb(c)).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Jpeg).unwrap();
        out
    }

    #[test]
    fn recompose_adds_versions_and_never_touches_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let svc = CompositionService::new(db.clone(), dir.path().join("out"), Some(dir.path().join("layouts")));
        db.conn().execute("INSERT INTO events (name) VALUES ('e')", []).unwrap();
        let mut caps = vec![];
        for (i, c) in [[255, 0, 0], [0, 255, 0], [0, 0, 255], [9, 9, 9]].iter().enumerate() {
            let p = dir.path().join(format!("{i}.jpg"));
            std::fs::write(&p, jpeg(*c)).unwrap();
            let conn = db.conn();
            conn.execute("INSERT INTO captures (event_id, path, width, height, kind) VALUES (1, ?1, 64, 48, 'still')", [p.to_string_lossy()]).unwrap();
            caps.push(conn.last_insert_rowid());
        }
        let first = svc
            .compose_strip(&ComposeRequest { layout_id: "10X15-1".into(), capture_ids: caps[..3].to_vec(), event_id: Some(1), ..Default::default() })
            .unwrap();
        let original_bytes = std::fs::read(&first.path).unwrap();

        let v2 = recompose(&db, &svc, 5, first.id, &RecomposeEdit { swaps: vec![Swap { slot: 0, capture_id: caps[3] }], ..Default::default() }).unwrap();
        let v3 = recompose(&db, &svc, 6, v2.id, &RecomposeEdit { grayscale: Some(true), ..Default::default() }).unwrap();
        assert_ne!(v2.path, first.path);
        assert_eq!(std::fs::read(&first.path).unwrap(), original_bytes, "original file is byte-identical");
        assert_ne!(std::fs::read(&v2.path).unwrap(), original_bytes);

        let conn = db.conn();
        let vs = versions(&conn, first.id).unwrap();
        assert_eq!(vs.iter().map(|v| (v.id, v.version, v.is_head)).collect::<Vec<_>>(), vec![(v3.id, 3, true), (v2.id, 2, false), (first.id, 1, false)]);
        let (caps_json, parent, root): (String, Option<i64>, i64) =
            conn.query_row("SELECT capture_ids, parent_id, root_id FROM compositions WHERE id = ?1", [v2.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((caps_json, parent, root), (format!("[{},{},{}]", caps[3], caps[1], caps[2]), Some(first.id), first.id));
        let orig_caps: String = conn.query_row("SELECT capture_ids FROM compositions WHERE id = ?1", [first.id], |r| r.get(0)).unwrap();
        assert_eq!(orig_caps, format!("[{},{},{}]", caps[0], caps[1], caps[2]), "original row unchanged");
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM operator_actions WHERE action = 'recompose'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn a_saved_template_decides_how_many_photos_a_recompose_uses() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        db.conn().execute("INSERT INTO events (id, name) VALUES (1, 'e')", []).unwrap();
        let store = Arc::new(TemplateStore::new(db.clone(), dir.path().join("assets")));
        let svc = CompositionService::new(db.clone(), dir.path().join("out"), None).with_templates(store.clone());
        let mut caps = vec![];
        for i in 0..4 {
            let p = dir.path().join(format!("{i}.jpg"));
            std::fs::write(&p, jpeg([i * 60, 0, 0])).unwrap();
            let conn = db.conn();
            conn.execute("INSERT INTO captures (event_id, path, width, height, kind) VALUES (1, ?1, 64, 48, 'still')", [p.to_string_lossy()]).unwrap();
            caps.push(conn.last_insert_rowid());
        }
        let first = svc
            .compose_strip(&ComposeRequest { layout_id: "10X15-1".into(), capture_ids: caps[..3].to_vec(), event_id: Some(1), ..Default::default() })
            .unwrap();
        let mut doc = default_template();
        let mut fourth = doc.layers[3].clone();
        fourth.id = "photo-4".into();
        fourth.kind = LayerKind::Photo { photo: 3, radius: 0.0 };
        doc.layers.push(fourth);
        store.save(1, &doc).unwrap();
        let v2 = recompose(&db, &svc, 5, first.id, &RecomposeEdit { grayscale: Some(true), ..Default::default() }).unwrap();
        let used = |id: i64| -> Vec<i64> {
            let json: String = db.conn().query_row("SELECT capture_ids FROM compositions WHERE id = ?1", [id], |r| r.get(0)).unwrap();
            serde_json::from_str(&json).unwrap()
        };
        assert_eq!(used(v2.id), caps);

        // Without the template the layout counts again, so the operator's slot list and the strip agree.
        store.reset(1).unwrap();
        let v3 = recompose(&db, &svc, 6, v2.id, &RecomposeEdit { grayscale: Some(false), ..Default::default() }).unwrap();
        assert_eq!(used(v3.id), caps[..3]);
    }
}
