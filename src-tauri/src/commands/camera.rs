use std::sync::Arc;

use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::State;

use super::{resolve_preview_options, CommandError, StartPreviewArgs};
use crate::capture::service::{CaptureRecord, CaptureService, PreviewSink};
use crate::capture::DeviceInfo;
use crate::state::AppState;

/// Pushes raw JPEG bytes through a Tauri channel (no base64, no polling).
struct ChannelSink(Channel<InvokeResponseBody>);

impl PreviewSink for ChannelSink {
    fn send(&self, jpeg: Vec<u8>) -> bool {
        self.0.send(InvokeResponseBody::Raw(jpeg)).is_ok()
    }
}

/// Camera calls block (device I/O, joins), so they never run on the async runtime threads.
async fn blocking<T: Send + 'static>(
    svc: Arc<CaptureService>,
    f: impl FnOnce(&CaptureService) -> Result<T, crate::capture::CaptureError> + Send + 'static,
) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(move || f(&svc))
        .await
        .map_err(|e| CommandError(e.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_cameras(state: State<'_, AppState>) -> Result<Vec<DeviceInfo>, CommandError> {
    blocking(state.capture.clone(), |s| s.list_cameras()).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn start_preview(
    state: State<'_, AppState>,
    device_id: String,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<u32>,
    mirror: Option<bool>,
    on_frame: Channel<InvokeResponseBody>,
) -> Result<u64, CommandError> {
    let options = resolve_preview_options(&state.db, StartPreviewArgs { device_id, width, height, fps, mirror })?;
    let sink: Arc<dyn PreviewSink> = Arc::new(ChannelSink(on_frame));
    blocking(state.capture.clone(), move |s| s.start_preview(options, sink)).await
}

/// The UI acknowledges each rendered frame; unacked frames cap the preview rate.
#[tauri::command]
pub fn preview_ack(state: State<'_, AppState>) {
    state.capture.ack_frame();
}

/// `preview_id` is what `start_preview` returned: a screen only ever stops its own preview.
#[tauri::command]
pub async fn stop_preview(state: State<'_, AppState>, preview_id: u64) -> Result<(), CommandError> {
    blocking(state.capture.clone(), move |s| {
        s.stop_preview_if(preview_id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn capture_still(
    state: State<'_, AppState>,
    device_id: Option<String>,
    event_id: Option<i64>,
    session_id: Option<i64>,
) -> Result<CaptureRecord, CommandError> {
    let event_id = state.events.resolve_event_id(event_id);
    let record =
        blocking(state.capture.clone(), move |s| s.capture_still_for_session(device_id.as_deref(), event_id, session_id)).await?;
    queue_raw_uploads(&state, std::slice::from_ref(&record));
    Ok(record)
}

/// Raw photos upload only when the event asks for it; hashing happens off the capture path.
fn queue_raw_uploads(state: &State<'_, AppState>, records: &[CaptureRecord]) {
    if records.iter().all(|r| r.event_id.is_none()) {
        return;
    }
    let uploads = state.uploads.clone();
    let ids: Vec<i64> = records.iter().map(|r| r.id).collect();
    tauri::async_runtime::spawn_blocking(move || {
        for id in ids {
            if let Err(e) = uploads.auto_enqueue_capture(id) {
                eprintln!("could not queue the photo upload: {e}");
            }
        }
    });
}

#[tauri::command]
pub async fn capture_burst(
    state: State<'_, AppState>,
    count: u32,
    interval_ms: u64,
    device_id: Option<String>,
    event_id: Option<i64>,
) -> Result<Vec<CaptureRecord>, CommandError> {
    let event_id = state.events.resolve_event_id(event_id);
    let records = blocking(state.capture.clone(), move |s| s.capture_burst(device_id.as_deref(), event_id, count, interval_ms)).await?;
    queue_raw_uploads(&state, &records);
    Ok(records)
}

/// JPEG thumbnail of a saved capture (raw bytes, no base64) for the review grid.
#[tauri::command]
pub async fn capture_thumbnail(
    state: State<'_, AppState>,
    capture_id: i64,
    max_edge: u32,
) -> Result<tauri::ipc::Response, CommandError> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let path: String = db
            .conn()
            .query_row("SELECT path FROM captures WHERE id = ?1", [capture_id], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        crate::capture::thumbnail::thumbnail_jpeg(std::path::Path::new(&path), max_edge, 82)
    })
    .await
    .map_err(|e| CommandError(e.to_string()))?
    .map(tauri::ipc::Response::new)
    .map_err(CommandError)
}
