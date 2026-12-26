//! Capture orchestrator: preview thread, still capture and bursts.
//!
//! The camera lives on a dedicated worker thread while previewing. Preview
//! frames are downscaled, JPEG-encoded and pushed to a [`PreviewSink`] (a Tauri
//! `Channel` in production). Back-pressure: at most [`MAX_IN_FLIGHT`] frames may
//! be unacknowledged by the UI; further frames are dropped before encoding.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::clip::{ClipSink, ClipSpec, ClipStats, Recorder, RecorderSlot};
use super::imaging::{encode_jpeg, preview_jpeg};
use super::{CameraSource, CaptureError, CaptureResult, DeviceInfo, Frame, Resolution};
use crate::db::Db;

pub type CameraFactory = Arc<dyn Fn() -> Box<dyn CameraSource> + Send + Sync>;

const MAX_IN_FLIGHT: usize = 2;
/// If the UI never acks (hung webview), resume sending after this long.
const ACK_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_CONSECUTIVE_ERRORS: u32 = 50;
const PREVIEW_QUALITY: u8 = 75;
const STILL_QUALITY: u8 = 95;
const STILL_DEFAULT_RESOLUTION: Resolution = Resolution { width: 1280, height: 720 };
const STILL_WARMUP_FRAMES: usize = 3;

/// Observes every decoded preview frame (presence detection). Called on the preview thread, so it must be cheap
/// and must rate-limit itself; it never opens the camera again.
pub trait FrameTap: Send + Sync + 'static {
    fn on_frame(&self, frame: &Frame);
}

pub type TapSlot = Arc<Mutex<Option<Arc<dyn FrameTap>>>>;

/// Destination for preview JPEGs. `send` returns `false` when the receiver is gone.
pub trait PreviewSink: Send + Sync + 'static {
    fn send(&self, jpeg: Vec<u8>) -> bool;
}

#[derive(Debug, Clone)]
pub struct PreviewOptions {
    pub device_id: String,
    pub resolution: Resolution,
    pub fps: u32,
    pub mirror: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CaptureRecord {
    pub id: i64,
    pub event_id: Option<i64>,
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub kind: String,
}

enum Command {
    Still(Sender<CaptureResult<Frame>>),
    Stop,
}

struct PreviewHandle {
    id: u64,
    commands: Sender<Command>,
    join: JoinHandle<()>,
    in_flight: Arc<AtomicUsize>,
    finished: Arc<AtomicBool>,
}

pub struct CaptureService {
    tap: TapSlot,
    /// Separate from `tap` (presence detection) so both observe the same frames.
    session_tap: TapSlot,
    recorder: RecorderSlot,
    factory: CameraFactory,
    db: Db,
    dir: PathBuf,
    preview: Mutex<Option<PreviewHandle>>,
    /// Held while the preview changes: opening takes about a second, and two overlapping changes would leave
    /// one camera running unowned or stop the wrong one.
    changing: Mutex<()>,
    preview_ids: AtomicU64,
    seq: AtomicU64,
}

impl CaptureService {
    pub fn new(factory: CameraFactory, db: Db, captures_dir: PathBuf) -> Self {
        Self { tap: TapSlot::default(), session_tap: TapSlot::default(), recorder: RecorderSlot::default(), factory, db, dir: captures_dir, preview: Mutex::new(None), changing: Mutex::new(()), preview_ids: AtomicU64::new(1), seq: AtomicU64::new(0) }
    }

    pub fn list_cameras(&self) -> CaptureResult<Vec<DeviceInfo>> {
        let factory = self.factory.clone();
        // Enumerate on a short-lived thread so COM state never leaks into callers.
        std::thread::spawn(move || factory().list_devices())
            .join()
            .map_err(|_| CaptureError::Camera("camera enumeration panicked".into()))?
    }

    /// Starts (or restarts) the preview. Returns once the camera is open, with the id that stops this preview
    /// and no other.
    pub fn start_preview(&self, options: PreviewOptions, sink: Arc<dyn PreviewSink>) -> CaptureResult<u64> {
        let _changing = self.changing.lock().unwrap_or_else(|p| p.into_inner());
        self.stop_current(|_| true);
        let (commands, command_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let in_flight = Arc::new(AtomicUsize::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            factory: self.factory.clone(),
            options,
            sink,
            tap: self.tap.clone(),
            session_tap: self.session_tap.clone(),
            recorder: self.recorder.clone(),
            commands: command_rx,
            in_flight: in_flight.clone(),
            finished: finished.clone(),
        };
        let join = std::thread::Builder::new()
            .name("camera-preview".into())
            .spawn(move || worker.run(ready_tx))?;
        match ready_rx.recv() {
            Ok(Ok(())) => {
                let id = self.preview_ids.fetch_add(1, Ordering::SeqCst);
                *self.preview.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(PreviewHandle { id, commands, join, in_flight, finished });
                Ok(id)
            }
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err(CaptureError::PreviewStopped)
            }
        }
    }

    pub fn stop_preview(&self) {
        let _changing = self.changing.lock().unwrap_or_else(|p| p.into_inner());
        self.stop_current(|_| true);
    }

    /// Stops the preview only while it is still the one `id` started; a screen that is gone must not take the
    /// camera from the one that replaced it.
    pub fn stop_preview_if(&self, id: u64) {
        let _changing = self.changing.lock().unwrap_or_else(|p| p.into_inner());
        self.stop_current(|current| current == id);
    }

    fn stop_current(&self, matches: impl Fn(u64) -> bool) {
        let handle = self.preview.lock().unwrap_or_else(|p| p.into_inner()).take_if(|h| matches(h.id));
        if let Some(h) = handle {
            let _ = h.commands.send(Command::Stop);
            let _ = h.join.join();
        }
    }

    /// The UI calls this after rendering a preview frame.
    pub fn ack_frame(&self) {
        if let Some(h) = self.preview.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            let _ = h.in_flight.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| Some(n.saturating_sub(1)));
        }
    }

    /// Installs (or removes) the observer fed with every preview frame, including while it is already running.
    pub fn set_frame_tap(&self, tap: Option<Arc<dyn FrameTap>>) {
        *self.tap.lock().unwrap_or_else(|p| p.into_inner()) = tap;
    }

    /// The session video's observer; it survives preview restarts.
    pub fn set_session_tap(&self, tap: Option<Arc<dyn FrameTap>>) {
        *self.session_tap.lock().unwrap_or_else(|p| p.into_inner()) = tap;
    }

    pub fn is_previewing(&self) -> bool {
        self.preview
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .is_some_and(|h| !h.finished.load(Ordering::SeqCst))
    }

    /// Full-resolution still. Reuses the preview camera when running, otherwise
    /// opens `device_id` (or the first device) just for this capture.
    pub fn capture_still(&self, device_id: Option<&str>, event_id: Option<i64>) -> CaptureResult<CaptureRecord> {
        self.capture_still_for_session(device_id, event_id, None)
    }

    /// A still of the guest flow, bound to the session that asked for it. The binding is stored with the row,
    /// so nothing uploaded later can be attributed to whoever is at the booth by then.
    pub fn capture_still_for_session(
        &self,
        device_id: Option<&str>,
        event_id: Option<i64>,
        session_id: Option<i64>,
    ) -> CaptureResult<CaptureRecord> {
        self.with_grabber(device_id, |grab| {
            let frame = grab()?;
            self.save_frame(&frame, "still", event_id, session_id)
        })
    }

    /// `n` stills spaced `interval_ms` apart (start to start). The camera is
    /// opened once for the whole burst. Countdown is the caller's concern.
    pub fn capture_burst(
        &self,
        device_id: Option<&str>,
        event_id: Option<i64>,
        n: u32,
        interval_ms: u64,
    ) -> CaptureResult<Vec<CaptureRecord>> {
        if n == 0 {
            return Err(CaptureError::InvalidArgument("burst needs at least 1 frame".into()));
        }
        self.with_grabber(device_id, |grab| {
            let start = Instant::now();
            let mut records = Vec::with_capacity(n as usize);
            for i in 0..n {
                let due = start + Duration::from_millis(interval_ms * u64::from(i));
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
                let frame = grab()?;
                records.push(self.save_frame(&frame, "burst", event_id, None)?);
            }
            Ok(records)
        })
    }

    /// Records a clip from the frames the camera owner already produces; the device is never opened twice.
    /// Preview-rate clips tap the running preview stream (which must be running); `high_quality` clips grab
    /// still-resolution frames through the same owner. Blocks until the clip is complete, `cancel` is set,
    /// or the preview stops.
    pub fn record_clip(&self, spec: &ClipSpec, sink: Arc<dyn ClipSink>, cancel: &Arc<AtomicBool>) -> CaptureResult<ClipStats> {
        spec.validate()?;
        if spec.high_quality {
            return self.record_stills(spec, sink, cancel);
        }
        if !self.is_previewing() {
            return Err(CaptureError::PreviewStopped);
        }
        let (tx, rx) = mpsc::channel();
        {
            let mut slot = self.recorder.lock().unwrap_or_else(|p| p.into_inner());
            if slot.is_some() {
                return Err(CaptureError::InvalidArgument("a clip is already being recorded".into()));
            }
            *slot = Some(Recorder::new(spec, sink, cancel.clone(), tx));
        }
        // Generous bound: the clip's own length plus slack for a slow camera. Never hangs the worker forever.
        let limit = spec.interval() * spec.frames + Duration::from_secs(15);
        let result = rx.recv_timeout(limit);
        // A timeout leaves the recorder installed; always clear it.
        self.recorder.lock().unwrap_or_else(|p| p.into_inner()).take();
        match result {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(CaptureError::Camera("clip recording timed out".into())),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(CaptureError::PreviewStopped),
        }
    }

    fn record_stills(&self, spec: &ClipSpec, sink: Arc<dyn ClipSink>, cancel: &Arc<AtomicBool>) -> CaptureResult<ClipStats> {
        let (frames, interval) = (spec.frames, spec.interval());
        let cancel = cancel.clone();
        self.with_grabber(None, move |grab| {
            let start = Instant::now();
            let mut stats = ClipStats { frames: 0, width: 0, height: 0 };
            for i in 0..frames {
                if cancel.load(Ordering::SeqCst) {
                    break;
                }
                if let Some(wait) = (start + interval * i).checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
                let frame = grab()?;
                sink.push(&frame).map_err(|e| CaptureError::Camera(format!("clip sink failed: {e}")))?;
                stats = ClipStats { frames: stats.frames + 1, width: frame.width, height: frame.height };
            }
            Ok(stats)
        })
    }

    fn with_grabber<R: Send>(
        &self,
        device_id: Option<&str>,
        f: impl FnOnce(&mut dyn FnMut() -> CaptureResult<Frame>) -> CaptureResult<R> + Send,
    ) -> CaptureResult<R> {
        let commands = {
            let guard = self.preview.lock().unwrap_or_else(|p| p.into_inner());
            guard.as_ref().filter(|h| !h.finished.load(Ordering::SeqCst)).map(|h| h.commands.clone())
        };
        if let Some(commands) = commands {
            let mut grab = || {
                let (tx, rx) = mpsc::channel();
                commands.send(Command::Still(tx)).map_err(|_| CaptureError::PreviewStopped)?;
                rx.recv().map_err(|_| CaptureError::PreviewStopped)?
            };
            return f(&mut grab);
        }
        // No preview: dedicated thread owns a temporary camera (COM-thread safe).
        let factory = self.factory.clone();
        std::thread::scope(|scope| {
            scope
                .spawn(move || {
                    let mut camera = factory();
                    let id = match device_id {
                        Some(d) => d.to_string(),
                        None => camera.list_devices()?.into_iter().next().ok_or(CaptureError::NoDevices)?.id,
                    };
                    camera.open(&id, STILL_DEFAULT_RESOLUTION, 30)?;
                    for _ in 0..STILL_WARMUP_FRAMES {
                        let _ = camera.next_frame();
                    }
                    let result = f(&mut || camera.capture_still());
                    camera.close();
                    result
                })
                .join()
                .map_err(|_| CaptureError::Camera("capture thread panicked".into()))?
        })
    }

    fn save_frame(&self, frame: &Frame, kind: &str, event_id: Option<i64>, session_id: Option<i64>) -> CaptureResult<CaptureRecord> {
        let jpeg = encode_jpeg(frame, STILL_QUALITY)?;
        std::fs::create_dir_all(&self.dir)?;
        let millis = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        let path = self.dir.join(format!("{millis}_{seq}.jpg"));
        // Write then rename so a crash never leaves a truncated JPEG under the final name.
        let tmp = path.with_extension("jpg.part");
        std::fs::write(&tmp, &jpeg)?;
        std::fs::rename(&tmp, &path)?;
        let path_str = path.to_string_lossy().into_owned();
        let inserted = self.db.conn().execute(
            // The subquery turns a session that no longer exists into NULL instead of failing the photo.
            "INSERT INTO captures (event_id, path, width, height, kind, session_id)
             VALUES (?1, ?2, ?3, ?4, ?5, (SELECT id FROM sessions WHERE id = ?6))",
            (event_id, &path_str, frame.width, frame.height, kind, session_id),
        );
        match inserted {
            Ok(_) => Ok(CaptureRecord {
                id: self.db.conn().last_insert_rowid(),
                event_id,
                path: path_str,
                width: frame.width,
                height: frame.height,
                kind: kind.to_string(),
            }),
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                Err(CaptureError::Db(e.into()))
            }
        }
    }
}

impl Drop for CaptureService {
    fn drop(&mut self) {
        self.stop_preview();
    }
}

struct Worker {
    factory: CameraFactory,
    options: PreviewOptions,
    sink: Arc<dyn PreviewSink>,
    tap: TapSlot,
    session_tap: TapSlot,
    recorder: RecorderSlot,
    commands: Receiver<Command>,
    in_flight: Arc<AtomicUsize>,
    finished: Arc<AtomicBool>,
}

impl Worker {
    fn run(self, ready: Sender<CaptureResult<()>>) {
        let mut camera = (self.factory)();
        let o = &self.options;
        if let Err(e) = camera.open(&o.device_id, o.resolution, o.fps) {
            self.finished.store(true, Ordering::SeqCst);
            let _ = ready.send(Err(e));
            return;
        }
        let _ = ready.send(Ok(()));
        self.stream(camera.as_mut());
        // A clip still waiting on this camera can never complete: dropping its sender wakes the caller.
        self.recorder.lock().unwrap_or_else(|p| p.into_inner()).take();
        camera.close();
        self.finished.store(true, Ordering::SeqCst);
    }

    fn feed_recorder(&self, frame: &Frame) {
        let mut slot = self.recorder.lock().unwrap_or_else(|p| p.into_inner());
        let Some(rec) = slot.as_mut() else { return };
        if let Some(result) = rec.on_frame(frame, Instant::now()) {
            if let Some(done) = slot.take() {
                let _ = done.done.send(result);
            }
        }
    }

    fn stream(&self, camera: &mut dyn CameraSource) {
        let mut errors = 0u32;
        let mut last_sent = Instant::now();
        loop {
            match self.commands.try_recv() {
                Ok(Command::Stop) | Err(TryRecvError::Disconnected) => return,
                Ok(Command::Still(reply)) => {
                    let _ = reply.send(camera.capture_still());
                    continue;
                }
                Err(TryRecvError::Empty) => {}
            }
            let frame = match camera.next_frame() {
                Ok(f) => {
                    errors = 0;
                    f
                }
                Err(_) => {
                    errors += 1;
                    if errors >= MAX_CONSECUTIVE_ERRORS {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
            };
            for slot in [&self.tap, &self.session_tap] {
                let tap = slot.lock().unwrap_or_else(|p| p.into_inner()).clone();
                if let Some(tap) = tap {
                    tap.on_frame(&frame);
                }
            }
            self.feed_recorder(&frame);
            if self.in_flight.load(Ordering::SeqCst) >= MAX_IN_FLIGHT {
                if last_sent.elapsed() < ACK_TIMEOUT {
                    continue; // UI is behind: drop this frame before spending CPU on it.
                }
                self.in_flight.store(0, Ordering::SeqCst);
            }
            let Ok(jpeg) = preview_jpeg(&frame, self.options.mirror, PREVIEW_QUALITY) else { continue };
            // Count before sending: the UI may ack before `send` returns.
            self.in_flight.fetch_add(1, Ordering::SeqCst);
            if !self.sink.send(jpeg) {
                return;
            }
            last_sent = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests;
