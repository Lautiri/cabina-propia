//! Persistent upload queue on the `uploads` table, drained by a single background worker.
//!
//! States: queued -> uploading -> completing -> done | failed | cancelled. Mirrors the print queue:
//! scheduling times are unix milliseconds from an injectable [`Clock`], so backoff is testable without
//! sleeping. Progress (`session_uri`, `bytes_sent`) is persisted after every chunk so a transfer resumes
//! after a crash or restart. Going offline never consumes attempts: the queue just probes again later.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use rusqlite::{params, OptionalExtension, Row};
use serde::Serialize;

use super::qr::share_qr_svg;
use super::reader::FileReader;
use super::resumable::{self, Transfer};
use super::{CreateUploadRequest, EventFolderRequest, FolderRef, UploadApi, UploadApiProvider, UploadError, UploadKind};
use crate::db::{Db, DbError};
use crate::events::service::{EventError, EventService};
use crate::printing::queue::Clock;

pub const SETTING_CHUNK_BYTES: &str = "uploads.chunk_bytes";

#[derive(Debug, Clone)]
pub struct UploadConfig {
    pub max_attempts: u32,
    pub backoff_base_ms: i64,
    pub backoff_max_ms: i64,
    /// While offline (or unauthorized / unconfigured) the queue probes again after this long.
    pub offline_probe_ms: i64,
    /// Worker wake-up period when nothing else wakes it.
    pub poll_ms: u64,
    /// Randomize backoff in [50%, 100%] so booths do not retry in lockstep.
    pub jitter: bool,
    /// Fresh sessions allowed within one run after Google reports the old one expired.
    pub max_session_restarts: u32,
    /// Minimum gap between attempts to create the active event's folder from the worker.
    pub folder_retry_ms: i64,
}

impl Default for UploadConfig {
    fn default() -> Self {
        Self {
            max_attempts: 8,
            backoff_base_ms: 5_000,
            backoff_max_ms: 5 * 60_000,
            offline_probe_ms: 15_000,
            poll_ms: 5_000,
            jitter: true,
            max_session_restarts: 3,
            folder_retry_ms: 60_000,
        }
    }
}

impl UploadConfig {
    /// base * 2^(n-1) capped at the max; `rand` (0..=255) scales it into [50%, 100%] when jitter is on.
    pub fn backoff_ms(&self, attempts: u32, rand: u8) -> i64 {
        let exp = attempts.saturating_sub(1).min(32);
        let raw = self.backoff_base_ms.saturating_mul(1i64 << exp).min(self.backoff_max_ms);
        if self.jitter { raw * (255 + i64::from(rand)) / 510 } else { raw }
    }

    fn backoff_random(&self, attempts: u32) -> i64 {
        let mut b = [0u8; 1];
        let _ = getrandom::fill(&mut b);
        self.backoff_ms(attempts, b[0])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Uploading,
    Completing,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    fn parse(s: &str) -> JobState {
        match s {
            "uploading" => JobState::Uploading,
            "completing" => JobState::Completing,
            "done" => JobState::Done,
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            _ => JobState::Queued,
        }
    }
}

/// What the UI sees of a job (never the session URI: it is a bearer capability).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadJob {
    pub id: i64,
    pub event_id: Option<i64>,
    pub composition_id: Option<i64>,
    pub kind: String,
    pub file_name: String,
    pub size: u64,
    pub bytes_sent: u64,
    pub state: JobState,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub next_attempt_at: Option<i64>,
    pub share_url: Option<String>,
    pub enqueued_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadCounts {
    /// queued + uploading + completing
    pub pending: u32,
    pub done: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum UploadEvent {
    Job { job: UploadJob },
    /// The share link of a composition is ready; the QR is already rendered.
    /// `covers_session`: the code leads to every file of the guest session, not just this one.
    Share { composition_id: i64, share_url: String, qr_svg: String, covers_session: bool },
    /// Connectivity as seen by the worker.
    Online { online: bool },
    Counts { counts: UploadCounts },
}

pub trait UploadListener: Send + Sync {
    /// Returning `false` means the receiver is gone and should be dropped.
    fn on_event(&self, event: &UploadEvent) -> bool;
}

#[derive(Debug, thiserror::Error)]
pub enum QueueError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("db error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Event(#[from] EventError),
    #[error(transparent)]
    Upload(#[from] UploadError),
    #[error("upload {0} not found")]
    NotFound(i64),
    #[error("cannot read {path}: {reason}")]
    File { path: String, reason: String },
    #[error("upload {id} is {state:?} and cannot {action}")]
    InvalidState { id: i64, state: JobState, action: &'static str },
}

#[derive(Debug, Clone)]
pub struct NewUpload {
    pub event_id: i64,
    pub kind: UploadKind,
    pub file_path: String,
    pub composition_id: Option<i64>,
    pub capture_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnqueueResult {
    pub job: UploadJob,
    /// True when the same file (sha256) was already queued/uploaded for this event.
    pub deduplicated: bool,
}

/// Share link status of one composition, for the guest Thanks screen.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareStatus {
    pub state: JobState,
    pub share_url: Option<String>,
    pub qr_svg: Option<String>,
    /// The link and code cover the whole guest session, not just this file.
    pub covers_session: bool,
}

/// The session-wide link wins over the file's own.
fn share_status_from_row(r: &Row<'_>) -> rusqlite::Result<(String, Option<String>, Option<String>)> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
}

fn to_share_status((state, file_url, session_url): (String, Option<String>, Option<String>)) -> ShareStatus {
    let covers_session = session_url.is_some();
    let share_url = session_url.or(file_url);
    let qr_svg = share_url.as_deref().and_then(|u| share_qr_svg(u).ok());
    ShareStatus { state: JobState::parse(&state), share_url, qr_svg, covers_session }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TickOutcome {
    Idle,
    /// No connection; nothing consumed. Probes again in `retry_in_ms`.
    Offline { retry_in_ms: i64 },
    /// Needs the operator (bad key / not configured).
    Blocked { reason: String },
    Done { job_id: i64 },
    WillRetry { job_id: i64, attempt: u32, at_ms: i64 },
    Failed { job_id: i64 },
    Cancelled { job_id: i64 },
}

const JOB_COLS: &str =
    "id, event_id, composition_id, kind, file_name, size, bytes_sent, state, attempts, last_error, next_attempt_at, share_url, enqueued_at";

fn job_from_row(r: &Row<'_>) -> rusqlite::Result<UploadJob> {
    Ok(UploadJob {
        id: r.get(0)?,
        event_id: r.get(1)?,
        composition_id: r.get(2)?,
        kind: r.get(3)?,
        file_name: r.get(4)?,
        size: r.get::<_, i64>(5)?.max(0) as u64,
        bytes_sent: r.get::<_, i64>(6)?.max(0) as u64,
        state: JobState::parse(&r.get::<_, String>(7)?),
        attempts: r.get(8)?,
        last_error: r.get(9)?,
        next_attempt_at: r.get(10)?,
        share_url: r.get(11)?,
        enqueued_at: r.get(12)?,
    })
}

/// The parts of a row only the worker needs.
struct Private {
    file_path: String,
    mime_type: String,
    sha256: Option<String>,
    session_uri: Option<String>,
    upload_id: Option<String>,
    drive_file_id: Option<String>,
    session_key: Option<String>,
}

fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        _ => "application/octet-stream",
    }
}

fn db_err(e: impl std::fmt::Display) -> UploadError {
    UploadError::Transient(format!("db error: {e}"))
}

fn to_upload_err(e: QueueError) -> UploadError {
    match e {
        QueueError::Upload(u) => u,
        other => UploadError::Transient(other.to_string()),
    }
}

pub struct UploadQueue {
    db: Db,
    events: Arc<EventService>,
    provider: Arc<dyn UploadApiProvider>,
    reader: Arc<dyn FileReader>,
    clock: Arc<dyn Clock>,
    config: UploadConfig,
    listener: Mutex<Option<Arc<dyn UploadListener>>>,
    /// Unix ms before which the worker does not probe (offline / blocked).
    paused_until: AtomicI64,
    blocked: Mutex<Option<String>>,
    online: AtomicBool,
    last_folder_try: AtomicI64,
    wake: (Mutex<bool>, Condvar),
}

impl UploadQueue {
    pub fn new(
        db: Db,
        events: Arc<EventService>,
        provider: Arc<dyn UploadApiProvider>,
        reader: Arc<dyn FileReader>,
        clock: Arc<dyn Clock>,
        config: UploadConfig,
    ) -> Self {
        Self {
            db,
            events,
            provider,
            reader,
            clock,
            config,
            listener: Mutex::new(None),
            paused_until: AtomicI64::new(0),
            blocked: Mutex::new(None),
            online: AtomicBool::new(true),
            last_folder_try: AtomicI64::new(i64::MIN),
            wake: (Mutex::new(false), Condvar::new()),
        }
    }

    pub fn set_listener(&self, listener: Arc<dyn UploadListener>) {
        *self.listener.lock().unwrap_or_else(|p| p.into_inner()) = Some(listener);
    }

    /// Never called with the database lock held: listeners may call back into the queue.
    fn emit(&self, event: UploadEvent) {
        let listener = self.listener.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(l) = listener {
            if !l.on_event(&event) {
                *self.listener.lock().unwrap_or_else(|p| p.into_inner()) = None;
            }
        }
    }

    fn emit_progress(&self, id: i64) {
        if let Ok(job) = self.get(id) {
            self.emit(UploadEvent::Job { job });
        }
    }

    fn emit_transition(&self, id: i64) {
        self.emit_progress(id);
        if let Ok(counts) = self.counts() {
            self.emit(UploadEvent::Counts { counts });
        }
    }

    // ---- enqueueing ------------------------------------------------------------------------------

    pub fn enqueue(&self, new: &NewUpload) -> Result<EnqueueResult, QueueError> {
        self.enqueue_in(new, self.recorded_session(new)?)
    }

    /// The guest session stored on the composition or capture being uploaded.
    fn recorded_session(&self, new: &NewUpload) -> Result<Option<i64>, QueueError> {
        let (sql, id) = match (new.composition_id, new.capture_id) {
            (Some(id), _) => ("SELECT session_id FROM compositions WHERE id=?1", id),
            (None, Some(id)) => ("SELECT session_id FROM captures WHERE id=?1", id),
            (None, None) => return Ok(None),
        };
        Ok(self.db.conn().query_row(sql, [id], |r| r.get::<_, Option<i64>>(0)).optional()?.flatten())
    }

    fn enqueue_in(&self, new: &NewUpload, session_id: Option<i64>) -> Result<EnqueueResult, QueueError> {
        // Unique across booths (the event key is random) and stable across retries (persisted on the row).
        let session_key = match session_id {
            Some(s) => Some(format!("{}-s{s}", self.events.drive_event_key(new.event_id)?)),
            None => None,
        };
        let file_err = |e: std::io::Error| QueueError::File { path: new.file_path.clone(), reason: e.to_string() };
        let size = self.reader.size(&new.file_path).map_err(file_err)?;
        let sha = self.reader.sha256(&new.file_path).map_err(file_err)?;
        let file_name = new.file_path.rsplit(['/', '\\']).next().unwrap_or(&new.file_path).to_string();
        let now = self.clock.now_ms();
        let (id, deduplicated) = {
            let conn = self.db.conn();
            let existing: Option<i64> = conn
                .query_row(
                    "SELECT id FROM uploads WHERE event_id=?1 AND sha256=?2 AND state NOT IN ('failed','cancelled') ORDER BY id LIMIT 1",
                    params![new.event_id, sha],
                    |r| r.get(0),
                )
                .optional()?;
            match existing {
                Some(id) => (id, true),
                None => {
                    conn.execute(
                        "INSERT INTO uploads (event_id, composition_id, capture_id, kind, file_path, file_name, mime_type, size, sha256, state, enqueued_at, session_key)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'queued', ?10, ?11)",
                        params![new.event_id, new.composition_id, new.capture_id, new.kind.as_str(), new.file_path, file_name, mime_for(&new.file_path), size as i64, sha, now, session_key],
                    )?;
                    (conn.last_insert_rowid(), false)
                }
            }
        };
        let job = self.get(id)?;
        if !deduplicated {
            self.emit_transition(id);
            self.notify();
        }
        Ok(EnqueueResult { job, deduplicated })
    }

    /// Whether this booth can talk to the platform at all (otherwise nothing is enqueued automatically).
    fn configured(&self) -> bool {
        !matches!(self.provider.api(), Err(UploadError::NotConfigured))
    }

    /// Enqueues a finished strip when its event's policy wants it. `Ok(None)` = not wanted.
    pub fn auto_enqueue_strip(&self, composition_id: i64) -> Result<Option<EnqueueResult>, QueueError> {
        let row: Option<(Option<i64>, String)> = self
            .db
            .conn()
            .query_row("SELECT event_id, path FROM compositions WHERE id=?1", [composition_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((Some(event_id), path)) = row else { return Ok(None) };
        let Ok(ev) = self.events.get(event_id) else { return Ok(None) };
        if !ev.overrides.upload_policy().strips || !self.configured() {
            return Ok(None);
        }
        let new = NewUpload { event_id, kind: UploadKind::Strip, file_path: path, composition_id: Some(composition_id), capture_id: None };
        self.enqueue(&new).map(Some)
    }

    /// Enqueues a raw capture when the event's policy wants raw photos.
    pub fn auto_enqueue_capture(&self, capture_id: i64) -> Result<Option<EnqueueResult>, QueueError> {
        let row: Option<(Option<i64>, String)> = self
            .db
            .conn()
            .query_row("SELECT event_id, path FROM captures WHERE id=?1", [capture_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((Some(event_id), path)) = row else { return Ok(None) };
        let Ok(ev) = self.events.get(event_id) else { return Ok(None) };
        if !ev.overrides.upload_policy().raw_photos || !self.configured() {
            return Ok(None);
        }
        let new = NewUpload { event_id, kind: UploadKind::Photo, file_path: path, composition_id: None, capture_id: Some(capture_id) };
        self.enqueue(&new).map(Some)
    }

    /// Enqueues a finished video / GIF when the event's policy wants media. `Ok(None)` = not wanted.
    pub fn auto_enqueue_media(&self, event_id: i64, kind: UploadKind, path: &str, session_id: Option<i64>) -> Result<Option<EnqueueResult>, QueueError> {
        let Ok(ev) = self.events.get(event_id) else { return Ok(None) };
        if !ev.overrides.upload_policy().media || !self.configured() {
            return Ok(None);
        }
        let new = NewUpload { event_id, kind, file_path: path.to_string(), composition_id: None, capture_id: None };
        self.enqueue_in(&new, session_id).map(Some)
    }

    /// Enqueues the session video when the event's policy wants it (its own switch, on by default).
    pub fn auto_enqueue_session_video(&self, event_id: i64, path: &str, session_id: Option<i64>) -> Result<Option<EnqueueResult>, QueueError> {
        let Ok(ev) = self.events.get(event_id) else { return Ok(None) };
        if !ev.overrides.upload_policy().session_video || !self.configured() {
            return Ok(None);
        }
        let new = NewUpload { event_id, kind: UploadKind::Video, file_path: path.to_string(), composition_id: None, capture_id: None };
        self.enqueue_in(&new, session_id).map(Some)
    }

    // ---- reads -----------------------------------------------------------------------------------

    pub fn get(&self, id: i64) -> Result<UploadJob, QueueError> {
        self.db
            .conn()
            .query_row(&format!("SELECT {JOB_COLS} FROM uploads WHERE id=?1"), [id], job_from_row)
            .optional()?
            .ok_or(QueueError::NotFound(id))
    }

    /// Newest first.
    pub fn list(&self, limit: u32) -> Result<Vec<UploadJob>, QueueError> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare(&format!("SELECT {JOB_COLS} FROM uploads ORDER BY id DESC LIMIT ?1"))?;
        let rows = stmt.query_map([limit], job_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn counts(&self) -> Result<UploadCounts, QueueError> {
        Ok(self.db.conn().query_row(
            "SELECT COALESCE(SUM(state IN ('queued','uploading','completing')), 0), COALESCE(SUM(state = 'done'), 0), COALESCE(SUM(state = 'failed'), 0) FROM uploads",
            [],
            |r| Ok(UploadCounts { pending: r.get(0)?, done: r.get(1)?, failed: r.get(2)? }),
        )?)
    }

    fn private(&self, id: i64) -> Result<Private, QueueError> {
        self.db
            .conn()
            .query_row("SELECT file_path, mime_type, sha256, session_uri, upload_id, drive_file_id, session_key FROM uploads WHERE id=?1", [id], |r| {
                Ok(Private { file_path: r.get(0)?, mime_type: r.get(1)?, sha256: r.get(2)?, session_uri: r.get(3)?, upload_id: r.get(4)?, drive_file_id: r.get(5)?, session_key: r.get(6)? })
            })
            .optional()?
            .ok_or(QueueError::NotFound(id))
    }

    /// Latest strip upload of a composition, with its QR once the share link exists.
    pub fn share_status(&self, composition_id: i64) -> Result<Option<ShareStatus>, QueueError> {
        let row = self
            .db
            .conn()
            .query_row(
                "SELECT state, share_url, session_share_url FROM uploads WHERE composition_id=?1 AND kind='strip' AND state != 'cancelled' ORDER BY id DESC LIMIT 1",
                [composition_id],
                share_status_from_row,
            )
            .optional()?;
        Ok(row.map(to_share_status))
    }

    /// Share link (and QR) of one upload, for clips that have no composition.
    pub fn share_status_of_upload(&self, upload_id: i64) -> Result<Option<ShareStatus>, QueueError> {
        let row = self
            .db
            .conn()
            .query_row("SELECT state, share_url, session_share_url FROM uploads WHERE id=?1 AND state != 'cancelled'", [upload_id], share_status_from_row)
            .optional()?;
        Ok(row.map(to_share_status))
    }

    // ---- operator actions ------------------------------------------------------------------------

    pub fn cancel(&self, id: i64) -> Result<UploadJob, QueueError> {
        let n = self.db.conn().execute(
            "UPDATE uploads SET state='cancelled', finished_at=datetime('now'), updated_at=datetime('now') WHERE id=?1 AND state IN ('queued','uploading')",
            [id],
        )?;
        if n == 0 {
            let job = self.get(id)?;
            return Err(QueueError::InvalidState { id, state: job.state, action: "be cancelled" });
        }
        self.emit_transition(id);
        self.get(id)
    }

    /// Failed or cancelled jobs go back to the queue; their session and progress are kept so they resume.
    pub fn retry(&self, id: i64) -> Result<UploadJob, QueueError> {
        let job = self.get(id)?;
        if !matches!(job.state, JobState::Failed | JobState::Cancelled) {
            return Err(QueueError::InvalidState { id, state: job.state, action: "be retried" });
        }
        self.db.conn().execute(
            "UPDATE uploads SET state='queued', attempts=0, last_error=NULL, next_attempt_at=NULL, finished_at=NULL, enqueued_at=?2, updated_at=datetime('now') WHERE id=?1",
            params![id, self.clock.now_ms()],
        )?;
        self.emit_transition(id);
        self.notify();
        self.get(id)
    }

    /// Clears every backoff so queued jobs run on the next tick (e.g. the operator fixed the network).
    pub fn retry_now(&self) -> Result<(), QueueError> {
        self.db.conn().execute("UPDATE uploads SET next_attempt_at=NULL WHERE state='queued'", [])?;
        self.paused_until.store(0, Ordering::SeqCst);
        self.notify();
        Ok(())
    }

    /// Jobs interrupted by a crash go back to the queue keeping their progress.
    pub fn recover(&self) -> Result<usize, QueueError> {
        let ids: Vec<i64> = {
            let conn = self.db.conn();
            let ids = conn
                .prepare("SELECT id FROM uploads WHERE state IN ('uploading','completing')")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<i64>, _>>()?;
            conn.execute("UPDATE uploads SET state='queued', next_attempt_at=NULL, updated_at=datetime('now') WHERE state IN ('uploading','completing')", [])?;
            ids
        };
        for id in &ids {
            self.emit_transition(*id);
        }
        if !ids.is_empty() {
            self.notify();
        }
        Ok(ids.len())
    }

    // ---- Drive folder ----------------------------------------------------------------------------

    /// Creates (or reuses) the event's Drive folder and stores it on the event. Idempotent both locally
    /// (a stored folder short-circuits) and remotely (stable `eventId` key).
    pub async fn ensure_folder(&self, event_id: i64) -> Result<FolderRef, QueueError> {
        let ev = self.events.get(event_id)?;
        if let (Some(folder_id), Some(folder_url)) = (&ev.drive_folder_id, &ev.drive_folder_url) {
            return Ok(FolderRef { folder_id: folder_id.clone(), folder_url: folder_url.clone() });
        }
        let key = self.events.drive_event_key(event_id)?;
        let date = ev.starts_at.as_deref().map(|s| s.chars().take(10).collect::<String>()).unwrap_or_default();
        let api = self.provider.api()?;
        let req = EventFolderRequest { event_id: key, name: ev.name.clone(), client_name: ev.client_name.clone(), date };
        let folder = api.ensure_event_folder(&req).await?;
        self.events.set_drive_folder(event_id, &folder.folder_id, Some(&folder.folder_url))?;
        Ok(folder)
    }

    /// Ensures the folder of the active event when it lacks one. `Ok(None)` = nothing to do.
    pub async fn ensure_active_folder(&self) -> Result<Option<FolderRef>, QueueError> {
        let Some(ev) = self.events.active()? else { return Ok(None) };
        if ev.drive_folder_id.is_some() && ev.drive_folder_url.is_some() {
            return Ok(None);
        }
        Ok(Some(self.ensure_folder(ev.id).await?))
    }

    /// Worker hook: keeps trying (throttled) to create the active event's folder, e.g. after starting offline.
    pub async fn maintain_folder(&self) {
        let now = self.clock.now_ms();
        let last = self.last_folder_try.load(Ordering::SeqCst);
        if now.saturating_sub(last) < self.config.folder_retry_ms {
            return;
        }
        let missing = matches!(self.events.active(), Ok(Some(ev)) if ev.drive_folder_id.is_none() || ev.drive_folder_url.is_none());
        if !missing {
            return;
        }
        self.last_folder_try.store(now, Ordering::SeqCst);
        if let Err(e) = self.ensure_active_folder().await {
            eprintln!("upload worker: cannot create the Drive folder yet: {e}");
        }
    }

    // ---- the worker step -------------------------------------------------------------------------

    pub async fn tick(&self) -> Result<TickOutcome, QueueError> {
        let now = self.clock.now_ms();
        let paused = self.paused_until.load(Ordering::SeqCst);
        if now < paused {
            return Ok(match self.blocked.lock().unwrap_or_else(|p| p.into_inner()).clone() {
                Some(reason) => TickOutcome::Blocked { reason },
                None => TickOutcome::Offline { retry_in_ms: paused - now },
            });
        }
        let next: Option<i64> = self
            .db
            .conn()
            .query_row(
                "SELECT id FROM uploads WHERE state='queued' AND (next_attempt_at IS NULL OR next_attempt_at <= ?1)
                 ORDER BY (kind = 'strip') DESC, id LIMIT 1",
                [now],
                |r| r.get(0),
            )
            .optional()?;
        match next {
            Some(id) => self.run_job(id, now).await,
            None => Ok(TickOutcome::Idle),
        }
    }

    fn set_online(&self, online: bool) {
        if self.online.swap(online, Ordering::SeqCst) != online {
            self.emit(UploadEvent::Online { online });
        }
    }

    fn pause(&self, until: i64, blocked: Option<String>) {
        self.paused_until.store(until, Ordering::SeqCst);
        *self.blocked.lock().unwrap_or_else(|p| p.into_inner()) = blocked;
    }

    /// Puts a claimed job back in the queue. `refund` returns the attempt consumed by the claim.
    fn requeue(&self, id: i64, at: i64, error: &str, refund: bool) -> Result<(), QueueError> {
        self.db.conn().execute(
            "UPDATE uploads SET state='queued', next_attempt_at=?2, last_error=?3, attempts=MAX(attempts - ?4, 0), updated_at=datetime('now')
             WHERE id=?1 AND state IN ('uploading','completing')",
            params![id, at, error, i64::from(refund)],
        )?;
        Ok(())
    }

    fn fail(&self, id: i64, error: &str) -> Result<(), QueueError> {
        self.db.conn().execute(
            "UPDATE uploads SET state='failed', last_error=?2, finished_at=datetime('now'), updated_at=datetime('now') WHERE id=?1 AND state IN ('uploading','completing')",
            params![id, error],
        )?;
        Ok(())
    }

    async fn run_job(&self, id: i64, now: i64) -> Result<TickOutcome, QueueError> {
        let claimed = self.db.conn().execute(
            "UPDATE uploads SET state='uploading', attempts=attempts+1, next_attempt_at=NULL, updated_at=datetime('now') WHERE id=?1 AND state='queued'",
            [id],
        )?;
        if claimed == 0 {
            return Ok(TickOutcome::Idle);
        }
        self.emit_transition(id);
        let result = self.process(id).await;
        let attempts = self.get(id)?.attempts;
        let outcome = match result {
            Ok(()) => {
                self.set_online(true);
                self.pause(0, None);
                TickOutcome::Done { job_id: id }
            }
            Err(UploadError::Cancelled) => TickOutcome::Cancelled { job_id: id },
            Err(UploadError::Offline(msg)) => {
                let until = now + self.config.offline_probe_ms;
                self.requeue(id, until, &msg, true)?;
                self.pause(until, None);
                self.set_online(false);
                TickOutcome::Offline { retry_in_ms: self.config.offline_probe_ms }
            }
            Err(e @ (UploadError::NotConfigured | UploadError::Unauthorized(_))) => {
                let until = now + self.config.offline_probe_ms;
                self.requeue(id, until, &e.to_string(), true)?;
                self.pause(until, Some(e.to_string()));
                TickOutcome::Blocked { reason: e.to_string() }
            }
            Err(UploadError::RateLimited { retry_after, message }) => {
                let wait = i64::try_from(retry_after.as_millis()).unwrap_or(i64::MAX).max(self.config.backoff_random(attempts));
                let at = now.saturating_add(wait);
                self.requeue(id, at, &message, true)?;
                TickOutcome::WillRetry { job_id: id, attempt: attempts.saturating_sub(1), at_ms: at }
            }
            Err(UploadError::Permanent(msg)) => {
                self.fail(id, &msg)?;
                TickOutcome::Failed { job_id: id }
            }
            Err(e) => {
                let msg = e.to_string();
                if attempts >= self.config.max_attempts {
                    self.fail(id, &msg)?;
                    TickOutcome::Failed { job_id: id }
                } else {
                    let at = now + self.config.backoff_random(attempts);
                    self.requeue(id, at, &msg, false)?;
                    TickOutcome::WillRetry { job_id: id, attempt: attempts, at_ms: at }
                }
            }
        };
        if !matches!(outcome, TickOutcome::Done { .. }) {
            self.emit_transition(id);
        }
        Ok(outcome)
    }

    fn is_cancelled(&self, id: i64) -> bool {
        self.db
            .conn()
            .query_row("SELECT state FROM uploads WHERE id=?1", [id], |r| r.get::<_, String>(0))
            .map(|s| s != "uploading")
            .unwrap_or(true)
    }

    async fn process(&self, id: i64) -> Result<(), UploadError> {
        let job = self.get(id).map_err(to_upload_err)?;
        let private = self.private(id).map_err(to_upload_err)?;
        let event_id = job.event_id.ok_or_else(|| UploadError::Permanent("the upload has no event".into()))?;
        let drive_file_id = match private.drive_file_id.clone() {
            Some(file_id) => file_id,
            None => {
                // Local problems are decided before touching the network.
                let size = self.reader.size(&private.file_path).map_err(|e| UploadError::Permanent(format!("file missing: {e}")))?;
                if size == 0 {
                    return Err(UploadError::Permanent("file is empty".into()));
                }
                if size != job.size {
                    return Err(UploadError::Permanent("the file changed after it was queued".into()));
                }
                let api = self.provider.api()?;
                self.transfer(api.as_ref(), id, event_id, &job, &private).await?
            }
        };
        let moved = self
            .db
            .conn()
            .execute(
                "UPDATE uploads SET state='completing', drive_file_id=?2, bytes_sent=size, updated_at=datetime('now') WHERE id=?1 AND state='uploading'",
                params![id, drive_file_id],
            )
            .map_err(db_err)?;
        if moved == 0 {
            return Err(UploadError::Cancelled);
        }
        self.emit_progress(id);
        let upload_id = self
            .private(id)
            .map_err(to_upload_err)?
            .upload_id
            .ok_or_else(|| UploadError::Permanent("the upload has no remote id".into()))?;
        let api = self.provider.api()?;
        let share = api.complete(&upload_id, &drive_file_id).await?;
        let session_url = share.session_share_url.clone().filter(|u| !u.is_empty());
        let done = self
            .db
            .conn()
            .execute(
                "UPDATE uploads SET state='done', share_id=?2, share_url=?3, session_share_url=?4, last_error=NULL, next_attempt_at=NULL, finished_at=datetime('now'), updated_at=datetime('now')
                 WHERE id=?1 AND state='completing'",
                params![id, share.share_id, share.share_url, session_url],
            )
            .map_err(db_err)?;
        if done == 0 {
            return Err(UploadError::Cancelled);
        }
        self.emit_transition(id);
        if let Some(composition_id) = job.composition_id {
            let covers_session = session_url.is_some();
            let share_url = session_url.unwrap_or(share.share_url);
            if let Ok(qr_svg) = share_qr_svg(&share_url) {
                self.emit(UploadEvent::Share { composition_id, share_url, qr_svg, covers_session });
            }
        }
        Ok(())
    }

    /// Creates or resumes the Google session and pushes the bytes; returns the Drive file id.
    async fn transfer(&self, api: &dyn UploadApi, id: i64, event_id: i64, job: &UploadJob, private: &Private) -> Result<String, UploadError> {
        self.ensure_folder(event_id).await.map_err(to_upload_err)?;
        let key = self.events.drive_event_key(event_id).map_err(|e| UploadError::Transient(e.to_string()))?;
        let chunk = resumable::normalize_chunk(self.db.get_setting::<u64>(SETTING_CHUNK_BYTES).ok().flatten().unwrap_or(resumable::DEFAULT_CHUNK));
        let mut session: Option<(String, u64)> = private.session_uri.clone().map(|uri| (uri, job.bytes_sent));
        let mut restarts = 0;
        loop {
            let (session_uri, resuming, sent) = match session.take() {
                Some((uri, sent)) => (uri, true, sent),
                None => {
                    let req = CreateUploadRequest {
                        event_id: key.clone(),
                        file_name: job.file_name.clone(),
                        mime_type: private.mime_type.clone(),
                        size: job.size,
                        sha256: private.sha256.clone(),
                        kind: UploadKind::parse(&job.kind),
                        session_key: private.session_key.clone(),
                    };
                    let created = api.create_upload(&req).await?;
                    self.db
                        .conn()
                        .execute(
                            "UPDATE uploads SET upload_id=?2, session_uri=?3, bytes_sent=0, updated_at=datetime('now') WHERE id=?1",
                            params![id, created.upload_id, created.session_uri],
                        )
                        .map_err(db_err)?;
                    (created.session_uri, false, 0)
                }
            };
            let mut transfer = Transfer::new(job.size, chunk, sent);
            let mut progress = |sent: u64| {
                let _ = self.db.conn().execute(
                    "UPDATE uploads SET bytes_sent=?2, updated_at=datetime('now') WHERE id=?1 AND state='uploading'",
                    params![id, sent as i64],
                );
                self.emit_progress(id);
                !self.is_cancelled(id)
            };
            match resumable::run_transfer(api, self.reader.as_ref(), &private.file_path, &session_uri, &mut transfer, resuming, &mut progress).await {
                Err(UploadError::SessionExpired) => {
                    restarts += 1;
                    if restarts > self.config.max_session_restarts {
                        return Err(UploadError::Transient("the upload session kept expiring".into()));
                    }
                    self.db
                        .conn()
                        .execute("UPDATE uploads SET session_uri=NULL, upload_id=NULL, bytes_sent=0 WHERE id=?1", [id])
                        .map_err(db_err)?;
                }
                other => return other,
            }
        }
    }

    pub fn notify(&self) {
        let (m, cv) = &self.wake;
        *m.lock().unwrap_or_else(|p| p.into_inner()) = true;
        cv.notify_all();
    }

    pub fn is_online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }

    /// Milliseconds until something becomes due (a backoff ending or a pause lifting).
    fn next_due_in_ms(&self) -> Option<i64> {
        let now = self.clock.now_ms();
        let backoff: Option<i64> = self
            .db
            .conn()
            .query_row("SELECT MIN(next_attempt_at) FROM uploads WHERE state='queued' AND next_attempt_at IS NOT NULL", [], |r| r.get(0))
            .ok()
            .flatten();
        let paused = Some(self.paused_until.load(Ordering::SeqCst)).filter(|p| *p > now);
        [backoff, paused].into_iter().flatten().map(|t| (t - now).max(0)).min()
    }
}

pub struct UploadWorker {
    stop: Arc<AtomicBool>,
    queue: Arc<UploadQueue>,
    handle: Option<JoinHandle<()>>,
}

impl UploadWorker {
    pub fn spawn(queue: Arc<UploadQueue>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (stop, queue) = (stop.clone(), queue.clone());
            std::thread::Builder::new()
                .name("upload-worker".into())
                .spawn(move || worker_loop(&queue, &stop))
                .expect("spawn upload worker")
        };
        Self { stop, queue, handle: Some(handle) }
    }
}

impl Drop for UploadWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.queue.notify();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Own thread + single-threaded runtime: uploads never touch the UI or the print worker.
fn worker_loop(queue: &UploadQueue, stop: &AtomicBool) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("upload worker: cannot start runtime: {e}");
            return;
        }
    };
    while !stop.load(Ordering::SeqCst) {
        rt.block_on(queue.maintain_folder());
        match rt.block_on(queue.tick()) {
            Ok(TickOutcome::Done { .. } | TickOutcome::WillRetry { .. } | TickOutcome::Failed { .. } | TickOutcome::Cancelled { .. }) => continue,
            Ok(_) => {}
            Err(e) => eprintln!("upload worker: {e}"),
        }
        let mut wait = queue.config.poll_ms;
        if let Some(due) = queue.next_due_in_ms() {
            wait = wait.min(due.max(1) as u64);
        }
        let (m, cv) = &queue.wake;
        let guard = m.lock().unwrap_or_else(|p| p.into_inner());
        let (mut woken, _) = cv.wait_timeout_while(guard, std::time::Duration::from_millis(wait), |w| !*w).unwrap_or_else(|p| p.into_inner());
        *woken = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::model::{EventInput, EventOverrides, UploadOverrides};
    use crate::uploads::fake::{FakeDrive, Fault, MemReader};
    use crate::uploads::StaticUploadProvider;
    use std::time::Duration;

    const KIB: usize = 1024;

    struct ManualClock(AtomicI64);
    impl Clock for ManualClock {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    #[derive(Default)]
    struct Recorder(Mutex<Vec<UploadEvent>>);
    impl UploadListener for Recorder {
        fn on_event(&self, e: &UploadEvent) -> bool {
            self.0.lock().unwrap().push(e.clone());
            true
        }
    }

    struct NotConfigured;
    impl UploadApiProvider for NotConfigured {
        fn api(&self) -> Result<Arc<dyn UploadApi>, UploadError> {
            Err(UploadError::NotConfigured)
        }
    }

    /// Cancels a job the moment its first chunk is persisted.
    struct CancelAfterFirstChunk {
        queue: Mutex<Option<Arc<UploadQueue>>>,
        fired: AtomicBool,
    }
    impl UploadListener for CancelAfterFirstChunk {
        fn on_event(&self, e: &UploadEvent) -> bool {
            if let UploadEvent::Job { job } = e {
                if job.bytes_sent > 0 && job.state == JobState::Uploading && !self.fired.swap(true, Ordering::SeqCst) {
                    let q = self.queue.lock().unwrap().clone().unwrap();
                    q.cancel(job.id).unwrap();
                }
            }
            true
        }
    }

    struct Fx {
        db: Db,
        events: Arc<EventService>,
        api: FakeDrive,
        reader: MemReader,
        clock: Arc<ManualClock>,
        q: Arc<UploadQueue>,
        rec: Arc<Recorder>,
        config: UploadConfig,
    }

    fn cfg() -> UploadConfig {
        UploadConfig { jitter: false, ..UploadConfig::default() }
    }

    fn fx() -> Fx {
        fx_with(cfg())
    }

    fn fx_with(config: UploadConfig) -> Fx {
        let db = Db::open_in_memory().unwrap();
        let clock = Arc::new(ManualClock(AtomicI64::new(1_000_000)));
        let events = Arc::new(EventService::new(db.clone(), clock.clone()));
        let api = FakeDrive::new();
        let reader = MemReader::new();
        db.set_setting(SETTING_CHUNK_BYTES, &(256 * 1024_u64)).unwrap();
        let q = Arc::new(new_queue(&db, &events, Arc::new(StaticUploadProvider(Arc::new(api.clone()))), &reader, &clock, &config));
        let rec = Arc::new(Recorder::default());
        q.set_listener(rec.clone());
        Fx { db, events, api, reader, clock, q, rec, config }
    }

    fn new_queue(db: &Db, events: &Arc<EventService>, provider: Arc<dyn UploadApiProvider>, reader: &MemReader, clock: &Arc<ManualClock>, config: &UploadConfig) -> UploadQueue {
        UploadQueue::new(db.clone(), events.clone(), provider, Arc::new(reader.clone()), clock.clone(), config.clone())
    }

    fn bytes(len: usize, seed: u8) -> Vec<u8> {
        (0..len).map(|i| ((i % 251) as u8).wrapping_add(seed)).collect()
    }

    impl Fx {
        fn event_named(&self, name: &str, activate: bool) -> i64 {
            let ev = self.events.create(&EventInput { name: name.into(), client_name: "Ana".into(), layout_id: "l".into(), starts_at: Some("2026-05-01T20:00".into()), ..Default::default() }).unwrap();
            if activate {
                self.events.activate(ev.id).unwrap();
            }
            ev.id
        }
        fn event(&self) -> i64 {
            self.event_named("Boda", true)
        }
        fn composition(&self, event: Option<i64>, path: &str) -> i64 {
            let c = self.db.conn();
            c.execute(
                "INSERT INTO compositions (event_id, layout_id, capture_ids, options, path, preview_path, width, height) VALUES (?1,'l','[]','{}',?2,'pp',1,1)",
                params![event, path],
            )
            .unwrap();
            c.last_insert_rowid()
        }
        fn capture(&self, event: Option<i64>, path: &str) -> i64 {
            let c = self.db.conn();
            c.execute("INSERT INTO captures (event_id, path, width, height, kind) VALUES (?1,?2,1,1,'still')", params![event, path]).unwrap();
            c.last_insert_rowid()
        }
        /// Registers a file and returns the enqueue request for it.
        fn strip(&self, event: i64, path: &str, data: Vec<u8>) -> NewUpload {
            self.reader.put(path, data);
            NewUpload { event_id: event, kind: UploadKind::Strip, file_path: path.into(), composition_id: Some(self.composition(Some(event), path)), capture_id: None }
        }
        fn photo(&self, event: i64, path: &str, data: Vec<u8>) -> NewUpload {
            self.reader.put(path, data);
            NewUpload { event_id: event, kind: UploadKind::Photo, file_path: path.into(), composition_id: None, capture_id: None }
        }
        fn state_of(&self, id: i64) -> UploadJob {
            self.q.get(id).unwrap()
        }
        fn advance(&self, ms: i64) {
            self.clock.0.fetch_add(ms, Ordering::SeqCst);
        }
        fn now(&self) -> i64 {
            self.clock.0.load(Ordering::SeqCst)
        }
        fn events_seen(&self) -> Vec<UploadEvent> {
            self.rec.0.lock().unwrap().clone()
        }
    }

    // ---- guest sessions --------------------------------------------------------------------------

    impl Fx {
        fn session(&self, event: i64) -> i64 {
            self.db.conn().execute("INSERT INTO sessions (event_id, started_at) VALUES (?1, 1)", [event]).unwrap();
            self.db.conn().last_insert_rowid()
        }
        fn end_sessions(&self) {
            self.db.conn().execute("UPDATE sessions SET ended_at = 2", []).unwrap();
        }
        async fn drain(&self) {
            while matches!(self.q.tick().await.unwrap(), TickOutcome::Done { .. }) {}
        }
    }

    #[tokio::test]
    async fn every_file_of_one_guest_session_is_sent_with_the_same_session_key() {
        let f = fx();
        let ev = f.event();
        let sid = f.session(ev);
        let strip = f.composition(Some(ev), "s.jpg");
        f.db.conn().execute("UPDATE compositions SET session_id = ?1 WHERE id = ?2", params![sid, strip]).unwrap();
        let photo = f.capture(Some(ev), "p.jpg");
        f.db.conn().execute("UPDATE captures SET session_id = ?1 WHERE id = ?2", params![sid, photo]).unwrap();
        f.reader.put("s.jpg", bytes(100, 1));
        f.reader.put("p.jpg", bytes(100, 2));
        f.reader.put("v.mp4", bytes(100, 3));
        let mut overrides = f.events.get(ev).unwrap().overrides;
        overrides.upload.raw_photos = Some(true);
        f.events.update_overrides(ev, &serde_json::to_value(overrides).unwrap()).unwrap();
        f.q.auto_enqueue_capture(photo).unwrap().unwrap();
        f.end_sessions();
        f.q.auto_enqueue_strip(strip).unwrap().unwrap();
        f.q.auto_enqueue_session_video(ev, "v.mp4", Some(sid)).unwrap().unwrap();
        f.q.enqueue(&f.photo(ev, "loose.jpg", bytes(100, 4))).unwrap();
        f.drain().await;
        let key = format!("{}-s{sid}", f.events.drive_event_key(ev).unwrap());
        let mut sent: Vec<(String, Option<String>)> = f.api.created().into_iter().map(|r| (r.file_name, r.session_key)).collect();
        sent.sort();
        let want = |n: &str| (n.to_string(), Some(key.clone()));
        assert_eq!(sent, vec![("loose.jpg".to_string(), None), want("p.jpg"), want("s.jpg"), want("v.mp4")]);
        assert_eq!(f.api.created().iter().find(|r| r.file_name == "v.mp4").unwrap().kind, UploadKind::Video);
    }

    #[tokio::test]
    async fn a_file_without_a_recorded_session_never_borrows_the_open_one() {
        let f = fx();
        let ev = f.event();
        let mut overrides = f.events.get(ev).unwrap().overrides;
        overrides.upload.raw_photos = Some(true);
        overrides.upload.media = Some(true);
        f.events.update_overrides(ev, &serde_json::to_value(overrides).unwrap()).unwrap();
        // Guest A's files were stored without a session; guest B's session is the open one.
        let strip = f.composition(Some(ev), "s.jpg");
        let photo = f.capture(Some(ev), "p.jpg");
        f.session(ev);
        f.reader.put("s.jpg", bytes(100, 1));
        f.reader.put("p.jpg", bytes(100, 2));
        f.reader.put("v.mp4", bytes(100, 3));
        f.q.auto_enqueue_strip(strip).unwrap().unwrap();
        f.q.auto_enqueue_capture(photo).unwrap().unwrap();
        f.q.auto_enqueue_media(ev, UploadKind::Video, "v.mp4", None).unwrap().unwrap();
        f.drain().await;
        let keys: Vec<Option<String>> = f.api.created().into_iter().map(|r| r.session_key).collect();
        assert_eq!(keys, vec![None, None, None]);
    }

    #[test]
    fn the_session_video_follows_its_own_upload_policy_not_the_media_one() {
        let f = fx();
        let ev = f.event();
        f.reader.put("v.mp4", bytes(100, 3));
        assert!(f.q.auto_enqueue_media(ev, UploadKind::Video, "v.mp4", None).unwrap().is_none(), "clips are opt-in");
        assert!(f.q.auto_enqueue_session_video(ev, "v.mp4", None).unwrap().is_some(), "on by default");
        f.events.update_overrides(ev, &serde_json::json!({"upload": {"sessionVideo": false}})).unwrap();
        f.reader.put("w.mp4", bytes(100, 4));
        assert!(f.q.auto_enqueue_session_video(ev, "w.mp4", None).unwrap().is_none());
    }

    #[tokio::test]
    async fn a_session_link_from_the_server_replaces_the_file_link_in_the_qr() {
        let f = fx();
        let ev = f.event();
        f.api.set_session_share_url(Some("https://share.test/session/abc"));
        let job = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(100, 1))).unwrap().job;
        f.drain().await;
        let pushed = f.events_seen().into_iter().find_map(|e| match e {
            UploadEvent::Share { share_url, covers_session, .. } => Some((share_url, covers_session)),
            _ => None,
        });
        assert_eq!(pushed, Some(("https://share.test/session/abc".to_string(), true)));
        let status = f.q.share_status(job.composition_id.unwrap()).unwrap().unwrap();
        assert_eq!((status.share_url.as_deref(), status.covers_session), (Some("https://share.test/session/abc"), true));
        assert_eq!(f.q.share_status_of_upload(job.id).unwrap().unwrap(), status);
        assert_eq!(f.state_of(job.id).share_url.as_deref(), Some("https://share.test/s/up-1"), "the file link is kept");
    }

    #[tokio::test]
    async fn without_a_session_link_the_qr_covers_only_its_file() {
        let f = fx();
        let ev = f.event();
        f.api.set_session_share_url(Some(""));
        let job = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(100, 1))).unwrap().job;
        f.drain().await;
        let status = f.q.share_status(job.composition_id.unwrap()).unwrap().unwrap();
        assert_eq!((status.share_url.as_deref(), status.covers_session), (Some("https://share.test/s/up-1"), false));
    }

    // ---- backoff -------------------------------------------------------------------------------

    #[test]
    fn backoff_doubles_and_caps() {
        let c = cfg();
        assert_eq!([1, 2, 3, 4].map(|n| c.backoff_ms(n, 255)), [5_000, 10_000, 20_000, 40_000]);
        assert_eq!(c.backoff_ms(30, 255), c.backoff_max_ms);
    }

    #[test]
    fn jitter_scales_into_half_to_full() {
        let c = UploadConfig { jitter: true, ..UploadConfig::default() };
        assert_eq!(c.backoff_ms(1, 0), 2_500);
        assert_eq!(c.backoff_ms(1, 255), 5_000);
        let mid = c.backoff_ms(1, 128);
        assert!((2_500..=5_000).contains(&mid));
    }

    // ---- enqueue / dedupe ----------------------------------------------------------------------

    #[test]
    fn same_file_in_same_event_is_deduplicated_but_not_across_events() {
        let f = fx();
        let (a, b) = (f.event(), f.event_named("Otro", false));
        let first = f.q.enqueue(&f.strip(a, "s1.jpg", bytes(1000, 1))).unwrap();
        assert!(!first.deduplicated);
        let again = f.q.enqueue(&f.photo(a, "copy-of-s1.jpg", bytes(1000, 1))).unwrap();
        assert!(again.deduplicated, "same sha256 in the same event");
        assert_eq!(again.job.id, first.job.id);
        let other_event = f.q.enqueue(&f.photo(b, "s1b.jpg", bytes(1000, 1))).unwrap();
        assert!(!other_event.deduplicated);
        let different = f.q.enqueue(&f.photo(a, "s2.jpg", bytes(1000, 2))).unwrap();
        assert!(!different.deduplicated);
    }

    #[test]
    fn a_failed_or_cancelled_upload_does_not_block_re_enqueueing_the_same_file() {
        let f = fx();
        let ev = f.event();
        let first = f.q.enqueue(&f.photo(ev, "a.jpg", bytes(500, 1))).unwrap().job;
        f.q.cancel(first.id).unwrap();
        let again = f.q.enqueue(&f.photo(ev, "a.jpg", bytes(500, 1))).unwrap();
        assert!(!again.deduplicated);
        assert_ne!(again.job.id, first.id);
    }

    #[test]
    fn enqueue_records_metadata_and_rejects_missing_files() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.strip(ev, "C:/data/strip_01.jpg", bytes(2048, 3))).unwrap().job;
        assert_eq!((job.kind.as_str(), job.file_name.as_str(), job.size, job.state), ("strip", "strip_01.jpg", 2048, JobState::Queued));
        let missing = NewUpload { event_id: ev, kind: UploadKind::Photo, file_path: "nope.jpg".into(), composition_id: None, capture_id: None };
        assert!(matches!(f.q.enqueue(&missing), Err(QueueError::File { .. })));
    }

    // ---- happy path ----------------------------------------------------------------------------

    #[tokio::test]
    async fn uploads_a_multi_chunk_file_completes_it_and_publishes_the_share_link() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(600 * KIB, 9))).unwrap().job;
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
        let done = f.state_of(job.id);
        assert_eq!((done.state, done.bytes_sent, done.attempts), (JobState::Done, 600 * 1024, 1));
        assert_eq!(done.share_url.as_deref(), Some("https://share.test/s/up-1"));
        assert_eq!(f.api.put_calls().len(), 3, "256 KiB, 256 KiB and a short last chunk");
        assert_eq!(f.api.completes(), vec![("up-1".to_string(), "drive-file-1".to_string())]);
        let created = f.api.created();
        assert_eq!((created[0].file_name.as_str(), created[0].size, created[0].kind), ("s.jpg", 600 * 1024, UploadKind::Strip));
        assert_eq!(created[0].sha256.as_deref().map(str::len), Some(64));
        let share = f.events_seen().into_iter().find_map(|e| match e {
            UploadEvent::Share { composition_id, share_url, qr_svg, .. } => Some((composition_id, share_url, qr_svg)),
            _ => None,
        });
        let (cid, url, svg) = share.expect("share event pushed");
        assert_eq!((cid, url.as_str()), (job.composition_id.unwrap(), "https://share.test/s/up-1"));
        assert!(svg.contains("<svg"));
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Idle);
    }

    #[tokio::test]
    async fn photos_without_a_composition_push_no_share_event() {
        let f = fx();
        let ev = f.event();
        f.q.enqueue(&f.photo(ev, "p.jpg", bytes(100, 1))).unwrap();
        f.q.tick().await.unwrap();
        assert!(!f.events_seen().iter().any(|e| matches!(e, UploadEvent::Share { .. })));
    }

    #[tokio::test]
    async fn strips_go_before_raw_photos() {
        let f = fx();
        let ev = f.event();
        f.q.enqueue(&f.photo(ev, "p.jpg", bytes(100, 1))).unwrap();
        let strip = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(100, 2))).unwrap().job;
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: strip.id });
    }

    #[tokio::test]
    async fn missing_empty_or_changed_files_fail_permanently_without_retrying() {
        let f = fx();
        let ev = f.event();
        let gone = f.q.enqueue(&f.photo(ev, "gone.jpg", bytes(100, 1))).unwrap().job;
        f.reader.remove("gone.jpg");
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Failed { job_id: gone.id });
        assert_eq!(f.state_of(gone.id).state, JobState::Failed);

        let empty = f.q.enqueue(&f.photo(ev, "empty.jpg", vec![])).unwrap().job;
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Failed { job_id: empty.id });

        let changed = f.q.enqueue(&f.photo(ev, "chg.jpg", bytes(100, 5))).unwrap().job;
        f.reader.put("chg.jpg", bytes(50, 5));
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Failed { job_id: changed.id });
        assert_eq!(f.api.calls(), 0, "no network use for local problems");
    }

    // ---- retries -------------------------------------------------------------------------------

    #[tokio::test]
    async fn transient_failures_back_off_exponentially_then_succeed() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.photo(ev, "p.jpg", bytes(1000, 1))).unwrap().job;
        f.api.script_puts(vec![Fault::Err(UploadError::Transient("boom".into())), Fault::Err(UploadError::Transient("boom".into()))]);
        let t0 = f.now();
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::WillRetry { job_id: job.id, attempt: 1, at_ms: t0 + 5_000 });
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Idle, "not due yet");
        assert_eq!(f.state_of(job.id).last_error.as_deref(), Some("boom"));
        f.advance(5_000);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::WillRetry { job_id: job.id, attempt: 2, at_ms: f.now() + 10_000 });
        f.advance(10_000);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
        assert_eq!(f.api.created().len(), 1, "the same session is reused across retries");
    }

    #[tokio::test]
    async fn gives_up_after_max_attempts() {
        let f = fx_with(UploadConfig { max_attempts: 2, ..cfg() });
        let ev = f.event();
        let job = f.q.enqueue(&f.photo(ev, "p.jpg", bytes(1000, 1))).unwrap().job;
        f.api.script_puts(vec![Fault::Err(UploadError::Transient("boom".into())), Fault::Err(UploadError::Transient("boom".into()))]);
        assert!(matches!(f.q.tick().await.unwrap(), TickOutcome::WillRetry { .. }));
        f.advance(5_000);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Failed { job_id: job.id });
        let j = f.state_of(job.id);
        assert_eq!((j.state, j.last_error.as_deref()), (JobState::Failed, Some("boom")));
    }

    #[tokio::test]
    async fn permanent_errors_fail_immediately() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.photo(ev, "p.jpg", bytes(1000, 1))).unwrap().job;
        f.api.script_create(vec![UploadError::Permanent("evento inexistente".into())]);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Failed { job_id: job.id });
        assert_eq!(f.state_of(job.id).last_error.as_deref(), Some("evento inexistente"));
    }

    #[tokio::test]
    async fn rate_limit_honors_retry_after_and_does_not_burn_an_attempt() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.photo(ev, "p.jpg", bytes(1000, 1))).unwrap().job;
        f.api.script_puts(vec![Fault::Err(UploadError::RateLimited { retry_after: Duration::from_secs(120), message: "calma".into() })]);
        let t0 = f.now();
        assert!(matches!(f.q.tick().await.unwrap(), TickOutcome::WillRetry { at_ms, .. } if at_ms == t0 + 120_000));
        assert_eq!(f.state_of(job.id).attempts, 0);
        f.advance(119_000);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Idle);
        f.advance(1_000);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
    }

    #[tokio::test]
    async fn completion_failure_keeps_the_uploaded_file_and_does_not_upload_twice() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(300 * KIB, 4))).unwrap().job;
        f.api.script_complete(vec![UploadError::Transient("502".into())]);
        assert!(matches!(f.q.tick().await.unwrap(), TickOutcome::WillRetry { .. }));
        let mid = f.state_of(job.id);
        assert_eq!(mid.state, JobState::Queued);
        let puts = f.api.put_calls().len();
        f.advance(5_000);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
        assert_eq!(f.api.put_calls().len(), puts, "only the completion call was repeated");
        assert_eq!(f.api.created().len(), 1);
    }

    // ---- offline -------------------------------------------------------------------------------

    #[tokio::test]
    async fn offline_pauses_without_consuming_attempts_and_resumes_by_itself() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.photo(ev, "p.jpg", bytes(1000, 1))).unwrap().job;
        f.api.set_offline(true);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Offline { retry_in_ms: 15_000 });
        assert!(!f.q.is_online());
        assert_eq!(f.state_of(job.id).attempts, 0, "being offline is not the job's fault");
        let calls = f.api.calls();
        assert!(matches!(f.q.tick().await.unwrap(), TickOutcome::Offline { .. }));
        assert_eq!(f.api.calls(), calls, "no probing before the pause ends");
        f.advance(15_000);
        f.api.set_offline(false);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
        assert!(f.q.is_online());
        let online: Vec<bool> = f.events_seen().into_iter().filter_map(|e| if let UploadEvent::Online { online } = e { Some(online) } else { None }).collect();
        assert_eq!(online, vec![false, true]);
    }

    #[tokio::test]
    async fn retry_now_skips_the_offline_pause() {
        let f = fx();
        let ev = f.event();
        f.q.enqueue(&f.photo(ev, "p.jpg", bytes(1000, 1))).unwrap();
        f.api.set_offline(true);
        f.q.tick().await.unwrap();
        f.api.set_offline(false);
        f.q.retry_now().unwrap();
        assert!(matches!(f.q.tick().await.unwrap(), TickOutcome::Done { .. }));
    }

    #[tokio::test]
    async fn not_configured_and_unauthorized_block_without_failing_jobs() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.photo(ev, "p.jpg", bytes(1000, 1))).unwrap().job;
        f.api.script_create(vec![UploadError::Unauthorized("clave inválida".into())]);
        assert!(matches!(f.q.tick().await.unwrap(), TickOutcome::Blocked { .. }));
        let j = f.state_of(job.id);
        assert_eq!((j.state, j.attempts), (JobState::Queued, 0));
        f.advance(15_000);
        let nc = new_queue(&f.db, &f.events, Arc::new(NotConfigured), &f.reader, &f.clock, &f.config);
        assert!(matches!(nc.tick().await.unwrap(), TickOutcome::Blocked { .. }));
    }

    // ---- resume / sessions ---------------------------------------------------------------------

    #[tokio::test]
    async fn persists_progress_and_resumes_the_same_session() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(600 * KIB, 7))).unwrap().job;
        f.api.script_puts(vec![Fault::Pass, Fault::Err(UploadError::Offline("wifi".into()))]);
        assert!(matches!(f.q.tick().await.unwrap(), TickOutcome::Offline { .. }));
        let mid = f.state_of(job.id);
        assert_eq!((mid.state, mid.bytes_sent), (JobState::Queued, 256 * 1024));
        f.advance(15_000);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
        assert_eq!(f.api.created().len(), 1, "no second session");
        assert_eq!(f.api.query_calls(), 1, "asked Google where to resume");
        assert_eq!(f.api.put_calls().iter().map(|c| c.start).collect::<Vec<_>>(), vec![0, 256 * 1024, 512 * 1024]);
    }

    #[tokio::test]
    async fn crash_recovery_requeues_interrupted_jobs_keeping_their_progress() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(600 * KIB, 7))).unwrap().job;
        f.api.script_puts(vec![Fault::Pass, Fault::Err(UploadError::Offline("kill".into()))]);
        f.q.tick().await.unwrap();
        // The process died while uploading: the row is left 'uploading'.
        f.db.conn().execute("UPDATE uploads SET state='uploading', next_attempt_at=NULL WHERE id=?1", [job.id]).unwrap();
        let restarted = new_queue(&f.db, &f.events, Arc::new(StaticUploadProvider(Arc::new(f.api.clone()))), &f.reader, &f.clock, &f.config);
        assert_eq!(restarted.recover().unwrap(), 1);
        let j = restarted.get(job.id).unwrap();
        assert_eq!((j.state, j.bytes_sent), (JobState::Queued, 256 * 1024));
        assert_eq!(restarted.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
        assert_eq!(f.api.created().len(), 1);
        assert_eq!(f.api.put_calls().last().unwrap().start, 512 * 1024);
    }

    #[tokio::test]
    async fn a_job_interrupted_while_completing_resumes_at_the_completion_call() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(1000, 7))).unwrap().job;
        f.api.script_complete(vec![UploadError::Transient("x".into())]);
        f.q.tick().await.unwrap();
        f.db.conn().execute("UPDATE uploads SET state='completing', next_attempt_at=NULL WHERE id=?1", [job.id]).unwrap();
        assert_eq!(f.q.recover().unwrap(), 1);
        let puts = f.api.put_calls().len();
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
        assert_eq!(f.api.put_calls().len(), puts);
    }

    #[tokio::test]
    async fn an_expired_session_is_replaced_and_the_upload_restarts() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(600 * KIB, 7))).unwrap().job;
        f.api.script_puts(vec![Fault::Pass, Fault::Err(UploadError::Offline("wifi".into()))]);
        f.q.tick().await.unwrap();
        f.api.expire_sessions();
        f.advance(15_000);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
        assert_eq!(f.api.created().len(), 2, "a fresh session was requested");
        let done = f.state_of(job.id);
        assert_eq!(done.state, JobState::Done);
        assert_eq!(f.api.completes()[0].0, "up-2", "completed against the new upload id");
    }

    #[tokio::test]
    async fn endless_session_expiry_does_not_loop_forever() {
        let f = fx_with(UploadConfig { max_session_restarts: 2, ..cfg() });
        let ev = f.event();
        let job = f.q.enqueue(&f.photo(ev, "p.jpg", bytes(1000, 1))).unwrap().job;
        f.api.script_puts(vec![Fault::Err(UploadError::SessionExpired); 10]);
        assert!(matches!(f.q.tick().await.unwrap(), TickOutcome::WillRetry { .. }));
        assert_eq!(f.api.created().len(), 3, "first session + 2 restarts");
        assert_eq!(f.state_of(job.id).state, JobState::Queued);
    }

    // ---- cancel / retry ------------------------------------------------------------------------

    #[tokio::test]
    async fn cancelling_mid_transfer_stops_after_the_current_chunk() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.strip(ev, "s.jpg", bytes(900 * KIB, 7))).unwrap().job;
        let l = Arc::new(CancelAfterFirstChunk { queue: Mutex::new(Some(f.q.clone())), fired: AtomicBool::new(false) });
        f.q.set_listener(l);
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Cancelled { job_id: job.id });
        assert_eq!(f.state_of(job.id).state, JobState::Cancelled);
        assert_eq!(f.api.put_calls().len(), 1);
        assert!(f.api.completes().is_empty());
    }

    #[test]
    fn cancel_and_retry_respect_states() {
        let f = fx();
        let ev = f.event();
        let job = f.q.enqueue(&f.photo(ev, "p.jpg", bytes(100, 1))).unwrap().job;
        assert!(matches!(f.q.retry(job.id), Err(QueueError::InvalidState { .. })), "queued jobs are not retried");
        assert_eq!(f.q.cancel(job.id).unwrap().state, JobState::Cancelled);
        assert!(matches!(f.q.cancel(job.id), Err(QueueError::InvalidState { .. })));
        let again = f.q.retry(job.id).unwrap();
        assert_eq!((again.state, again.attempts, again.next_attempt_at), (JobState::Queued, 0, None));
        assert!(matches!(f.q.cancel(999), Err(QueueError::NotFound(999))));
    }

    #[tokio::test]
    async fn counts_and_share_status() {
        let f = fx();
        let ev = f.event();
        let strip = f.strip(ev, "s.jpg", bytes(100, 1));
        let cid = strip.composition_id.unwrap();
        let job = f.q.enqueue(&strip).unwrap().job;
        f.q.enqueue(&f.photo(ev, "p.jpg", bytes(100, 2))).unwrap();
        let pending = f.q.share_status(cid).unwrap().unwrap();
        assert_eq!((pending.state, pending.share_url, pending.qr_svg), (JobState::Queued, None, None));
        assert_eq!(f.q.counts().unwrap(), UploadCounts { pending: 2, done: 0, failed: 0 });
        f.q.tick().await.unwrap();
        let ready = f.q.share_status(cid).unwrap().unwrap();
        assert_eq!((ready.state, ready.share_url.as_deref()), (JobState::Done, Some("https://share.test/s/up-1")));
        assert!(ready.qr_svg.unwrap().contains("<svg"));
        assert_eq!(f.q.counts().unwrap(), UploadCounts { pending: 1, done: 1, failed: 0 });
        assert!(f.q.share_status(12345).unwrap().is_none());
        let _ = job;
    }

    // ---- Drive folder ----------------------------------------------------------------------------

    #[tokio::test]
    async fn an_upload_queued_before_switching_events_goes_to_its_own_event() {
        let f = fx();
        let a = f.event();
        let b = f.event_named("Otro", false);
        let job = f.q.enqueue(&f.strip(a, "s.jpg", bytes(600, 4))).unwrap().job;
        f.events.switch_active(b).unwrap();
        assert_eq!(f.q.tick().await.unwrap(), TickOutcome::Done { job_id: job.id });
        assert!(f.events.get(a).unwrap().drive_folder_id.is_some());
        assert_eq!(f.events.get(b).unwrap().drive_folder_id, None);
        assert_eq!(f.api.folder_calls()[0].name, "Boda");
    }

    #[tokio::test]
    async fn ensure_folder_stores_it_on_the_event_and_is_idempotent() {
        let f = fx();
        let ev = f.event();
        let folder = f.q.ensure_folder(ev).await.unwrap();
        let stored = f.events.get(ev).unwrap();
        assert_eq!((stored.drive_folder_id.as_deref(), stored.drive_folder_url.as_deref()), (Some(folder.folder_id.as_str()), Some(folder.folder_url.as_str())));
        let call = &f.api.folder_calls()[0];
        assert_eq!((call.name.as_str(), call.client_name.as_str(), call.date.as_str()), ("Boda", "Ana", "2026-05-01"));
        assert_eq!(call.event_id, f.events.drive_event_key(ev).unwrap());
        assert_eq!(f.q.ensure_folder(ev).await.unwrap(), folder);
        assert_eq!(f.api.folder_calls().len(), 1, "already stored: no second call");
    }

    #[tokio::test]
    async fn ensure_folder_offline_leaves_the_event_untouched_and_retries_with_the_same_key() {
        let f = fx();
        let ev = f.event();
        f.api.set_offline(true);
        assert!(matches!(f.q.ensure_folder(ev).await, Err(QueueError::Upload(UploadError::Offline(_)))));
        assert_eq!(f.events.get(ev).unwrap().drive_folder_id, None);
        f.api.set_offline(false);
        f.q.ensure_folder(ev).await.unwrap();
        assert_eq!(f.api.folder_calls()[0].event_id, f.events.drive_event_key(ev).unwrap());
    }

    #[tokio::test]
    async fn ensure_active_folder_only_acts_on_an_active_event_missing_its_folder() {
        let f = fx();
        assert_eq!(f.q.ensure_active_folder().await.unwrap(), None, "no active event");
        let ev = f.event();
        assert!(f.q.ensure_active_folder().await.unwrap().is_some());
        assert_eq!(f.events.get(ev).unwrap().drive_folder_id.as_deref().map(|s| s.starts_with("folder-")), Some(true));
        assert_eq!(f.q.ensure_active_folder().await.unwrap(), None, "already has one");
        assert_eq!(f.api.folder_calls().len(), 1);
    }

    #[tokio::test]
    async fn a_job_creates_the_event_folder_first_when_it_is_missing() {
        let f = fx();
        let ev = f.event();
        f.q.enqueue(&f.photo(ev, "p.jpg", bytes(100, 1))).unwrap();
        f.q.tick().await.unwrap();
        assert_eq!(f.api.folder_calls().len(), 1);
        assert_eq!(f.api.created()[0].event_id, f.events.drive_event_key(ev).unwrap());
    }

    // ---- automatic enqueueing by policy ----------------------------------------------------------

    #[test]
    fn strips_are_uploaded_by_default_and_raw_photos_only_when_the_event_asks() {
        let f = fx();
        let ev = f.event();
        f.reader.put("s.jpg", bytes(100, 1));
        f.reader.put("c.jpg", bytes(100, 2));
        let comp = f.composition(Some(ev), "s.jpg");
        let cap = f.capture(Some(ev), "c.jpg");
        let strip = f.q.auto_enqueue_strip(comp).unwrap().expect("strips on by default");
        assert_eq!((strip.job.kind.as_str(), strip.job.composition_id), ("strip", Some(comp)));
        assert!(f.q.auto_enqueue_capture(cap).unwrap().is_none(), "raw photos are off by default");

        f.events
            .update(ev, &EventInput { name: "Boda".into(), layout_id: "l".into(), overrides: EventOverrides { upload: UploadOverrides { raw_photos: Some(true), strips: Some(false), media: None, session_video: None }, ..Default::default() }, ..Default::default() })
            .unwrap();
        let photo = f.q.auto_enqueue_capture(cap).unwrap().expect("raw photos on");
        assert_eq!(photo.job.kind, "photo");
        f.reader.put("s2.jpg", bytes(100, 3));
        let comp2 = f.composition(Some(ev), "s2.jpg");
        assert!(f.q.auto_enqueue_strip(comp2).unwrap().is_none(), "strips switched off");
    }

    #[test]
    fn nothing_is_enqueued_without_an_event_or_without_configuration() {
        let f = fx();
        f.reader.put("s.jpg", bytes(100, 1));
        let orphan = f.composition(None, "s.jpg");
        assert!(f.q.auto_enqueue_strip(orphan).unwrap().is_none(), "no event, no Drive folder");
        let ev = f.event();
        let comp = f.composition(Some(ev), "s.jpg");
        let nc = new_queue(&f.db, &f.events, Arc::new(NotConfigured), &f.reader, &f.clock, &f.config);
        assert!(nc.auto_enqueue_strip(comp).unwrap().is_none(), "uploads are not set up on this booth");
        assert!(f.q.auto_enqueue_strip(9999).unwrap().is_none(), "unknown composition");
    }
}
