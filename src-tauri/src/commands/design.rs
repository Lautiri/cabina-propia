//! Design platform commands: connection settings, gallery, cache, generation and the pre-event checklist.
//! Errors reach the UI as `[code] message` so it can pick a translated text from the stable code.

use std::sync::Arc;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use super::CommandError;
use crate::design_api::cache::CachedEntry;
use crate::design_api::config::{ApiConfigView, ConfigError, ConfigStore};
use crate::design_api::precheck::{self, Checklist, Sources};
use crate::design_api::service::{DesignError, GeneratedDesign, PrefetchOutcome, RemoteList};
use crate::design_api::{ApiError, CancelToken, GenerateParams, Progress};
use crate::state::AppState;

fn api_err(e: &ApiError) -> CommandError {
    CommandError(format!("[{}] {}", e.code(), match e {
        ApiError::Unauthorized(m) | ApiError::Forbidden(m) | ApiError::NotFound(m) | ApiError::BadRequest(m) => m.clone(),
        ApiError::RateLimited { message, .. } | ApiError::Server { message, .. } => message.clone(),
        other => other.to_string(),
    }))
}

impl From<DesignError> for CommandError {
    fn from(e: DesignError) -> Self {
        match e {
            DesignError::Api(a) => api_err(&a),
            DesignError::Busy => Self("[busy] a design is already being generated".into()),
            other => Self(format!("[internal] {other}")),
        }
    }
}

impl From<ApiError> for CommandError {
    fn from(e: ApiError) -> Self {
        api_err(&e)
    }
}

impl From<ConfigError> for CommandError {
    fn from(e: ConfigError) -> Self {
        match e {
            ConfigError::BadUrl => Self("[bad_url] invalid base URL".into()),
            other => Self(format!("[internal] {other}")),
        }
    }
}

#[tauri::command]
pub fn get_api_config(state: State<'_, AppState>) -> Result<ApiConfigView, CommandError> {
    Ok(ConfigStore { db: &state.db, secrets: state.secrets.as_ref() }.view()?)
}

/// `api_key` is only replaced when present and non-empty; it is stored in the OS credential store.
#[tauri::command]
pub fn set_api_config(state: State<'_, AppState>, base_url: String, key_label: String, api_key: Option<String>) -> Result<ApiConfigView, CommandError> {
    Ok(ConfigStore { db: &state.db, secrets: state.secrets.as_ref() }.save(&base_url, &key_label, api_key.as_deref())?)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    pub design_count: usize,
}

#[tauri::command]
pub async fn test_api_connection(state: State<'_, AppState>) -> Result<ConnectionTest, CommandError> {
    let n = state.design.test_connection(&CancelToken::new()).await?;
    Ok(ConnectionTest { design_count: n })
}

#[tauri::command]
pub async fn list_remote_designs(state: State<'_, AppState>) -> Result<RemoteList, CommandError> {
    Ok(state.design.list_remote(&CancelToken::new()).await?)
}

#[tauri::command]
pub async fn get_design_thumb(state: State<'_, AppState>, remote_id: String) -> Result<Option<String>, CommandError> {
    Ok(state.design.design_thumb(&remote_id, &CancelToken::new()).await?)
}

#[tauri::command]
pub async fn cache_design(state: State<'_, AppState>, remote_id: String, version: Option<u32>) -> Result<CachedEntry, CommandError> {
    Ok(state.design.cache_design(&remote_id, version, &CancelToken::new()).await?.0)
}

#[tauri::command]
pub fn get_cached_design(state: State<'_, AppState>, remote_id: String) -> Result<Option<CachedEntry>, CommandError> {
    Ok(state.design.cached_design(&remote_id)?)
}

/// Assigns (or, with `None`, clears) the event's design; downloads it unless already cached.
#[tauri::command]
pub async fn assign_event_design(state: State<'_, AppState>, event_id: i64, remote_id: Option<String>) -> Result<crate::events::model::Event, CommandError> {
    Ok(state.design.assign_design(event_id, remote_id.as_deref(), &CancelToken::new()).await?)
}

#[tauri::command]
pub async fn prefetch_event_design(state: State<'_, AppState>, event_id: i64) -> Result<PrefetchOutcome, CommandError> {
    Ok(state.design.prefetch_for_event(event_id, &CancelToken::new()).await?)
}

/// Recomputes the guest screen colors from the event's cached design.
#[tauri::command]
pub async fn refresh_event_theme(state: State<'_, AppState>, event_id: i64) -> Result<crate::events::model::Event, CommandError> {
    Ok(state.design.refresh_theme(event_id).await?)
}

/// Streams [`Progress`] over `on_progress`, then resolves with the cached design.
#[tauri::command]
pub async fn generate_design(state: State<'_, AppState>, params: GenerateParams, on_progress: Channel<Progress>) -> Result<GeneratedDesign, CommandError> {
    let sink: crate::design_api::ProgressSink = Arc::new(move |p| {
        let _ = on_progress.send(p);
    });
    Ok(state.design.generate(&params, sink, CancelToken::new()).await?)
}

#[tauri::command]
pub fn cancel_generation(state: State<'_, AppState>) -> bool {
    state.design.cancel_generation()
}

/// Checklist for `event_id` (default: the active event) before going live.
#[tauri::command]
pub async fn pre_event_check(app: AppHandle, state: State<'_, AppState>, event_id: Option<i64>) -> Result<Checklist, CommandError> {
    let id = event_id.or_else(|| state.events.active_id()).ok_or_else(|| CommandError("[no_event] no event selected".into()))?;
    let event = state.events.get(id).map_err(|e| CommandError(format!("[internal] {e}")))?;
    let settings = state.events.effective_settings().map_err(|e| CommandError(format!("[internal] {e}")))?.settings;
    let data_dir = app.path().app_data_dir().map_err(|e| CommandError(e.to_string()))?;
    let backend = state.printer_backend();
    let (design, capture, layouts_dir) = (state.design.clone(), state.capture.clone(), state.layouts_dir.clone());
    // Printer and camera enumeration talk to drivers and can block.
    let checklist = tauri::async_runtime::spawn_blocking(move || {
        let inputs = precheck::gather(
            &event,
            &Sources {
                cache: design.cache(),
                layouts_dir: layouts_dir.as_deref(),
                printer: backend.as_ref(),
                printer_name: settings.printer.as_deref(),
                capture: &capture,
                camera_id: settings.camera_device_id.as_deref(),
                free_bytes: precheck::free_disk_bytes(&data_dir),
            },
        );
        precheck::evaluate(&inputs)
    })
    .await
    .map_err(|e| CommandError(e.to_string()))?;
    Ok(checklist)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_carry_a_stable_code_and_the_server_message() {
        let e: CommandError = ApiError::Unauthorized("Clave de servicio inválida o revocada.".into()).into();
        assert_eq!(e.0, "[unauthorized] Clave de servicio inválida o revocada.");
        let e: CommandError = DesignError::Busy.into();
        assert!(e.0.starts_with("[busy]"));
        let e: CommandError = ApiError::Timeout.into();
        assert!(e.0.starts_with("[timeout]"));
    }
}
