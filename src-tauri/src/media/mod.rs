//! Video, GIF and boomerang clips for the guest flows.
//!
//! Frames come from the capture service (the single camera owner) and are encoded by an ffmpeg sidecar
//! behind [`MediaEncoder`], so the whole pipeline is testable with fakes. Jobs persist in SQLite
//! ([`queue::MediaQueue`]); finished files are registered in `media` and handed to the upload queue.

pub mod ffmpeg;
pub mod locate;
pub mod process;
pub mod queue;
pub mod session;
pub mod settings;
pub mod sizecap;
pub mod source;

#[cfg(test)]
pub mod fake;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::capture::clip::{ClipSink, ClipSpec, ClipStats};
use crate::capture::service::FrameTap;
use crate::db::DbError;
use crate::uploads::UploadKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipKind {
    Video,
    Gif,
    Boomerang,
    /// Recorded while the guest session runs, not through [`queue::MediaQueue::enqueue`].
    Session,
}

impl ClipKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ClipKind::Video => "video",
            ClipKind::Gif => "gif",
            ClipKind::Boomerang => "boomerang",
            ClipKind::Session => "session",
        }
    }

    pub fn parse(s: &str) -> ClipKind {
        match s {
            "gif" => ClipKind::Gif,
            "boomerang" => ClipKind::Boomerang,
            "session" => ClipKind::Session,
            _ => ClipKind::Video,
        }
    }
}

/// What a guest takes home. `Strip` is the existing photo strip; the rest are clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Experience {
    #[default]
    Strip,
    Video,
    Gif,
    Boomerang,
}

impl Experience {
    pub fn clip_kind(self) -> Option<ClipKind> {
        match self {
            Experience::Strip => None,
            Experience::Video => Some(ClipKind::Video),
            Experience::Gif => Some(ClipKind::Gif),
            Experience::Boomerang => Some(ClipKind::Boomerang),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("ffmpeg was not found")]
    FfmpegMissing,
    #[error("encoder error: {0}")]
    Encoder(String),
    #[error("encoding timed out")]
    Timeout,
    #[error("cancelled")]
    Cancelled,
    #[error("not enough free disk space ({free_mb} MB free, {needed_mb} MB required)")]
    LowDisk { free_mb: u64, needed_mb: u64 },
    #[error("capture error: {0}")]
    Capture(String),
    #[error("invalid request: {0}")]
    Invalid(String),
    #[error("media job {0} not found")]
    NotFound(i64),
    #[error("media job {id} is {state} and cannot be cancelled")]
    InvalidState { id: i64, state: String },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

/// Supplies the frames of a clip. Implemented by the capture service; faked in tests.
pub trait ClipSource: Send + Sync {
    fn record(&self, spec: &ClipSpec, sink: Arc<dyn ClipSink>, cancel: &Arc<AtomicBool>) -> Result<ClipStats, MediaError>;
    /// Installs (or removes) the observer of the session video, independent of clips being recorded.
    fn tap_session(&self, tap: Option<Arc<dyn FrameTap>>);
}

/// One running ffmpeg process.
pub trait EncodeProc: Send {
    fn pid(&self) -> Option<u32>;
    /// Raw RGB bytes of one frame (only for processes spawned with stdin).
    fn write_frame(&mut self, rgb: &[u8]) -> Result<(), MediaError>;
    /// Signals end of input so the encoder can finish.
    fn close_input(&mut self);
    /// Blocks until the process exits. Kills it (and fails) on timeout or cancel. `progress` receives the
    /// output timestamp in milliseconds.
    fn wait(&mut self, timeout: Duration, cancel: &AtomicBool, progress: &mut dyn FnMut(u64)) -> Result<(), MediaError>;
    fn kill(&mut self);
}

pub trait MediaEncoder: Send + Sync {
    /// Starts ffmpeg with `args`; `stdin` says whether raw frames will be written to it.
    fn spawn(&self, args: Vec<String>, stdin: bool) -> Result<Box<dyn EncodeProc>, MediaError>;
}

/// Hands a finished file to the Drive upload queue. `None` = not wanted for this event (or not configured).
pub trait MediaUploader: Send + Sync {
    fn enqueue(&self, event_id: i64, kind: UploadKind, path: &str, session_id: Option<i64>) -> Option<i64>;
    /// The session video follows its own upload switch.
    fn enqueue_session_video(&self, event_id: i64, path: &str, session_id: Option<i64>) -> Option<i64>;
}

pub trait DiskSpace: Send + Sync {
    /// Free bytes on the volume holding `dir`; `None` when unknown (the guard is then skipped).
    fn free_bytes(&self, dir: &Path) -> Option<u64>;
}

pub trait ProcessKiller: Send + Sync {
    /// Kills a leftover ffmpeg from a previous run.
    fn kill(&self, pid: u32);
}
