use tauri::State;

use super::CommandError;
use crate::booth::pin::{self, PinError};
use crate::booth::settings::{self, BoothSettings, SettingsError};
use crate::printing::queue::SETTING_PAPER;
use crate::printing::testpage::render_test_page;
use crate::printing::{Calibration, PaperSpec, PrintOptions};
use crate::state::AppState;

impl From<SettingsError> for CommandError {
    fn from(e: SettingsError) -> Self {
        Self(e.to_string())
    }
}

impl From<PinError> for CommandError {
    fn from(e: PinError) -> Self {
        Self(e.to_string())
    }
}

#[tauri::command]
pub fn get_booth_settings(state: State<'_, AppState>) -> BoothSettings {
    settings::load(&state.db)
}

#[tauri::command]
pub fn save_booth_settings(state: State<'_, AppState>, settings: BoothSettings) -> Result<BoothSettings, CommandError> {
    settings::save(&state.db, &settings)?;
    Ok(settings)
}

/// Hashing is deliberately slow (iterated), so it stays off the async runtime threads.
#[tauri::command]
pub async fn verify_operator_pin(state: State<'_, AppState>, pin: String) -> Result<bool, CommandError> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || pin::verify_pin(&db, &pin))
        .await
        .map_err(|e| CommandError(e.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub async fn change_operator_pin(state: State<'_, AppState>, current: String, new: String) -> Result<(), CommandError> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || pin::change_pin(&db, &current, &new))
        .await
        .map_err(|e| CommandError(e.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub fn operator_pin_is_default(state: State<'_, AppState>) -> Result<bool, CommandError> {
    Ok(pin::is_default_pin(&state.db)?)
}

/// Prints the calibration page with the given (not necessarily saved) overscan/offset so the operator can tune live.
#[tauri::command]
pub async fn print_test_page(
    state: State<'_, AppState>,
    printer: String,
    overscan_pct: f32,
    offset_x_pct: f32,
    offset_y_pct: f32,
) -> Result<(), CommandError> {
    let backend = state.printer_backend();
    let paper = state.db.get_setting::<PaperSpec>(SETTING_PAPER).ok().flatten().unwrap_or(PaperSpec::Driver);
    let options = PrintOptions {
        paper,
        overscan_pct,
        calibration: Calibration { offset_x_pct, offset_y_pct, scale_pct: 0.0 },
        ..PrintOptions::default()
    };
    tauri::async_runtime::spawn_blocking(move || backend.print_image(&printer, &render_test_page(1200, 1800), &options))
        .await
        .map_err(|e| CommandError(e.to_string()))?
        .map(|_| ())
        .map_err(|e| CommandError(e.to_string()))
}
