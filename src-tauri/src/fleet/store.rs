//! Fleet persistence on SQLite: machine identity, config version, command bookkeeping, per-kind watermarks and the
//! outbox. Every write is one short statement or one transaction, so the guest flow never waits on this for long.

use std::sync::Arc;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{SyncItem, SyncKind};
use crate::db::{Db, DbError};
use crate::printing::queue::Clock;

pub const KEY_MACHINE_ID: &str = "fleet.machine_id";
pub const KEY_LABEL: &str = "fleet.label";
pub const KEY_CONFIG_VERSION: &str = "fleet.config_version";
pub const KEY_COMMANDS: &str = "fleet.commands";

/// An item that fails this many times is parked as rejected instead of blocking the queue forever.
pub const MAX_ATTEMPTS: u32 = 12;
/// Handled command ids remembered for de-duplication.
const HANDLED_CAP: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct CommandBook {
    /// Ids already executed (the server may redeliver until it sees the ack).
    handled: Vec<String>,
    /// Executed, not yet reported in a heartbeat.
    to_ack: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewItem {
    pub key: String,
    pub kind: SyncKind,
    pub payload: serde_json::Value,
    pub occurred_at: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxCounts {
    pub pending: u32,
    pub rejected: u32,
    pub sent: u32,
}

#[derive(Clone)]
pub struct Store {
    db: Db,
    clock: Arc<dyn Clock>,
}

impl Store {
    pub fn new(db: Db, clock: Arc<dyn Clock>) -> Self {
        Self { db, clock }
    }

    pub fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    /// Stable per-installation id, created on first use.
    pub fn machine_id(&self) -> Result<String, DbError> {
        if let Some(id) = self.db.get_setting::<String>(KEY_MACHINE_ID)?.filter(|s| !s.is_empty()) {
            return Ok(id);
        }
        let mut b = [0u8; 8];
        let _ = getrandom::fill(&mut b);
        let id = format!("cab-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>());
        self.db.set_setting(KEY_MACHINE_ID, &id)?;
        Ok(id)
    }

    pub fn label(&self) -> String {
        self.db.get_setting::<String>(KEY_LABEL).ok().flatten().unwrap_or_default()
    }

    pub fn set_label(&self, label: &str) -> Result<(), DbError> {
        self.db.set_setting(KEY_LABEL, &label.trim().chars().take(80).collect::<String>())
    }

    pub fn config_version(&self) -> u64 {
        self.db.get_setting::<u64>(KEY_CONFIG_VERSION).ok().flatten().unwrap_or(0)
    }

    pub fn set_config_version(&self, v: u64) -> Result<(), DbError> {
        self.db.set_setting(KEY_CONFIG_VERSION, &v)
    }

    fn book(&self) -> CommandBook {
        self.db.get_setting::<CommandBook>(KEY_COMMANDS).ok().flatten().unwrap_or_default()
    }

    pub fn command_handled(&self, id: &str) -> bool {
        self.book().handled.iter().any(|h| h == id)
    }

    /// Records a command as executed and queues its ack for the next heartbeat.
    pub fn record_command(&self, id: &str) -> Result<(), DbError> {
        let mut b = self.book();
        if !b.handled.iter().any(|h| h == id) {
            b.handled.push(id.to_string());
            let excess = b.handled.len().saturating_sub(HANDLED_CAP);
            b.handled.drain(..excess);
        }
        if !b.to_ack.iter().any(|h| h == id) {
            b.to_ack.push(id.to_string());
        }
        self.db.set_setting(KEY_COMMANDS, &b)
    }

    pub fn pending_acks(&self) -> Vec<String> {
        self.book().to_ack
    }

    /// Called after a heartbeat that carried `sent` got through.
    pub fn clear_acks(&self, sent: &[String]) -> Result<(), DbError> {
        let mut b = self.book();
        b.to_ack.retain(|a| !sent.contains(a));
        self.db.set_setting(KEY_COMMANDS, &b)
    }

    pub fn watermark(&self, kind: SyncKind) -> i64 {
        self.db
            .conn()
            .query_row("SELECT value FROM sync_watermarks WHERE kind = ?1", [kind.as_str()], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    /// Queues items (duplicates by key are ignored) and advances the watermark in one transaction, so a crash
    /// can neither lose a scanned change nor queue it twice.
    pub fn enqueue(&self, items: &[NewItem], watermark: Option<(SyncKind, i64)>) -> Result<usize, DbError> {
        let now = self.now_ms();
        let conn = self.db.conn();
        let tx = conn.unchecked_transaction()?;
        let mut added = 0;
        for it in items {
            added += tx.execute(
                "INSERT OR IGNORE INTO sync_outbox (key, kind, payload, occurred_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![it.key, it.kind.as_str(), serde_json::to_string(&it.payload)?, it.occurred_at, now],
            )?;
        }
        if let Some((kind, value)) = watermark {
            tx.execute(
                "INSERT INTO sync_watermarks (kind, value) VALUES (?1, ?2) ON CONFLICT(kind) DO UPDATE SET value = MAX(value, excluded.value)",
                params![kind.as_str(), value],
            )?;
        }
        tx.commit()?;
        Ok(added)
    }

    /// Oldest pending items whose backoff has elapsed.
    pub fn due(&self, limit: usize) -> Result<Vec<SyncItem>, DbError> {
        let now = self.now_ms();
        let conn = self.db.conn();
        let mut st = conn.prepare(
            "SELECT key, kind, payload, occurred_at FROM sync_outbox
             WHERE state = 'pending' AND (next_attempt_at IS NULL OR next_attempt_at <= ?1) ORDER BY id LIMIT ?2",
        )?;
        let rows = st.query_map(params![now, limit as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (key, kind, payload, occurred_at) = row?;
            let (Some(kind), Ok(payload)) = (SyncKind::parse(&kind), serde_json::from_str(&payload)) else { continue };
            out.push(SyncItem { key, kind, payload, occurred_at });
        }
        Ok(out)
    }

    pub fn mark_sent(&self, keys: &[String]) -> Result<(), DbError> {
        let now = self.now_ms();
        let conn = self.db.conn();
        let tx = conn.unchecked_transaction()?;
        for k in keys {
            tx.execute("UPDATE sync_outbox SET state='sent', sent_at=?2, next_attempt_at=NULL WHERE key=?1 AND state='pending'", params![k, now])?;
        }
        Ok(tx.commit()?)
    }

    pub fn mark_rejected(&self, key: &str, code: &str) -> Result<(), DbError> {
        self.db.conn().execute("UPDATE sync_outbox SET state='rejected', reject_code=?2, next_attempt_at=NULL WHERE key=?1 AND state='pending'", params![key, code])?;
        Ok(())
    }

    /// Schedules a retry with exponential backoff; past [`MAX_ATTEMPTS`] the item is parked as rejected.
    pub fn mark_failed(&self, keys: &[String]) -> Result<(), DbError> {
        let now = self.now_ms();
        let conn = self.db.conn();
        let tx = conn.unchecked_transaction()?;
        for k in keys {
            let attempts: Option<u32> = tx.query_row("SELECT attempts FROM sync_outbox WHERE key=?1 AND state='pending'", [k], |r| r.get(0)).optional()?;
            let Some(prev) = attempts else { continue };
            let attempts = prev + 1;
            if attempts >= MAX_ATTEMPTS {
                tx.execute("UPDATE sync_outbox SET state='rejected', reject_code='max_attempts', attempts=?2, next_attempt_at=NULL WHERE key=?1", params![k, attempts])?;
            } else {
                let at = now + super::schedule::outbox_retry_delay_ms(attempts) as i64;
                tx.execute("UPDATE sync_outbox SET attempts=?2, next_attempt_at=?3 WHERE key=?1", params![k, attempts, at])?;
            }
        }
        Ok(tx.commit()?)
    }

    /// The operator forces a resync: clears every backoff and revives parked items.
    pub fn retry_all(&self) -> Result<(), DbError> {
        self.db.conn().execute("UPDATE sync_outbox SET state='pending', attempts=0, next_attempt_at=NULL, reject_code=NULL WHERE state IN ('pending','rejected')", [])?;
        Ok(())
    }

    /// Milliseconds until the next pending item becomes due (0 = now); `None` when nothing is pending.
    pub fn next_due_in_ms(&self) -> Option<u64> {
        let now = self.now_ms();
        let at: Option<Option<i64>> = self
            .db
            .conn()
            .query_row("SELECT MIN(COALESCE(next_attempt_at, 0)) FROM sync_outbox WHERE state='pending'", [], |r| r.get(0))
            .optional()
            .ok()
            .flatten();
        at.flatten().map(|t| (t - now).max(0) as u64)
    }

    pub fn counts(&self) -> OutboxCounts {
        let conn = self.db.conn();
        conn.query_row(
            "SELECT COALESCE(SUM(state='pending'),0), COALESCE(SUM(state='rejected'),0), COALESCE(SUM(state='sent'),0) FROM sync_outbox",
            [],
            |r| Ok(OutboxCounts { pending: r.get(0)?, rejected: r.get(1)?, sent: r.get(2)? }),
        )
        .unwrap_or_default()
    }

    /// Drops delivered items older than `keep_ms` (the idempotency key only has to outlive retries).
    pub fn prune_sent(&self, keep_ms: i64) -> Result<usize, DbError> {
        let cutoff = self.now_ms() - keep_ms;
        Ok(self.db.conn().execute("DELETE FROM sync_outbox WHERE state='sent' AND sent_at < ?1", [cutoff])?)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;

    pub struct ManualClock(pub AtomicI64);
    impl Clock for ManualClock {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    pub fn store() -> (Store, Arc<ManualClock>) {
        let clock = Arc::new(ManualClock(AtomicI64::new(1_000_000)));
        (Store::new(Db::open_in_memory().unwrap(), clock.clone()), clock)
    }

    pub fn item(key: &str) -> NewItem {
        NewItem { key: key.into(), kind: SyncKind::EventUpsert, payload: serde_json::json!({"k": key}), occurred_at: "2026-01-01T00:00:00Z".into() }
    }

    #[test]
    fn machine_id_is_created_once_and_stable() {
        let (s, _) = store();
        let a = s.machine_id().unwrap();
        assert!(a.starts_with("cab-") && a.len() == 20, "{a}");
        assert_eq!(s.machine_id().unwrap(), a);
    }

    #[test]
    fn label_is_trimmed_and_capped() {
        let (s, _) = store();
        s.set_label(&format!("  {} ", "x".repeat(200))).unwrap();
        assert_eq!(s.label().chars().count(), 80);
    }

    #[test]
    fn enqueue_dedupes_by_key_and_advances_the_watermark_monotonically() {
        let (s, _) = store();
        assert_eq!(s.enqueue(&[item("a"), item("b")], Some((SyncKind::EventUpsert, 50))).unwrap(), 2);
        assert_eq!(s.enqueue(&[item("a")], Some((SyncKind::EventUpsert, 10))).unwrap(), 0, "same key is ignored");
        assert_eq!(s.watermark(SyncKind::EventUpsert), 50, "watermark never goes back");
        assert_eq!(s.watermark(SyncKind::SessionCounts), 0);
        assert_eq!(s.counts().pending, 2);
    }

    #[test]
    fn due_returns_fifo_and_honours_backoff_then_sent_leaves_the_queue() {
        let (s, clock) = store();
        s.enqueue(&[item("a"), item("b"), item("c")], None).unwrap();
        assert_eq!(s.due(2).unwrap().iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        s.mark_failed(&["a".to_string()]).unwrap();
        assert_eq!(s.due(10).unwrap().iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["b", "c"], "a is backing off");
        assert_eq!(s.next_due_in_ms(), Some(0));
        clock.0.fetch_add(5_000, Ordering::SeqCst);
        assert_eq!(s.due(10).unwrap().len(), 3, "a is due again after its delay");
        s.mark_sent(&["a".into(), "b".into()]).unwrap();
        assert_eq!(s.counts(), OutboxCounts { pending: 1, rejected: 0, sent: 2 });
    }

    #[test]
    fn repeated_failures_back_off_exponentially_then_park_the_item() {
        let (s, clock) = store();
        s.enqueue(&[item("a")], None).unwrap();
        s.mark_failed(&["a".into()]).unwrap();
        assert_eq!(s.next_due_in_ms(), Some(5_000));
        s.mark_failed(&["a".into()]).unwrap();
        assert_eq!(s.next_due_in_ms(), Some(10_000));
        for _ in 0..MAX_ATTEMPTS {
            clock.0.fetch_add(10 * 60_000, Ordering::SeqCst);
            s.mark_failed(&["a".into()]).unwrap();
        }
        assert_eq!(s.counts(), OutboxCounts { pending: 0, rejected: 1, sent: 0 });
        s.retry_all().unwrap();
        assert_eq!(s.counts().pending, 1, "the operator can revive parked items");
    }

    #[test]
    fn rejected_items_stop_retrying() {
        let (s, _) = store();
        s.enqueue(&[item("a")], None).unwrap();
        s.mark_rejected("a", "invalid").unwrap();
        assert!(s.due(10).unwrap().is_empty());
        assert_eq!(s.next_due_in_ms(), None);
    }

    #[test]
    fn prune_removes_only_old_sent_items() {
        let (s, clock) = store();
        s.enqueue(&[item("old"), item("new"), item("pending")], None).unwrap();
        s.mark_sent(&["old".into()]).unwrap();
        clock.0.fetch_add(10_000, Ordering::SeqCst);
        s.mark_sent(&["new".into()]).unwrap();
        assert_eq!(s.prune_sent(5_000).unwrap(), 1);
        assert_eq!(s.counts(), OutboxCounts { pending: 1, rejected: 0, sent: 1 });
    }

    #[test]
    fn commands_are_deduplicated_acked_once_and_the_memory_is_bounded() {
        let (s, _) = store();
        assert!(!s.command_handled("c1"));
        s.record_command("c1").unwrap();
        s.record_command("c1").unwrap();
        assert!(s.command_handled("c1"));
        assert_eq!(s.pending_acks(), ["c1"]);
        s.clear_acks(&["c1".to_string()]).unwrap();
        assert!(s.pending_acks().is_empty() && s.command_handled("c1"), "acked commands are still remembered");
        for i in 0..300 {
            s.record_command(&format!("x{i}")).unwrap();
        }
        assert!(!s.command_handled("c1") && s.command_handled("x299"));
    }

    #[test]
    fn config_version_persists() {
        let (s, _) = store();
        assert_eq!(s.config_version(), 0);
        s.set_config_version(7).unwrap();
        assert_eq!(s.config_version(), 7);
    }
}
