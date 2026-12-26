//! Persistent print queue on the `print_jobs` table, drained by a single worker.
//!
//! States: queued -> printing -> done | failed | cancelled. All scheduling times are unix
//! milliseconds from an injectable [`Clock`], so retry/backoff is testable without sleeping.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;

use super::{Calibration, PaperSpec, PrintError, PrintOptions, PrinterBackend, PrinterStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use crate::db::{Db, DbError};
use crate::events::limits::{self, LimitCode};
use crate::manual::rules as manual_rules;

pub const SETTING_PAPER: &str = "print.paper";
pub const SETTING_OVERSCAN_PCT: &str = "print.overscan_pct";
pub const DEFAULT_OVERSCAN_PCT: f32 = 2.0;
pub fn calibration_key(printer: &str) -> String {
    format!("print.calibration.{printer}")
}

pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
pub struct QueueConfig {
    pub max_attempts: u32,
    pub backoff_base_ms: i64,
    pub backoff_max_ms: i64,
    /// Same composition + printer enqueued again within this window returns the existing job.
    pub dedupe_window_ms: i64,
    /// Max copies (queued + printing + done) per event; `None` = unlimited.
    pub copies_limit_per_event: Option<u32>,
    /// Worker wake-up period when nothing else wakes it (status polling, paused printers).
    pub poll_ms: u64,
}

impl Default for QueueConfig {
    fn default() -> Self {
        Self { max_attempts: 5, backoff_base_ms: 2_000, backoff_max_ms: 60_000, dedupe_window_ms: 10_000, copies_limit_per_event: None, poll_ms: 2_000 }
    }
}

impl QueueConfig {
    /// Delay before the next attempt after `attempts` failed attempts (1-based): base * 2^(n-1), capped.
    pub fn backoff_ms(&self, attempts: u32) -> i64 {
        let exp = attempts.saturating_sub(1).min(32);
        self.backoff_base_ms.saturating_mul(1i64 << exp).min(self.backoff_max_ms)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Printing,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Printing => "printing",
            JobState::Done => "done",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
        }
    }

    fn parse(s: &str) -> JobState {
        match s {
            "printing" => JobState::Printing,
            "done" => JobState::Done,
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            _ => JobState::Queued,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PrintJob {
    pub id: i64,
    pub composition_id: Option<i64>,
    pub printer: String,
    pub copies: u32,
    pub state: JobState,
    pub attempts: u32,
    pub last_error: Option<String>,
    /// Unix ms; set while the job waits out a backoff.
    pub next_attempt_at: Option<i64>,
    pub enqueued_at: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QueueEvent {
    Job { job: PrintJob },
    Printer { printer: String, status: PrinterStatus },
}

/// Receives queue pushes. Returning `false` means the receiver is gone and should be dropped.
pub trait QueueListener: Send + Sync {
    fn on_event(&self, event: &QueueEvent) -> bool;
}

#[derive(Debug, thiserror::Error)]
pub enum QueueError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("db error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("composition {0} not found")]
    UnknownComposition(i64),
    #[error("print job {0} not found")]
    NotFound(i64),
    #[error("no printer available")]
    NoPrinter,
    #[error("copies must be at least 1")]
    InvalidCopies,
    #[error("copies limit reached for this event ({used} of {limit} used)")]
    CopiesLimit { limit: u32, used: u32 },
    /// Display is the stable limit code (`event_print_limit`) the guest UI maps to a message.
    #[error("{0}")]
    EventLimit(LimitCode),
    #[error("job {id} is {state:?} and cannot {action}")]
    InvalidState { id: i64, state: JobState, action: &'static str },
    #[error(transparent)]
    Backend(#[from] PrintError),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EnqueueResult {
    pub job: PrintJob,
    /// True when an equivalent recent job already existed and was returned instead.
    pub deduplicated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ManualEnqueue {
    Queued {
        job: PrintJob,
        /// Set when an explicit operator confirmation let the job exceed a print limit.
        overridden: Option<manual_rules::Breach>,
    },
    NeedsConfirm(manual_rules::Breach),
}

#[derive(Debug, Clone, PartialEq)]
pub enum TickOutcome {
    Idle,
    /// Every runnable job targets a printer that needs a human; nothing consumed.
    Paused { printer: String, status: PrinterStatus },
    Printed { job_id: i64 },
    WillRetry { job_id: i64, attempt: u32, at_ms: i64 },
    Failed { job_id: i64 },
}

pub struct PrintQueue {
    db: Db,
    backend: Arc<dyn PrinterBackend>,
    clock: Arc<dyn Clock>,
    config: QueueConfig,
    listener: Mutex<Option<Arc<dyn QueueListener>>>,
    last_status: Mutex<HashMap<String, PrinterStatus>>,
    wake: (Mutex<bool>, Condvar),
}

impl PrintQueue {
    pub fn new(db: Db, backend: Arc<dyn PrinterBackend>, clock: Arc<dyn Clock>, config: QueueConfig) -> Self {
        Self { db, backend, clock, config, listener: Mutex::new(None), last_status: Mutex::new(HashMap::new()), wake: (Mutex::new(false), Condvar::new()) }
    }

    pub fn set_listener(&self, listener: Arc<dyn QueueListener>) {
        *self.listener.lock().unwrap_or_else(|p| p.into_inner()) = Some(listener);
    }

    fn emit(&self, event: QueueEvent) {
        let listener = self.listener.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(l) = listener {
            if !l.on_event(&event) {
                *self.listener.lock().unwrap_or_else(|p| p.into_inner()) = None;
            }
        }
    }

    fn emit_job(&self, id: i64) {
        if let Ok(job) = self.get(id) {
            self.emit(QueueEvent::Job { job });
        }
    }

    pub fn enqueue(&self, composition_id: i64, printer: Option<&str>, copies: u32) -> Result<EnqueueResult, QueueError> {
        if copies == 0 {
            return Err(QueueError::InvalidCopies);
        }
        let exists: Option<i64> = self.db.conn().query_row("SELECT id FROM compositions WHERE id=?1", [composition_id], |r| r.get(0)).optional()?;
        if exists.is_none() {
            return Err(QueueError::UnknownComposition(composition_id));
        }
        let printer = match printer {
            Some(p) => p.to_string(),
            None => {
                let all = self.backend.list_printers()?;
                all.iter().find(|p| p.is_default).or(all.first()).map(|p| p.name.clone()).ok_or(QueueError::NoPrinter)?
            }
        };
        let now = self.clock.now_ms();
        let (id, deduplicated) = {
            let conn = self.db.conn();
            let existing: Option<i64> = conn
                .query_row(
                    "SELECT id FROM print_jobs WHERE composition_id=?1 AND printer=?2 AND state IN ('queued','printing','done')
                     AND enqueued_at > ?3 ORDER BY id DESC LIMIT 1",
                    params![composition_id, printer, now - self.config.dedupe_window_ms],
                    |r| r.get(0),
                )
                .optional()?;
            match existing {
                Some(id) => (id, true),
                None => {
                    self.check_copies_limit(&conn, composition_id, copies)?;
                    self.check_event_limit(&conn, composition_id, copies)?;
                    conn.execute(
                        "INSERT INTO print_jobs (composition_id, printer, copies, state, enqueued_at, event_id)
                         VALUES (?1, ?2, ?3, 'queued', ?4, (SELECT event_id FROM compositions WHERE id = ?1))",
                        params![composition_id, printer, copies, now],
                    )?;
                    (conn.last_insert_rowid(), false)
                }
            }
        };
        let job = self.get(id)?;
        if !deduplicated {
            self.emit(QueueEvent::Job { job: job.clone() });
            self.notify();
        }
        Ok(EnqueueResult { job, deduplicated })
    }

    /// Operator reprint: never deduplicated (a reprint is deliberate) and, unlike `enqueue`, an exceeded print limit
    /// is not an error: without `override_confirmed` the caller gets `NeedsConfirm` to ask the operator, with it
    /// the job is queued and the breach is reported so it can be audited.
    pub fn enqueue_manual(&self, composition_id: i64, printer: Option<&str>, copies: u32, override_confirmed: bool) -> Result<ManualEnqueue, QueueError> {
        if copies == 0 {
            return Err(QueueError::InvalidCopies);
        }
        let event_id: Option<Option<i64>> =
            self.db.conn().query_row("SELECT event_id FROM compositions WHERE id=?1", [composition_id], |r| r.get(0)).optional()?;
        let Some(event_id) = event_id else { return Err(QueueError::UnknownComposition(composition_id)) };
        let printer = match printer {
            Some(p) => p.to_string(),
            None => {
                let all = self.backend.list_printers()?;
                all.iter().find(|p| p.is_default).or(all.first()).map(|p| p.name.clone()).ok_or(QueueError::NoPrinter)?
            }
        };
        let id = {
            let conn = self.db.conn();
            let event_limit: Option<u32> = match event_id {
                Some(e) => conn.query_row("SELECT max_prints FROM events WHERE id = ?1", [e], |r| r.get(0)).optional()?.flatten(),
                None => None,
            };
            let event_used = match event_id {
                Some(e) => limits::prints_used(&conn, e)?,
                None => 0,
            };
            let global_used: u32 = conn.query_row(
                "SELECT COALESCE(SUM(pj.copies), 0) FROM print_jobs pj JOIN compositions c ON c.id = pj.composition_id
                 WHERE pj.state IN ('queued','printing','done') AND c.event_id IS ?1",
                [event_id],
                |r| r.get(0),
            )?;
            let found = manual_rules::breach(event_limit, event_used, copies).or(manual_rules::breach(self.config.copies_limit_per_event, global_used, copies));
            let overridden = match manual_rules::resolve_reprint(found, override_confirmed) {
                manual_rules::Reprint::NeedsConfirm(b) => return Ok(ManualEnqueue::NeedsConfirm(b)),
                manual_rules::Reprint::Override(b) => Some(b),
                manual_rules::Reprint::Proceed => None,
            };
            conn.execute(
                "INSERT INTO print_jobs (composition_id, printer, copies, state, enqueued_at, event_id) VALUES (?1, ?2, ?3, 'queued', ?4, ?5)",
                params![composition_id, printer, copies, self.clock.now_ms(), event_id],
            )?;
            (conn.last_insert_rowid(), overridden)
        };
        let job = self.get(id.0)?;
        self.emit(QueueEvent::Job { job: job.clone() });
        self.notify();
        Ok(ManualEnqueue::Queued { job, overridden: id.1 })
    }

    fn check_copies_limit(&self, conn: &Connection, composition_id: i64, copies: u32) -> Result<(), QueueError> {
        let Some(limit) = self.config.copies_limit_per_event else { return Ok(()) };
        let used: u32 = conn.query_row(
            "SELECT COALESCE(SUM(pj.copies), 0) FROM print_jobs pj JOIN compositions c ON c.id = pj.composition_id
             WHERE pj.state IN ('queued','printing','done')
               AND c.event_id IS (SELECT event_id FROM compositions WHERE id = ?1)",
            [composition_id],
            |r| r.get(0),
        )?;
        if used + copies > limit {
            return Err(QueueError::CopiesLimit { limit, used });
        }
        Ok(())
    }

    /// The event's own `max_prints` budget (distinct from the global copies cap above).
    fn check_event_limit(&self, conn: &Connection, composition_id: i64, copies: u32) -> Result<(), QueueError> {
        let event_id: Option<i64> =
            conn.query_row("SELECT event_id FROM compositions WHERE id = ?1", [composition_id], |r| r.get(0)).optional()?.flatten();
        limits::check_print(conn, event_id, copies).map_err(QueueError::EventLimit)
    }

    pub fn get(&self, id: i64) -> Result<PrintJob, QueueError> {
        self.db
            .conn()
            .query_row(&format!("{JOB_SELECT} WHERE id = ?1"), [id], job_from_row)
            .optional()?
            .ok_or(QueueError::NotFound(id))
    }

    /// Newest first.
    pub fn list(&self, limit: u32) -> Result<Vec<PrintJob>, QueueError> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare(&format!("{JOB_SELECT} ORDER BY id DESC LIMIT ?1"))?;
        let rows = stmt.query_map([limit], job_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Only queued jobs can be cancelled; a job already on the printer cannot be recalled.
    pub fn cancel(&self, id: i64) -> Result<PrintJob, QueueError> {
        let n = self.db.conn().execute(
            "UPDATE print_jobs SET state='cancelled', finished_at=datetime('now'), updated_at=datetime('now') WHERE id=?1 AND state='queued'",
            [id],
        )?;
        if n == 0 {
            let job = self.get(id)?;
            return Err(QueueError::InvalidState { id, state: job.state, action: "be cancelled" });
        }
        self.emit_job(id);
        self.get(id)
    }

    /// Failed or cancelled jobs go back to the queue with a fresh attempt budget.
    pub fn retry(&self, id: i64) -> Result<PrintJob, QueueError> {
        let job = self.get(id)?;
        if !matches!(job.state, JobState::Failed | JobState::Cancelled) {
            return Err(QueueError::InvalidState { id, state: job.state, action: "be retried" });
        }
        {
            let conn = self.db.conn();
            if let Some(c) = job.composition_id {
                self.check_copies_limit(&conn, c, job.copies)?;
                self.check_event_limit(&conn, c, job.copies)?;
            }
            conn.execute(
                "UPDATE print_jobs SET state='queued', attempts=0, last_error=NULL, next_attempt_at=NULL, finished_at=NULL,
                 enqueued_at=?2, updated_at=datetime('now') WHERE id=?1",
                params![id, self.clock.now_ms()],
            )?;
        }
        self.emit_job(id);
        self.notify();
        self.get(id)
    }

    /// Startup crash recovery: jobs left `printing` go back to `queued` (attempt already counted),
    /// or `failed` if that was their last allowed attempt. Idempotent. Returns jobs touched.
    pub fn recover(&self) -> Result<usize, QueueError> {
        let ids: Vec<i64> = {
            let conn = self.db.conn();
            let ids = conn
                .prepare("SELECT id FROM print_jobs WHERE state='printing'")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<i64>, _>>()?;
            conn.execute(
                "UPDATE print_jobs SET state='failed', last_error='interrupted by a restart on the last attempt', finished_at=datetime('now'),
                 updated_at=datetime('now') WHERE state='printing' AND attempts >= ?1",
                [self.config.max_attempts],
            )?;
            conn.execute("UPDATE print_jobs SET state='queued', updated_at=datetime('now') WHERE state='printing'", [])?;
            ids
        };
        for id in &ids {
            self.emit_job(*id);
        }
        if !ids.is_empty() {
            self.notify();
        }
        Ok(ids.len())
    }

    /// Re-sends every printer status, e.g. to a freshly subscribed UI.
    pub fn refresh_statuses_force(&self) {
        self.last_status.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.refresh_statuses();
    }

    /// Polls printer statuses and pushes changes to the listener.
    pub fn refresh_statuses(&self) {
        let Ok(printers) = self.backend.list_printers() else { return };
        for p in printers {
            let changed = {
                let mut last = self.last_status.lock().unwrap_or_else(|e| e.into_inner());
                last.insert(p.name.clone(), p.status) != Some(p.status)
            };
            if changed {
                self.emit(QueueEvent::Printer { printer: p.name, status: p.status });
            }
        }
    }

    /// Runs at most one job. Pure of sleeping: callers (the worker, tests) decide when to call.
    pub fn tick(&self) -> Result<TickOutcome, QueueError> {
        self.refresh_statuses();
        let now = self.clock.now_ms();
        let candidates: Vec<(i64, String)> = {
            let conn = self.db.conn();
            let mut stmt = conn.prepare(
                "SELECT id, COALESCE(printer, '') FROM print_jobs WHERE state='queued' AND (next_attempt_at IS NULL OR next_attempt_at <= ?1) ORDER BY id",
            )?;
            let rows = stmt.query_map([now], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut blocked: Option<(String, PrinterStatus)> = None;
        let mut seen: HashMap<String, PrinterStatus> = HashMap::new();
        for (id, printer) in candidates {
            let status = *seen.entry(printer.clone()).or_insert_with(|| self.backend.printer_status(&printer).unwrap_or(PrinterStatus::Unknown));
            if status.blocks_printing() {
                blocked.get_or_insert((printer, status));
                continue;
            }
            return self.run_job(id, now);
        }
        Ok(match blocked {
            Some((printer, status)) => TickOutcome::Paused { printer, status },
            None => TickOutcome::Idle,
        })
    }

    fn print_options(&self, printer: &str, copies: u32) -> PrintOptions {
        PrintOptions {
            copies,
            paper: self.db.get_setting::<PaperSpec>(SETTING_PAPER).ok().flatten().unwrap_or(PaperSpec::Driver),
            overscan_pct: self.db.get_setting::<f32>(SETTING_OVERSCAN_PCT).ok().flatten().unwrap_or(DEFAULT_OVERSCAN_PCT),
            calibration: self.db.get_setting::<Calibration>(&calibration_key(printer)).ok().flatten().unwrap_or_default(),
            ..PrintOptions::default()
        }
    }

    fn run_job(&self, id: i64, now: i64) -> Result<TickOutcome, QueueError> {
        // Attempts are counted before printing so a crash mid-print still consumes one.
        let claimed = self.db.conn().execute(
            "UPDATE print_jobs SET state='printing', attempts=attempts+1, next_attempt_at=NULL, updated_at=datetime('now') WHERE id=?1 AND state='queued'",
            [id],
        )?;
        if claimed == 0 {
            return Ok(TickOutcome::Idle);
        }
        self.emit_job(id);
        let job = self.get(id)?;
        let result = self.print_job(&job);
        let outcome = match result {
            Ok(()) => {
                self.finish(id, "done", None)?;
                TickOutcome::Printed { job_id: id }
            }
            Err(e) if e.is_permanent() || job.attempts >= self.config.max_attempts => {
                self.finish(id, "failed", Some(&e.to_string()))?;
                TickOutcome::Failed { job_id: id }
            }
            Err(e) => {
                let at = now + self.config.backoff_ms(job.attempts);
                self.db.conn().execute(
                    "UPDATE print_jobs SET state='queued', next_attempt_at=?2, last_error=?3, updated_at=datetime('now') WHERE id=?1",
                    params![id, at, e.to_string()],
                )?;
                TickOutcome::WillRetry { job_id: id, attempt: job.attempts, at_ms: at }
            }
        };
        self.emit_job(id);
        Ok(outcome)
    }

    fn finish(&self, id: i64, state: &str, error: Option<&str>) -> Result<(), QueueError> {
        self.db.conn().execute(
            "UPDATE print_jobs SET state=?2, last_error=?3, finished_at=datetime('now'), updated_at=datetime('now') WHERE id=?1",
            params![id, state, error],
        )?;
        Ok(())
    }

    fn print_job(&self, job: &PrintJob) -> Result<(), PrintError> {
        let path: Option<String> = match job.composition_id {
            Some(c) => self
                .db
                .conn()
                .query_row("SELECT path FROM compositions WHERE id=?1", [c], |r| r.get(0))
                .optional()
                .map_err(|e| PrintError::Transient(e.to_string()))?,
            None => None,
        };
        let path = path.ok_or_else(|| PrintError::Permanent("composition no longer exists".into()))?;
        let bytes = std::fs::read(&path).map_err(|e| PrintError::Permanent(format!("cannot read {path}: {e}")))?;
        let options = self.print_options(&job.printer, job.copies);
        self.backend.print_image(&job.printer, &bytes, &options).map(|_| ())
    }

    /// Milliseconds until the earliest backoff expires, if any job is waiting on one.
    pub fn next_due_in_ms(&self) -> Result<Option<i64>, QueueError> {
        let next: Option<i64> = self.db.conn().query_row(
            "SELECT MIN(next_attempt_at) FROM print_jobs WHERE state='queued' AND next_attempt_at IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(next.map(|t| (t - self.clock.now_ms()).max(0)))
    }

    pub fn notify(&self) {
        let (m, cv) = &self.wake;
        *m.lock().unwrap_or_else(|p| p.into_inner()) = true;
        cv.notify_all();
    }
}

const JOB_SELECT: &str = "SELECT id, composition_id, COALESCE(printer, ''), copies, state, attempts, last_error, next_attempt_at, enqueued_at, created_at, updated_at FROM print_jobs";

fn job_from_row(r: &Row<'_>) -> rusqlite::Result<PrintJob> {
    Ok(PrintJob {
        id: r.get(0)?,
        composition_id: r.get(1)?,
        printer: r.get(2)?,
        copies: r.get(3)?,
        state: JobState::parse(&r.get::<_, String>(4)?),
        attempts: r.get(5)?,
        last_error: r.get(6)?,
        next_attempt_at: r.get(7)?,
        enqueued_at: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

pub struct PrintWorker {
    stop: Arc<AtomicBool>,
    queue: Arc<PrintQueue>,
    handle: Option<JoinHandle<()>>,
}

impl PrintWorker {
    pub fn spawn(queue: Arc<PrintQueue>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (stop, queue) = (stop.clone(), queue.clone());
            std::thread::Builder::new()
                .name("print-worker".into())
                .spawn(move || worker_loop(&queue, &stop))
                .expect("spawn print worker")
        };
        Self { stop, queue, handle: Some(handle) }
    }
}

impl Drop for PrintWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.queue.notify();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn worker_loop(queue: &PrintQueue, stop: &AtomicBool) {
    while !stop.load(Ordering::SeqCst) {
        match queue.tick() {
            // More work may be ready right away.
            Ok(TickOutcome::Printed { .. } | TickOutcome::WillRetry { .. } | TickOutcome::Failed { .. }) => continue,
            Ok(_) => {}
            Err(e) => eprintln!("print worker: {e}"),
        }
        let mut wait = queue.config.poll_ms;
        if let Ok(Some(due)) = queue.next_due_in_ms() {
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
    use crate::printing::fake::FakePrinter;
    use std::sync::atomic::{AtomicI64, Ordering};

    struct ManualClock(AtomicI64);
    impl ManualClock {
        fn advance(&self, ms: i64) {
            self.0.fetch_add(ms, Ordering::SeqCst);
        }
    }
    impl Clock for ManualClock {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    #[derive(Default)]
    struct Recorder(Mutex<Vec<QueueEvent>>);
    impl QueueListener for Recorder {
        fn on_event(&self, e: &QueueEvent) -> bool {
            self.0.lock().unwrap().push(e.clone());
            true
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        db: Db,
        printer: FakePrinter,
        clock: Arc<ManualClock>,
        queue: PrintQueue,
        events: Arc<Recorder>,
    }

    fn fixture_with(config: QueueConfig) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let printer = FakePrinter::with_default("Epson L3250");
        let clock = Arc::new(ManualClock(AtomicI64::new(1_000_000)));
        let queue = PrintQueue::new(db.clone(), Arc::new(printer.clone()), clock.clone(), config);
        let events = Arc::new(Recorder::default());
        queue.set_listener(events.clone());
        Fixture { _dir: dir, db, printer, clock, queue, events }
    }

    fn fixture() -> Fixture {
        fixture_with(QueueConfig::default())
    }

    impl Fixture {
        fn composition(&self, event_id: Option<i64>) -> i64 {
            let path = self._dir.path().join(format!("c{}.jpg", rand_id()));
            std::fs::write(&path, b"jpegbytes").unwrap();
            let conn = self.db.conn();
            conn.execute(
                "INSERT INTO compositions (event_id, layout_id, capture_ids, options, path, preview_path, width, height)
                 VALUES (?1, 'l', '[]', '{}', ?2, 'p.jpg', 1200, 1800)",
                params![event_id, path.to_string_lossy()],
            )
            .unwrap();
            conn.last_insert_rowid()
        }

        fn event(&self) -> i64 {
            let conn = self.db.conn();
            conn.execute("INSERT INTO events (name) VALUES ('e')", []).unwrap();
            conn.last_insert_rowid()
        }

        fn state(&self, id: i64) -> JobState {
            self.queue.get(id).unwrap().state
        }
    }

    fn rand_id() -> u64 {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        N.fetch_add(1, Ordering::SeqCst)
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let c = QueueConfig { backoff_base_ms: 2_000, backoff_max_ms: 10_000, ..Default::default() };
        assert_eq!(c.backoff_ms(1), 2_000);
        assert_eq!(c.backoff_ms(2), 4_000);
        assert_eq!(c.backoff_ms(3), 8_000);
        assert_eq!(c.backoff_ms(4), 10_000);
        assert_eq!(c.backoff_ms(60), 10_000, "no overflow on large attempt counts");
    }

    #[test]
    fn a_job_queued_before_switching_events_still_prints_for_its_own_event() {
        let f = fixture();
        let events = crate::events::service::EventService::new(f.db.clone(), f.clock.clone());
        let (a, b) = (f.event(), f.event());
        events.switch_active(a).unwrap();
        let job = f.queue.enqueue(f.composition(Some(a)), None, 1).unwrap().job;
        events.switch_active(b).unwrap();
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Printed { job_id: job.id });
        let event: i64 = f.db.conn().query_row("SELECT event_id FROM print_jobs WHERE id=?1", [job.id], |r| r.get(0)).unwrap();
        assert_eq!(event, a);
    }

    #[test]
    fn enqueue_uses_default_printer_and_prints_in_one_tick() {
        let f = fixture();
        let comp = f.composition(None);
        let r = f.queue.enqueue(comp, None, 2).unwrap();
        assert!(!r.deduplicated);
        assert_eq!(r.job.state, JobState::Queued);
        assert_eq!(r.job.printer, "Epson L3250");
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Printed { job_id: r.job.id });
        let job = f.queue.get(r.job.id).unwrap();
        assert_eq!(job.state, JobState::Done);
        assert_eq!(job.attempts, 1);
        let jobs = f.printer.jobs();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].options.copies, 2);
        assert_eq!(jobs[0].bytes, 9);
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Idle);
    }

    #[test]
    fn enqueue_validates_input() {
        let f = fixture();
        let comp = f.composition(None);
        assert!(matches!(f.queue.enqueue(999, None, 1), Err(QueueError::UnknownComposition(999))));
        assert!(matches!(f.queue.enqueue(comp, None, 0), Err(QueueError::InvalidCopies)));
        let empty = PrintQueue::new(f.db.clone(), Arc::new(FakePrinter::new()), f.clock.clone(), QueueConfig::default());
        assert!(matches!(empty.enqueue(comp, None, 1), Err(QueueError::NoPrinter)));
    }

    #[test]
    fn transient_failures_back_off_exponentially_then_fail() {
        let f = fixture();
        let comp = f.composition(None);
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        f.printer.fail_next((0..5).map(|_| PrintError::Transient("spooler busy".into())));
        let now = f.clock.now_ms();
        let mut expected_delay = [2_000, 4_000, 8_000, 16_000].into_iter();
        let mut t = now;
        for attempt in 1..=4u32 {
            let d = expected_delay.next().unwrap();
            assert_eq!(f.queue.tick().unwrap(), TickOutcome::WillRetry { job_id: id, attempt, at_ms: t + d });
            assert_eq!(f.state(id), JobState::Queued);
            // Not due yet: nothing runs and no attempt is consumed.
            f.clock.advance(d - 1);
            assert_eq!(f.queue.tick().unwrap(), TickOutcome::Idle);
            assert_eq!(f.queue.get(id).unwrap().attempts, attempt);
            f.clock.advance(1);
            t += d;
        }
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Failed { job_id: id });
        let job = f.queue.get(id).unwrap();
        assert_eq!(job.state, JobState::Failed);
        assert_eq!(job.attempts, 5);
        assert_eq!(job.last_error.as_deref(), Some("spooler busy"));
        assert!(f.printer.jobs().is_empty());
    }

    #[test]
    fn permanent_error_fails_immediately() {
        let f = fixture();
        let comp = f.composition(None);
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        f.printer.fail_next([PrintError::Permanent("bad image".into())]);
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Failed { job_id: id });
        assert_eq!(f.queue.get(id).unwrap().attempts, 1);
    }

    #[test]
    fn missing_composition_file_fails_permanently() {
        let f = fixture();
        let comp = f.composition(None);
        let path: String = f.db.conn().query_row("SELECT path FROM compositions WHERE id=?1", [comp], |r| r.get(0)).unwrap();
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        std::fs::remove_file(path).unwrap();
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Failed { job_id: id });
        assert!(f.queue.get(id).unwrap().last_error.unwrap().contains("read"));
    }

    #[test]
    fn pauses_on_paper_out_without_consuming_attempts_and_resumes() {
        let f = fixture();
        let comp = f.composition(None);
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        f.printer.set_status("Epson L3250", PrinterStatus::PaperOut);
        for _ in 0..3 {
            assert_eq!(
                f.queue.tick().unwrap(),
                TickOutcome::Paused { printer: "Epson L3250".into(), status: PrinterStatus::PaperOut }
            );
        }
        let job = f.queue.get(id).unwrap();
        assert_eq!((job.state, job.attempts), (JobState::Queued, 0));
        assert!(f.printer.jobs().is_empty());
        // UI was told once about the status change, not on every tick.
        let statuses: Vec<_> = f.events.0.lock().unwrap().iter().filter_map(|e| match e {
            QueueEvent::Printer { status, .. } => Some(*status),
            _ => None,
        }).collect();
        assert_eq!(statuses.iter().filter(|s| **s == PrinterStatus::PaperOut).count(), 1);

        f.printer.set_status("Epson L3250", PrinterStatus::Ready);
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Printed { job_id: id });
        assert_eq!(f.queue.get(id).unwrap().attempts, 1);
    }

    #[test]
    fn offline_and_door_open_also_pause_but_low_ink_does_not() {
        let f = fixture();
        let comp = f.composition(None);
        f.queue.enqueue(comp, None, 1).unwrap();
        for s in [PrinterStatus::Offline, PrinterStatus::DoorOpen] {
            f.printer.set_status("Epson L3250", s);
            assert!(matches!(f.queue.tick().unwrap(), TickOutcome::Paused { .. }));
        }
        f.printer.set_status("Epson L3250", PrinterStatus::LowInk);
        assert!(matches!(f.queue.tick().unwrap(), TickOutcome::Printed { .. }));
    }

    #[test]
    fn blocked_printer_does_not_starve_other_printers() {
        let f = fixture();
        f.printer.add_printer("Epson L1250", false);
        f.printer.set_status("Epson L3250", PrinterStatus::PaperOut);
        let c1 = f.composition(None);
        let c2 = f.composition(None);
        let a = f.queue.enqueue(c1, Some("Epson L3250"), 1).unwrap().job.id;
        let b = f.queue.enqueue(c2, Some("Epson L1250"), 1).unwrap().job.id;
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Printed { job_id: b });
        assert_eq!(f.state(a), JobState::Queued);
    }

    #[test]
    fn jobs_print_in_fifo_order() {
        let f = fixture();
        let ids: Vec<i64> = (0..3)
            .map(|_| {
                let c = f.composition(None);
                f.queue.enqueue(c, None, 1).unwrap().job.id
            })
            .collect();
        let printed: Vec<i64> = (0..3)
            .map(|_| match f.queue.tick().unwrap() {
                TickOutcome::Printed { job_id } => job_id,
                o => panic!("unexpected {o:?}"),
            })
            .collect();
        assert_eq!(printed, ids);
    }

    #[test]
    fn a_backing_off_job_does_not_block_later_jobs() {
        let f = fixture();
        let c1 = f.composition(None);
        let c2 = f.composition(None);
        let first = f.queue.enqueue(c1, None, 1).unwrap().job.id;
        let second = f.queue.enqueue(c2, None, 1).unwrap().job.id;
        f.printer.fail_next([PrintError::Transient("x".into())]);
        assert!(matches!(f.queue.tick().unwrap(), TickOutcome::WillRetry { .. }));
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Printed { job_id: second });
        f.clock.advance(2_000);
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Printed { job_id: first });
    }

    #[test]
    fn recover_requeues_printing_jobs_exactly_once() {
        let f = fixture();
        let comp = f.composition(None);
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        f.db.conn().execute("UPDATE print_jobs SET state='printing', attempts=1 WHERE id=?1", [id]).unwrap();
        assert_eq!(f.queue.recover().unwrap(), 1);
        let job = f.queue.get(id).unwrap();
        assert_eq!((job.state, job.attempts), (JobState::Queued, 1));
        assert_eq!(f.queue.recover().unwrap(), 0, "second recovery is a no-op");
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Printed { job_id: id });
        assert_eq!(f.queue.get(id).unwrap().attempts, 2);
    }

    #[test]
    fn recover_fails_jobs_that_exhausted_attempts() {
        let f = fixture();
        let comp = f.composition(None);
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        f.db.conn().execute("UPDATE print_jobs SET state='printing', attempts=5 WHERE id=?1", [id]).unwrap();
        f.queue.recover().unwrap();
        let job = f.queue.get(id).unwrap();
        assert_eq!(job.state, JobState::Failed);
        assert!(job.last_error.is_some());
    }

    #[test]
    fn duplicate_enqueue_within_window_returns_existing_job() {
        let f = fixture();
        let comp = f.composition(None);
        let a = f.queue.enqueue(comp, None, 1).unwrap();
        f.clock.advance(5_000);
        let b = f.queue.enqueue(comp, None, 1).unwrap();
        assert!(b.deduplicated);
        assert_eq!(a.job.id, b.job.id);
        assert_eq!(f.queue.list(10).unwrap().len(), 1);
        f.clock.advance(5_001);
        let c = f.queue.enqueue(comp, None, 1).unwrap();
        assert!(!c.deduplicated);
        assert_ne!(c.job.id, a.job.id);
    }

    #[test]
    fn dedupe_ignores_cancelled_jobs_and_other_printers() {
        let f = fixture();
        f.printer.add_printer("Epson L1250", false);
        let comp = f.composition(None);
        let a = f.queue.enqueue(comp, Some("Epson L3250"), 1).unwrap().job.id;
        assert!(!f.queue.enqueue(comp, Some("Epson L1250"), 1).unwrap().deduplicated);
        f.queue.cancel(a).unwrap();
        assert!(!f.queue.enqueue(comp, Some("Epson L3250"), 1).unwrap().deduplicated);
    }

    #[test]
    fn cancel_while_queued_prevents_printing() {
        let f = fixture();
        let comp = f.composition(None);
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        assert_eq!(f.queue.cancel(id).unwrap().state, JobState::Cancelled);
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Idle);
        assert!(f.printer.jobs().is_empty());
        assert!(matches!(f.queue.cancel(id), Err(QueueError::InvalidState { .. })));
        assert!(matches!(f.queue.cancel(12345), Err(QueueError::NotFound(12345))));
    }

    #[test]
    fn cannot_cancel_a_job_that_is_printing_or_done() {
        let f = fixture();
        let comp = f.composition(None);
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        f.db.conn().execute("UPDATE print_jobs SET state='printing' WHERE id=?1", [id]).unwrap();
        assert!(matches!(f.queue.cancel(id), Err(QueueError::InvalidState { .. })));
    }

    #[test]
    fn retry_requeues_failed_and_cancelled_with_fresh_budget() {
        let f = fixture();
        let comp = f.composition(None);
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        f.printer.fail_next([PrintError::Permanent("boom".into())]);
        f.queue.tick().unwrap();
        assert_eq!(f.state(id), JobState::Failed);
        let job = f.queue.retry(id).unwrap();
        assert_eq!((job.state, job.attempts, job.last_error.clone(), job.next_attempt_at), (JobState::Queued, 0, None, None));
        assert_eq!(f.queue.tick().unwrap(), TickOutcome::Printed { job_id: id });
        assert!(matches!(f.queue.retry(id), Err(QueueError::InvalidState { .. })), "done jobs are not retried");
    }

    #[test]
    fn copies_limit_per_event_counts_active_and_done_jobs() {
        let f = fixture_with(QueueConfig { copies_limit_per_event: Some(3), ..Default::default() });
        let ev = f.event();
        let other = f.event();
        let c1 = f.composition(Some(ev));
        let c2 = f.composition(Some(ev));
        let c3 = f.composition(Some(other));
        f.queue.enqueue(c1, None, 2).unwrap();
        match f.queue.enqueue(c2, None, 2) {
            Err(QueueError::CopiesLimit { limit: 3, used: 2 }) => {}
            r => panic!("expected limit error, got {r:?}"),
        }
        // Another event has its own budget.
        f.queue.enqueue(c3, None, 3).unwrap();
        // One more copy still fits for the first event.
        f.queue.enqueue(c2, None, 1).unwrap();
    }

    #[test]
    fn enqueue_records_the_event_and_enforces_the_event_print_limit() {
        let f = fixture();
        let ev = f.event();
        f.db.conn().execute("UPDATE events SET max_prints = 3 WHERE id = ?1", [ev]).unwrap();
        let c1 = f.composition(Some(ev));
        let c2 = f.composition(Some(ev));
        let free = f.composition(None);
        let job = f.queue.enqueue(c1, None, 2).unwrap().job;
        let event_id: Option<i64> = f.db.conn().query_row("SELECT event_id FROM print_jobs WHERE id = ?1", [job.id], |r| r.get(0)).unwrap();
        assert_eq!(event_id, Some(ev));
        match f.queue.enqueue(c2, None, 2) {
            Err(QueueError::EventLimit(LimitCode::EventPrintLimit)) => {}
            r => panic!("expected event limit, got {r:?}"),
        }
        assert_eq!(QueueError::EventLimit(LimitCode::EventPrintLimit).to_string(), "event_print_limit");
        f.queue.enqueue(c2, None, 1).unwrap();
        // "No event" compositions are never limited and record NULL.
        let id = f.queue.enqueue(free, None, 9).unwrap().job.id;
        let none: Option<i64> = f.db.conn().query_row("SELECT event_id FROM print_jobs WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(none, None);
    }

    #[test]
    fn retry_is_blocked_when_the_event_budget_was_reused() {
        let f = fixture();
        let ev = f.event();
        f.db.conn().execute("UPDATE events SET max_prints = 2 WHERE id = ?1", [ev]).unwrap();
        let c1 = f.composition(Some(ev));
        let c2 = f.composition(Some(ev));
        let id = f.queue.enqueue(c1, None, 2).unwrap().job.id;
        f.queue.cancel(id).unwrap();
        f.queue.enqueue(c2, None, 2).unwrap();
        assert!(matches!(f.queue.retry(id), Err(QueueError::EventLimit(LimitCode::EventPrintLimit))));
    }

    #[test]
    fn cancelled_and_failed_jobs_free_copies_budget() {
        let f = fixture_with(QueueConfig { copies_limit_per_event: Some(2), ..Default::default() });
        let ev = f.event();
        let c1 = f.composition(Some(ev));
        let c2 = f.composition(Some(ev));
        let id = f.queue.enqueue(c1, None, 2).unwrap().job.id;
        f.queue.cancel(id).unwrap();
        f.queue.enqueue(c2, None, 2).unwrap();
        // Retrying the cancelled one would exceed the limit.
        assert!(matches!(f.queue.retry(id), Err(QueueError::CopiesLimit { .. })));
    }

    #[test]
    fn print_options_come_from_settings() {
        let f = fixture();
        f.db.set_setting(SETTING_PAPER, &PaperSpec::P10x15).unwrap();
        f.db.set_setting(SETTING_OVERSCAN_PCT, &3.5_f32).unwrap();
        f.db.set_setting(&calibration_key("Epson L3250"), &Calibration { offset_x_pct: 0.5, offset_y_pct: -0.5, scale_pct: 1.0 }).unwrap();
        let comp = f.composition(None);
        f.queue.enqueue(comp, None, 1).unwrap();
        f.queue.tick().unwrap();
        let o = &f.printer.jobs()[0].options;
        assert_eq!(o.paper, PaperSpec::P10x15);
        assert_eq!(o.overscan_pct, 3.5);
        assert_eq!(o.calibration.offset_x_pct, 0.5);
    }

    #[test]
    fn listener_receives_job_transitions_in_order() {
        let f = fixture();
        let comp = f.composition(None);
        let id = f.queue.enqueue(comp, None, 1).unwrap().job.id;
        f.queue.tick().unwrap();
        let states: Vec<JobState> = f.events.0.lock().unwrap().iter().filter_map(|e| match e {
            QueueEvent::Job { job } if job.id == id => Some(job.state),
            _ => None,
        }).collect();
        assert_eq!(states, vec![JobState::Queued, JobState::Printing, JobState::Done]);
    }

    #[test]
    fn worker_thread_drains_the_queue() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let printer = FakePrinter::with_default("P");
        let queue = Arc::new(PrintQueue::new(db.clone(), Arc::new(printer.clone()), Arc::new(SystemClock), QueueConfig { poll_ms: 20, ..Default::default() }));
        let path = dir.path().join("c.jpg");
        std::fs::write(&path, b"x").unwrap();
        db.conn().execute(
            "INSERT INTO compositions (layout_id, capture_ids, options, path, preview_path, width, height) VALUES ('l','[]','{}',?1,'p',1,1)",
            [path.to_string_lossy()],
        ).unwrap();
        let worker = PrintWorker::spawn(queue.clone());
        let id = queue.enqueue(1, None, 1).unwrap().job.id;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while queue.get(id).unwrap().state != JobState::Done {
            assert!(std::time::Instant::now() < deadline, "worker did not print in time");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(worker);
        assert_eq!(printer.jobs().len(), 1);
    }
}
