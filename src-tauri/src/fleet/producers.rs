//! Turns local changes into outbox items. Each producer scans only what changed since its watermark, so the cost
//! of a scan is proportional to the change, not to the history. Payloads carry business data only: never the PIN,
//! API key, file paths or calibration.

use rusqlite::params;
use serde_json::{json, Value};

use super::store::{NewItem, Store};
use super::time::{iso_from_ms, iso_from_sqlite};
use super::SyncKind;
use crate::db::{Db, DbError};

/// Recent writes are left for the next scan so a change committed in the same instant is never skipped.
const GRACE_MS: i64 = 2_000;

/// Runs every producer; returns how many items were queued.
pub fn scan_all(store: &Store, db: &Db) -> Result<usize, DbError> {
    Ok(scan_events(store, db)? + scan_summaries(store, db)? + scan_session_counts(store, db)?)
}

pub fn scan_events(store: &Store, db: &Db) -> Result<usize, DbError> {
    let wm = store.watermark(SyncKind::EventUpsert);
    // `updated_at` has one-second resolution: only whole seconds strictly in the past are scanned.
    let upper = (store.now_ms() - GRACE_MS).div_euclid(1000);
    if upper <= wm {
        return Ok(0);
    }
    let items = {
        let conn = db.conn();
        let mut st = conn.prepare(
            "SELECT id, name, client_name, starts_at, ends_at, layout_id, design_remote_id, max_prints, max_sessions, hard_stop_at, status,
                    updated_at, CAST(strftime('%s', updated_at) AS INTEGER) AS ts
             FROM events WHERE ts > ?1 AND ts <= ?2 ORDER BY ts, id",
        )?;
        let rows = st.query_map(params![wm, upper], |r| {
            let id: i64 = r.get(0)?;
            let ts: i64 = r.get(12)?;
            let updated: String = r.get(11)?;
            Ok(NewItem {
                key: format!("ev:{id}:{ts}"),
                kind: SyncKind::EventUpsert,
                occurred_at: iso_from_sqlite(&updated),
                payload: json!({
                    "eventId": id.to_string(),
                    "name": r.get::<_, String>(1)?,
                    "clientName": r.get::<_, String>(2)?,
                    "startsAt": r.get::<_, Option<String>>(3)?,
                    "endsAt": r.get::<_, Option<String>>(4)?,
                    "layoutId": r.get::<_, String>(5)?,
                    "designId": r.get::<_, Option<String>>(6)?,
                    "maxPrints": r.get::<_, Option<i64>>(7)?,
                    "maxSessions": r.get::<_, Option<i64>>(8)?,
                    "hardStopAt": r.get::<_, Option<i64>>(9)?.map(iso_from_ms),
                    "status": r.get::<_, String>(10)?,
                }),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    store.enqueue(&items, Some((SyncKind::EventUpsert, upper)))
}

pub fn scan_summaries(store: &Store, db: &Db) -> Result<usize, DbError> {
    let wm = store.watermark(SyncKind::EventSummary);
    let upper = store.now_ms() - GRACE_MS;
    if upper <= wm {
        return Ok(0);
    }
    let items = {
        let conn = db.conn();
        let mut st = conn.prepare("SELECT event_id, closed_at, stats FROM event_summaries WHERE closed_at > ?1 AND closed_at <= ?2 ORDER BY closed_at, event_id")?;
        let rows = st.query_map(params![wm, upper], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?;
        let mut items = Vec::new();
        for row in rows {
            let (id, closed_at, stats) = row?;
            let Ok(stats) = serde_json::from_str::<Value>(&stats) else { continue };
            items.push(NewItem {
                key: format!("sum:{id}:{closed_at}"),
                kind: SyncKind::EventSummary,
                occurred_at: iso_from_ms(closed_at),
                payload: json!({"eventId": id.to_string(), "closedAt": iso_from_ms(closed_at), "stats": stats}),
            });
        }
        items
    };
    store.enqueue(&items, Some((SyncKind::EventSummary, upper)))
}

/// Finished sessions since the last scan, aggregated per event (sessions without an event are not reported).
pub fn scan_session_counts(store: &Store, db: &Db) -> Result<usize, DbError> {
    let wm = store.watermark(SyncKind::SessionCounts);
    let upper = store.now_ms() - GRACE_MS;
    if upper <= wm {
        return Ok(0);
    }
    let items = {
        let conn = db.conn();
        let mut st = conn.prepare(
            "SELECT event_id, COUNT(*), COALESCE(SUM(outcome='completed'),0), COALESCE(SUM(outcome='abandoned'),0), COALESCE(SUM(outcome='error'),0),
                    COALESCE(SUM(shots_taken),0), COALESCE(SUM(retakes),0), COALESCE(SUM(printed_copies),0)
             FROM sessions WHERE event_id IS NOT NULL AND ended_at > ?1 AND ended_at <= ?2 GROUP BY event_id ORDER BY event_id",
        )?;
        let rows = st.query_map(params![wm, upper], |r| {
            let id: i64 = r.get(0)?;
            Ok(NewItem {
                key: format!("cnt:{id}:{wm}-{upper}"),
                kind: SyncKind::SessionCounts,
                occurred_at: iso_from_ms(upper),
                payload: json!({
                    "eventId": id.to_string(), "from": iso_from_ms(wm), "to": iso_from_ms(upper),
                    "sessions": r.get::<_, i64>(1)?, "completed": r.get::<_, i64>(2)?, "abandoned": r.get::<_, i64>(3)?, "errors": r.get::<_, i64>(4)?,
                    "shots": r.get::<_, i64>(5)?, "retakes": r.get::<_, i64>(6)?, "printedCopies": r.get::<_, i64>(7)?,
                }),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    store.enqueue(&items, Some((SyncKind::SessionCounts, upper)))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::fleet::store::tests::ManualClock;
    use std::sync::{atomic::AtomicI64, Arc};

    // 2026-01-01T00:00:00Z
    const T0: i64 = 1_767_225_600_000;

    fn setup() -> (Store, Db, Arc<ManualClock>) {
        let db = Db::open_in_memory().unwrap();
        let clock = Arc::new(ManualClock(AtomicI64::new(T0)));
        (Store::new(db.clone(), clock.clone()), db, clock)
    }

    fn payloads(s: &Store, kind: SyncKind) -> Vec<Value> {
        s.due(1000).unwrap().into_iter().filter(|i| i.kind == kind).map(|i| i.payload).collect()
    }

    #[test]
    fn event_changes_are_queued_once_with_business_fields_only() {
        let (s, db, clock) = setup();
        db.conn()
            .execute(
                "INSERT INTO events (id, name, client_name, layout_id, design_overlay_path, drive_folder_id, status, updated_at)
                 VALUES (1, 'Boda', 'Ana', '10X15-1', 'C:/secret/overlay.png', 'drv-1', 'active', '2026-01-01 00:00:00')",
                [],
            )
            .unwrap();
        clock.0.store(T0 + 10_000, Ordering::SeqCst);
        assert_eq!(scan_events(&s, &db).unwrap(), 1);
        assert_eq!(scan_events(&s, &db).unwrap(), 0, "unchanged event is not re-sent");
        let p = payloads(&s, SyncKind::EventUpsert);
        assert_eq!(p[0]["eventId"], "1");
        assert_eq!(p[0]["name"], "Boda");
        assert_eq!(p[0]["status"], "active");
        let text = p[0].to_string();
        assert!(!text.contains("secret") && !text.contains("drv-1") && !text.contains("overlay"), "{text}");
        assert_eq!(s.due(10).unwrap()[0].occurred_at, "2026-01-01T00:00:00Z");
        // A later edit produces a new item (new key) for the same event.
        db.conn().execute("UPDATE events SET name='Boda 2', updated_at='2026-01-01 00:00:20' WHERE id=1", []).unwrap();
        clock.0.store(T0 + 30_000, Ordering::SeqCst);
        assert_eq!(scan_events(&s, &db).unwrap(), 1);
        assert_eq!(s.counts().pending, 2);
    }

    #[test]
    fn events_inside_the_grace_window_wait_for_the_next_scan() {
        let (s, db, clock) = setup();
        db.conn().execute("INSERT INTO events (id, name, updated_at) VALUES (1, 'x', '2026-01-01 00:00:09')", []).unwrap();
        clock.0.store(T0 + 10_000, Ordering::SeqCst); // upper = 8s
        assert_eq!(scan_events(&s, &db).unwrap(), 0);
        clock.0.store(T0 + 12_000, Ordering::SeqCst); // upper = 10s
        assert_eq!(scan_events(&s, &db).unwrap(), 1);
    }

    #[test]
    fn closed_event_summary_is_queued_with_its_stats() {
        let (s, db, clock) = setup();
        db.conn().execute("INSERT INTO events (id, name) VALUES (3, 'e')", []).unwrap();
        db.conn().execute("INSERT INTO event_summaries (event_id, closed_at, stats) VALUES (3, ?1, '{\"sessionsTotal\":9}')", [T0 + 1_000]).unwrap();
        clock.0.store(T0 + 10_000, Ordering::SeqCst);
        assert_eq!(scan_summaries(&s, &db).unwrap(), 1);
        assert_eq!(scan_summaries(&s, &db).unwrap(), 0);
        let item = s.due(10).unwrap().remove(0);
        assert_eq!((item.key.as_str(), item.kind), ("sum:3:1767225601000", SyncKind::EventSummary));
        assert_eq!(item.payload["stats"]["sessionsTotal"], 9);
        assert_eq!(item.payload["eventId"], "3");
    }

    #[test]
    fn session_counts_aggregate_new_finished_sessions_per_event_in_disjoint_windows() {
        let (s, db, clock) = setup();
        {
            let c = db.conn();
            c.execute("INSERT INTO events (id, name) VALUES (1,'a'),(2,'b')", []).unwrap();
            let ins = "INSERT INTO sessions (event_id, started_at, ended_at, outcome, shots_taken, retakes, printed_copies) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
            c.execute(ins, params![1, T0, T0 + 1_000, "completed", 4, 1, 2]).unwrap();
            c.execute(ins, params![1, T0, T0 + 2_000, "abandoned", 1, 0, 0]).unwrap();
            c.execute(ins, params![2, T0, T0 + 3_000, "error", 0, 0, 0]).unwrap();
            c.execute("INSERT INTO sessions (event_id, started_at) VALUES (1, ?1)", [T0]).unwrap(); // still open: not counted
            c.execute("INSERT INTO sessions (event_id, started_at, ended_at, outcome) VALUES (NULL, ?1, ?2, 'completed')", params![T0, T0 + 500]).unwrap();
        }
        clock.0.store(T0 + 10_000, Ordering::SeqCst);
        assert_eq!(scan_session_counts(&s, &db).unwrap(), 2);
        let p = payloads(&s, SyncKind::SessionCounts);
        let e1 = p.iter().find(|v| v["eventId"] == "1").unwrap();
        assert_eq!((e1["sessions"].as_i64(), e1["completed"].as_i64(), e1["abandoned"].as_i64(), e1["shots"].as_i64(), e1["retakes"].as_i64(), e1["printedCopies"].as_i64()), (Some(2), Some(1), Some(1), Some(5), Some(1), Some(2)));
        assert_eq!(scan_session_counts(&s, &db).unwrap(), 0, "no double counting");
        // A session finishing later lands in the next window only.
        db.conn().execute("UPDATE sessions SET ended_at=?1, outcome='completed' WHERE event_id=1 AND ended_at IS NULL", [T0 + 15_000]).unwrap();
        clock.0.store(T0 + 20_000, Ordering::SeqCst);
        assert_eq!(scan_session_counts(&s, &db).unwrap(), 1);
        assert_eq!(s.counts().pending, 3);
    }

    #[test]
    fn scan_all_is_incremental_and_idempotent() {
        let (s, db, clock) = setup();
        db.conn().execute("INSERT INTO events (id, name, updated_at) VALUES (1, 'x', '2026-01-01 00:00:00')", []).unwrap();
        clock.0.store(T0 + 10_000, Ordering::SeqCst);
        assert_eq!(scan_all(&s, &db).unwrap(), 1);
        assert_eq!(scan_all(&s, &db).unwrap(), 0);
    }
}
