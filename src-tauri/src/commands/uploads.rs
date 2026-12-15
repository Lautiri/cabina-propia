//! Drive upload queue commands. Thin: the behaviour lives in [`crate::uploads`].

use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::State;

use super::CommandError;
use crate::state::AppState;
use crate::uploads::queue::{QueueError, ShareStatus, UploadCounts, UploadEvent, UploadJob, UploadListener};

impl From<QueueError> for CommandError {
    fn from(e: QueueError) -> Self {
        Self(e.to_string())
    }
}

/// Pushes queue changes to the UI over a Tauri channel.
struct ChannelListener(Channel<UploadEvent>);

impl UploadListener for ChannelListener {
    fn on_event(&self, event: &UploadEvent) -> bool {
        self.0.send(event.clone()).is_ok()
    }
}

/// Replaces any previous subscriber (one UI window). The UI fans events out to its components.
#[tauri::command]
pub fn subscribe_upload_events(state: State<'_, AppState>, on_event: Channel<UploadEvent>) {
    state.uploads.set_listener(Arc::new(ChannelListener(on_event)));
}

#[tauri::command]
pub fn list_uploads(state: State<'_, AppState>, limit: u32) -> Result<Vec<UploadJob>, CommandError> {
    state.uploads.list(limit).map_err(Into::into)
}

#[tauri::command]
pub fn get_upload_counts(state: State<'_, AppState>) -> Result<UploadCounts, CommandError> {
    state.uploads.counts().map_err(Into::into)
}

#[tauri::command]
pub fn cancel_upload(state: State<'_, AppState>, id: i64) -> Result<UploadJob, CommandError> {
    state.uploads.cancel(id).map_err(Into::into)
}

#[tauri::command]
pub fn retry_upload(state: State<'_, AppState>, id: i64) -> Result<UploadJob, CommandError> {
    state.uploads.retry(id).map_err(Into::into)
}

/// Skips every backoff and offline pause (the operator fixed the connection).
#[tauri::command]
pub fn retry_uploads_now(state: State<'_, AppState>) -> Result<(), CommandError> {
    state.uploads.retry_now().map_err(Into::into)
}

/// Share link (and QR) of a composition; `None` when nothing is uploading for it.
#[tauri::command]
pub fn get_share_status(state: State<'_, AppState>, composition_id: i64) -> Result<Option<ShareStatus>, CommandError> {
    state.uploads.share_status(composition_id).map_err(Into::into)
}
