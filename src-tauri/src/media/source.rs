//! Adapters between the media worker and the real services.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::{ClipSource, MediaError, MediaUploader};
use crate::capture::clip::{ClipSink, ClipSpec, ClipStats};
use crate::capture::service::CaptureService;
use crate::uploads::queue::UploadQueue;
use crate::uploads::UploadKind;

/// Frames from the preview stream (or still-resolution bursts) of the one camera owner.
pub struct CaptureClipSource(pub Arc<CaptureService>);

impl ClipSource for CaptureClipSource {
    fn record(&self, spec: &ClipSpec, sink: Arc<dyn ClipSink>, cancel: &Arc<AtomicBool>) -> Result<ClipStats, MediaError> {
        self.0.record_clip(spec, sink, cancel).map_err(|e| MediaError::Capture(e.to_string()))
    }
}

/// Enqueues finished clips when the event wants them uploaded.
pub struct QueueUploader(pub Arc<UploadQueue>);

impl MediaUploader for QueueUploader {
    fn enqueue(&self, event_id: i64, kind: UploadKind, path: &str) -> Option<i64> {
        match self.0.auto_enqueue_media(event_id, kind, path) {
            Ok(r) => r.map(|r| r.job.id),
            Err(e) => {
                eprintln!("media upload enqueue failed: {e}");
                None
            }
        }
    }
}
