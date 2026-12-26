//! Event lifecycle (draft -> active -> closed), guest sessions and CSV export.
//!
//! All state lives in SQLite; the clock is injected so time-dependent rules are testable.
//! Methods hold the single connection lock for their whole check-then-write, which is what
//! makes "exactly one active event" race-free (the partial unique index is the backstop).

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::csv::{Cell, CsvWriter};
use super::limits::{self, LimitCode};
use super::model::{effective_settings, EffectiveSettings, Event, EventInput, EventOverrides, EventStatus};
use super::stats::{self, Scope, Stats, DEFAULT_PAPER_ROLL_SIZE, SETTING_PAPER_ROLL_SIZE};
use super::theme::EventTheme;
use crate::booth::settings::{self, ValidationIssue};
use crate::db::Db;
use crate::printing::queue::Clock;

#[derive(Debug, thiserror::Error)]
pub enum EventError {
    #[error("db error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("invalid event: {}", .0.iter().map(|i| format!("{}: {}", i.field, i.message)).collect::<Vec<_>>().join("; "))]
    Invalid(Vec<ValidationIssue>),
    #[error("event {0} not found")]
    NotFound(i64),
    #[error("another event ({0}) is already active; close it first")]
    AnotherActive(i64),
    #[error("event {id} is {status} and cannot {action}")]
    InvalidStatus { id: i64, status: &'static str, action: &'static str },
    #[error("event {0} has recorded data and cannot be deleted")]
    HasData(i64),
    /// Display is the stable code (`event_print_limit`, ...) the guest UI maps to a message.
    #[error("{0}")]
    Limit(LimitCode),
    #[error("session {0} not found")]
    SessionNotFound(i64),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionOutcome {
    Completed,
    Abandoned,
    Error,
}

impl SessionOutcome {
    fn as_str(self) -> &'static str {
        match self {
            SessionOutcome::Completed => "completed",
            SessionOutcome::Abandoned => "abandoned",
            SessionOutcome::Error => "error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: i64,
    pub event_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishSession {
    pub outcome: SessionOutcome,
    /// Only kept for `error` outcomes (`camera`, `compose`, ...).
    pub error_kind: Option<String>,
    pub shots_taken: u32,
    pub retakes: u32,
    pub printed_copies: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventSummary {
    pub closed_at: i64,
    pub stats: Stats,
}

const COLS: &str = "id, name, client_name, starts_at, ends_at, layout_id, design_remote_id, design_overlay_path, overrides, \
                    max_prints, max_sessions, hard_stop_at, status, drive_folder_id, created_at, updated_at, drive_folder_url, event_type, theme, \
                    (EXISTS(SELECT 1 FROM sessions WHERE event_id = events.id) OR EXISTS(SELECT 1 FROM captures WHERE event_id = events.id) \
                     OR EXISTS(SELECT 1 FROM compositions WHERE event_id = events.id) OR EXISTS(SELECT 1 FROM print_jobs WHERE event_id = events.id) \
                     OR EXISTS(SELECT 1 FROM media_jobs WHERE event_id = events.id) OR EXISTS(SELECT 1 FROM media WHERE event_id = events.id) \
                     OR EXISTS(SELECT 1 FROM uploads WHERE event_id = events.id)) AS has_data";

fn event_from_row(r: &Row<'_>) -> rusqlite::Result<Event> {
    let overrides: String = r.get(8)?;
    Ok(Event {
        id: r.get(0)?,
        name: r.get(1)?,
        client_name: r.get(2)?,
        starts_at: r.get(3)?,
        ends_at: r.get(4)?,
        layout_id: r.get(5)?,
        design_remote_id: r.get(6)?,
        design_overlay_path: r.get(7)?,
        overrides: serde_json::from_str::<EventOverrides>(&overrides).unwrap_or_default(),
        max_prints: r.get(9)?,
        max_sessions: r.get(10)?,
        hard_stop_at: r.get(11)?,
        status: EventStatus::parse(&r.get::<_, String>(12)?),
        drive_folder_id: r.get(13)?,
        created_at: r.get(14)?,
        updated_at: r.get(15)?,
        has_data: r.get(19)?,
        drive_folder_url: r.get(16)?,
        event_type: r.get(17)?,
        theme: r.get::<_, Option<String>>(18)?.and_then(|t| serde_json::from_str::<EventTheme>(&t).ok()).filter(|t| t.validate().is_ok()),
    })
}

fn get_event(conn: &Connection, id: i64) -> Result<Event, EventError> {
    conn.query_row(&format!("SELECT {COLS} FROM events WHERE id = ?1"), [id], event_from_row)
        .optional()?
        .ok_or(EventError::NotFound(id))
}

/// Ends the sessions of an event that can no longer finish them.
fn abandon_sessions(conn: &Connection, event_id: i64, now: i64) -> Result<(), EventError> {
    conn.execute(
        "UPDATE sessions SET ended_at=?2, outcome='abandoned', updated_at=datetime('now') WHERE event_id=?1 AND ended_at IS NULL",
        params![event_id, now],
    )?;
    Ok(())
}

fn active_event(conn: &Connection) -> Result<Option<Event>, EventError> {
    Ok(conn.query_row(&format!("SELECT {COLS} FROM events WHERE status = 'active'"), [], event_from_row).optional()?)
}

pub struct EventService {
    db: Db,
    clock: Arc<dyn Clock>,
}

impl EventService {
    pub fn new(db: Db, clock: Arc<dyn Clock>) -> Self {
        Self { db, clock }
    }

    pub fn create(&self, input: &EventInput) -> Result<Event, EventError> {
        input.validate().map_err(EventError::Invalid)?;
        let conn = self.db.conn();
        conn.execute(
            "INSERT INTO events (name, client_name, starts_at, ends_at, layout_id, overrides, max_prints, max_sessions, hard_stop_at, event_type)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                input.name.trim(),
                input.client_name.trim(),
                input.starts_at,
                input.ends_at,
                input.layout_id.trim(),
                serde_json::to_string(&input.overrides)?,
                input.max_prints,
                input.max_sessions,
                input.hard_stop_at,
                input.event_type
            ],
        )?;
        get_event(&conn, conn.last_insert_rowid())
    }

    /// Draft and active events are editable; closed ones are history.
    pub fn update(&self, id: i64, input: &EventInput) -> Result<Event, EventError> {
        input.validate().map_err(EventError::Invalid)?;
        let conn = self.db.conn();
        let current = get_event(&conn, id)?;
        if current.status == EventStatus::Closed {
            return Err(EventError::InvalidStatus { id, status: "closed", action: "be edited" });
        }
        conn.execute(
            "UPDATE events SET name=?2, client_name=?3, starts_at=?4, ends_at=?5, layout_id=?6, overrides=?7,
                    max_prints=?8, max_sessions=?9, hard_stop_at=?10, event_type=?11, updated_at=datetime('now')
             WHERE id=?1",
            params![
                id,
                input.name.trim(),
                input.client_name.trim(),
                input.starts_at,
                input.ends_at,
                input.layout_id.trim(),
                serde_json::to_string(&input.overrides)?,
                input.max_prints,
                input.max_sessions,
                input.hard_stop_at,
                input.event_type
            ],
        )?;
        get_event(&conn, id)
    }

    /// Merges a partial overrides patch under the connection lock, so concurrent quick settings never lose
    /// each other's changes. Allowed on draft and active events.
    pub fn update_overrides(&self, id: i64, patch: &serde_json::Value) -> Result<Event, EventError> {
        let conn = self.db.conn();
        let current = get_event(&conn, id)?;
        if current.status == EventStatus::Closed {
            return Err(EventError::InvalidStatus { id, status: "closed", action: "be edited" });
        }
        let overrides = current.overrides.patched(patch).map_err(EventError::Invalid)?;
        conn.execute("UPDATE events SET overrides=?2, updated_at=datetime('now') WHERE id=?1", params![id, serde_json::to_string(&overrides)?])?;
        get_event(&conn, id)
    }

    /// Stores (or clears) the event's guest screen colors.
    pub fn set_theme(&self, id: i64, theme: Option<&EventTheme>) -> Result<Event, EventError> {
        if let Some(t) = theme {
            t.validate().map_err(EventError::Invalid)?;
        }
        let conn = self.db.conn();
        let current = get_event(&conn, id)?;
        if current.status == EventStatus::Closed {
            return Err(EventError::InvalidStatus { id, status: "closed", action: "change its theme" });
        }
        let json = theme.map(serde_json::to_string).transpose()?;
        conn.execute("UPDATE events SET theme=?2, updated_at=datetime('now') WHERE id=?1", params![id, json])?;
        get_event(&conn, id)
    }

    /// Assigns (or clears) the event's platform design and its cached overlay path. Closed events are history.
    /// A different design drops the stored theme, which was derived from the previous one.
    pub fn set_design(&self, id: i64, remote_id: Option<&str>, overlay_path: Option<&str>) -> Result<Event, EventError> {
        let conn = self.db.conn();
        let current = get_event(&conn, id)?;
        if current.status == EventStatus::Closed {
            return Err(EventError::InvalidStatus { id, status: "closed", action: "change its design" });
        }
        conn.execute(
            "UPDATE events SET theme = CASE WHEN design_remote_id IS ?2 THEN theme END,
                    design_remote_id=?2, design_overlay_path=?3, updated_at=datetime('now') WHERE id=?1",
            params![id, remote_id, overlay_path],
        )?;
        get_event(&conn, id)
    }

    /// Stores the Drive folder the platform created for the event. Idempotent.
    pub fn set_drive_folder(&self, id: i64, folder_id: &str, folder_url: Option<&str>) -> Result<Event, EventError> {
        let conn = self.db.conn();
        get_event(&conn, id)?;
        conn.execute(
            "UPDATE events SET drive_folder_id=?2, drive_folder_url=?3, updated_at=datetime('now') WHERE id=?1",
            params![id, folder_id, folder_url],
        )?;
        get_event(&conn, id)
    }

    /// Remote key for the event (`eventId` of the Drive API). Generated once and persisted before the
    /// first call so a retry after a lost response reaches the same remote folder.
    pub fn drive_event_key(&self, id: i64) -> Result<String, EventError> {
        let conn = self.db.conn();
        get_event(&conn, id)?;
        let existing: Option<String> = conn.query_row("SELECT drive_event_key FROM events WHERE id=?1", [id], |r| r.get(0))?;
        if let Some(k) = existing {
            return Ok(k);
        }
        let mut bytes = [0u8; 12];
        getrandom::fill(&mut bytes).map_err(|e| EventError::Io(std::io::Error::other(e.to_string())))?;
        let key = format!("cab-{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>());
        conn.execute("UPDATE events SET drive_event_key=?2 WHERE id=?1", params![id, key])?;
        Ok(key)
    }

    /// Remote ids of designs that draft/active events still need (never evicted from the cache).
    pub fn protected_design_ids(&self) -> Result<Vec<String>, EventError> {
        let conn = self.db.conn();
        let mut st = conn.prepare("SELECT design_remote_id FROM events WHERE status IN ('draft','active') AND design_remote_id IS NOT NULL")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get(&self, id: i64) -> Result<Event, EventError> {
        get_event(&self.db.conn(), id)
    }

    /// Newest first.
    pub fn list(&self) -> Result<Vec<Event>, EventError> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM events ORDER BY id DESC"))?;
        let rows = stmt.query_map([], event_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn active(&self) -> Result<Option<Event>, EventError> {
        active_event(&self.db.conn())
    }

    pub fn active_id(&self) -> Option<i64> {
        self.active().ok().flatten().map(|e| e.id)
    }

    /// Explicit id wins; otherwise whatever event is active (`None` = "no event").
    pub fn resolve_event_id(&self, explicit: Option<i64>) -> Option<i64> {
        explicit.or_else(|| self.active_id())
    }

    /// Draft -> active. Refuses while another event is active.
    pub fn activate(&self, id: i64) -> Result<Event, EventError> {
        let conn = self.db.conn();
        let ev = get_event(&conn, id)?;
        if ev.status != EventStatus::Draft {
            return Err(EventError::InvalidStatus { id, status: ev.status.as_str(), action: "be activated" });
        }
        if let Some(other) = active_event(&conn)? {
            return Err(EventError::AnotherActive(other.id));
        }
        conn.execute("UPDATE events SET status='active', updated_at=datetime('now') WHERE id=?1", [id])?;
        get_event(&conn, id)
    }

    /// Makes `id` the active event, pausing the current one (back to draft, data intact) instead of finishing it.
    /// Sessions left open on the paused event are abandoned. Queued prints and uploads carry their own event id.
    pub fn switch_active(&self, id: i64) -> Result<Event, EventError> {
        let now = self.clock.now_ms();
        let conn = self.db.conn();
        let target = get_event(&conn, id)?;
        match target.status {
            EventStatus::Active => return Ok(target),
            EventStatus::Closed => return Err(EventError::InvalidStatus { id, status: "closed", action: "be activated" }),
            EventStatus::Draft => {}
        }
        let tx = conn.unchecked_transaction()?;
        if let Some(previous) = active_event(&tx)? {
            abandon_sessions(&tx, previous.id, now)?;
            // Pause before activating: the partial unique index allows one active row at any instant.
            tx.execute("UPDATE events SET status='draft', updated_at=datetime('now') WHERE id=?1", [previous.id])?;
        }
        tx.execute("UPDATE events SET status='active', updated_at=datetime('now') WHERE id=?1", [id])?;
        tx.commit()?;
        get_event(&conn, id)
    }

    /// Active -> closed: ends dangling sessions and stores a summary row with the final numbers.
    pub fn close(&self, id: i64, tz_offset_minutes: i32) -> Result<Event, EventError> {
        let roll = self.paper_roll_size();
        let now = self.clock.now_ms();
        let conn = self.db.conn();
        let ev = get_event(&conn, id)?;
        if ev.status != EventStatus::Active {
            return Err(EventError::InvalidStatus { id, status: ev.status.as_str(), action: "be closed" });
        }
        let tx = conn.unchecked_transaction()?;
        abandon_sessions(&tx, id, now)?;
        let final_stats = stats::compute(&tx, Scope::Event(id), tz_offset_minutes, roll)?;
        tx.execute(
            "INSERT INTO event_summaries (event_id, closed_at, stats) VALUES (?1, ?2, ?3)
             ON CONFLICT(event_id) DO UPDATE SET closed_at=excluded.closed_at, stats=excluded.stats, updated_at=datetime('now')",
            params![id, now, serde_json::to_string(&final_stats)?],
        )?;
        tx.execute("UPDATE events SET status='closed', updated_at=datetime('now') WHERE id=?1", [id])?;
        tx.commit()?;
        get_event(&conn, id)
    }

    pub fn summary(&self, id: i64) -> Result<Option<EventSummary>, EventError> {
        let row: Option<(i64, String)> = self
            .db
            .conn()
            .query_row("SELECT closed_at, stats FROM event_summaries WHERE event_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        row.map(|(closed_at, json)| Ok(EventSummary { closed_at, stats: serde_json::from_str(&json)? })).transpose()
    }

    /// Allowed unless the event is active or has any recorded data.
    pub fn delete(&self, id: i64) -> Result<(), EventError> {
        let conn = self.db.conn();
        let ev = get_event(&conn, id)?;
        if ev.status == EventStatus::Active {
            return Err(EventError::InvalidStatus { id, status: "active", action: "be deleted" });
        }
        if ev.has_data {
            return Err(EventError::HasData(id));
        }
        conn.execute("DELETE FROM events WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Global settings overlaid with the active event's overrides.
    pub fn effective_settings(&self) -> Result<EffectiveSettings, EventError> {
        let global = settings::load(&self.db);
        let active = self.active()?;
        Ok(effective_settings(&global, active.as_ref()))
    }

    /// Can a new guest session (printing the configured copies) start right now?
    pub fn start_gate(&self) -> Result<(), EventError> {
        let copies = self.effective_settings()?.settings.copies;
        limits::check_can_start(&self.db.conn(), self.clock.now_ms(), copies).map(|_| ()).map_err(EventError::Limit)
    }

    pub fn paper_roll_size(&self) -> u32 {
        self.db.get_setting::<u32>(SETTING_PAPER_ROLL_SIZE).ok().flatten().filter(|n| *n > 0).unwrap_or(DEFAULT_PAPER_ROLL_SIZE)
    }

    // --- sessions -----------------------------------------------------------------------

    /// Starts a session on the active event (or "no event"), enforcing its session limits.
    /// A session still open from before is closed as abandoned.
    pub fn start_session(&self) -> Result<SessionRecord, EventError> {
        self.start_session_as("guest")
    }

    /// `source` is `guest` or `manual`. Only guest sessions are gated by the event's session limits (the operator
    /// runs the console on purpose), and a session only abandons open sessions of its own source, so the operator
    /// console never kills a guest session or the other way round.
    pub fn start_session_as(&self, source: &str) -> Result<SessionRecord, EventError> {
        let now = self.clock.now_ms();
        let conn = self.db.conn();
        let event_id = if source == "guest" {
            limits::check_session(&conn, now).map_err(EventError::Limit)?
        } else {
            conn.query_row("SELECT id FROM events WHERE status = 'active'", [], |r| r.get(0)).optional()?
        };
        conn.execute(
            "UPDATE sessions SET ended_at=?2, outcome='abandoned', updated_at=datetime('now') WHERE event_id IS ?1 AND source = ?3 AND ended_at IS NULL",
            params![event_id, now, source],
        )?;
        conn.execute("INSERT INTO sessions (event_id, started_at, source) VALUES (?1, ?2, ?3)", params![event_id, now, source])?;
        Ok(SessionRecord { id: conn.last_insert_rowid(), event_id })
    }

    /// Idempotent: finishing a session that already ended keeps the first result.
    pub fn finish_session(&self, id: i64, f: &FinishSession) -> Result<(), EventError> {
        let now = self.clock.now_ms();
        let conn = self.db.conn();
        let kind = if f.outcome == SessionOutcome::Error { f.error_kind.as_deref() } else { None };
        let updated = conn.execute(
            "UPDATE sessions SET ended_at=?2, outcome=?3, error_kind=?4, shots_taken=?5, retakes=?6, printed_copies=?7, updated_at=datetime('now')
             WHERE id=?1 AND ended_at IS NULL",
            params![id, now, f.outcome.as_str(), kind, f.shots_taken, f.retakes, f.printed_copies],
        )?;
        if updated == 0 {
            let exists: Option<i64> = conn.query_row("SELECT id FROM sessions WHERE id=?1", [id], |r| r.get(0)).optional()?;
            if exists.is_none() {
                return Err(EventError::SessionNotFound(id));
            }
        }
        Ok(())
    }

    /// Crash recovery: sessions left open by a previous run can never finish.
    pub fn abandon_open_sessions(&self) -> Result<usize, EventError> {
        Ok(self.db.conn().execute(
            "UPDATE sessions SET ended_at=?1, outcome='abandoned', updated_at=datetime('now') WHERE ended_at IS NULL",
            [self.clock.now_ms()],
        )?)
    }

    // --- statistics and export ----------------------------------------------------------

    pub fn event_stats(&self, id: i64, tz_offset_minutes: i32) -> Result<Stats, EventError> {
        let roll = self.paper_roll_size();
        let conn = self.db.conn();
        get_event(&conn, id)?;
        Ok(stats::compute(&conn, Scope::Event(id), tz_offset_minutes, roll)?)
    }

    pub fn global_stats(&self, tz_offset_minutes: i32) -> Result<Stats, EventError> {
        let roll = self.paper_roll_size();
        Ok(stats::compute(&self.db.conn(), Scope::Global, tz_offset_minutes, roll)?)
    }

    /// Writes `event-<id>-<slug>.csv` (one row per session) and `event-<id>-<slug>-operator-actions.csv` (audit log)
    /// into `dir`; returns the sessions file path.
    pub fn export_event_csv(&self, id: i64, dir: &Path) -> Result<PathBuf, EventError> {
        let conn = self.db.conn();
        let ev = get_event(&conn, id)?;
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("event-{}-{}.csv", ev.id, slug(&ev.name)));
        write_sessions_csv(&conn, &ev, BufWriter::new(File::create(&path)?))?;
        // The operator audit log travels with the export as a second file.
        let audit_path = dir.join(format!("event-{}-{}-operator-actions.csv", ev.id, slug(&ev.name)));
        crate::manual::audit::write_csv(&conn, ev.id, &ev.name, BufWriter::new(File::create(&audit_path)?))?;
        Ok(path)
    }
}

/// ASCII-only file name fragment; anything else collapses into single dashes.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.chars().take(40).collect::<String>().trim_end_matches('-').to_string();
    if out.is_empty() { "event".into() } else { out }
}

pub const CSV_HEADER: [&str; 10] =
    ["event", "session_id", "started_at_utc", "ended_at_utc", "duration_seconds", "outcome", "error_kind", "shots", "retakes", "printed_copies"];

fn write_sessions_csv<W: std::io::Write>(conn: &Connection, ev: &Event, out: W) -> Result<W, EventError> {
    let mut csv = CsvWriter::new(out, &CSV_HEADER)?;
    let mut stmt = conn.prepare(
        "SELECT id,
                strftime('%Y-%m-%dT%H:%M:%SZ', started_at / 1000, 'unixepoch'),
                COALESCE(strftime('%Y-%m-%dT%H:%M:%SZ', ended_at / 1000, 'unixepoch'), ''),
                COALESCE(CAST((ended_at - started_at) / 1000 AS TEXT), ''),
                COALESCE(outcome, 'in_progress'), COALESCE(error_kind, ''), shots_taken, retakes, printed_copies
         FROM sessions WHERE event_id = ?1 ORDER BY started_at, id",
    )?;
    let mut rows = stmt.query([ev.id])?;
    while let Some(r) = rows.next()? {
        let plain = |i: usize| -> rusqlite::Result<Cell> {
            Ok(Cell::Plain(match r.get_ref(i)? {
                rusqlite::types::ValueRef::Integer(n) => n.to_string(),
                rusqlite::types::ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                _ => String::new(),
            }))
        };
        csv.row(&[
            Cell::Text(ev.name.clone()),
            plain(0)?,
            plain(1)?,
            plain(2)?,
            plain(3)?,
            plain(4)?,
            Cell::Text(r.get::<_, String>(5)?),
            plain(6)?,
            plain(7)?,
            plain(8)?,
        ])?;
    }
    Ok(csv.finish()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::model::Branding;
    use std::sync::atomic::{AtomicI64, Ordering};

    struct ManualClock(AtomicI64);
    impl Clock for ManualClock {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    struct Fx {
        db: Db,
        clock: Arc<ManualClock>,
        svc: EventService,
    }

    fn fx() -> Fx {
        let db = Db::open_in_memory().unwrap();
        let clock = Arc::new(ManualClock(AtomicI64::new(1_000_000)));
        let svc = EventService::new(db.clone(), clock.clone());
        Fx { db, clock, svc }
    }

    fn input(name: &str) -> EventInput {
        EventInput { name: name.into(), layout_id: "10X15-1".into(), ..Default::default() }
    }

    fn finish(outcome: SessionOutcome) -> FinishSession {
        FinishSession { outcome, error_kind: None, shots_taken: 4, retakes: 1, printed_copies: 2 }
    }

    fn print_job(db: &Db, event: i64, state: &str, copies: u32) {
        db.conn().execute("INSERT INTO print_jobs (event_id, printer, state, copies) VALUES (?1, 'P', ?2, ?3)", params![event, state, copies]).unwrap();
    }

    #[test]
    fn switching_pauses_the_previous_event_without_finishing_it() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        let b = f.svc.create(&input("B")).unwrap();
        f.svc.activate(a.id).unwrap();
        let open = f.svc.start_session().unwrap();
        print_job(&f.db, a.id, "queued", 2);

        let now = f.svc.switch_active(b.id).unwrap();
        assert_eq!((now.id, now.status), (b.id, EventStatus::Active));
        let paused = f.svc.get(a.id).unwrap();
        assert_eq!(paused.status, EventStatus::Draft);
        assert!(paused.has_data, "a paused event does not look new");
        assert!(!now.has_data);
        assert_eq!(f.svc.summary(a.id).unwrap(), None, "no final summary: it is not closed");
        let (ended, outcome): (Option<i64>, String) =
            f.db.conn().query_row("SELECT ended_at, outcome FROM sessions WHERE id=?1", [open.id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((ended, outcome.as_str()), (Some(1_000_000), "abandoned"));
        let queued: (i64, String) = f.db.conn().query_row("SELECT event_id, state FROM print_jobs", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(queued, (a.id, "queued".to_string()), "queued prints stay with their event");
    }

    #[test]
    fn switching_back_keeps_the_numbers_and_the_event_can_still_be_closed() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        let b = f.svc.create(&input("B")).unwrap();
        f.svc.switch_active(a.id).unwrap();
        let s = f.svc.start_session().unwrap();
        f.svc.finish_session(s.id, &finish(SessionOutcome::Completed)).unwrap();
        f.svc.switch_active(b.id).unwrap();
        assert_eq!(f.svc.event_stats(a.id, 0).unwrap().sessions_total, 1);
        f.svc.switch_active(a.id).unwrap();
        assert_eq!(f.svc.active_id(), Some(a.id));
        assert_eq!(f.svc.event_stats(a.id, 0).unwrap().sessions_completed, 1);
        assert_eq!(f.svc.close(a.id, 0).unwrap().status, EventStatus::Closed);
    }

    #[test]
    fn switching_to_the_active_event_changes_nothing() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        f.svc.activate(a.id).unwrap();
        let open = f.svc.start_session().unwrap();
        assert_eq!(f.svc.switch_active(a.id).unwrap().status, EventStatus::Active);
        let ended: Option<i64> = f.db.conn().query_row("SELECT ended_at FROM sessions WHERE id=?1", [open.id], |r| r.get(0)).unwrap();
        assert_eq!(ended, None, "the running session goes on");
    }

    #[test]
    fn a_closed_or_missing_target_leaves_the_active_event_alone() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        let b = f.svc.create(&input("B")).unwrap();
        f.svc.activate(a.id).unwrap();
        f.svc.close(a.id, 0).unwrap();
        f.svc.activate(b.id).unwrap();
        assert!(matches!(f.svc.switch_active(a.id), Err(EventError::InvalidStatus { .. })));
        assert!(matches!(f.svc.switch_active(999), Err(EventError::NotFound(999))));
        assert_eq!(f.svc.active_id(), Some(b.id));
    }

    #[test]
    fn a_paused_event_with_data_cannot_be_deleted_and_keeps_its_design_protected() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        let b = f.svc.create(&input("B")).unwrap();
        f.svc.set_design(a.id, Some("d1"), None).unwrap();
        f.svc.activate(a.id).unwrap();
        // A clip alone is data too.
        f.db.conn().execute("INSERT INTO media (event_id, kind, path, created_at) VALUES (?1, 'video', 'v.mp4', 0)", [a.id]).unwrap();
        f.svc.switch_active(b.id).unwrap();
        assert!(matches!(f.svc.delete(a.id), Err(EventError::HasData(_))));
        assert_eq!(f.svc.protected_design_ids().unwrap(), ["d1"]);
    }

    #[test]
    fn set_design_assigns_clears_and_protects_open_events_only() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        let b = f.svc.create(&input("B")).unwrap();
        let ev = f.svc.set_design(a.id, Some("d1"), Some("C:/c/x.png")).unwrap();
        assert_eq!((ev.design_remote_id.as_deref(), ev.design_overlay_path.as_deref()), (Some("d1"), Some("C:/c/x.png")));
        f.svc.set_design(b.id, Some("d2"), None).unwrap();
        let mut p = f.svc.protected_design_ids().unwrap();
        p.sort();
        assert_eq!(p, ["d1", "d2"]);
        f.svc.activate(a.id).unwrap();
        f.svc.close(a.id, 0).unwrap();
        assert_eq!(f.svc.protected_design_ids().unwrap(), ["d2"]);
        assert!(f.svc.set_design(a.id, None, None).is_err(), "closed events are history");
        assert_eq!(f.svc.set_design(b.id, None, None).unwrap().design_remote_id, None);
    }

    #[test]
    fn update_keeps_the_assigned_design() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        f.svc.set_design(a.id, Some("d1"), Some("p")).unwrap();
        let ev = f.svc.update(a.id, &input("A2")).unwrap();
        assert_eq!(ev.design_remote_id.as_deref(), Some("d1"));
    }

    #[test]
    fn event_type_and_theme_roundtrip_and_a_design_change_drops_the_theme() {
        let f = fx();
        let a = f.svc.create(&EventInput { event_type: Some("empresa".into()), ..input("A") }).unwrap();
        assert_eq!((a.event_type.as_deref(), a.theme), (Some("empresa"), None));
        assert_eq!(f.svc.update(a.id, &input("A")).unwrap().event_type, None);

        f.svc.set_design(a.id, Some("d1"), Some("p")).unwrap();
        let themed = f.svc.set_theme(a.id, Some(&EventTheme::veko())).unwrap();
        assert_eq!(themed.theme, Some(EventTheme::veko()));
        assert_eq!(f.svc.set_design(a.id, Some("d1"), Some("p2")).unwrap().theme, Some(EventTheme::veko()), "same design keeps it");
        assert_eq!(f.svc.set_design(a.id, Some("d2"), Some("p")).unwrap().theme, None);

        let unreadable = EventTheme { ink: "#b80d1a".into(), ..EventTheme::veko() };
        assert!(matches!(f.svc.set_theme(a.id, Some(&unreadable)), Err(EventError::Invalid(_))));
        f.db.conn().execute("UPDATE events SET theme='junk' WHERE id=?1", [a.id]).unwrap();
        assert_eq!(f.svc.get(a.id).unwrap().theme, None, "a corrupt theme never breaks the event");
    }

    #[test]
    fn update_overrides_merges_a_partial_patch_on_an_active_event() {
        let f = fx();
        let stored = EventOverrides {
            copies: Some(2),
            welcome_text: Some("hola".into()),
            branding: Branding { title: Some("Boda".into()), accent_color: None },
            ..Default::default()
        };
        let a = f.svc.create(&EventInput { overrides: stored, ..input("A") }).unwrap();
        f.svc.activate(a.id).unwrap();
        let patch = serde_json::json!({"countdownSeconds": 5, "welcomeText": null, "branding": {"accentColor": "#112233"}, "upload": {"sessionVideo": false}});
        let o = f.svc.update_overrides(a.id, &patch).unwrap().overrides;
        assert_eq!((o.copies, o.countdown_seconds, o.welcome_text.as_deref()), (Some(2), Some(5), None), "absent keeps, null clears");
        assert_eq!((o.branding.title.as_deref(), o.branding.accent_color.as_deref()), (Some("Boda"), Some("#112233")));
        assert_eq!(o.upload.session_video, Some(false));
        assert_eq!(f.svc.effective_settings().unwrap().settings.countdown_seconds, 5);
    }

    #[test]
    fn update_overrides_rejects_bad_patches_without_writing() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        for patch in [
            serde_json::json!({"countdownSeconds": 99}),
            serde_json::json!({"countdownSeconds": "3"}),
            serde_json::json!({"nope": 1}),
            serde_json::json!({"upload": {"nope": true}}),
            serde_json::json!({"branding": null}),
            serde_json::json!([1]),
        ] {
            assert!(matches!(f.svc.update_overrides(a.id, &patch), Err(EventError::Invalid(_))), "{patch}");
        }
        assert_eq!(f.svc.get(a.id).unwrap().overrides, EventOverrides::default());
        assert!(matches!(f.svc.update_overrides(999, &serde_json::json!({})), Err(EventError::NotFound(999))));
        f.svc.activate(a.id).unwrap();
        f.svc.close(a.id, 0).unwrap();
        assert!(matches!(f.svc.update_overrides(a.id, &serde_json::json!({})), Err(EventError::InvalidStatus { .. })));
    }

    #[test]
    fn create_stores_a_draft_with_overrides_and_limits() {
        let f = fx();
        let i = EventInput {
            client_name: "Ana".into(),
            max_prints: Some(100),
            max_sessions: Some(50),
            hard_stop_at: Some(9_999),
            overrides: EventOverrides { copies: Some(2), branding: Branding { title: Some("Boda".into()), accent_color: None }, ..Default::default() },
            ..input(" Boda de Ana ")
        };
        let ev = f.svc.create(&i).unwrap();
        assert_eq!((ev.name.as_str(), ev.status, ev.max_prints, ev.max_sessions, ev.hard_stop_at), ("Boda de Ana", EventStatus::Draft, Some(100), Some(50), Some(9_999)));
        assert_eq!(f.svc.get(ev.id).unwrap().overrides, i.overrides);
        assert_eq!((ev.design_remote_id, ev.drive_folder_id), (None, None));
    }

    #[test]
    fn drive_folder_is_stored_and_event_key_is_stable() {
        let f = fx();
        let ev = f.svc.create(&input("Boda")).unwrap();
        let key = f.svc.drive_event_key(ev.id).unwrap();
        assert!(key.starts_with("cab-") && key.len() > 8);
        assert_eq!(f.svc.drive_event_key(ev.id).unwrap(), key, "same key on every call");
        let ev = f.svc.set_drive_folder(ev.id, "F1", Some("https://drive.example/F1")).unwrap();
        assert_eq!((ev.drive_folder_id.as_deref(), ev.drive_folder_url.as_deref()), (Some("F1"), Some("https://drive.example/F1")));
        assert!(f.svc.set_drive_folder(999, "x", None).is_err());
    }

    #[test]
    fn create_and_update_reject_invalid_input_without_writing() {
        let f = fx();
        assert!(matches!(f.svc.create(&EventInput::default()), Err(EventError::Invalid(_))));
        assert!(f.svc.list().unwrap().is_empty());
        let ev = f.svc.create(&input("A")).unwrap();
        assert!(matches!(f.svc.update(ev.id, &input("")), Err(EventError::Invalid(_))));
        assert_eq!(f.svc.get(ev.id).unwrap().name, "A");
    }

    #[test]
    fn update_edits_draft_and_active_but_not_closed() {
        let f = fx();
        let ev = f.svc.create(&input("A")).unwrap();
        assert_eq!(f.svc.update(ev.id, &input("A2")).unwrap().name, "A2");
        f.svc.activate(ev.id).unwrap();
        assert_eq!(f.svc.update(ev.id, &input("A3")).unwrap().name, "A3");
        f.svc.close(ev.id, 0).unwrap();
        assert!(matches!(f.svc.update(ev.id, &input("A4")), Err(EventError::InvalidStatus { .. })));
        assert!(matches!(f.svc.update(99, &input("x")), Err(EventError::NotFound(99))));
    }

    #[test]
    fn only_one_event_can_be_active_at_a_time() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        let b = f.svc.create(&input("B")).unwrap();
        assert_eq!(f.svc.active_id(), None);
        f.svc.activate(a.id).unwrap();
        assert!(matches!(f.svc.activate(b.id), Err(EventError::AnotherActive(id)) if id == a.id));
        assert_eq!(f.svc.active_id(), Some(a.id));
        f.svc.close(a.id, 0).unwrap();
        assert_eq!(f.svc.active_id(), None);
        assert_eq!(f.svc.activate(b.id).unwrap().status, EventStatus::Active);
        assert_eq!(f.svc.list().unwrap().iter().filter(|e| e.status == EventStatus::Active).count(), 1);
    }

    #[test]
    fn status_transitions_are_one_way() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        assert!(matches!(f.svc.close(a.id, 0), Err(EventError::InvalidStatus { .. })), "a draft cannot be closed");
        f.svc.activate(a.id).unwrap();
        assert!(matches!(f.svc.activate(a.id), Err(EventError::InvalidStatus { .. })));
        f.svc.close(a.id, 0).unwrap();
        assert!(matches!(f.svc.activate(a.id), Err(EventError::InvalidStatus { .. })), "closed events stay closed");
        assert!(matches!(f.svc.close(a.id, 0), Err(EventError::InvalidStatus { .. })));
    }

    #[test]
    fn delete_only_when_not_active_and_without_data() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        f.svc.delete(a.id).unwrap();
        assert!(matches!(f.svc.get(a.id), Err(EventError::NotFound(_))));

        let b = f.svc.create(&input("B")).unwrap();
        f.svc.activate(b.id).unwrap();
        assert!(matches!(f.svc.delete(b.id), Err(EventError::InvalidStatus { .. })));
        f.svc.start_session().unwrap();
        f.svc.close(b.id, 0).unwrap();
        assert!(matches!(f.svc.delete(b.id), Err(EventError::HasData(_))));

        let c = f.svc.create(&input("C")).unwrap();
        f.db.conn().execute("INSERT INTO captures (event_id, path, width, height, kind) VALUES (?1, 'a', 1, 1, 'still')", [c.id]).unwrap();
        assert!(matches!(f.svc.delete(c.id), Err(EventError::HasData(_))), "a draft with captures keeps its data");
    }

    #[test]
    fn closing_stores_a_summary_row_and_abandons_open_sessions() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        f.svc.activate(a.id).unwrap();
        let s1 = f.svc.start_session().unwrap();
        f.svc.finish_session(s1.id, &finish(SessionOutcome::Completed)).unwrap();
        f.svc.start_session().unwrap(); // left open
        f.clock.0.store(2_000_000, Ordering::SeqCst);
        f.svc.close(a.id, 0).unwrap();

        let sum = f.svc.summary(a.id).unwrap().expect("summary row");
        assert_eq!(sum.closed_at, 2_000_000);
        assert_eq!((sum.stats.sessions_total, sum.stats.sessions_completed, sum.stats.sessions_abandoned), (2, 1, 1));
        assert_eq!(sum.stats.shots_total, 4);
        let open: i64 = f.db.conn().query_row("SELECT COUNT(*) FROM sessions WHERE ended_at IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(open, 0);
        assert_eq!(f.svc.summary(12345).unwrap(), None);
    }

    #[test]
    fn resolve_event_id_prefers_explicit_then_active() {
        let f = fx();
        assert_eq!(f.svc.resolve_event_id(None), None);
        let a = f.svc.create(&input("A")).unwrap();
        f.svc.activate(a.id).unwrap();
        assert_eq!(f.svc.resolve_event_id(None), Some(a.id));
        assert_eq!(f.svc.resolve_event_id(Some(42)), Some(42));
    }

    #[test]
    fn effective_settings_follow_the_active_event() {
        let f = fx();
        assert_eq!(f.svc.effective_settings().unwrap().settings.copies, 1);
        let i = EventInput { overrides: EventOverrides { copies: Some(3), ..Default::default() }, layout_id: "10X15-7".into(), ..input("A") };
        let a = f.svc.create(&i).unwrap();
        assert_eq!(f.svc.effective_settings().unwrap().settings.copies, 1, "drafts do not apply");
        f.svc.activate(a.id).unwrap();
        let e = f.svc.effective_settings().unwrap();
        assert_eq!((e.settings.copies, e.settings.layout_id.as_str(), e.event_id), (3, "10X15-7", Some(a.id)));
        f.svc.close(a.id, 0).unwrap();
        assert_eq!(f.svc.effective_settings().unwrap().settings.copies, 1);
    }

    // --- limits -------------------------------------------------------------------------

    #[test]
    fn print_limit_counts_queued_printing_and_done_copies_only() {
        let f = fx();
        let a = f.svc.create(&EventInput { max_prints: Some(5), ..input("A") }).unwrap();
        {
            let conn = f.db.conn();
            assert_eq!(limits::check_print(&conn, Some(a.id), 5), Ok(()));
            assert_eq!(limits::check_print(&conn, Some(a.id), 6), Err(LimitCode::EventPrintLimit));
        }
        print_job(&f.db, a.id, "done", 2);
        print_job(&f.db, a.id, "queued", 1);
        print_job(&f.db, a.id, "failed", 4);
        print_job(&f.db, a.id, "cancelled", 4);
        let conn = f.db.conn();
        assert_eq!(limits::prints_used(&conn, a.id).unwrap(), 3);
        assert_eq!(limits::check_print(&conn, Some(a.id), 2), Ok(()));
        assert_eq!(limits::check_print(&conn, Some(a.id), 3), Err(LimitCode::EventPrintLimit));
    }

    #[test]
    fn print_limit_never_applies_without_an_event_or_a_limit() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        print_job(&f.db, a.id, "done", 1000);
        let conn = f.db.conn();
        assert_eq!(limits::check_print(&conn, None, 999), Ok(()));
        assert_eq!(limits::check_print(&conn, Some(a.id), 999), Ok(()));
    }

    #[test]
    fn session_limit_blocks_the_session_after_the_last_allowed_one() {
        let f = fx();
        let a = f.svc.create(&EventInput { max_sessions: Some(2), ..input("A") }).unwrap();
        f.svc.activate(a.id).unwrap();
        for _ in 0..2 {
            let s = f.svc.start_session().unwrap();
            f.svc.finish_session(s.id, &finish(SessionOutcome::Abandoned)).unwrap();
        }
        assert!(matches!(f.svc.start_session(), Err(EventError::Limit(LimitCode::EventSessionLimit))));
        assert!(matches!(f.svc.start_gate(), Err(EventError::Limit(LimitCode::EventSessionLimit))));
    }

    #[test]
    fn hard_stop_blocks_sessions_from_that_instant_on() {
        let f = fx();
        let a = f.svc.create(&EventInput { hard_stop_at: Some(1_500_000), ..input("A") }).unwrap();
        f.svc.activate(a.id).unwrap();
        f.clock.0.store(1_499_999, Ordering::SeqCst);
        f.svc.start_session().unwrap();
        f.clock.0.store(1_500_000, Ordering::SeqCst);
        assert!(matches!(f.svc.start_session(), Err(EventError::Limit(LimitCode::EventHardStop))));
    }

    #[test]
    fn start_gate_also_requires_paper_for_the_configured_copies() {
        let f = fx();
        let i = EventInput { max_prints: Some(3), overrides: EventOverrides { copies: Some(2), ..Default::default() }, ..input("A") };
        let a = f.svc.create(&i).unwrap();
        f.svc.activate(a.id).unwrap();
        assert!(f.svc.start_gate().is_ok());
        print_job(&f.db, a.id, "done", 2);
        assert!(matches!(f.svc.start_gate(), Err(EventError::Limit(LimitCode::EventPrintLimit))), "1 print left but 2 copies are needed");
    }

    #[test]
    fn limit_errors_display_as_their_stable_code() {
        assert_eq!(EventError::Limit(LimitCode::EventPrintLimit).to_string(), "event_print_limit");
        assert_eq!(LimitCode::EventSessionLimit.code(), "event_session_limit");
        assert_eq!(LimitCode::EventHardStop.to_string(), "event_hard_stop");
    }

    // --- sessions -----------------------------------------------------------------------

    #[test]
    fn session_without_active_event_is_recorded_as_no_event() {
        let f = fx();
        let s = f.svc.start_session().unwrap();
        assert_eq!(s.event_id, None);
        let ev: Option<i64> = f.db.conn().query_row("SELECT event_id FROM sessions WHERE id=?1", [s.id], |r| r.get(0)).unwrap();
        assert_eq!(ev, None);
    }

    #[test]
    fn session_lifecycle_records_times_outcome_and_counters() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        f.svc.activate(a.id).unwrap();
        let s = f.svc.start_session().unwrap();
        assert_eq!(s.event_id, Some(a.id));
        f.clock.0.store(1_090_000, Ordering::SeqCst);
        f.svc.finish_session(s.id, &finish(SessionOutcome::Completed)).unwrap();
        let row: (i64, i64, String, Option<String>, u32, u32, u32) = f
            .db
            .conn()
            .query_row("SELECT started_at, ended_at, outcome, error_kind, shots_taken, retakes, printed_copies FROM sessions WHERE id=?1", [s.id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })
            .unwrap();
        assert_eq!(row, (1_000_000, 1_090_000, "completed".into(), None, 4, 1, 2));
    }

    #[test]
    fn error_outcome_keeps_its_kind_other_outcomes_drop_it() {
        let f = fx();
        let s1 = f.svc.start_session().unwrap();
        f.svc.finish_session(s1.id, &FinishSession { error_kind: Some("camera".into()), ..finish(SessionOutcome::Error) }).unwrap();
        let s2 = f.svc.start_session().unwrap();
        f.svc.finish_session(s2.id, &FinishSession { error_kind: Some("camera".into()), ..finish(SessionOutcome::Abandoned) }).unwrap();
        let conn = f.db.conn();
        let mut stmt = conn.prepare("SELECT error_kind FROM sessions ORDER BY id").unwrap();
        let kinds: Vec<Option<String>> = stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(kinds, vec![Some("camera".to_string()), None]);
    }

    #[test]
    fn finishing_twice_keeps_the_first_result_and_unknown_ids_fail() {
        let f = fx();
        let s = f.svc.start_session().unwrap();
        f.svc.finish_session(s.id, &finish(SessionOutcome::Completed)).unwrap();
        f.svc.finish_session(s.id, &finish(SessionOutcome::Abandoned)).unwrap();
        let outcome: String = f.db.conn().query_row("SELECT outcome FROM sessions WHERE id=?1", [s.id], |r| r.get(0)).unwrap();
        assert_eq!(outcome, "completed");
        assert!(matches!(f.svc.finish_session(999, &finish(SessionOutcome::Completed)), Err(EventError::SessionNotFound(999))));
    }

    #[test]
    fn starting_a_session_abandons_the_one_left_open() {
        let f = fx();
        let first = f.svc.start_session().unwrap();
        f.clock.0.store(1_200_000, Ordering::SeqCst);
        f.svc.start_session().unwrap();
        let (outcome, ended): (String, i64) =
            f.db.conn().query_row("SELECT outcome, ended_at FROM sessions WHERE id=?1", [first.id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((outcome.as_str(), ended), ("abandoned", 1_200_000));
    }

    #[test]
    fn abandon_open_sessions_recovers_after_a_crash() {
        let f = fx();
        let done = f.svc.start_session().unwrap();
        f.svc.finish_session(done.id, &finish(SessionOutcome::Completed)).unwrap();
        f.svc.start_session().unwrap();
        assert_eq!(f.svc.abandon_open_sessions().unwrap(), 1);
        assert_eq!(f.svc.abandon_open_sessions().unwrap(), 0);
    }

    // --- stats facade and export --------------------------------------------------------

    #[test]
    fn csv_export_adds_the_operator_actions_file() {
        let f = fx();
        let a = f.svc.create(&input("Boda")).unwrap();
        crate::manual::audit::record(&f.db.conn(), 1_000, Some(a.id), "delete_hard", &[7], &serde_json::json!({})).unwrap();
        let dir = tempfile::tempdir().unwrap();
        f.svc.export_event_csv(a.id, dir.path()).unwrap();
        let text = std::fs::read_to_string(dir.path().join(format!("event-{}-boda-operator-actions.csv", a.id))).unwrap();
        assert!(text.contains("delete_hard") && text.contains(&crate::manual::audit::CSV_HEADER.join(",")), "{text}");
    }

    #[test]
    fn manual_sessions_skip_limits_and_never_abandon_guest_sessions() {
        let f = fx();
        let mut input = input("Cap");
        input.max_sessions = Some(1);
        let a = f.svc.create(&input).unwrap();
        f.svc.activate(a.id).unwrap();
        let guest = f.svc.start_session().unwrap();
        let manual = f.svc.start_session_as("manual").unwrap();
        let manual2 = f.svc.start_session_as("manual").unwrap();
        let conn = f.db.conn();
        let outcome = |id: i64| conn.query_row("SELECT COALESCE(outcome, 'open') FROM sessions WHERE id = ?1", [id], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(outcome(guest.id), "open", "operator sessions leave the guest session alone");
        assert_eq!((outcome(manual.id).as_str(), outcome(manual2.id).as_str()), ("abandoned", "open"));
        let src: String = conn.query_row("SELECT source FROM sessions WHERE id = ?1", [manual2.id], |r| r.get(0)).unwrap();
        assert_eq!(src, "manual");
    }

    #[test]
    fn stats_use_the_configured_paper_roll_size() {
        let f = fx();
        let a = f.svc.create(&input("A")).unwrap();
        print_job(&f.db, a.id, "done", 50);
        assert_eq!(f.svc.event_stats(a.id, 0).unwrap().paper_roll_size, DEFAULT_PAPER_ROLL_SIZE);
        f.db.set_setting(SETTING_PAPER_ROLL_SIZE, &100_u32).unwrap();
        let s = f.svc.event_stats(a.id, 0).unwrap();
        assert_eq!((s.paper_roll_size, s.paper_rolls_used, s.paper_rolls_needed), (100, 0.5, 1));
        assert_eq!(f.svc.global_stats(0).unwrap().prints_total, 50);
        assert!(matches!(f.svc.event_stats(999, 0), Err(EventError::NotFound(999))));
    }

    #[test]
    fn csv_export_has_bom_header_and_one_row_per_session() {
        let f = fx();
        let a = f.svc.create(&input("Fiesta de Año, \"Ñandú\"")).unwrap();
        f.svc.activate(a.id).unwrap();
        let s = f.svc.start_session().unwrap();
        f.clock.0.store(1_060_000, Ordering::SeqCst);
        f.svc.finish_session(s.id, &FinishSession { error_kind: Some("camera".into()), ..finish(SessionOutcome::Error) }).unwrap();
        f.svc.start_session().unwrap(); // in progress

        let dir = tempfile::tempdir().unwrap();
        let path = f.svc.export_event_csv(a.id, &dir.path().join("exports")).unwrap();
        assert_eq!(path.file_name().unwrap().to_str().unwrap(), format!("event-{}-fiesta-de-a-o-and.csv", a.id));
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
        let text = String::from_utf8(bytes).unwrap();
        let lines: Vec<&str> = text.trim_start_matches('\u{feff}').split("\r\n").filter(|l| !l.is_empty()).collect();
        assert_eq!(lines[0], CSV_HEADER.join(","));
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], "\"Fiesta de Año, \"\"Ñandú\"\"\",1,1970-01-01T00:16:40Z,1970-01-01T00:17:40Z,60,error,camera,4,1,2");
        assert!(lines[2].ends_with(",,,in_progress,,0,0,0"), "{}", lines[2]);
    }

    #[test]
    fn slug_is_ascii_and_bounded() {
        assert_eq!(slug("Boda de Ana!"), "boda-de-ana");
        assert_eq!(slug("¡¡¡"), "event");
        assert_eq!(slug(&"a".repeat(100)).len(), 40);
    }
}
