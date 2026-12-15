use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::State;

use super::CommandError;
use crate::printing::queue::{EnqueueResult, PrintJob, QueueEvent, QueueListener};
use crate::printing::{PrinterInfo, PrinterStatus};
use crate::state::AppState;

/// Pushes queue and printer-status changes to the UI over a Tauri channel.
struct ChannelListener(Channel<QueueEvent>);

impl QueueListener for ChannelListener {
    fn on_event(&self, event: &QueueEvent) -> bool {
        self.0.send(event.clone()).is_ok()
    }
}

/// Printer enumeration talks to the spooler and can block, so it stays off the async runtime threads.
#[tauri::command]
pub async fn list_printers(state: State<'_, AppState>) -> Result<Vec<PrinterInfo>, CommandError> {
    let backend = state.printer_backend();
    tauri::async_runtime::spawn_blocking(move || backend.list_printers())
        .await
        .map_err(|e| CommandError(e.to_string()))?
        .map_err(|e| CommandError(e.to_string()))
}

#[tauri::command]
pub async fn printer_status(state: State<'_, AppState>, name: String) -> Result<PrinterStatus, CommandError> {
    let backend = state.printer_backend();
    tauri::async_runtime::spawn_blocking(move || backend.printer_status(&name))
        .await
        .map_err(|e| CommandError(e.to_string()))?
        .map_err(|e| CommandError(e.to_string()))
}

#[tauri::command]
pub async fn enqueue_print(
    state: State<'_, AppState>,
    composition_id: i64,
    printer: Option<String>,
    copies: u32,
) -> Result<EnqueueResult, CommandError> {
    let queue = state.printing.clone();
    tauri::async_runtime::spawn_blocking(move || queue.enqueue(composition_id, printer.as_deref(), copies))
        .await
        .map_err(|e| CommandError(e.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub fn cancel_print(state: State<'_, AppState>, job_id: i64) -> Result<PrintJob, CommandError> {
    state.printing.cancel(job_id).map_err(Into::into)
}

#[tauri::command]
pub fn retry_print(state: State<'_, AppState>, job_id: i64) -> Result<PrintJob, CommandError> {
    state.printing.retry(job_id).map_err(Into::into)
}

#[tauri::command]
pub fn list_print_jobs(state: State<'_, AppState>, limit: u32) -> Result<Vec<PrintJob>, CommandError> {
    state.printing.list(limit).map_err(Into::into)
}

/// Replaces any previous subscriber (one UI window).
#[tauri::command]
pub fn subscribe_print_events(state: State<'_, AppState>, on_event: Channel<QueueEvent>) {
    state.printing.set_listener(Arc::new(ChannelListener(on_event)));
    state.printing.refresh_statuses_force();
}
