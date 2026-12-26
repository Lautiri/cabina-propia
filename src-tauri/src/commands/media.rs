//! Video / GIF / boomerang commands. Thin: the behaviour lives in [`crate::media`].

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::State;

use super::CommandError;
use crate::media::process::{diagnose, Diagnostics};
use crate::media::queue::{MediaEvent, MediaJob, MediaListener, MediaQueue, NewMediaJob};
use crate::media::settings::{self, MediaSettings};
use crate::media::{ClipKind, MediaError};
use crate::state::AppState;
use crate::uploads::queue::ShareStatus;

impl From<MediaError> for CommandError {
    fn from(e: MediaError) -> Self {
        Self(e.to_string())
    }
}

struct ChannelListener(Channel<MediaEvent>);

impl MediaListener for ChannelListener {
    fn on_event(&self, event: &MediaEvent) -> bool {
        self.0.send(event.clone()).is_ok()
    }
}

#[tauri::command]
pub fn get_media_settings(state: State<'_, AppState>) -> MediaSettings {
    settings::load(&state.db)
}

#[tauri::command]
pub fn save_media_settings(state: State<'_, AppState>, settings: MediaSettings) -> Result<MediaSettings, CommandError> {
    settings::save(&state.db, &settings)?;
    Ok(settings)
}

/// Locates ffmpeg, checks version / libx264 and lists dshow devices. Spawns processes, so it runs off the UI thread.
#[tauri::command]
pub async fn media_diagnostics(state: State<'_, AppState>) -> Result<Diagnostics, CommandError> {
    let path = settings::load(&state.db).ffmpeg_path;
    tauri::async_runtime::spawn_blocking(move || diagnose(Some(path.as_str()))).await.map_err(|e| CommandError(e.to_string()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartMediaJobArgs {
    pub kind: ClipKind,
    pub event_id: Option<i64>,
    pub session_id: Option<i64>,
    pub seconds: Option<u32>,
    #[serde(default)]
    pub mirror: bool,
}

/// Queues a clip; the worker records and encodes it. Refuses when the disk is nearly full.
#[tauri::command]
pub async fn start_media_job(state: State<'_, AppState>, args: StartMediaJobArgs) -> Result<MediaJob, CommandError> {
    let queue = state.media.clone();
    let event_id = state.events.resolve_event_id(args.event_id);
    tauri::async_runtime::spawn_blocking(move || {
        queue.enqueue(&NewMediaJob { kind: args.kind, event_id, session_id: args.session_id, seconds: args.seconds, mirror: args.mirror })
    })
    .await
    .map_err(|e| CommandError(e.to_string()))?
    .map_err(Into::into)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecording {
    pub recording_id: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionJob {
    pub job_id: i64,
}

/// Session video commands spawn processes and join threads, so they run off the UI thread.
async fn on_queue<T: Send + 'static>(
    queue: Arc<MediaQueue>,
    f: impl FnOnce(&MediaQueue) -> Result<T, MediaError> + Send + 'static,
) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(move || f(&queue)).await.map_err(|e| CommandError(e.to_string()))?.map_err(Into::into)
}

/// Starts recording what happens between photos for the active event's guest session.
#[tauri::command]
pub async fn start_session_video(state: State<'_, AppState>, session_id: Option<i64>) -> Result<SessionRecording, CommandError> {
    let event_id = state.events.active_id();
    let recording_id = on_queue(state.media.clone(), move |q| q.start_session_video(event_id, session_id)).await?;
    Ok(SessionRecording { recording_id })
}

#[tauri::command]
pub async fn finish_session_video(state: State<'_, AppState>, recording_id: i64) -> Result<SessionJob, CommandError> {
    let job_id = on_queue(state.media.clone(), move |q| q.finish_session_video(recording_id)).await?;
    Ok(SessionJob { job_id })
}

#[tauri::command]
pub async fn cancel_session_video(state: State<'_, AppState>, recording_id: i64) -> Result<(), CommandError> {
    on_queue(state.media.clone(), move |q| q.cancel(recording_id).map(|_| ())).await
}

#[tauri::command]
pub async fn cancel_media_job(state: State<'_, AppState>, id: i64) -> Result<MediaJob, CommandError> {
    on_queue(state.media.clone(), move |q| q.cancel(id)).await
}

#[tauri::command]
pub fn get_media_job(state: State<'_, AppState>, id: i64) -> Result<MediaJob, CommandError> {
    state.media.get(id).map_err(Into::into)
}

#[tauri::command]
pub fn list_media_jobs(state: State<'_, AppState>, limit: u32) -> Result<Vec<MediaJob>, CommandError> {
    state.media.list(limit).map_err(Into::into)
}

/// Replaces any previous subscriber (one UI window).
#[tauri::command]
pub fn subscribe_media_events(state: State<'_, AppState>, on_event: Channel<MediaEvent>) {
    state.media.set_listener(Arc::new(ChannelListener(on_event)));
}

/// Raw bytes of a finished clip so the webview can play it from a Blob URL (no asset-protocol scope needed).
#[tauri::command]
pub async fn read_media_file(state: State<'_, AppState>, media_id: i64) -> Result<tauri::ipc::Response, CommandError> {
    let path = state.media.output_path(media_id)?;
    tauri::async_runtime::spawn_blocking(move || std::fs::read(path))
        .await
        .map_err(|e| CommandError(e.to_string()))?
        .map(tauri::ipc::Response::new)
        .map_err(|e| CommandError(e.to_string()))
}

/// Share link and QR of a clip's upload; `None` when it is not being uploaded.
#[tauri::command]
pub fn get_media_share(state: State<'_, AppState>, upload_id: i64) -> Result<Option<ShareStatus>, CommandError> {
    state.uploads.share_status_of_upload(upload_id).map_err(Into::into)
}

/// The guest kept the session video: it may be uploaded. Hashing the file runs off the UI thread.
#[tauri::command]
pub async fn release_session_video(state: State<'_, AppState>, job_id: i64) -> Result<MediaJob, CommandError> {
    on_queue(state.media.clone(), move |q| q.release_session_video(job_id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cancelling a session recording joins its writer thread and kills ffmpeg: never on the UI thread.
    #[test]
    fn cancel_media_job_is_async() {
        fn is_async<'a, F: std::future::Future>(_: fn(State<'a, AppState>, i64) -> F) {}
        is_async(cancel_media_job);
    }
}
