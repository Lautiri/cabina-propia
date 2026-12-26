//! Events, sessions and statistics. Thin wrappers over [`crate::events`].

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::CommandError;
use crate::design_api::CancelToken;
use crate::events::model::{EffectiveSettings, Event, EventInput};
use crate::events::service::{EventError, FinishSession, SessionRecord};
use crate::events::stats::Stats;
use crate::state::AppState;

impl From<EventError> for CommandError {
    fn from(e: EventError) -> Self {
        Self(e.to_string())
    }
}

#[tauri::command]
pub fn list_events(state: State<'_, AppState>) -> Result<Vec<Event>, CommandError> {
    Ok(state.events.list()?)
}

#[tauri::command]
pub fn create_event(state: State<'_, AppState>, input: EventInput) -> Result<Event, CommandError> {
    Ok(state.events.create(&input)?)
}

#[tauri::command]
pub fn update_event(state: State<'_, AppState>, id: i64, input: EventInput) -> Result<Event, CommandError> {
    Ok(state.events.update(id, &input)?)
}

/// Merges a partial overrides object into the event (quick settings, usable while it is active).
#[tauri::command]
pub fn update_event_overrides(state: State<'_, AppState>, event_id: i64, patch: serde_json::Value) -> Result<Event, CommandError> {
    Ok(state.events.update_overrides(event_id, &patch)?)
}

/// Activates a draft while no other event is active.
#[tauri::command]
pub async fn activate_event(state: State<'_, AppState>, id: i64) -> Result<Event, CommandError> {
    state.events.activate(id)?;
    after_activation(&state, id).await
}

/// Activates the event, pausing whichever one is active; nothing is finished.
#[tauri::command]
pub async fn switch_active_event(state: State<'_, AppState>, id: i64) -> Result<Event, CommandError> {
    state.events.switch_active(id)?;
    // Tell the panel now instead of at the next heartbeat.
    state.fleet.wake_now();
    after_activation(&state, id).await
}

/// Prefetches the design so it runs offline and prepares the Drive folder. A slow or failing step never
/// blocks the activation.
async fn after_activation(state: &AppState, id: i64) -> Result<Event, CommandError> {
    let cancel = CancelToken::new();
    let prefetch = state.design.prefetch_for_event(id, &cancel);
    match tokio::time::timeout(PREFETCH_BUDGET, prefetch).await {
        Ok(Ok(outcome)) => eprintln!("design prefetch for event {id}: {outcome:?}"),
        Ok(Err(e)) => eprintln!("design prefetch for event {id} failed: {e}"),
        Err(_) => eprintln!("design prefetch for event {id} timed out"),
    }
    // The Drive folder is created now so the first guest does not wait for it; offline, the upload
    // worker keeps trying and every upload creates it lazily first.
    match tokio::time::timeout(FOLDER_BUDGET, state.uploads.ensure_folder(id)).await {
        Ok(Ok(folder)) => eprintln!("drive folder for event {id}: {}", folder.folder_url),
        Ok(Err(e)) => eprintln!("drive folder for event {id} not ready: {e}"),
        Err(_) => eprintln!("drive folder for event {id} timed out"),
    }
    state.uploads.notify();
    Ok(state.events.get(id)?)
}

const FOLDER_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);
const PREFETCH_BUDGET: std::time::Duration = std::time::Duration::from_secs(20);

/// `tz_offset_minutes` (minutes east of UTC) shifts the hour buckets of the stored summary.
#[tauri::command]
pub fn close_event(state: State<'_, AppState>, id: i64, tz_offset_minutes: i32) -> Result<Event, CommandError> {
    Ok(state.events.close(id, tz_offset_minutes)?)
}

#[tauri::command]
pub fn delete_event(state: State<'_, AppState>, id: i64) -> Result<(), CommandError> {
    state.events.delete(id)?;
    // The rows went with the event; a failed sweep is retried at the next app start.
    if let Err(e) = state.templates.sweep_files() {
        eprintln!("template asset sweep failed: {e}");
    }
    Ok(())
}

#[tauri::command]
pub fn get_active_event(state: State<'_, AppState>) -> Result<Option<Event>, CommandError> {
    Ok(state.events.active()?)
}

/// Global settings overlaid with the active event's overrides: what the guest flow runs with.
#[tauri::command]
pub async fn get_effective_settings(state: State<'_, AppState>) -> Result<EffectiveSettings, CommandError> {
    // Events assigned a design before themes existed get theirs here, once.
    if let Some(id) = state.events.active_id() {
        state.design.ensure_theme(id).await;
    }
    Ok(state.events.effective_settings()?)
}

/// Stable code when the fleet panel parked this booth (`lock_guest_flow`).
pub const FLEET_LOCKED: &str = "fleet_locked";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartGate {
    pub allowed: bool,
    /// Stable limit code (`event_print_limit`, `event_session_limit`, `event_hard_stop`) when blocked.
    pub reason: Option<String>,
}

#[tauri::command]
pub fn get_start_gate(state: State<'_, AppState>) -> Result<StartGate, CommandError> {
    if state.fleet.lock.is_locked() {
        return Ok(StartGate { allowed: false, reason: Some(FLEET_LOCKED.into()) });
    }
    match state.events.start_gate() {
        Ok(()) => Ok(StartGate { allowed: true, reason: None }),
        Err(EventError::Limit(code)) => Ok(StartGate { allowed: false, reason: Some(code.code().into()) }),
        Err(e) => Err(e.into()),
    }
}

#[tauri::command]
pub fn start_session(state: State<'_, AppState>) -> Result<SessionRecord, CommandError> {
    if state.fleet.lock.is_locked() {
        return Err(CommandError(format!("[{FLEET_LOCKED}] el panel bloqueó el flujo de invitados")));
    }
    Ok(state.events.start_session()?)
}

#[tauri::command]
pub fn finish_session(state: State<'_, AppState>, id: i64, result: FinishSession) -> Result<(), CommandError> {
    Ok(state.events.finish_session(id, &result)?)
}

#[tauri::command]
pub fn get_event_stats(state: State<'_, AppState>, id: i64, tz_offset_minutes: i32) -> Result<Stats, CommandError> {
    Ok(state.events.event_stats(id, tz_offset_minutes)?)
}

#[tauri::command]
pub fn get_global_stats(state: State<'_, AppState>, tz_offset_minutes: i32) -> Result<Stats, CommandError> {
    Ok(state.events.global_stats(tz_offset_minutes)?)
}

/// Writes the CSV under `<app data>/exports` and returns its absolute path.
#[tauri::command]
pub async fn export_event_csv(app: AppHandle, state: State<'_, AppState>, id: i64) -> Result<String, CommandError> {
    let dir: PathBuf = app.path().app_data_dir().map_err(|e| CommandError(e.to_string()))?.join("exports");
    let events = state.events.clone();
    let path = tauri::async_runtime::spawn_blocking(move || events.export_event_csv(id, &dir))
        .await
        .map_err(|e| CommandError(e.to_string()))??;
    Ok(path.to_string_lossy().into_owned())
}
