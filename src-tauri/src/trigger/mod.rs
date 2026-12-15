//! Guest triggers for the magic-mirror mode: anything that says "a guest wants a session".
//!
//! Every source implements [`TriggerSource`] and pushes [`TriggerMessage`]s into a [`TriggerSink`]
//! (a Tauri `Channel` in production), so the UI never polls. Hardware is isolated behind small traits
//! ([`serial::SerialOpener`], the preview [`crate::capture::service::FrameTap`]) and every behaviour is
//! tested with fakes and synthetic frames.

pub mod debounce;
pub mod fake;
pub mod keyboard;
pub mod presence;
pub mod serial;
pub mod service;

use std::sync::Arc;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerKind {
    Keyboard,
    Serial,
    Presence,
}

/// What a source pushes to the UI.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TriggerMessage {
    /// A guest asked for a session. `at` is milliseconds on the service clock.
    Trigger { source: TriggerKind, at: u64, detail: Option<String> },
    /// Live presence score (0..1), only sent while diagnostics are on.
    Score { score: f32, present: bool },
    /// A link-based source (serial) connected or lost its device.
    Link { source: TriggerKind, connected: bool, detail: Option<String> },
}

pub trait TriggerSink: Send + Sync + 'static {
    /// Returns `false` when the receiver is gone.
    fn emit(&self, message: TriggerMessage) -> bool;
}

#[derive(Debug, thiserror::Error)]
pub enum TriggerError {
    #[error("serial error: {0}")]
    Serial(String),
    #[error("invalid trigger configuration: {0}")]
    InvalidConfig(String),
}

pub trait TriggerSource: Send {
    fn kind(&self) -> TriggerKind;
    /// Begins pushing messages into `sink`. Must return promptly (spawn threads for blocking IO).
    fn start(&mut self, sink: Arc<dyn TriggerSink>) -> Result<(), TriggerError>;
    /// Stops pushing and releases the device. Idempotent.
    fn stop(&mut self);
}
