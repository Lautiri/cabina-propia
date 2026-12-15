//! Operator reprints: respects the event print limit, lets the operator override it with an explicit confirmation
//! and records every override in the audit log.

use serde_json::json;

use super::audit;
use crate::db::Db;
use crate::printing::queue::{ManualEnqueue, PrintQueue, QueueError};

/// Queues `copies` of a composition. A limit breach without `override_confirmed` returns `NeedsConfirm`
/// and queues nothing; with it, the job is queued and the override is audited.
pub fn reprint(
    queue: &PrintQueue,
    db: &Db,
    now_ms: i64,
    composition_id: i64,
    printer: Option<&str>,
    copies: u32,
    override_confirmed: bool,
) -> Result<ManualEnqueue, QueueError> {
    let result = queue.enqueue_manual(composition_id, printer, copies, override_confirmed)?;
    if let ManualEnqueue::Queued { job, overridden } = &result {
        let conn = db.conn();
        let event_id: Option<i64> = conn
            .query_row("SELECT event_id FROM compositions WHERE id = ?1", [composition_id], |r| r.get(0))
            .ok()
            .flatten();
        if let Some(b) = overridden {
            audit::record(&conn, now_ms, event_id, "reprint_override", &[composition_id], &json!({"copies": copies, "limit": b.limit, "used": b.used, "jobId": job.id}))?;
        } else {
            audit::record(&conn, now_ms, event_id, "reprint", &[composition_id], &json!({"copies": copies, "jobId": job.id}))?;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manual::rules::Breach;
    use crate::printing::fake::FakePrinter;
    use crate::printing::queue::{QueueConfig, SystemClock};
    use std::sync::Arc;

    fn setup(max_prints: Option<u32>, global: Option<u32>) -> (Db, PrintQueue, i64) {
        let db = Db::open_in_memory().unwrap();
        {
            let conn = db.conn();
            conn.execute("INSERT INTO events (name, max_prints) VALUES ('e', ?1)", [max_prints]).unwrap();
            conn.execute(
                "INSERT INTO compositions (event_id, layout_id, capture_ids, options, path, preview_path, width, height)
                 VALUES (1, 'L', '[]', '{}', 'p', 'pp', 1, 1)",
                [],
            )
            .unwrap();
        }
        let config = QueueConfig { copies_limit_per_event: global, ..QueueConfig::default() };
        let q = PrintQueue::new(db.clone(), Arc::new(FakePrinter::with_default("P")), Arc::new(SystemClock), config);
        (db, q, 1)
    }

    fn actions(db: &Db) -> Vec<(String, String)> {
        db.conn()
            .prepare("SELECT action, params FROM operator_actions ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn reprint_is_not_deduplicated_and_is_logged() {
        let (db, q, c) = setup(None, None);
        let a = reprint(&q, &db, 1, c, None, 1, false).unwrap();
        let b = reprint(&q, &db, 2, c, None, 1, false).unwrap();
        let (ManualEnqueue::Queued { job: ja, .. }, ManualEnqueue::Queued { job: jb, .. }) = (a, b) else { panic!("both queue") };
        assert_ne!(ja.id, jb.id, "two deliberate reprints in the same second are two jobs");
        assert_eq!(actions(&db).iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), vec!["reprint", "reprint"]);
    }

    #[test]
    fn over_the_event_limit_asks_first_then_overrides_with_an_audit_row() {
        let (db, q, c) = setup(Some(2), None);
        assert!(matches!(reprint(&q, &db, 1, c, None, 2, false).unwrap(), ManualEnqueue::Queued { overridden: None, .. }));
        let blocked = reprint(&q, &db, 2, c, None, 1, false).unwrap();
        assert_eq!(blocked, ManualEnqueue::NeedsConfirm(Breach { limit: 2, used: 2 }));
        let jobs: i64 = db.conn().query_row("SELECT COUNT(*) FROM print_jobs", [], |r| r.get(0)).unwrap();
        assert_eq!(jobs, 1, "nothing queued while waiting for the confirmation");
        assert_eq!(actions(&db).len(), 1, "a refused attempt is not an action");

        let ok = reprint(&q, &db, 3, c, None, 1, true).unwrap();
        assert!(matches!(ok, ManualEnqueue::Queued { overridden: Some(Breach { limit: 2, used: 2 }), .. }));
        let log = actions(&db);
        assert_eq!(log[1].0, "reprint_override");
        assert!(log[1].1.contains("\"copies\":1") && log[1].1.contains("\"limit\":2"), "{}", log[1].1);
    }

    #[test]
    fn the_global_copies_cap_is_overridable_the_same_way() {
        let (db, q, c) = setup(None, Some(1));
        reprint(&q, &db, 1, c, None, 1, false).unwrap();
        assert!(matches!(reprint(&q, &db, 2, c, None, 1, false).unwrap(), ManualEnqueue::NeedsConfirm(_)));
        assert!(matches!(reprint(&q, &db, 3, c, None, 1, true).unwrap(), ManualEnqueue::Queued { overridden: Some(_), .. }));
    }

    #[test]
    fn unknown_composition_and_zero_copies_are_errors() {
        let (db, q, _) = setup(None, None);
        assert!(matches!(reprint(&q, &db, 1, 99, None, 1, false), Err(QueueError::UnknownComposition(99))));
        assert!(matches!(reprint(&q, &db, 1, 1, None, 0, false), Err(QueueError::InvalidCopies)));
    }
}
