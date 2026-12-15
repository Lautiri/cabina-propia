use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::State;

use super::CommandError;
use crate::state::AppState;
use crate::trigger::serial::list_ports;
use crate::trigger::{TriggerMessage, TriggerSink};

struct ChannelSink(Channel<TriggerMessage>);

impl TriggerSink for ChannelSink {
    fn emit(&self, message: TriggerMessage) -> bool {
        self.0.send(message).is_ok()
    }
}

/// Starts the sources configured in the effective settings and pushes their messages over `on_event`.
#[tauri::command]
pub fn start_triggers(state: State<'_, AppState>, on_event: Channel<TriggerMessage>) -> Result<(), CommandError> {
    let effective = state.events.effective_settings().map_err(|e| CommandError(e.to_string()))?;
    let cfg = effective.settings.mirror.trigger_config(effective.settings.mirror_preview);
    state.triggers.start(&cfg, Arc::new(ChannelSink(on_event))).map_err(|e| CommandError(e.to_string()))
}

#[tauri::command]
pub fn stop_triggers(state: State<'_, AppState>) {
    state.triggers.stop();
}

/// The webview forwards key presses; matching and debouncing happen in Rust.
#[tauri::command]
pub fn trigger_key(state: State<'_, AppState>, key: String) -> bool {
    state.triggers.press_key(&key)
}

#[tauri::command]
pub fn set_trigger_diagnostics(state: State<'_, AppState>, on: bool) {
    state.triggers.set_diagnostics(on);
}

#[tauri::command]
pub fn list_serial_ports() -> Vec<String> {
    list_ports()
}

