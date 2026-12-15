use serde::Serialize;
use tauri::State;

use super::CommandError;
use crate::capture::service::CaptureRecord;
use crate::compositor::layout::load_layouts;
use crate::compositor::service::{ComposeRequest, CompositionRecord};
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct LayoutInfo {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub photo_count: usize,
}

#[tauri::command]
pub fn list_layouts(state: State<'_, AppState>) -> Result<Vec<LayoutInfo>, CommandError> {
    let layouts = load_layouts(state.layouts_dir.as_deref()).map_err(|e| CommandError(e.to_string()))?;
    Ok(layouts
        .into_iter()
        .map(|l| LayoutInfo { photo_count: l.photo_count(), name: if l.name.is_empty() { l.id.clone() } else { l.name }, id: l.id, width: l.width, height: l.height })
        .collect())
}

/// Most recent captures first.
#[tauri::command]
pub fn list_recent_captures(state: State<'_, AppState>, limit: u32) -> Result<Vec<CaptureRecord>, CommandError> {
    super::recent_captures(&state.db, limit).map_err(Into::into)
}

/// Composition is CPU-heavy (resize + JPEG encode), so it runs on a blocking worker thread.
#[tauri::command]
pub async fn compose_strip(
    state: State<'_, AppState>,
    mut request: ComposeRequest,
) -> Result<CompositionRecord, CommandError> {
    request.event_id = state.events.resolve_event_id(request.event_id);
    // The active event's cached design is the default overlay; works fully offline.
    if request.overlay_path.is_none() && request.event_id == state.events.active_id() {
        request.overlay_path = state.design.active_overlay_path();
    }
    let svc = state.compositions.clone();
    let uploads = state.uploads.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let record = svc.compose_strip(&request)?;
        // Queued before returning so the Thanks screen finds the upload; hashing a strip is quick and
        // the transfer itself happens on the upload worker. A failure here never blocks the guest.
        if let Err(e) = uploads.auto_enqueue_strip(record.id) {
            eprintln!("could not queue the strip upload: {e}");
        }
        Ok::<_, crate::compositor::service::CompositionError>(record)
    })
    .await
    .map_err(|e| CommandError(e.to_string()))?
    .map_err(|e| CommandError(e.to_string()))
}

#[derive(Debug, Serialize)]
pub struct CompositionSummary {
    pub id: i64,
    pub layout_id: String,
    pub path: String,
    pub width: u32,
    pub height: u32,
}

/// Most recent compositions first.
#[tauri::command]
pub fn list_recent_compositions(state: State<'_, AppState>, limit: u32) -> Result<Vec<CompositionSummary>, CommandError> {
    let conn = state.db.conn();
    let mut stmt = conn
        .prepare("SELECT id, layout_id, path, width, height FROM compositions ORDER BY id DESC LIMIT ?1")
        .map_err(|e| CommandError(e.to_string()))?;
    let rows = stmt
        .query_map([limit], |r| Ok(CompositionSummary { id: r.get(0)?, layout_id: r.get(1)?, path: r.get(2)?, width: r.get(3)?, height: r.get(4)? }))
        .map_err(|e| CommandError(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| CommandError(e.to_string()))
}
