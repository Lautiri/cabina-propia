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
    request: ComposeRequest,
) -> Result<CompositionRecord, CommandError> {
    let svc = state.compositions.clone();
    tauri::async_runtime::spawn_blocking(move || svc.compose_strip(&request))
        .await
        .map_err(|e| CommandError(e.to_string()))?
        .map_err(|e| CommandError(e.to_string()))
}
