//! Operator console commands. Thin: argument mapping and threading; the logic lives in [`crate::manual`].

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::CommandError;
use crate::compositor::service::CompositionRecord;
use crate::manual::audit::{self, ActionRow};
use crate::manual::export::{self, ExportReport};
use crate::manual::gallery::{self, Cursor, GalleryFilter, Page};
use crate::manual::lifecycle::{self, HardDeleted};
use crate::manual::recompose::{self, CaptureRef, RecomposeEdit, VersionInfo};
use crate::manual::reprint;
use crate::manual::rules::DEFAULT_UNDO_WINDOW_MS;
use crate::manual::shoot::{self, ShootDeps, ShootRequest, ShootResult};
use crate::printing::queue::ManualEnqueue;
use crate::state::AppState;
use crate::uploads::queue::{JobState, NewUpload, ShareStatus};
use crate::uploads::UploadKind;

fn err(e: impl std::fmt::Display) -> CommandError {
    CommandError(e.to_string())
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, CommandError> + Send + 'static) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(err)?
}

#[tauri::command]
pub async fn manual_list_gallery(state: State<'_, AppState>, filter: GalleryFilter, cursor: Option<Cursor>, limit: u32) -> Result<Page, CommandError> {
    let db = state.db.clone();
    blocking(move || gallery::list_page(&db.conn(), &filter, cursor.as_ref(), limit).map_err(err)).await
}

/// Thumbnail bytes (JPEG, 320 px) for a known strip or capture file. Raw bytes: no base64 on the IPC.
#[tauri::command]
pub async fn manual_get_thumb(state: State<'_, AppState>, path: String) -> Result<tauri::ipc::Response, CommandError> {
    let known: bool = {
        let conn = state.db.conn();
        conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM compositions WHERE preview_path = ?1 OR path = ?1) OR EXISTS (SELECT 1 FROM captures WHERE path = ?1)",
            [&path],
            |r| r.get(0),
        )
        .map_err(err)?
    };
    if !known {
        return Err(CommandError("unknown image".into()));
    }
    let rx = state.thumbs.request(PathBuf::from(path)).map_err(err)?;
    let thumb = rx.await.map_err(err)?.map_err(err)?;
    let bytes = tauri::async_runtime::spawn_blocking(move || std::fs::read(thumb)).await.map_err(err)?.map_err(err)?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn manual_shoot(state: State<'_, AppState>, mut request: ShootRequest) -> Result<ShootResult, CommandError> {
    let (db, capture, comps, events, printing, uploads) =
        (state.db.clone(), state.capture.clone(), state.compositions.clone(), state.events.clone(), state.printing.clone(), state.uploads.clone());
    if request.overlay_path.is_none() {
        request.overlay_path = state.design.active_overlay_path();
    }
    blocking(move || {
        let deps = ShootDeps { db: &db, capture: &capture, compositions: &comps, events: &events, printing: Some(&printing), uploads: Some(&uploads) };
        shoot::shoot(&deps, &request).map_err(err)
    })
    .await
}

/// `needsConfirm` carries the breached limit; the UI asks the operator and calls again with `overrideConfirmed`.
#[tauri::command]
pub async fn manual_reprint(
    state: State<'_, AppState>,
    composition_id: i64,
    copies: u32,
    printer: Option<String>,
    override_confirmed: bool,
) -> Result<ManualEnqueue, CommandError> {
    let (db, queue) = (state.db.clone(), state.printing.clone());
    blocking(move || reprint::reprint(&queue, &db, now_ms(), composition_id, printer.as_deref(), copies, override_confirmed).map_err(err)).await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkReprint {
    pub queued: usize,
    pub overridden: usize,
    /// Items that stopped at a print limit and need the operator's confirmation.
    pub needs_confirm: Vec<i64>,
    pub failed: Vec<i64>,
}

#[tauri::command]
pub async fn manual_bulk_reprint(
    state: State<'_, AppState>,
    ids: Vec<i64>,
    copies: u32,
    printer: Option<String>,
    override_confirmed: bool,
) -> Result<BulkReprint, CommandError> {
    let (db, queue) = (state.db.clone(), state.printing.clone());
    blocking(move || {
        let mut out = BulkReprint { queued: 0, overridden: 0, needs_confirm: vec![], failed: vec![] };
        for id in ids {
            match reprint::reprint(&queue, &db, now_ms(), id, printer.as_deref(), copies, override_confirmed) {
                Ok(ManualEnqueue::Queued { overridden, .. }) => {
                    out.queued += 1;
                    out.overridden += usize::from(overridden.is_some());
                }
                Ok(ManualEnqueue::NeedsConfirm(_)) => out.needs_confirm.push(id),
                Err(_) => out.failed.push(id),
            }
        }
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn manual_recompose(state: State<'_, AppState>, id: i64, edit: RecomposeEdit) -> Result<CompositionRecord, CommandError> {
    let (db, svc, uploads) = (state.db.clone(), state.compositions.clone(), state.uploads.clone());
    blocking(move || {
        let record = recompose::recompose(&db, &svc, now_ms(), id, &edit).map_err(err)?;
        if let Err(e) = uploads.auto_enqueue_strip(record.id) {
            eprintln!("could not queue the recomposed strip upload: {e}");
        }
        Ok(record)
    })
    .await
}

#[tauri::command]
pub fn manual_versions(state: State<'_, AppState>, id: i64) -> Result<Vec<VersionInfo>, CommandError> {
    recompose::versions(&state.db.conn(), id).map_err(err)
}

/// Captures of the same session (or neighbours) the operator may swap into a slot.
#[tauri::command]
pub fn manual_alternatives(state: State<'_, AppState>, id: i64) -> Result<Vec<CaptureRef>, CommandError> {
    let conn = state.db.conn();
    let orig = recompose::load_original(&conn, id).map_err(err)?.ok_or_else(|| CommandError(format!("composition {id} not found")))?;
    recompose::alternatives(&conn, &orig, 200).map_err(err)
}

#[tauri::command]
pub fn manual_delete_soft(state: State<'_, AppState>, ids: Vec<i64>) -> Result<usize, CommandError> {
    lifecycle::soft_delete(&mut state.db.conn(), &ids, now_ms()).map_err(err)
}

#[tauri::command]
pub fn manual_undo_delete(state: State<'_, AppState>, ids: Vec<i64>) -> Result<usize, CommandError> {
    lifecycle::undo_delete(&mut state.db.conn(), &ids, now_ms(), DEFAULT_UNDO_WINDOW_MS).map_err(err)
}

#[tauri::command]
pub fn manual_restore(state: State<'_, AppState>, ids: Vec<i64>) -> Result<usize, CommandError> {
    lifecycle::restore(&mut state.db.conn(), &ids, now_ms()).map_err(err)
}

/// Permanent: the UI must have asked for an explicit confirmation.
#[tauri::command]
pub fn manual_delete_hard(state: State<'_, AppState>, ids: Vec<i64>) -> Result<HardDeleted, CommandError> {
    lifecycle::hard_delete(&mut state.db.conn(), &ids, now_ms()).map_err(err)
}

#[tauri::command]
pub fn manual_set_favorite(state: State<'_, AppState>, ids: Vec<i64>, favorite: bool) -> Result<usize, CommandError> {
    lifecycle::set_favorite(&state.db.conn(), &ids, favorite).map_err(err)
}

/// Share QR of a strip, re-enqueueing its upload when it is missing or failed.
#[tauri::command]
pub async fn manual_show_qr(state: State<'_, AppState>, composition_id: i64) -> Result<Option<ShareStatus>, CommandError> {
    let uploads = state.uploads.clone();
    let db = state.db.clone();
    let (latest, event_path) = {
        let conn = db.conn();
        let latest: Option<(i64, String)> = conn
            .query_row("SELECT id, state FROM uploads WHERE composition_id = ?1 AND kind = 'strip' ORDER BY id DESC LIMIT 1", [composition_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .ok();
        let ep: Option<(Option<i64>, String)> = conn.query_row("SELECT event_id, path FROM compositions WHERE id = ?1", [composition_id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        (latest, ep)
    };
    blocking(move || {
        match latest {
            Some((id, s)) if s == "failed" || s == "cancelled" => {
                uploads.retry(id).map_err(err)?;
            }
            Some(_) => {}
            None => {
                let (event, path) = event_path.ok_or_else(|| CommandError("composition not found".into()))?;
                let event_id = event.ok_or_else(|| CommandError("this strip has no event, so it cannot be uploaded".into()))?;
                uploads
                    .enqueue(&NewUpload { event_id, kind: UploadKind::Strip, file_path: path, composition_id: Some(composition_id), capture_id: None })
                    .map_err(err)?;
            }
        }
        uploads.share_status(composition_id).map_err(err)
    })
    .await
}

/// Re-queues the failed strip uploads among `ids`; returns how many were re-queued.
#[tauri::command]
pub async fn manual_bulk_reupload(state: State<'_, AppState>, ids: Vec<i64>) -> Result<usize, CommandError> {
    let (db, uploads) = (state.db.clone(), state.uploads.clone());
    blocking(move || {
        let mut failed: Vec<i64> = vec![];
        {
            let conn = db.conn();
            let mut stmt = conn
                .prepare("SELECT id FROM uploads WHERE composition_id = ?1 AND state = 'failed' ORDER BY id DESC LIMIT 1")
                .map_err(err)?;
            for id in &ids {
                if let Ok(u) = stmt.query_row([id], |r| r.get::<_, i64>(0)) {
                    failed.push(u);
                }
            }
        }
        let mut n = 0;
        for u in failed {
            if uploads.get(u).map(|j| matches!(j.state, JobState::Failed)).unwrap_or(false) && uploads.retry(u).is_ok() {
                n += 1;
            }
        }
        Ok(n)
    })
    .await
}

#[tauri::command]
pub async fn manual_export_selection(app: AppHandle, state: State<'_, AppState>, ids: Vec<i64>) -> Result<ExportReport, CommandError> {
    let dir = app.path().app_data_dir().map_err(err)?.join("exports").join(format!("selection-{}", now_ms()));
    let db = state.db.clone();
    blocking(move || export::export_selection(&db.conn(), &ids, &dir).map_err(err)).await
}

#[tauri::command]
pub fn manual_list_actions(state: State<'_, AppState>, event_id: Option<i64>, before_id: Option<i64>, limit: u32) -> Result<Vec<ActionRow>, CommandError> {
    audit::list(&state.db.conn(), event_id, before_id, limit).map_err(err)
}

/// Retake for one slot: grabs a still from the live camera (the preview keeps running) and offers it as a swap
/// source for this strip. Nothing is composed until the operator applies the recompose.
#[tauri::command]
pub async fn manual_retake_capture(state: State<'_, AppState>, composition_id: i64, device_id: Option<String>) -> Result<CaptureRef, CommandError> {
    let (db, capture) = (state.db.clone(), state.capture.clone());
    blocking(move || {
        let (event_id, session_id): (Option<i64>, Option<i64>) = db
            .conn()
            .query_row("SELECT event_id, session_id FROM compositions WHERE id = ?1", [composition_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?;
        let rec = capture.capture_still(device_id.as_deref(), event_id).map_err(err)?;
        let conn = db.conn();
        if let Some(s) = session_id {
            conn.execute("UPDATE captures SET session_id = ?1 WHERE id = ?2", [s, rec.id]).map_err(err)?;
        }
        recompose::attach_capture(&conn, composition_id, rec.id).map_err(err)?;
        let created_at: String = conn.query_row("SELECT created_at FROM captures WHERE id = ?1", [rec.id], |r| r.get(0)).map_err(err)?;
        Ok(CaptureRef { id: rec.id, path: rec.path, created_at })
    })
    .await
}
