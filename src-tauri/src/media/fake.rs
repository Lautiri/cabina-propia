//! In-memory doubles for the media worker tests.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{ClipSource, DiskSpace, EncodeProc, MediaEncoder, MediaError, MediaUploader, ProcessKiller};
use crate::capture::clip::{ClipSink, ClipSpec, ClipStats};
use crate::capture::fake::FakeCamera;
use crate::capture::service::FrameTap;
use crate::uploads::UploadKind;

/// What the next spawned ffmpeg does.
#[derive(Debug, Clone)]
pub enum Behavior {
    /// Writes `bytes` to the last argument (the output path) and exits cleanly.
    Ok { bytes: usize },
    /// Exits with an error carrying this stderr text.
    Fail(String),
    /// Never exits on its own: only a timeout or a cancel ends it.
    Hang,
    /// `spawn` itself fails (ffmpeg missing).
    SpawnFails,
}

#[derive(Debug, Clone)]
pub struct Call {
    pub args: Vec<String>,
    pub stdin: bool,
}

#[derive(Default)]
pub struct FakeEncoder {
    script: Mutex<VecDeque<Behavior>>,
    pub calls: Mutex<Vec<Call>>,
    pub frames_written: Arc<AtomicU32>,
    pub kills: Arc<AtomicU32>,
    next_pid: AtomicU32,
}

impl FakeEncoder {
    pub fn new(script: Vec<Behavior>) -> Arc<Self> {
        Arc::new(Self { script: Mutex::new(script.into()), next_pid: AtomicU32::new(4000), ..Default::default() })
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

impl MediaEncoder for FakeEncoder {
    fn spawn(&self, args: Vec<String>, stdin: bool) -> Result<Box<dyn EncodeProc>, MediaError> {
        self.calls.lock().unwrap().push(Call { args: args.clone(), stdin });
        // The last scripted behavior repeats.
        let behavior = {
            let mut s = self.script.lock().unwrap();
            if s.len() > 1 { s.pop_front().unwrap() } else { s.front().cloned().unwrap_or(Behavior::Ok { bytes: 1000 }) }
        };
        if matches!(behavior, Behavior::SpawnFails) {
            return Err(MediaError::FfmpegMissing);
        }
        Ok(Box::new(FakeProc {
            behavior,
            output: args.last().map(PathBuf::from).unwrap_or_default(),
            pid: self.next_pid.fetch_add(1, Ordering::SeqCst),
            frames: self.frames_written.clone(),
            kills: self.kills.clone(),
            input_closed: false,
        }))
    }
}

struct FakeProc {
    behavior: Behavior,
    output: PathBuf,
    pid: u32,
    frames: Arc<AtomicU32>,
    kills: Arc<AtomicU32>,
    input_closed: bool,
}

impl EncodeProc for FakeProc {
    fn pid(&self) -> Option<u32> {
        Some(self.pid)
    }

    fn write_frame(&mut self, _rgb: &[u8]) -> Result<(), MediaError> {
        if self.input_closed {
            return Err(MediaError::Encoder("stdin closed".into()));
        }
        self.frames.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn close_input(&mut self) {
        self.input_closed = true;
    }

    fn wait(&mut self, timeout: Duration, cancel: &AtomicBool, progress: &mut dyn FnMut(u64)) -> Result<(), MediaError> {
        progress(500);
        match &self.behavior {
            Behavior::Ok { bytes } => {
                if let Some(parent) = self.output.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::write(&self.output, vec![7u8; *bytes])?;
                progress(1000);
                Ok(())
            }
            Behavior::Fail(msg) => Err(MediaError::Encoder(msg.clone())),
            Behavior::Hang => {
                let end = Instant::now() + timeout;
                loop {
                    if cancel.load(Ordering::SeqCst) {
                        self.kill();
                        return Err(MediaError::Cancelled);
                    }
                    if Instant::now() >= end {
                        self.kill();
                        return Err(MediaError::Timeout);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            Behavior::SpawnFails => unreachable!(),
        }
    }

    fn kill(&mut self) {
        self.kills.fetch_add(1, Ordering::SeqCst);
    }
}

/// Source that pushes synthetic frames immediately (or blocks until cancelled).
pub struct FakeSource {
    pub width: u32,
    pub height: u32,
    pub block_until_cancel: bool,
    pub fail: Option<String>,
    pub specs: Mutex<Vec<ClipSpec>>,
    /// The installed session video observer.
    pub session_tap: Mutex<Option<Arc<dyn FrameTap>>>,
}

impl FakeSource {
    fn make(block_until_cancel: bool, fail: Option<String>) -> Arc<Self> {
        Arc::new(Self { width: 640, height: 360, block_until_cancel, fail, specs: Mutex::new(Vec::new()), session_tap: Mutex::new(None) })
    }

    pub fn new() -> Arc<Self> {
        Self::make(false, None)
    }

    pub fn blocking() -> Arc<Self> {
        Self::make(true, None)
    }

    pub fn failing(msg: &str) -> Arc<Self> {
        Self::make(false, Some(msg.into()))
    }
}

impl ClipSource for FakeSource {
    fn tap_session(&self, tap: Option<Arc<dyn FrameTap>>) {
        *self.session_tap.lock().unwrap() = tap;
    }

    fn record(&self, spec: &ClipSpec, sink: Arc<dyn ClipSink>, cancel: &Arc<AtomicBool>) -> Result<ClipStats, MediaError> {
        self.specs.lock().unwrap().push(*spec);
        if let Some(msg) = &self.fail {
            return Err(MediaError::Capture(msg.clone()));
        }
        let mut pushed = 0;
        for i in 0..spec.frames {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            sink.push(&FakeCamera::render(self.width, self.height, i as u8)).map_err(MediaError::Capture)?;
            pushed += 1;
        }
        if self.block_until_cancel {
            while !cancel.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(ClipStats { frames: pushed, width: self.width, height: self.height })
    }
}

#[derive(Default)]
pub struct FakeUploader {
    pub calls: Mutex<Vec<(i64, UploadKind, String)>>,
    /// Session videos: (event, session, path).
    pub session_videos: Mutex<Vec<(i64, Option<i64>, String)>>,
    pub decline: AtomicBool,
    /// When set, every accepted file gets a real `uploads` row so foreign keys hold.
    pub db: Option<crate::db::Db>,
}

impl FakeUploader {
    pub fn with_db(db: crate::db::Db) -> Self {
        Self { db: Some(db), ..Default::default() }
    }
}

impl MediaUploader for FakeUploader {
    fn enqueue_session_video(&self, event_id: i64, path: &str, session_id: Option<i64>) -> Option<i64> {
        self.session_videos.lock().unwrap().push((event_id, session_id, path.to_string()));
        self.enqueue(event_id, UploadKind::Video, path, session_id)
    }

    fn enqueue(&self, event_id: i64, kind: UploadKind, path: &str, _session_id: Option<i64>) -> Option<i64> {
        let mut calls = self.calls.lock().unwrap();
        calls.push((event_id, kind, path.to_string()));
        if self.decline.load(Ordering::SeqCst) {
            return None;
        }
        match &self.db {
            Some(db) => {
                let conn = db.conn();
                conn.execute("INSERT INTO uploads (state) VALUES ('queued')", []).ok()?;
                Some(conn.last_insert_rowid())
            }
            None => Some(calls.len() as i64),
        }
    }
}

pub struct FakeDisk(pub Mutex<Option<u64>>);

impl FakeDisk {
    pub fn with_free(bytes: u64) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Some(bytes))))
    }
}

impl DiskSpace for FakeDisk {
    fn free_bytes(&self, _dir: &std::path::Path) -> Option<u64> {
        *self.0.lock().unwrap()
    }
}

#[derive(Default)]
pub struct FakeKiller(pub Mutex<Vec<u32>>);

impl ProcessKiller for FakeKiller {
    fn kill(&self, pid: u32) {
        self.0.lock().unwrap().push(pid);
    }
}
