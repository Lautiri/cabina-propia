//! Statistics, aggregated in SQL on the `(event_id, ...)` indexes. Nothing is loaded row by row
//! except the tiny hourly and error-kind groupings.

use std::collections::BTreeMap;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

pub const SETTING_PAPER_ROLL_SIZE: &str = "print.paper_roll_size";
pub const DEFAULT_PAPER_ROLL_SIZE: u32 = 700;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every row, including "no event" ones.
    Global,
    Event(i64),
}

impl Scope {
    fn param(self) -> Option<i64> {
        match self {
            Scope::Global => None,
            Scope::Event(id) => Some(id),
        }
    }

    /// `WHERE` clause on the table's `event_id`; `?1` is always bound to the event id (NULL = global).
    fn filter(self, extra: &str) -> String {
        let base = match self {
            Scope::Global => "WHERE ?1 IS NULL",
            Scope::Event(_) => "WHERE event_id = ?1",
        };
        if extra.is_empty() { base.to_string() } else { format!("{base} AND {extra}") }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub sessions_total: u32,
    pub sessions_completed: u32,
    pub sessions_abandoned: u32,
    pub sessions_error: u32,
    /// completed / finished sessions (0 when none finished).
    pub completion_rate: f64,
    pub shots_total: u32,
    pub retakes_total: u32,
    pub captures_total: u32,
    /// Copies of print jobs that finished printing.
    pub prints_total: u32,
    pub print_jobs_done: u32,
    pub print_jobs_failed: u32,
    /// Extra attempts beyond the first, summed over all jobs.
    pub print_retries: u32,
    /// Drive uploads: finished, waiting (queued/uploading/completing) and failed.
    #[serde(default)]
    pub uploads_done: u32,
    #[serde(default)]
    pub uploads_pending: u32,
    #[serde(default)]
    pub uploads_failed: u32,
    /// Finished clips by kind (`video`, `gif`, `boomerang`).
    #[serde(default)]
    pub clips_by_kind: BTreeMap<String, u32>,
    #[serde(default)]
    pub clips_failed: u32,
    /// Average encode time of finished clips, in milliseconds.
    #[serde(default)]
    pub clip_avg_encode_ms: Option<f64>,
    /// Average duration of completed sessions.
    pub avg_session_seconds: Option<f64>,
    /// Sessions started per local hour of day (24 entries).
    pub hourly: Vec<u32>,
    pub peak_hour: Option<u32>,
    pub paper_roll_size: u32,
    pub paper_rolls_used: f64,
    pub paper_rolls_needed: u32,
    pub errors_by_kind: BTreeMap<String, u32>,
}

pub(crate) fn sessions_sql(scope: Scope) -> String {
    format!(
        "SELECT COUNT(*),
                COALESCE(SUM(outcome = 'completed'), 0),
                COALESCE(SUM(outcome = 'abandoned'), 0),
                COALESCE(SUM(outcome = 'error'), 0),
                COALESCE(SUM(shots_taken), 0),
                COALESCE(SUM(retakes), 0),
                AVG(CASE WHEN outcome = 'completed' THEN (ended_at - started_at) / 1000.0 END)
         FROM sessions {}",
        scope.filter("")
    )
}

pub(crate) fn hourly_sql(scope: Scope) -> String {
    format!(
        "SELECT CAST(strftime('%H', started_at / 1000, 'unixepoch', printf('%+d minutes', ?2)) AS INTEGER) AS h, COUNT(*)
         FROM sessions {} GROUP BY h",
        scope.filter("")
    )
}

pub(crate) fn errors_sql(scope: Scope) -> String {
    format!("SELECT COALESCE(error_kind, 'unknown'), COUNT(*) FROM sessions {} GROUP BY 1", scope.filter("outcome = 'error'"))
}

pub(crate) fn prints_sql(scope: Scope) -> String {
    format!(
        "SELECT COALESCE(SUM(CASE WHEN state = 'done' THEN copies END), 0),
                COALESCE(SUM(state = 'done'), 0),
                COALESCE(SUM(state = 'failed'), 0),
                COALESCE(SUM(MAX(attempts - 1, 0)), 0)
         FROM print_jobs {}",
        scope.filter("")
    )
}

pub(crate) fn uploads_sql(scope: Scope) -> String {
    format!(
        "SELECT COALESCE(SUM(state = 'done'), 0),
                COALESCE(SUM(state IN ('queued', 'uploading', 'completing')), 0),
                COALESCE(SUM(state = 'failed'), 0)
         FROM uploads {}",
        scope.filter("")
    )
}

pub(crate) fn clips_sql(scope: Scope) -> String {
    format!("SELECT kind, COUNT(*), AVG(encode_ms) FROM media_jobs {} GROUP BY kind", scope.filter("state = 'done'"))
}

pub(crate) fn clips_failed_sql(scope: Scope) -> String {
    format!("SELECT COUNT(*) FROM media_jobs {}", scope.filter("state = 'failed'"))
}

pub(crate) fn captures_sql(scope: Scope) -> String {
    format!("SELECT COUNT(*) FROM captures {}", scope.filter(""))
}

/// `tz_offset_minutes` is minutes east of UTC (so UTC-3 is -180); it only shifts the hourly histogram.
pub fn compute(conn: &Connection, scope: Scope, tz_offset_minutes: i32, paper_roll_size: u32) -> Result<Stats, rusqlite::Error> {
    let ev = scope.param();
    let (total, completed, abandoned, error, shots, retakes, avg): (u32, u32, u32, u32, u32, u32, Option<f64>) =
        conn.query_row(&sessions_sql(scope), params![ev], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        })?;
    let finished = completed + abandoned + error;

    let mut hourly = vec![0u32; 24];
    {
        let mut stmt = conn.prepare(&hourly_sql(scope))?;
        let rows = stmt.query_map(params![ev, tz_offset_minutes], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?)))?;
        for row in rows {
            let (h, n) = row?;
            if let Some(slot) = usize::try_from(h).ok().and_then(|h| hourly.get_mut(h)) {
                *slot = n;
            }
        }
    }
    // Earliest hour wins a tie.
    let peak_hour = hourly
        .iter()
        .enumerate()
        .filter(|(_, n)| **n > 0)
        .fold(None::<(usize, u32)>, |best, (h, &n)| match best {
            Some((_, bn)) if bn >= n => best,
            _ => Some((h, n)),
        })
        .map(|(h, _)| h as u32);

    let mut errors_by_kind = BTreeMap::new();
    {
        let mut stmt = conn.prepare(&errors_sql(scope))?;
        let rows = stmt.query_map(params![ev], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))?;
        for row in rows {
            let (kind, n) = row?;
            errors_by_kind.insert(kind, n);
        }
    }

    let (prints_total, done, failed, retries): (u32, u32, u32, u32) =
        conn.query_row(&prints_sql(scope), params![ev], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    if failed > 0 {
        errors_by_kind.insert("print".into(), failed);
    }
    let (uploads_done, uploads_pending, uploads_failed): (u32, u32, u32) =
        conn.query_row(&uploads_sql(scope), params![ev], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let mut clips_by_kind = BTreeMap::new();
    let (mut encode_sum, mut encode_n) = (0.0f64, 0u32);
    {
        let mut stmt = conn.prepare(&clips_sql(scope))?;
        let rows = stmt.query_map(params![ev], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?, r.get::<_, Option<f64>>(2)?)))?;
        for row in rows {
            let (kind, n, avg) = row?;
            if let Some(avg) = avg {
                encode_sum += avg * f64::from(n);
                encode_n += n;
            }
            clips_by_kind.insert(kind, n);
        }
    }
    let clips_failed: u32 = conn.query_row(&clips_failed_sql(scope), params![ev], |r| r.get(0))?;
    if clips_failed > 0 {
        errors_by_kind.insert("media".into(), clips_failed);
    }
    let captures_total: u32 = conn.query_row(&captures_sql(scope), params![ev], |r| r.get(0))?;

    let (paper_rolls_used, paper_rolls_needed) = if paper_roll_size == 0 {
        (0.0, 0)
    } else {
        (prints_total as f64 / paper_roll_size as f64, prints_total.div_ceil(paper_roll_size))
    };

    Ok(Stats {
        sessions_total: total,
        sessions_completed: completed,
        sessions_abandoned: abandoned,
        sessions_error: error,
        completion_rate: if finished == 0 { 0.0 } else { completed as f64 / finished as f64 },
        shots_total: shots,
        retakes_total: retakes,
        captures_total,
        prints_total,
        print_jobs_done: done,
        print_jobs_failed: failed,
        print_retries: retries,
        uploads_done,
        uploads_pending,
        uploads_failed,
        clips_by_kind,
        clips_failed,
        clip_avg_encode_ms: (encode_n > 0).then(|| encode_sum / f64::from(encode_n)),
        avg_session_seconds: avg,
        hourly,
        peak_hour,
        paper_roll_size,
        paper_rolls_used,
        paper_rolls_needed,
        errors_by_kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    const H: i64 = 3_600_000;
    /// 2026-05-01 00:00:00 UTC in unix ms.
    const DAY: i64 = 1_777_593_600_000;

    fn db_with_events() -> Db {
        let db = Db::open_in_memory().unwrap();
        db.conn().execute("INSERT INTO events (name, layout_id) VALUES ('A', 'l'), ('B', 'l')", []).unwrap();
        db
    }

    #[allow(clippy::too_many_arguments)]
    fn session(db: &Db, event: Option<i64>, start: i64, dur_s: Option<i64>, outcome: Option<&str>, kind: Option<&str>, shots: u32, retakes: u32) {
        db.conn()
            .execute(
                "INSERT INTO sessions (event_id, started_at, ended_at, outcome, error_kind, shots_taken, retakes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![event, start, dur_s.map(|d| start + d * 1000), outcome, kind, shots, retakes],
            )
            .unwrap();
    }

    fn job(db: &Db, event: Option<i64>, state: &str, copies: u32, attempts: u32) {
        db.conn()
            .execute(
                "INSERT INTO print_jobs (event_id, printer, state, copies, attempts) VALUES (?1, 'P', ?2, ?3, ?4)",
                params![event, state, copies, attempts],
            )
            .unwrap();
    }

    fn capture(db: &Db, event: Option<i64>) {
        db.conn().execute("INSERT INTO captures (event_id, path, width, height, kind) VALUES (?1, 'a', 1, 1, 'still')", [event]).unwrap();
    }

    /// Event 1: 3 completed (60s, 120s, 90s), 1 abandoned, 1 error(camera), 1 in progress. Event 2 and "no event" add noise.
    fn seeded() -> Db {
        let db = db_with_events();
        session(&db, Some(1), DAY + 20 * H, Some(60), Some("completed"), None, 4, 0);
        session(&db, Some(1), DAY + 20 * H + 1000, Some(120), Some("completed"), None, 4, 1);
        session(&db, Some(1), DAY + 21 * H, Some(90), Some("completed"), None, 3, 0);
        session(&db, Some(1), DAY + 21 * H + 5, Some(10), Some("abandoned"), None, 1, 0);
        session(&db, Some(1), DAY + 22 * H, Some(5), Some("error"), Some("camera"), 0, 0);
        session(&db, Some(1), DAY + 22 * H + 9, None, None, None, 0, 0);
        session(&db, Some(2), DAY + 3 * H, Some(30), Some("completed"), None, 2, 0);
        session(&db, None, DAY + 3 * H, Some(40), Some("error"), Some("compose"), 0, 0);
        job(&db, Some(1), "done", 2, 1);
        job(&db, Some(1), "done", 1, 3);
        job(&db, Some(1), "failed", 1, 5);
        job(&db, Some(1), "cancelled", 1, 0);
        job(&db, Some(1), "queued", 1, 0);
        job(&db, Some(2), "done", 5, 1);
        job(&db, None, "failed", 1, 2);
        for e in [Some(1), Some(1), Some(1), Some(2), None] {
            capture(&db, e);
        }
        db
    }

    fn upload(db: &Db, event: Option<i64>, state: &str) {
        db.conn().execute("INSERT INTO uploads (event_id, state) VALUES (?1, ?2)", params![event, state]).unwrap();
    }

    fn clip_job(db: &Db, event: Option<i64>, kind: &str, state: &str, encode_ms: Option<i64>) {
        db.conn()
            .execute("INSERT INTO media_jobs (event_id, kind, spec, state, encode_ms) VALUES (?1, ?2, '{}', ?3, ?4)", params![event, kind, state, encode_ms])
            .unwrap();
    }

    #[test]
    fn clips_are_counted_by_kind_with_encode_time_and_failures() {
        let db = seeded();
        for (e, k, st, ms) in [
            (Some(1), "video", "done", Some(4000)),
            (Some(1), "video", "done", Some(2000)),
            (Some(1), "gif", "done", Some(900)),
            (Some(1), "boomerang", "done", None),
            (Some(1), "video", "failed", Some(100)),
            (Some(1), "gif", "cancelled", None),
            (Some(1), "gif", "queued", None),
            (Some(2), "video", "done", Some(10_000)),
            (None, "gif", "failed", None),
        ] {
            clip_job(&db, e, k, st, ms);
        }
        let s = ev1(&db);
        assert_eq!(s.clips_by_kind.get("video"), Some(&2));
        assert_eq!(s.clips_by_kind.get("gif"), Some(&1));
        assert_eq!(s.clips_by_kind.get("boomerang"), Some(&1));
        assert_eq!(s.clips_failed, 1);
        assert_eq!(s.errors_by_kind.get("media"), Some(&1));
        assert_eq!(s.clip_avg_encode_ms, Some(2300.0), "(4000+2000+900)/3, jobs without a timing are skipped");
        let g = compute(&db.conn(), Scope::Global, 0, 700).unwrap();
        assert_eq!((g.clips_by_kind.get("video"), g.clips_failed), (Some(&3), 2));
        let empty = compute(&Db::open_in_memory().unwrap().conn(), Scope::Global, 0, 700).unwrap();
        assert!(empty.clips_by_kind.is_empty() && empty.clip_avg_encode_ms.is_none());
    }

    #[test]
    fn uploads_are_counted_per_event_and_globally() {
        let db = seeded();
        for (e, st) in [(Some(1), "done"), (Some(1), "done"), (Some(1), "queued"), (Some(1), "uploading"), (Some(1), "completing"), (Some(1), "failed"), (Some(1), "cancelled"), (Some(2), "done"), (None, "queued")] {
            upload(&db, e, st);
        }
        let s = ev1(&db);
        assert_eq!((s.uploads_done, s.uploads_pending, s.uploads_failed), (2, 3, 1), "cancelled uploads count nowhere");
        let g = compute(&db.conn(), Scope::Global, 0, 700).unwrap();
        assert_eq!((g.uploads_done, g.uploads_pending, g.uploads_failed), (3, 4, 1));
        let none = compute(&db.conn(), Scope::Event(2), 0, 700).unwrap();
        assert_eq!((none.uploads_done, none.uploads_pending), (1, 0));
    }

    fn ev1(db: &Db) -> Stats {
        compute(&db.conn(), Scope::Event(1), 0, 700).unwrap()
    }

    #[test]
    fn session_counts_and_completion_rate_only_use_finished_sessions() {
        let s = ev1(&seeded());
        assert_eq!((s.sessions_total, s.sessions_completed, s.sessions_abandoned, s.sessions_error), (6, 3, 1, 1));
        assert!((s.completion_rate - 0.6).abs() < 1e-9, "3 of 5 finished, the in-progress one is ignored");
    }

    #[test]
    fn shots_retakes_and_captures_are_summed_per_event() {
        let s = ev1(&seeded());
        assert_eq!((s.shots_total, s.retakes_total, s.captures_total), (12, 1, 3));
    }

    #[test]
    fn average_duration_covers_completed_sessions_only() {
        assert_eq!(ev1(&seeded()).avg_session_seconds, Some(90.0));
    }

    #[test]
    fn prints_count_done_copies_failures_and_retries() {
        let s = ev1(&seeded());
        assert_eq!(s.prints_total, 3, "2 + 1 copies of done jobs");
        assert_eq!((s.print_jobs_done, s.print_jobs_failed), (2, 1));
        assert_eq!(s.print_retries, 0 + 2 + 4, "attempts beyond the first: 0, 2, 4 (cancelled/queued have none)");
    }

    #[test]
    fn hourly_histogram_and_peak_hour() {
        let s = ev1(&seeded());
        assert_eq!(s.hourly.len(), 24);
        assert_eq!((s.hourly[20], s.hourly[21], s.hourly[22]), (2, 2, 2));
        assert_eq!(s.hourly.iter().sum::<u32>(), 6);
        assert_eq!(s.peak_hour, Some(20), "earliest hour wins a tie");
    }

    #[test]
    fn hourly_histogram_shifts_with_the_timezone_offset() {
        let db = seeded();
        let s = compute(&db.conn(), Scope::Event(1), -180, 700).unwrap();
        assert_eq!((s.hourly[17], s.hourly[18], s.hourly[19]), (2, 2, 2));
        let s = compute(&db.conn(), Scope::Event(1), 240, 700).unwrap();
        assert_eq!((s.hourly[0], s.hourly[1], s.hourly[2]), (2, 2, 2), "20h-22h UTC wrap past midnight at +4h");
    }

    #[test]
    fn peak_hour_picks_the_busiest_hour() {
        let db = db_with_events();
        session(&db, Some(1), DAY + 5 * H, Some(1), Some("completed"), None, 1, 0);
        session(&db, Some(1), DAY + 9 * H, Some(1), Some("completed"), None, 1, 0);
        session(&db, Some(1), DAY + 9 * H + 10, Some(1), Some("completed"), None, 1, 0);
        assert_eq!(ev1(&db).peak_hour, Some(9));
    }

    #[test]
    fn errors_by_kind_merge_session_errors_and_print_failures() {
        let s = ev1(&seeded());
        assert_eq!(s.errors_by_kind, BTreeMap::from([("camera".to_string(), 1), ("print".to_string(), 1)]));
    }

    #[test]
    fn session_errors_without_a_kind_are_unknown() {
        let db = db_with_events();
        session(&db, Some(1), DAY, Some(1), Some("error"), None, 0, 0);
        assert_eq!(ev1(&db).errors_by_kind.get("unknown"), Some(&1));
    }

    #[test]
    fn paper_usage_is_prints_per_roll() {
        let db = seeded();
        let s = compute(&db.conn(), Scope::Event(1), 0, 2).unwrap();
        assert_eq!((s.paper_roll_size, s.paper_rolls_needed), (2, 2));
        assert!((s.paper_rolls_used - 1.5).abs() < 1e-9);
        let s = compute(&db.conn(), Scope::Event(1), 0, 0).unwrap();
        assert_eq!((s.paper_rolls_used, s.paper_rolls_needed), (0.0, 0), "a zero roll size must not divide by zero");
    }

    #[test]
    fn global_scope_includes_every_event_and_no_event_rows() {
        let db = seeded();
        let g = compute(&db.conn(), Scope::Global, 0, 700).unwrap();
        assert_eq!((g.sessions_total, g.sessions_completed, g.sessions_error), (8, 4, 2));
        assert_eq!(g.prints_total, 8);
        assert_eq!((g.print_jobs_failed, g.captures_total), (2, 5));
        assert_eq!(g.errors_by_kind, BTreeMap::from([("camera".to_string(), 1), ("compose".to_string(), 1), ("print".to_string(), 2)]));
    }

    #[test]
    fn empty_database_yields_zeroes() {
        let db = Db::open_in_memory().unwrap();
        let g = compute(&db.conn(), Scope::Global, 0, 700).unwrap();
        assert_eq!((g.sessions_total, g.prints_total, g.peak_hour, g.avg_session_seconds), (0, 0, None, None));
        assert_eq!(g.completion_rate, 0.0);
        assert!(g.errors_by_kind.is_empty());
    }

    fn plan(conn: &Connection, sql: &str, scope: Scope) -> String {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let n = stmt.parameter_count();
        let args: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Integer(scope.param().unwrap_or(0)), rusqlite::types::Value::Integer(0)];
        let rows = stmt.query_map(rusqlite::params_from_iter(args.into_iter().take(n)), |r| r.get::<_, String>(3)).unwrap();
        rows.map(|r| r.unwrap()).collect::<Vec<_>>().join(" | ")
    }

    #[test]
    fn event_scoped_queries_use_the_event_indexes() {
        let db = seeded();
        let conn = db.conn();
        let scope = Scope::Event(1);
        for (sql, index) in [
            (sessions_sql(scope), "idx_sessions_event_started"),
            (hourly_sql(scope), "idx_sessions_event_started"),
            (errors_sql(scope), "idx_sessions_event_started"),
            (prints_sql(scope), "idx_print_jobs_event_created"),
            (captures_sql(scope), "idx_captures_event_created"),
        ] {
            let p = plan(&conn, &sql, scope);
            assert!(p.contains(index) && p.contains("SEARCH"), "expected {index} in plan: {p}");
        }
    }
}
