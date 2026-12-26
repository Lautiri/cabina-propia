//! Adapters between the media worker and the real services.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::{ClipSource, MediaError, MediaUploader};
use crate::capture::clip::{ClipSink, ClipSpec, ClipStats};
use crate::capture::service::{CaptureService, FrameTap};
use crate::uploads::queue::{EnqueueResult, QueueError, UploadQueue};
use crate::uploads::UploadKind;

/// Frames from the preview stream (or still-resolution bursts) of the one camera owner.
pub struct CaptureClipSource(pub Arc<CaptureService>);

impl ClipSource for CaptureClipSource {
    fn record(&self, spec: &ClipSpec, sink: Arc<dyn ClipSink>, cancel: &Arc<AtomicBool>) -> Result<ClipStats, MediaError> {
        self.0.record_clip(spec, sink, cancel).map_err(|e| MediaError::Capture(e.to_string()))
    }

    fn tap_session(&self, tap: Option<Arc<dyn FrameTap>>) {
        self.0.set_session_tap(tap);
    }
}

fn job_id(result: Result<Option<EnqueueResult>, QueueError>) -> Option<i64> {
    match result {
        Ok(r) => r.map(|r| r.job.id),
        Err(e) => {
            eprintln!("media upload enqueue failed: {e}");
            None
        }
    }
}

/// Enqueues finished clips when the event wants them uploaded.
pub struct QueueUploader(pub Arc<UploadQueue>);

impl MediaUploader for QueueUploader {
    fn enqueue(&self, event_id: i64, kind: UploadKind, path: &str, session_id: Option<i64>) -> Option<i64> {
        job_id(self.0.auto_enqueue_media(event_id, kind, path, session_id))
    }

    fn enqueue_session_video(&self, event_id: i64, path: &str, session_id: Option<i64>) -> Option<i64> {
        job_id(self.0.auto_enqueue_session_video(event_id, path, session_id))
    }
}
