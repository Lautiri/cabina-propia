//! Clip recording: a paced tap over the frames the preview thread already decodes. There is exactly one
//! camera owner (the preview worker); recording never opens the device a second time.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{CaptureError, CaptureResult, Frame};

/// What to record: `frames` frames at `fps` (so the clip lasts `frames / fps`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipSpec {
    pub frames: u32,
    pub fps: u32,
    /// Use still-resolution captures (slower, sharper) instead of the preview stream.
    pub high_quality: bool,
}

impl ClipSpec {
    pub fn interval(&self) -> Duration {
        Duration::from_nanos(1_000_000_000 / u64::from(self.fps.max(1)))
    }

    pub fn validate(&self) -> CaptureResult<()> {
        if self.frames == 0 || self.fps == 0 {
            return Err(CaptureError::InvalidArgument("a clip needs at least 1 frame and a positive fps".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipStats {
    pub frames: u32,
    pub width: u32,
    pub height: u32,
}

/// Receives the frames of a clip. Called on the camera thread, so it must be quick; errors stop the recording.
pub trait ClipSink: Send + Sync {
    fn push(&self, frame: &Frame) -> Result<(), String>;
}

/// Paces the preview stream down to the clip rate. A stalled camera repeats the last frame so the timeline
/// (and therefore the clip duration) stays correct.
pub struct Recorder {
    sink: Arc<dyn ClipSink>,
    interval: Duration,
    next_due: Option<Instant>,
    remaining: u32,
    pushed: u32,
    size: (u32, u32),
    cancel: Arc<AtomicBool>,
    pub(crate) done: Sender<CaptureResult<ClipStats>>,
}

impl Recorder {
    pub fn new(spec: &ClipSpec, sink: Arc<dyn ClipSink>, cancel: Arc<AtomicBool>, done: Sender<CaptureResult<ClipStats>>) -> Self {
        Self { sink, interval: spec.interval(), next_due: None, remaining: spec.frames, pushed: 0, size: (0, 0), cancel, done }
    }

    /// Feeds one preview frame; returns the outcome once the clip is complete (or failed / cancelled).
    pub fn on_frame(&mut self, frame: &Frame, now: Instant) -> Option<CaptureResult<ClipStats>> {
        if self.cancel.load(Ordering::SeqCst) {
            return Some(Ok(self.stats()));
        }
        let due = *self.next_due.get_or_insert(now);
        let mut due = due;
        while now >= due && self.remaining > 0 {
            if let Err(e) = self.sink.push(frame) {
                return Some(Err(CaptureError::Camera(format!("clip sink failed: {e}"))));
            }
            self.size = (frame.width, frame.height);
            self.pushed += 1;
            self.remaining -= 1;
            due += self.interval;
        }
        self.next_due = Some(due);
        (self.remaining == 0).then(|| Ok(self.stats()))
    }

    fn stats(&self) -> ClipStats {
        ClipStats { frames: self.pushed, width: self.size.0, height: self.size.1 }
    }
}

pub type RecorderSlot = Arc<Mutex<Option<Recorder>>>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::fake::FakeCamera;
    use std::sync::mpsc;

    #[derive(Default)]
    struct Count(Mutex<u32>);
    impl ClipSink for Count {
        fn push(&self, _: &Frame) -> Result<(), String> {
            *self.0.lock().unwrap() += 1;
            Ok(())
        }
    }

    struct Failing;
    impl ClipSink for Failing {
        fn push(&self, _: &Frame) -> Result<(), String> {
            Err("disk full".into())
        }
    }

    fn rec(frames: u32, fps: u32, sink: Arc<dyn ClipSink>) -> (Recorder, Arc<AtomicBool>) {
        let (tx, _rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        (Recorder::new(&ClipSpec { frames, fps, high_quality: false }, sink, cancel.clone(), tx), cancel)
    }

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn paces_a_fast_stream_down_to_the_clip_rate() {
        let count = Arc::new(Count::default());
        let (mut r, _) = rec(3, 10, count.clone()); // one frame per 100 ms
        let f = FakeCamera::render(8, 8, 0);
        let t0 = Instant::now();
        let mut finished = None;
        for i in 0..40u64 {
            if let Some(res) = r.on_frame(&f, at(t0, i * 33)) {
                finished = Some(res.unwrap());
                break;
            }
        }
        let stats = finished.expect("clip completes");
        assert_eq!((stats.frames, stats.width, stats.height), (3, 8, 8));
        assert_eq!(*count.0.lock().unwrap(), 3);
    }

    #[test]
    fn a_stalled_camera_repeats_the_frame_to_keep_the_timeline() {
        let count = Arc::new(Count::default());
        let (mut r, _) = rec(5, 10, count.clone());
        let f = FakeCamera::render(4, 4, 0);
        let t0 = Instant::now();
        assert!(r.on_frame(&f, t0).is_none());
        // 350 ms of silence, then one frame: frames due at 100/200/300 ms are filled in.
        assert!(r.on_frame(&f, at(t0, 350)).is_none());
        assert_eq!(*count.0.lock().unwrap(), 4);
    }

    #[test]
    fn a_failing_sink_aborts_with_an_error() {
        let (mut r, _) = rec(5, 10, Arc::new(Failing));
        let res = r.on_frame(&FakeCamera::render(2, 2, 0), Instant::now()).expect("finishes");
        assert!(matches!(res, Err(CaptureError::Camera(m)) if m.contains("disk full")));
    }

    #[test]
    fn cancel_stops_early_with_the_partial_stats() {
        let count = Arc::new(Count::default());
        let (mut r, cancel) = rec(30, 10, count.clone());
        let f = FakeCamera::render(2, 2, 0);
        let t0 = Instant::now();
        assert!(r.on_frame(&f, t0).is_none());
        cancel.store(true, Ordering::SeqCst);
        let stats = r.on_frame(&f, at(t0, 100)).expect("cancelled").unwrap();
        assert_eq!(stats.frames, 1);
    }

    #[test]
    fn spec_validation_and_interval() {
        assert!(ClipSpec { frames: 0, fps: 10, high_quality: false }.validate().is_err());
        assert!(ClipSpec { frames: 3, fps: 0, high_quality: false }.validate().is_err());
        assert_eq!(ClipSpec { frames: 3, fps: 10, high_quality: false }.interval(), Duration::from_millis(100));
    }
}
