//! Fleet agent commands. Thin: behaviour lives in [`crate::fleet`].

use serde::Deserialize;
use tauri::State;

use super::CommandError;
use crate::fleet::service::FleetStatus;
use crate::fleet::RunMode;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetReport {
    /// `null` clears the override (back to the derived mode).
    pub mode: Option<RunMode>,
    /// What the guest UI knows about the camera (it owns the preview).
    pub camera_ok: Option<bool>,
    pub last_error: Option<String>,
}

/// Called by the UI when its mode or health changes. Cheap and non-blocking.
#[tauri::command]
pub fn fleet_report_state(state: State<'_, AppState>, report: FleetReport) {
    state.fleet.set_mode(report.mode);
    state.fleet.set_last_error(report.last_error);
    *state.fleet_camera.lock().unwrap_or_else(|p| p.into_inner()) = report.camera_ok;
}

#[tauri::command]
pub fn get_fleet_status(state: State<'_, AppState>) -> FleetStatus {
    state.fleet.status()
}

#[tauri::command]
pub fn set_fleet_label(state: State<'_, AppState>, label: String) -> Result<(), CommandError> {
    state.fleet.store().set_label(&label).map_err(|e| CommandError(e.to_string()))?;
    state.fleet.wake_now();
    Ok(())
}

/// Operator button: retry everything now, including items parked after repeated failures.
#[tauri::command]
pub fn fleet_sync_now(state: State<'_, AppState>) -> Result<(), CommandError> {
    state.fleet.store().retry_all().map_err(|e| CommandError(e.to_string()))?;
    state.fleet.wake_now();
    Ok(())
}
