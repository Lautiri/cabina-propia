//! Persistent media-job queue on `media_jobs`, drained by one background worker (same shape as the print and
//! upload queues). States: queued -> encoding -> done | failed | cancelled.
//!
//! A job covers the whole clip: recording frames from the capture service (the single camera owner) and
//! encoding them with an ffmpeg sidecar. Heavy work never runs on the UI thread: commands only enqueue and
//! the worker thread does the rest, reporting progress to the UI through a listener (a Tauri channel).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::ffmpeg::{self, BoomerangParams, GifParams, VideoParams, FRAME_PATTERN};
use super::session::{self, SessionRecorder, SESSION_FPS, SESSION_MAX_SECONDS};
use super::settings::{self, MediaSettings, MAX_VIDEO_SECONDS, MIN_VIDEO_SECONDS};
use super::sizecap::{self, Attempt};
use super::{ClipKind, ClipSource, DiskSpace, EncodeProc, MediaEncoder, MediaError, MediaUploader, ProcessKiller};
use crate::capture::clip::{ClipSink, ClipSpec, ClipStats};
use crate::capture::imaging::encode_jpeg;
use crate::capture::Frame;
use crate::db::Db;
use crate::printing::queue::Clock;
use crate::uploads::UploadKind;

const MB: u64 = 1024 * 1024;
const FRAME_JPEG_QUALITY: u8 = 92;
const SESSION_FILE: &str = "session.mp4";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Encoding,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    fn parse(s: &str) -> JobState {
        match s {
            "encoding" => JobState::Encoding,
            "done" => JobState::Done,
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            _ => JobState::Queued,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Encoding => "encoding",
            JobState::Done => "done",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaOutput {
    pub id: i64,
    /// `video` or `gif` (a boomerang is a video unless exported as GIF).
    pub kind: String,
    pub path: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub size: u64,
    pub duration_ms: u64,
    pub upload_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaJob {
    pub id: i64,
    pub event_id: Option<i64>,
    pub session_id: Option<i64>,
    pub kind: String,
    pub state: JobState,
    /// `recording` or `processing` while encoding.
    pub phase: Option<String>,
    pub progress: u32,
    pub last_error: Option<String>,
    pub enqueued_at: i64,
    pub encode_ms: Option<i64>,
    pub outputs: Vec<MediaOutput>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum MediaEvent {
    Job { job: MediaJob },
    Progress { job_id: i64, phase: String, percent: u32 },
}

pub trait MediaListener: Send + Sync {
    /// Returning `false` means the receiver is gone and should be dropped.
    fn on_event(&self, event: &MediaEvent) -> bool;
}

#[derive(Debug, Clone)]
pub struct NewMediaJob {
    pub kind: ClipKind,
    pub event_id: Option<i64>,
    pub session_id: Option<i64>,
    /// Video length; `None` means 10 s. Ignored for gif / boomerang, which use the media settings.
    pub seconds: Option<u32>,
    pub mirror: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TickOutcome {
    Idle,
    Done { job_id: i64 },
    Failed { job_id: i64 },
    Cancelled { job_id: i64 },
}

#[derive(Debug, Clone)]
pub struct MediaConfig {
    /// Final files live in `<media_dir>/event_<id>/`; scratch space in `<media_dir>/tmp/`.
    pub media_dir: PathBuf,
    pub poll_ms: u64,
    /// Overrides the settings' encode timeout (tests).
    pub timeout_override: Option<Duration>,
}

impl MediaConfig {
    pub fn new(media_dir: PathBuf) -> Self {
        Self { media_dir, poll_ms: 5_000, timeout_override: None }
    }
}

/// Everything the worker needs, frozen when the job is created so a settings change mid-event never
/// alters a job that is already queued.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct JobSpec {
    seconds: u32,
    mirror: bool,
    settings: MediaSettings,
}

const JOB_COLS: &str = "id, event_id, session_id, kind, state, phase, progress, last_error, enqueued_at, encode_ms";

fn job_from_row(r: &Row<'_>) -> rusqlite::Result<MediaJob> {
    Ok(MediaJob {
        id: r.get(0)?,
        event_id: r.get(1)?,
        session_id: r.get(2)?,
        kind: r.get(3)?,
        state: JobState::parse(&r.get::<_, String>(4)?),
        phase: r.get(5)?,
        progress: r.get::<_, i64>(6)?.clamp(0, 100) as u32,
        last_error: r.get(7)?,
        enqueued_at: r.get(8)?,
        encode_ms: r.get(9)?,
        outputs: Vec::new(),
    })
}

fn mime_for_kind(kind: &str) -> &'static str {
    if kind == "gif" { "image/gif" } else { "video/mp4" }
}

/// Session videos encode outside the worker (the guest is still in front of the camera); the worker only
/// waits for and registers the finished ones.
#[derive(Default)]
struct Sessions {
    live: Option<(i64, SessionRecorder)>,
    finishing: HashMap<i64, SessionRecorder>,
}

pub struct MediaQueue {
    db: Db,
    encoder: Arc<dyn MediaEncoder>,
    source: Arc<dyn ClipSource>,
    uploader: Arc<dyn MediaUploader>,
    disk: Arc<dyn DiskSpace>,
    killer: Arc<dyn ProcessKiller>,
    clock: Arc<dyn Clock>,
    config: MediaConfig,
    listener: Mutex<Option<Arc<dyn MediaListener>>>,
    /// The running job and its cancel flag.
    active: Mutex<Option<(i64, Arc<AtomicBool>)>>,
    wake: (Mutex<bool>, Condvar),
    sessions: Mutex<Sessions>,
    /// Session-video jobs whose guest accepted them; only these are ever uploaded. Kept in memory: a restart
    /// fails every unfinished job anyway. The lock also keeps the worker and a release from enqueueing twice.
    released: Mutex<std::collections::HashSet<i64>>,
}

/// Percent of the recording done, reported to `on_progress` only when it changes.
struct RecordProgress {
    total: u32,
    seen: AtomicU32,
    last: AtomicU32,
    on_progress: Box<dyn Fn(u32) + Send + Sync>,
}

impl RecordProgress {
    fn frame(&self) {
        let n = self.seen.fetch_add(1, Ordering::SeqCst) + 1;
        let percent = if self.total == 0 { 0 } else { (n * 100 / self.total).min(100) };
        if self.last.swap(percent, Ordering::SeqCst) != percent {
            (self.on_progress)(percent);
        }
    }
}

impl MediaQueue {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: Db,
        encoder: Arc<dyn MediaEncoder>,
        source: Arc<dyn ClipSource>,
        uploader: Arc<dyn MediaUploader>,
        disk: Arc<dyn DiskSpace>,
        killer: Arc<dyn ProcessKiller>,
        clock: Arc<dyn Clock>,
        config: MediaConfig,
    ) -> Self {
        Self {
            db,
            encoder,
            source,
            uploader,
            disk,
            killer,
            clock,
            config,
            listener: Mutex::new(None),
            active: Mutex::new(None),
            wake: (Mutex::new(false), Condvar::new()),
            sessions: Mutex::default(),
            released: Mutex::default(),
        }
    }

    pub fn set_listener(&self, listener: Arc<dyn MediaListener>) {
        *self.listener.lock().unwrap_or_else(|p| p.into_inner()) = Some(listener);
    }

    /// Never called with the database lock held: listeners may call back into the queue.
    fn emit(&self, event: MediaEvent) {
        let listener = self.listener.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(l) = listener {
            if !l.on_event(&event) {
                *self.listener.lock().unwrap_or_else(|p| p.into_inner()) = None;
            }
        }
    }

    fn emit_job(&self, id: i64) {
        if let Ok(job) = self.get(id) {
            self.emit(MediaEvent::Job { job });
        }
    }

    fn emit_progress(&self, id: i64, phase: &str, percent: u32) {
        self.emit(MediaEvent::Progress { job_id: id, phase: phase.into(), percent });
    }

    /// Progress callback usable from the capture thread (it owns no queue reference).
    fn recording_progress(&self, id: i64, total: u32) -> Arc<RecordProgress> {
        let listener = self.listener.lock().unwrap_or_else(|p| p.into_inner()).clone();
        Arc::new(RecordProgress {
            total,
            seen: AtomicU32::new(0),
            last: AtomicU32::new(0),
            on_progress: Box::new(move |percent| {
                if let Some(l) = &listener {
                    l.on_event(&MediaEvent::Progress { job_id: id, phase: "recording".into(), percent });
                }
            }),
        })
    }

    fn tmp_root(&self) -> PathBuf {
        self.config.media_dir.join("tmp")
    }

    fn job_tmp(&self, id: i64) -> PathBuf {
        self.tmp_root().join(format!("job_{id}"))
    }

    // ---- enqueueing and reads --------------------------------------------------------------------

    /// Queues a clip. Refuses (before anything is recorded) when the disk is nearly full.
    pub fn enqueue(&self, new: &NewMediaJob) -> Result<MediaJob, MediaError> {
        let st = settings::load(&self.db);
        let seconds = match new.kind {
            ClipKind::Video => {
                let s = new.seconds.unwrap_or(10);
                if !(MIN_VIDEO_SECONDS..=MAX_VIDEO_SECONDS).contains(&s) {
                    return Err(MediaError::Invalid(format!("video length must be {MIN_VIDEO_SECONDS}-{MAX_VIDEO_SECONDS} seconds")));
                }
                s
            }
            ClipKind::Gif => st.gif_seconds,
            ClipKind::Boomerang => 0,
            ClipKind::Session => return Err(MediaError::Invalid("the session video is started with start_session_video".into())),
        };
        self.check_disk(&st)?;
        let spec = serde_json::to_string(&JobSpec { seconds, mirror: new.mirror, settings: st }).map_err(|e| MediaError::Invalid(e.to_string()))?;
        let id = {
            let conn = self.db.conn();
            conn.execute(
                "INSERT INTO media_jobs (event_id, session_id, kind, spec, state, enqueued_at) VALUES (?1, ?2, ?3, ?4, 'queued', ?5)",
                params![new.event_id, new.session_id, new.kind.as_str(), spec, self.clock.now_ms()],
            )?;
            conn.last_insert_rowid()
        };
        self.emit_job(id);
        self.notify();
        self.get(id)
    }

    fn check_disk(&self, st: &MediaSettings) -> Result<(), MediaError> {
        std::fs::create_dir_all(&self.config.media_dir)?;
        if let Some(free) = self.disk.free_bytes(&self.config.media_dir) {
            let needed = u64::from(st.min_free_mb) * MB;
            if free < needed {
                return Err(MediaError::LowDisk { free_mb: free / MB, needed_mb: needed / MB });
            }
        }
        Ok(())
    }

    // ---- session video ---------------------------------------------------------------------------

    fn sessions(&self) -> std::sync::MutexGuard<'_, Sessions> {
        self.sessions.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Starts recording the preview for the current guest session; returns the job id. A recording the UI
    /// never finished is cancelled first.
    pub fn start_session_video(&self, event_id: Option<i64>) -> Result<i64, MediaError> {
        let st = settings::load(&self.db);
        self.check_disk(&st)?;
        let stale = self.sessions().live.as_ref().map(|(id, _)| *id);
        if let Some(id) = stale {
            self.cancel(id)?;
        }
        let spec = JobSpec { seconds: SESSION_MAX_SECONDS, mirror: false, settings: st.clone() };
        let spec = serde_json::to_string(&spec).map_err(|e| MediaError::Invalid(e.to_string()))?;
        let id = {
            let mut sessions = self.sessions();
            let id = {
                let conn = self.db.conn();
                let session_id: Option<i64> = conn
                    .query_row(
                        "SELECT id FROM sessions WHERE event_id=?1 AND ended_at IS NULL AND source='guest' ORDER BY id DESC LIMIT 1",
                        [event_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let now = self.clock.now_ms();
                conn.execute(
                    "INSERT INTO media_jobs (event_id, session_id, kind, spec, state, phase, enqueued_at, started_at) VALUES (?1, ?2, ?3, ?4, 'encoding', 'recording', ?5, ?5)",
                    params![event_id, session_id, ClipKind::Session.as_str(), spec, now],
                )?;
                conn.last_insert_rowid()
            };
            let tmp = self.job_tmp(id);
            std::fs::create_dir_all(&tmp)?;
            let db = self.db.clone();
            let on_pid = Box::new(move |pid: Option<u32>| {
                let _ = db.conn().execute("UPDATE media_jobs SET pid=?2 WHERE id=?1", params![id, pid.map(i64::from)]);
            });
            let recorder = SessionRecorder::start(self.encoder.clone(), st, tmp.join(SESSION_FILE), on_pid)?;
            self.source.tap_session(Some(recorder.tap()));
            sessions.live = Some((id, recorder));
            id
        };
        self.emit_job(id);
        Ok(id)
    }

    /// Ends the recording and queues it; returns at once.
    pub fn finish_session_video(&self, id: i64) -> Result<i64, MediaError> {
        {
            let mut sessions = self.sessions();
            let Some((live, recorder)) = sessions.live.take_if(|(live, _)| *live == id) else {
                drop(sessions);
                let job = self.get(id)?;
                return Err(MediaError::InvalidState { id, state: job.state.as_str().into() });
            };
            self.source.tap_session(None);
            recorder.finish_input();
            sessions.finishing.insert(live, recorder);
            self.db.conn().execute("UPDATE media_jobs SET state='queued', phase=NULL, updated_at=datetime('now') WHERE id=?1", [id])?;
        }
        self.emit_job(id);
        self.notify();
        Ok(id)
    }

    /// The guest kept this session video: upload it now, or as soon as it is encoded.
    pub fn release_session_video(&self, id: i64) -> Result<MediaJob, MediaError> {
        let job = self.get(id)?;
        if job.kind != ClipKind::Session.as_str() {
            return Err(MediaError::Invalid("only a session video is released".into()));
        }
        self.released.lock().unwrap_or_else(|p| p.into_inner()).insert(id);
        if self.upload_released(id)? {
            self.emit_job(id);
        }
        self.get(id)
    }

    /// Hands the files of a released job that are not queued yet to the upload queue.
    fn upload_released(&self, id: i64) -> Result<bool, MediaError> {
        let released = self.released.lock().unwrap_or_else(|p| p.into_inner());
        if !released.contains(&id) {
            return Ok(false);
        }
        let pending: Vec<(i64, i64, Option<i64>, String)> = {
            let conn = self.db.conn();
            let rows = conn
                .prepare(
                    "SELECT m.id, m.event_id, j.session_id, m.path FROM media m JOIN media_jobs j ON j.id = m.job_id
                     WHERE m.job_id=?1 AND m.upload_id IS NULL AND m.event_id IS NOT NULL",
                )?
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<_, _>>()?;
            rows
        };
        let mut queued = false;
        for (media_id, event_id, session_id, path) in pending {
            if let Some(upload_id) = self.uploader.enqueue_session_video(event_id, &path, session_id) {
                self.db.conn().execute("UPDATE media SET upload_id=?2 WHERE id=?1", params![media_id, upload_id])?;
                queued = true;
            }
        }
        Ok(queued)
    }

    /// Removes a session video the worker has not picked up yet.
    fn take_session(&self, id: i64) -> Option<SessionRecorder> {
        let mut sessions = self.sessions();
        if let Some((_, recorder)) = sessions.live.take_if(|(live, _)| *live == id) {
            self.source.tap_session(None);
            return Some(recorder);
        }
        sessions.finishing.remove(&id)
    }

    fn discard_session(&self, id: i64, recorder: SessionRecorder, state: JobState, reason: Option<&str>) -> Result<(), MediaError> {
        recorder.abort();
        let _ = std::fs::remove_dir_all(self.job_tmp(id));
        self.db.conn().execute(
            "UPDATE media_jobs SET state=?2, phase=NULL, pid=NULL, last_error=?3, finished_at=?4, updated_at=datetime('now') WHERE id=?1",
            params![id, state.as_str(), reason, self.clock.now_ms()],
        )?;
        self.emit_job(id);
        Ok(())
    }

    /// App exit: no ffmpeg process or scratch file of a session video may outlive the app.
    pub fn shutdown_sessions(&self) {
        let ids: Vec<i64> = {
            let sessions = self.sessions();
            sessions.live.iter().map(|(id, _)| *id).chain(sessions.finishing.keys().copied()).collect()
        };
        for id in ids {
            if let Some(recorder) = self.take_session(id)
                && let Err(e) = self.discard_session(id, recorder, JobState::Failed, Some("interrupted: the app was closed"))
            {
                eprintln!("could not discard session video {id}: {e}");
            }
        }
    }

    fn run_session(&self, id: i64, spec: &JobSpec, tmp: &Path, cancel: &AtomicBool) -> Result<Vec<Produced>, MediaError> {
        let recorder = self.sessions().finishing.remove(&id);
        let Some(recorder) = recorder else {
            let cancelled = cancel.load(Ordering::SeqCst) || self.get(id)?.state == JobState::Cancelled;
            return Err(if cancelled { MediaError::Cancelled } else { MediaError::Encoder("the session recording was interrupted".into()) });
        };
        self.set_phase(id, "processing");
        let mut rec = recorder.wait();
        if let Some(e) = rec.error.take() {
            if let Some(mut p) = rec.proc.take() {
                p.kill();
            }
            return Err(e);
        }
        let Some(mut proc) = rec.proc.take() else {
            return Err(MediaError::Encoder("no frames were recorded".into()));
        };
        let duration_ms = u64::from(rec.frames) * 1000 / u64::from(SESSION_FPS);
        let waited = self.wait_proc(id, proc.as_mut(), self.timeout(spec), cancel, duration_ms);
        self.set_pid(id, None);
        waited?;
        let (width, height) = session::output_size(&spec.settings, rec.size.0, rec.size.1);
        Ok(vec![Produced { kind: "video", path: tmp.join(SESSION_FILE), width, height, duration_ms }])
    }

    pub fn get(&self, id: i64) -> Result<MediaJob, MediaError> {
        let mut job = self
            .db
            .conn()
            .query_row(&format!("SELECT {JOB_COLS} FROM media_jobs WHERE id=?1"), [id], job_from_row)
            .optional()?
            .ok_or(MediaError::NotFound(id))?;
        job.outputs = self.outputs_of(id)?;
        Ok(job)
    }

    pub fn list(&self, limit: u32) -> Result<Vec<MediaJob>, MediaError> {
        let mut jobs: Vec<MediaJob> = {
            let conn = self.db.conn();
            let mut stmt = conn.prepare(&format!("SELECT {JOB_COLS} FROM media_jobs ORDER BY id DESC LIMIT ?1"))?;
            let rows = stmt.query_map([limit], job_from_row)?;
            rows.collect::<Result<_, _>>()?
        };
        for j in &mut jobs {
            j.outputs = self.outputs_of(j.id)?;
        }
        Ok(jobs)
    }

    fn outputs_of(&self, job_id: i64) -> Result<Vec<MediaOutput>, MediaError> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare("SELECT id, kind, path, width, height, size, duration_ms, upload_id FROM media WHERE job_id=?1 ORDER BY id")?;
        let rows = stmt.query_map([job_id], |r| {
            let kind: String = r.get(1)?;
            Ok(MediaOutput {
                id: r.get(0)?,
                mime: mime_for_kind(&kind).into(),
                kind,
                path: r.get(2)?,
                width: r.get(3)?,
                height: r.get(4)?,
                size: r.get::<_, i64>(5)?.max(0) as u64,
                duration_ms: r.get::<_, i64>(6)?.max(0) as u64,
                upload_id: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Path of a registered output (the UI reads it to preview the clip).
    pub fn output_path(&self, media_id: i64) -> Result<String, MediaError> {
        self.db
            .conn()
            .query_row("SELECT path FROM media WHERE id=?1", [media_id], |r| r.get(0))
            .optional()?
            .ok_or(MediaError::NotFound(media_id))
    }

    // ---- operator / guest actions ----------------------------------------------------------------

    /// Queued jobs are cancelled at once; a running one is told to stop and its ffmpeg is killed.
    pub fn cancel(&self, id: i64) -> Result<MediaJob, MediaError> {
        if let Some(recorder) = self.take_session(id) {
            self.discard_session(id, recorder, JobState::Cancelled, None)?;
            return self.get(id);
        }
        let n = self.db.conn().execute(
            "UPDATE media_jobs SET state='cancelled', finished_at=?2, updated_at=datetime('now') WHERE id=?1 AND state='queued'",
            params![id, self.clock.now_ms()],
        )?;
        if n == 1 {
            self.emit_job(id);
            return self.get(id);
        }
        let active = self.active.lock().unwrap_or_else(|p| p.into_inner()).clone();
        match active {
            Some((aid, flag)) if aid == id => {
                flag.store(true, Ordering::SeqCst);
                self.get(id)
            }
            _ => {
                let job = self.get(id)?;
                Err(MediaError::InvalidState { id, state: job.state.as_str().into() })
            }
        }
    }

    /// A crash leaves jobs that can never finish (the guest is gone): kill orphan ffmpeg processes, fail the
    /// jobs, and delete scratch files.
    pub fn recover(&self) -> Result<usize, MediaError> {
        let stale: Vec<(i64, Option<i64>)> = {
            let conn = self.db.conn();
            let rows = conn
                .prepare("SELECT id, pid FROM media_jobs WHERE state IN ('queued', 'encoding')")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            rows
        };
        for (id, pid) in &stale {
            if let Some(pid) = pid.and_then(|p| u32::try_from(p).ok()) {
                self.killer.kill(pid);
            }
            self.db.conn().execute(
                "UPDATE media_jobs SET state='failed', phase=NULL, pid=NULL, last_error='interrupted by a restart', finished_at=?2, updated_at=datetime('now') WHERE id=?1",
                params![id, self.clock.now_ms()],
            )?;
        }
        // Scratch space is only ever needed by a running job, and none is running yet.
        let _ = std::fs::remove_dir_all(self.tmp_root());
        Ok(stale.len())
    }

    /// Deletes local files older than the retention window, except ones still waiting to be uploaded.
    pub fn purge_expired(&self) -> Result<usize, MediaError> {
        let days = settings::load(&self.db).retention_days;
        if days == 0 {
            return Ok(0);
        }
        let cutoff = self.clock.now_ms() - i64::from(days) * 86_400_000;
        let expired: Vec<(i64, String)> = {
            let conn = self.db.conn();
            let rows = conn
                .prepare(
                    "SELECT m.id, m.path FROM media m WHERE m.created_at < ?1
                       AND NOT EXISTS (SELECT 1 FROM uploads u WHERE u.file_path = m.path AND u.state IN ('queued','uploading','completing'))",
                )?
                .query_map([cutoff], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            rows
        };
        for (id, path) in &expired {
            let _ = std::fs::remove_file(path);
            self.db.conn().execute("DELETE FROM media WHERE id=?1", [id])?;
        }
        Ok(expired.len())
    }

    // ---- worker ----------------------------------------------------------------------------------

    pub fn notify(&self) {
        let (m, cv) = &self.wake;
        *m.lock().unwrap_or_else(|p| p.into_inner()) = true;
        cv.notify_all();
    }

    /// Runs the oldest queued job to completion.
    pub fn tick(&self) -> Result<TickOutcome, MediaError> {
        let next: Option<(i64, String, String)> = self
            .db
            .conn()
            .query_row("SELECT id, kind, spec FROM media_jobs WHERE state='queued' ORDER BY id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        let Some((id, kind, spec_json)) = next else { return Ok(TickOutcome::Idle) };
        let started = Instant::now();
        let claimed = self.db.conn().execute(
            "UPDATE media_jobs SET state='encoding', phase=CASE kind WHEN 'session' THEN 'processing' ELSE 'recording' END, progress=0, started_at=?2, updated_at=datetime('now') WHERE id=?1 AND state='queued'",
            params![id, self.clock.now_ms()],
        )?;
        if claimed == 0 {
            return Ok(TickOutcome::Idle); // cancelled between the select and the claim
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *self.active.lock().unwrap_or_else(|p| p.into_inner()) = Some((id, cancel.clone()));
        self.emit_job(id);

        let result = match serde_json::from_str::<JobSpec>(&spec_json) {
            Ok(spec) => self.execute(id, ClipKind::parse(&kind), &spec, &cancel),
            Err(e) => Err(MediaError::Invalid(format!("corrupt job spec: {e}"))),
        };
        *self.active.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let _ = std::fs::remove_dir_all(self.job_tmp(id));
        let encode_ms = started.elapsed().as_millis() as i64;
        let now = self.clock.now_ms();
        let outcome = match result {
            Ok(()) => {
                self.db.conn().execute(
                    "UPDATE media_jobs SET state='done', phase=NULL, progress=100, pid=NULL, encode_ms=?2, finished_at=?3, updated_at=datetime('now') WHERE id=?1",
                    params![id, encode_ms, now],
                )?;
                TickOutcome::Done { job_id: id }
            }
            Err(MediaError::Cancelled) => {
                self.db.conn().execute(
                    "UPDATE media_jobs SET state='cancelled', phase=NULL, pid=NULL, finished_at=?2, updated_at=datetime('now') WHERE id=?1",
                    params![id, now],
                )?;
                TickOutcome::Cancelled { job_id: id }
            }
            Err(e) => {
                eprintln!("media job {id} failed: {e}");
                self.db.conn().execute(
                    "UPDATE media_jobs SET state='failed', phase=NULL, pid=NULL, last_error=?2, encode_ms=?3, finished_at=?4, updated_at=datetime('now') WHERE id=?1",
                    params![id, e.to_string(), encode_ms, now],
                )?;
                TickOutcome::Failed { job_id: id }
            }
        };
        self.emit_job(id);
        if let Err(e) = self.purge_expired() {
            eprintln!("media retention sweep failed: {e}");
        }
        Ok(outcome)
    }

    fn timeout(&self, spec: &JobSpec) -> Duration {
        self.config.timeout_override.unwrap_or_else(|| Duration::from_secs(u64::from(spec.settings.encode_timeout_seconds)))
    }

    fn set_pid(&self, id: i64, pid: Option<u32>) {
        let _ = self.db.conn().execute("UPDATE media_jobs SET pid=?2 WHERE id=?1", params![id, pid.map(i64::from)]);
    }

    fn set_phase(&self, id: i64, phase: &str) {
        let _ = self.db.conn().execute("UPDATE media_jobs SET phase=?2, progress=0 WHERE id=?1", params![id, phase]);
        self.emit_progress(id, phase, 0);
    }

    fn execute(&self, id: i64, kind: ClipKind, spec: &JobSpec, cancel: &Arc<AtomicBool>) -> Result<(), MediaError> {
        let tmp = self.job_tmp(id);
        std::fs::create_dir_all(&tmp)?;
        let produced = match kind {
            ClipKind::Video => self.run_video(id, spec, &tmp, cancel)?,
            ClipKind::Gif => self.run_gif(id, spec, &tmp, cancel)?,
            ClipKind::Boomerang => self.run_boomerang(id, spec, &tmp, cancel)?,
            ClipKind::Session => self.run_session(id, spec, &tmp, cancel)?,
        };
        self.register(id, kind, produced)
    }

    // ---- video: frames stream straight into ffmpeg's stdin ---------------------------------------

    fn run_video(&self, id: i64, spec: &JobSpec, tmp: &Path, cancel: &Arc<AtomicBool>) -> Result<Vec<Produced>, MediaError> {
        let st = &spec.settings;
        let out = tmp.join("clip.mp4");
        let fps = st.video_fps;
        let total = fps * spec.seconds;
        let db = self.db.clone();
        let sink = Arc::new(VideoSink {
            encoder: self.encoder.clone(),
            st: st.clone(),
            mirror: spec.mirror,
            seconds: spec.seconds,
            out: out.clone(),
            inner: Mutex::new(VideoInner { proc: None, size: None, error: None }),
            on_pid: Box::new(move |pid| {
                let _ = db.conn().execute("UPDATE media_jobs SET pid=?2 WHERE id=?1", params![id, pid.map(i64::from)]);
            }),
            progress: self.recording_progress(id, total),
        });
        let clip = ClipSpec { frames: total, fps, high_quality: false };
        let recorded = self.source.record(&clip, sink.clone(), cancel);
        let mut inner = sink.inner.lock().unwrap_or_else(|p| p.into_inner());
        let abort = |inner: &mut VideoInner| {
            if let Some(mut p) = inner.proc.take() {
                p.kill();
            }
        };
        if cancel.load(Ordering::SeqCst) {
            abort(&mut inner);
            return Err(MediaError::Cancelled);
        }
        if let Some(e) = inner.error.take() {
            abort(&mut inner);
            return Err(e);
        }
        let stats = match recorded {
            Ok(s) => s,
            Err(e) => {
                abort(&mut inner);
                return Err(e);
            }
        };
        let Some(mut proc) = inner.proc.take() else {
            return Err(MediaError::Encoder("no frames were recorded".into()));
        };
        let size = inner.size;
        drop(inner);
        proc.close_input();
        self.set_phase(id, "processing");
        let waited = self.wait_proc(id, proc.as_mut(), self.timeout(spec), cancel, u64::from(spec.seconds) * 1000);
        self.set_pid(id, None);
        waited?;
        let (w, h) = size.unwrap_or((stats.width, stats.height));
        let (ow, oh) = ffmpeg::capped_size(w, h, st.max_height * 16 / 9, st.max_height);
        Ok(vec![Produced { kind: "video", path: out, width: ow, height: oh, duration_ms: u64::from(spec.seconds) * 1000 }])
    }

    /// Waits for ffmpeg, mapping its progress to the "processing" ring; kills it on timeout / cancel.
    fn wait_proc(&self, id: i64, proc: &mut dyn EncodeProc, timeout: Duration, cancel: &AtomicBool, expected_ms: u64) -> Result<(), MediaError> {
        let mut last = 0u32;
        let mut progress = |elapsed_ms: u64| {
            let percent = if expected_ms == 0 { 0 } else { (elapsed_ms * 100 / expected_ms).min(99) as u32 };
            if percent != last {
                last = percent;
                self.emit_progress(id, "processing", percent);
            }
        };
        proc.wait(timeout, cancel, &mut progress)
    }

    // ---- gif / boomerang: frames go to a scratch dir, ffmpeg reads the sequence ------------------

    fn record_frames(&self, id: i64, clip: &ClipSpec, tmp: &Path, cancel: &Arc<AtomicBool>) -> Result<ClipStats, MediaError> {
        let sink = Arc::new(FrameFilesSink { dir: tmp.to_path_buf(), next: Mutex::new(1), progress: self.recording_progress(id, clip.frames) });
        let stats = self.source.record(clip, sink, cancel)?;
        if cancel.load(Ordering::SeqCst) {
            return Err(MediaError::Cancelled);
        }
        if stats.frames < 3 {
            return Err(MediaError::Encoder(format!("only {} frame(s) were recorded", stats.frames)));
        }
        Ok(stats)
    }

    /// Runs one ffmpeg invocation over the frame sequence and returns the output size.
    fn encode_once(&self, id: i64, args: Vec<String>, out: &Path, timeout: Duration, cancel: &AtomicBool, expected_ms: u64) -> Result<u64, MediaError> {
        let mut proc = self.encoder.spawn(args, false)?;
        self.set_pid(id, proc.pid());
        let waited = self.wait_proc(id, proc.as_mut(), timeout, cancel, expected_ms);
        self.set_pid(id, None);
        waited?;
        std::fs::metadata(out).map(|m| m.len()).map_err(|_| MediaError::Encoder("ffmpeg produced no output file".into()))
    }

    /// Encodes a GIF, retrying smaller until it fits the cap. `build` maps an attempt to ffmpeg arguments.
    /// Returns the final file and the attempt that produced it.
    #[allow(clippy::too_many_arguments)]
    fn gif_with_cap(
        &self,
        id: i64,
        spec: &JobSpec,
        tmp: &Path,
        start: Attempt,
        expected_ms: u64,
        cancel: &AtomicBool,
        build: &dyn Fn(Attempt, &Path) -> Vec<String>,
    ) -> Result<(PathBuf, Attempt), MediaError> {
        let max_bytes = u64::from(spec.settings.gif_max_mb) * MB;
        let mut cur = start;
        let mut n = 1u32;
        let mut best: Option<(PathBuf, Attempt)> = None;
        loop {
            let out = tmp.join(format!("gif_{n}.gif"));
            let size = self.encode_once(id, build(cur, &out), &out, self.timeout(spec), cancel, expected_ms)?;
            if let Some((prev, _)) = best.replace((out, cur)) {
                let _ = std::fs::remove_file(prev);
            }
            match sizecap::next_attempt(cur, size, max_bytes, n) {
                Some(next) => {
                    cur = next;
                    n += 1;
                }
                None => return best.ok_or_else(|| MediaError::Encoder("no gif produced".into())),
            }
        }
    }

    fn run_gif(&self, id: i64, spec: &JobSpec, tmp: &Path, cancel: &Arc<AtomicBool>) -> Result<Vec<Produced>, MediaError> {
        let st = &spec.settings;
        let clip = ClipSpec { frames: st.gif_fps * st.gif_seconds, fps: st.gif_fps, high_quality: st.high_quality };
        let stats = self.record_frames(id, &clip, tmp, cancel)?;
        self.set_phase(id, "processing");
        let (in_fps, mirror, loop_count) = (st.gif_fps, spec.mirror, st.gif_loop);
        let width = st.gif_width.min(stats.width) & !1;
        let (path, used) =
            self.gif_with_cap(id, spec, tmp, Attempt { width, fps: st.gif_fps }, u64::from(st.gif_seconds) * 1000, cancel, &|a, out| {
                ffmpeg::build_gif_args(tmp, &GifParams { in_fps, fps: a.fps, width: a.width, loop_count, mirror }, out)
            })?;
        Ok(vec![Produced {
            kind: "gif",
            path,
            width: used.width,
            height: scaled_height(stats.width, stats.height, used.width),
            duration_ms: u64::from(st.gif_seconds) * 1000,
        }])
    }

    fn run_boomerang(&self, id: i64, spec: &JobSpec, tmp: &Path, cancel: &Arc<AtomicBool>) -> Result<Vec<Produced>, MediaError> {
        let st = &spec.settings;
        let clip = ClipSpec { frames: st.boomerang_frames, fps: st.boomerang_fps, high_quality: st.high_quality };
        let stats = self.record_frames(id, &clip, tmp, cancel)?;
        self.set_phase(id, "processing");
        let frames = stats.frames.min(st.boomerang_frames);
        let width = st.boomerang_width.min(stats.width) & !1;
        let bp = BoomerangParams { frames, fps: st.boomerang_fps, width, crf: st.crf, preset: st.preset.clone(), mirror: spec.mirror };
        let play_ms = u64::from(frames * 2 - 2) * 1000 / u64::from(st.boomerang_fps);
        let mp4 = tmp.join("boomerang.mp4");
        self.encode_once(id, ffmpeg::build_boomerang_mp4_args(tmp, &bp, &mp4), &mp4, self.timeout(spec), cancel, play_ms)?;
        let mut out = vec![Produced { kind: "video", path: mp4, width, height: scaled_height(stats.width, stats.height, width) & !1, duration_ms: play_ms }];
        if st.boomerang_also_gif {
            let gif_width = st.gif_width.min(width) & !1;
            let (path, used) = self.gif_with_cap(id, spec, tmp, Attempt { width: gif_width, fps: st.boomerang_fps }, play_ms, cancel, &|a, o| {
                let gp = GifParams { in_fps: st.boomerang_fps, fps: a.fps, width: a.width, loop_count: st.gif_loop, mirror: spec.mirror };
                ffmpeg::build_boomerang_gif_args(tmp, &bp, &gp, o)
            })?;
            out.push(Produced { kind: "gif", path, width: used.width, height: scaled_height(stats.width, stats.height, used.width), duration_ms: play_ms });
        }
        Ok(out)
    }

    // ---- result ----------------------------------------------------------------------------------

    /// Moves outputs into their final place, registers them and hands them to the upload queue. A session video
    /// waits there until the guest accepts it.
    fn register(&self, id: i64, kind: ClipKind, produced: Vec<Produced>) -> Result<(), MediaError> {
        let (event_id, session_id): (Option<i64>, Option<i64>) =
            self.db.conn().query_row("SELECT event_id, session_id FROM media_jobs WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let dir = self.config.media_dir.join(match event_id {
            Some(e) => format!("event_{e}"),
            None => "no_event".into(),
        });
        std::fs::create_dir_all(&dir)?;
        for p in produced {
            let ext = if p.kind == "gif" { "gif" } else { "mp4" };
            let final_path = dir.join(format!("{}_{id}.{ext}", kind.as_str()));
            move_file(&p.path, &final_path)?;
            let size = std::fs::metadata(&final_path)?.len();
            let path_str = final_path.to_string_lossy().into_owned();
            let media_id = {
                let conn = self.db.conn();
                conn.execute(
                    "INSERT INTO media (event_id, job_id, kind, path, width, height, duration_ms, size, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![event_id, id, p.kind, path_str, p.width, p.height, p.duration_ms as i64, size as i64, self.clock.now_ms()],
                )?;
                conn.last_insert_rowid()
            };
            if let Some(ev) = event_id
                && kind != ClipKind::Session
            {
                let upload_kind = if p.kind == "gif" { UploadKind::Gif } else { UploadKind::Video };
                if let Some(upload_id) = self.uploader.enqueue(ev, upload_kind, &path_str, session_id) {
                    self.db.conn().execute("UPDATE media SET upload_id=?2 WHERE id=?1", params![media_id, upload_id])?;
                }
            }
        }
        if kind == ClipKind::Session {
            self.upload_released(id)?;
        }
        Ok(())
    }
}

fn move_file(from: &Path, to: &Path) -> Result<(), MediaError> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

fn scaled_height(w: u32, h: u32, target_w: u32) -> u32 {
    if w == 0 { h } else { (u64::from(h) * u64::from(target_w) / u64::from(w)) as u32 }
}

struct Produced {
    kind: &'static str,
    path: PathBuf,
    width: u32,
    height: u32,
    duration_ms: u64,
}

// ---- sinks -----------------------------------------------------------------------------------------

struct VideoInner {
    proc: Option<Box<dyn EncodeProc>>,
    size: Option<(u32, u32)>,
    error: Option<MediaError>,
}

/// Starts ffmpeg when the first frame shows the real frame size, then streams raw RGB into its stdin.
struct VideoSink {
    encoder: Arc<dyn MediaEncoder>,
    st: MediaSettings,
    mirror: bool,
    seconds: u32,
    out: PathBuf,
    inner: Mutex<VideoInner>,
    on_pid: Box<dyn Fn(Option<u32>) + Send + Sync>,
    progress: Arc<RecordProgress>,
}

impl ClipSink for VideoSink {
    fn push(&self, frame: &Frame) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if inner.proc.is_none() {
            let params = VideoParams {
                in_width: frame.width,
                in_height: frame.height,
                fps: self.st.video_fps,
                crf: self.st.crf,
                preset: self.st.preset.clone(),
                max_width: self.st.max_height * 16 / 9,
                max_height: self.st.max_height,
                mirror: self.mirror,
                slow_motion: Some(self.st.slow_motion).filter(|s| *s > 1.0),
                overlay: self.st.overlay_opt(),
                audio_device: self.st.audio_device_opt(),
                seconds: self.seconds,
            };
            match self.encoder.spawn(ffmpeg::build_video_args(&params, &self.out), true) {
                Ok(p) => {
                    (self.on_pid)(p.pid());
                    inner.proc = Some(p);
                    inner.size = Some((frame.width, frame.height));
                }
                Err(e) => {
                    let msg = e.to_string();
                    inner.error = Some(e);
                    return Err(msg);
                }
            }
        }
        if let Some(Err(e)) = inner.proc.as_mut().map(|p| p.write_frame(&frame.rgb)) {
            let msg = e.to_string();
            inner.error = Some(e);
            return Err(msg);
        }
        drop(inner);
        self.progress.frame();
        Ok(())
    }
}

/// Writes every frame as a numbered JPEG so ffmpeg can read the sequence (and be re-run by the size-cap loop).
struct FrameFilesSink {
    dir: PathBuf,
    next: Mutex<u32>,
    progress: Arc<RecordProgress>,
}

impl ClipSink for FrameFilesSink {
    fn push(&self, frame: &Frame) -> Result<(), String> {
        let jpeg = encode_jpeg(frame, FRAME_JPEG_QUALITY).map_err(|e| e.to_string())?;
        let n = {
            let mut next = self.next.lock().unwrap_or_else(|p| p.into_inner());
            let n = *next;
            *next += 1;
            n
        };
        std::fs::write(self.dir.join(FRAME_PATTERN.replace("%04d", &format!("{n:04}"))), jpeg).map_err(|e| e.to_string())?;
        self.progress.frame();
        Ok(())
    }
}

// ---- worker thread -----------------------------------------------------------------------------------

pub struct MediaWorker {
    stop: Arc<AtomicBool>,
    queue: Arc<MediaQueue>,
    handle: Option<JoinHandle<()>>,
}

impl MediaWorker {
    pub fn spawn(queue: Arc<MediaQueue>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (stop, queue) = (stop.clone(), queue.clone());
            std::thread::Builder::new()
                .name("media-worker".into())
                .spawn(move || worker_loop(&queue, &stop))
                .expect("spawn media worker")
        };
        Self { stop, queue, handle: Some(handle) }
    }
}

impl Drop for MediaWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.queue.notify();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn worker_loop(queue: &MediaQueue, stop: &AtomicBool) {
    while !stop.load(Ordering::SeqCst) {
        match queue.tick() {
            Ok(TickOutcome::Idle) => {}
            Ok(_) => continue,
            Err(e) => eprintln!("media worker: {e}"),
        }
        let (m, cv) = &queue.wake;
        let guard = m.lock().unwrap_or_else(|p| p.into_inner());
        let (mut woken, _) = cv.wait_timeout_while(guard, Duration::from_millis(queue.config.poll_ms), |w| !*w).unwrap_or_else(|p| p.into_inner());
        *woken = false;
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
