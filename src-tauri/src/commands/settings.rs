use serde_json::Value;
use tauri::State;

use super::CommandError;
use crate::state::AppState;

#[tauri::command]
pub fn get_setting(state: State<'_, AppState>, key: String) -> Result<Option<Value>, CommandError> {
    Ok(state.db.get_setting_json(&key)?)
}

#[tauri::command]
pub fn set_setting(state: State<'_, AppState>, key: String, value: Value) -> Result<(), CommandError> {
    Ok(state.db.set_setting_json(&key, &value)?)
}
