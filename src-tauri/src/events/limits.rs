//! Event limits, checked in Rust before a session starts or a print is enqueued.
//! Failures carry a stable code the guest UI maps to a friendly message.

use std::fmt;

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum LimitCode {
    EventPrintLimit,
    EventSessionLimit,
    EventHardStop,
}

impl LimitCode {
    pub fn code(self) -> &'static str {
        match self {
            LimitCode::EventPrintLimit => "event_print_limit",
            LimitCode::EventSessionLimit => "event_session_limit",
            LimitCode::EventHardStop => "event_hard_stop",
        }
    }
}

impl fmt::Display for LimitCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Copies already counted against the event: everything queued, printing or done.
pub fn prints_used(conn: &Connection, event_id: i64) -> Result<u32, rusqlite::Error> {
    conn.query_row(
        "SELECT COALESCE(SUM(copies), 0) FROM print_jobs WHERE event_id = ?1 AND state IN ('queued', 'printing', 'done')",
        [event_id],
        |r| r.get(0),
    )
}

/// `event_id = None` ("no event") is never limited.
pub fn check_print(conn: &Connection, event_id: Option<i64>, copies: u32) -> Result<(), LimitCode> {
    let Some(event_id) = event_id else { return Ok(()) };
    let limit: Option<u32> = conn
        .query_row("SELECT max_prints FROM events WHERE id = ?1", [event_id], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
        .flatten();
    let Some(limit) = limit else { return Ok(()) };
    let used = prints_used(conn, event_id).map_err(|_| LimitCode::EventPrintLimit)?;
    if used.saturating_add(copies) > limit { Err(LimitCode::EventPrintLimit) } else { Ok(()) }
}

/// Session limits of the active event. Returns its id (`None` when no event is active).
pub fn check_session(conn: &Connection, now_ms: i64) -> Result<Option<i64>, LimitCode> {
    let row: Option<(i64, Option<u32>, Option<i64>)> = conn
        .query_row("SELECT id, max_sessions, hard_stop_at FROM events WHERE status = 'active'", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(|_| LimitCode::EventHardStop)?;
    let Some((id, max_sessions, hard_stop)) = row else { return Ok(None) };
    if hard_stop.is_some_and(|stop| now_ms >= stop) {
        return Err(LimitCode::EventHardStop);
    }
    if let Some(max) = max_sessions {
        let started: u32 = conn
            .query_row("SELECT COUNT(*) FROM sessions WHERE event_id = ?1", [id], |r| r.get(0))
            .map_err(|_| LimitCode::EventSessionLimit)?;
        if started >= max {
            return Err(LimitCode::EventSessionLimit);
        }
    }
    Ok(Some(id))
}

/// Can a guest start a session that will print `copies` copies?
pub fn check_can_start(conn: &Connection, now_ms: i64, copies: u32) -> Result<Option<i64>, LimitCode> {
    let event = check_session(conn, now_ms)?;
    check_print(conn, event, copies)?;
    Ok(event)
}
