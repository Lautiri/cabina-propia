use tauri::State;

use super::CommandError;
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

#[tauri::command]
pub fn get_booth_settings(state: State<'_, AppState>) -> BoothSettings {
    settings::load(&state.db)
}

#[tauri::command]
pub fn save_booth_settings(state: State<'_, AppState>, settings: BoothSettings) -> Result<BoothSettings, CommandError> {
    settings::save(&state.db, &settings)?;
    Ok(settings)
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
