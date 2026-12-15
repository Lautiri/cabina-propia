//! Soft delete (hide, undo window), restore, hard delete and favorites of compositions.
//! Pure database functions: callers pass the clock, so the undo window is testable.

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde::Serialize;
use serde_json::json;

use super::audit;
use super::rules::undo_allowed;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardDeleted {
    pub removed: usize,
    pub uploads_cancelled: usize,
    pub prints_cancelled: usize,
    /// Files that were on disk for the removed rows (already deleted best-effort).
    pub files: Vec<String>,
}

fn marks(n: usize) -> String {
    vec!["?"; n].join(",")
}

fn to_params(ids: &[i64]) -> Vec<&dyn rusqlite::ToSql> {
    ids.iter().map(|i| i as &dyn rusqlite::ToSql).collect()
}

/// Ids grouped by event, so one bulk action writes one audit row per event.
fn by_event(conn: &Connection, ids: &[i64]) -> rusqlite::Result<BTreeMap<Option<i64>, Vec<i64>>> {
    let mut out: BTreeMap<Option<i64>, Vec<i64>> = BTreeMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let mut stmt = conn.prepare(&format!("SELECT id, event_id FROM compositions WHERE id IN ({})", marks(ids.len())))?;
    let rows = stmt.query_map(to_params(ids).as_slice(), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)))?;
    for row in rows {
        let (id, ev) = row?;
        out.entry(ev).or_default().push(id);
    }
    Ok(out)
}

fn audit_groups(conn: &Connection, ids: &[i64], now_ms: i64, action: &str, extra: serde_json::Value) -> rusqlite::Result<()> {
    for (event, group) in by_event(conn, ids)? {
        audit::record(conn, now_ms, event, action, &group, &extra)?;
    }
    Ok(())
}

/// The subset of `ids` that exists and is (not) hidden, so no-ops are neither applied nor audited.
fn with_hidden_state(conn: &Connection, ids: &[i64], hidden: bool) -> rusqlite::Result<Vec<i64>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let cmp = if hidden { "IS NOT NULL" } else { "IS NULL" };
    let mut stmt = conn.prepare(&format!("SELECT id FROM compositions WHERE hidden_at {cmp} AND id IN ({})", marks(ids.len())))?;
    let rows = stmt.query_map(to_params(ids).as_slice(), |r| r.get::<_, i64>(0))?;
    rows.collect()
}

/// Hides the compositions (idempotent). Returns how many were newly hidden.
pub fn soft_delete(conn: &mut Connection, ids: &[i64], now_ms: i64) -> rusqlite::Result<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    let tx = conn.transaction()?;
    let ids = &with_hidden_state(&tx, ids, false)?;
    if ids.is_empty() {
        return Ok(0);
    }
    audit_groups(&tx, ids, now_ms, "delete_soft", json!({}))?;
    let sql = format!("UPDATE compositions SET hidden_at = ?, updated_at = datetime('now') WHERE hidden_at IS NULL AND id IN ({})", marks(ids.len()));
    let mut args: Vec<&dyn rusqlite::ToSql> = vec![&now_ms];
    args.extend(to_params(ids));
    let n = tx.execute(&sql, args.as_slice())?;
    tx.commit()?;
    Ok(n)
}

/// Quick undo: only items hidden within `window_ms` come back. Returns how many were restored.
pub fn undo_delete(conn: &mut Connection, ids: &[i64], now_ms: i64, window_ms: i64) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let mut eligible = Vec::new();
    {
        let mut stmt = tx.prepare("SELECT hidden_at FROM compositions WHERE id = ?1 AND hidden_at IS NOT NULL")?;
        for id in ids {
            let hidden: Option<i64> = stmt.query_row([id], |r| r.get(0)).ok();
            if hidden.is_some_and(|h| undo_allowed(h, now_ms, window_ms)) {
                eligible.push(*id);
            }
        }
    }
    let n = restore_ids(&tx, &eligible, now_ms, "delete_undo")?;
    tx.commit()?;
    Ok(n)
}

/// Brings items back from the trash at any time (explicit action, audited).
pub fn restore(conn: &mut Connection, ids: &[i64], now_ms: i64) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let n = restore_ids(&tx, ids, now_ms, "delete_restore")?;
    tx.commit()?;
    Ok(n)
}

fn restore_ids(conn: &Connection, ids: &[i64], now_ms: i64, action: &str) -> rusqlite::Result<usize> {
    let ids = &with_hidden_state(conn, ids, true)?;
    if ids.is_empty() {
        return Ok(0);
    }
    audit_groups(conn, ids, now_ms, action, json!({}))?;
    let sql = format!("UPDATE compositions SET hidden_at = NULL, updated_at = datetime('now') WHERE hidden_at IS NOT NULL AND id IN ({})", marks(ids.len()));
    conn.execute(&sql, to_params(ids).as_slice())
}

/// Permanent removal. Not-yet-uploaded transfers and queued prints of the items are cancelled so the queues never
/// try to read a file that is gone; finished uploads cannot be recalled and are kept as history.
pub fn hard_delete(conn: &mut Connection, ids: &[i64], now_ms: i64) -> rusqlite::Result<HardDeleted> {
    let mut out = HardDeleted::default();
    if ids.is_empty() {
        return Ok(out);
    }
    let tx = conn.transaction()?;
    audit_groups(&tx, ids, now_ms, "delete_hard", json!({}))?;
    for id in ids {
        let row: Option<(String, String, Option<i64>, i64, bool)> = tx
            .query_row(
                "SELECT path, preview_path, root_id, id, is_head FROM compositions WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? != 0)),
            )
            .ok();
        let Some((path, preview, root, _, was_head)) = row else { continue };
        out.uploads_cancelled += tx.execute(
            "UPDATE uploads SET state = 'cancelled', finished_at = datetime('now'), updated_at = datetime('now')
             WHERE composition_id = ?1 AND state IN ('queued', 'uploading', 'completing', 'failed')",
            [id],
        )?;
        out.prints_cancelled += tx.execute(
            "UPDATE print_jobs SET state = 'cancelled', finished_at = datetime('now'), updated_at = datetime('now')
             WHERE composition_id = ?1 AND state = 'queued'",
            [id],
        )?;
        out.removed += tx.execute("DELETE FROM compositions WHERE id = ?1", [id])?;
        if was_head && let Some(root) = root {
            // The previous version becomes the visible one again.
            tx.execute(
                "UPDATE compositions SET is_head = 1 WHERE id = (SELECT id FROM compositions WHERE root_id = ?1 ORDER BY version DESC, id DESC LIMIT 1)",
                [root],
            )?;
        }
        out.files.push(path);
        out.files.push(preview);
    }
    tx.commit()?;
    for f in &out.files {
        let _ = std::fs::remove_file(f);
    }
    Ok(out)
}

pub fn set_favorite(conn: &Connection, ids: &[i64], favorite: bool) -> rusqlite::Result<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    let fav = i64::from(favorite);
    let sql = format!("UPDATE compositions SET favorite = ?, updated_at = datetime('now') WHERE id IN ({})", marks(ids.len()));
    let mut args: Vec<&dyn rusqlite::ToSql> = vec![&fav];
    args.extend(to_params(ids));
    conn.execute(&sql, args.as_slice())
}


#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use crate::db::Db;
    use crate::manual::gallery::{list_page, GalleryFilter, View};

    fn comp(conn: &Connection, dir: &std::path::Path, name: &str, event: Option<i64>) -> i64 {
        let (p, pp) = (dir.join(format!("{name}.jpg")), dir.join(format!("{name}_p.jpg")));
        std::fs::write(&p, b"x").unwrap();
        std::fs::write(&pp, b"x").unwrap();
        conn.execute(
            "INSERT INTO compositions (event_id, layout_id, capture_ids, options, path, preview_path, width, height)
             VALUES (?1, 'L', '[]', '{}', ?2, ?3, 1, 1)",
            params![event, p.to_string_lossy(), pp.to_string_lossy()],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        conn.execute("UPDATE compositions SET root_id = id WHERE id = ?1", [id]).unwrap();
        id
    }

    fn upload(conn: &Connection, comp: i64, state: &str) -> i64 {
        conn.execute("INSERT INTO uploads (composition_id, kind, state) VALUES (?1, 'strip', ?2)", params![comp, state]).unwrap();
        conn.last_insert_rowid()
    }

    fn visible(conn: &Connection, view: View) -> Vec<i64> {
        list_page(conn, &GalleryFilter { view, ..Default::default() }, None, 50).unwrap().items.iter().map(|i| i.id).collect()
    }

    fn actions(conn: &Connection) -> Vec<String> {
        conn.prepare("SELECT action FROM operator_actions ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    #[test]
    fn soft_delete_hides_and_undo_only_works_inside_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let mut conn = db.conn();
        let (a, b) = (comp(&conn, dir.path(), "a", None), comp(&conn, dir.path(), "b", None));
        assert_eq!(soft_delete(&mut conn, &[a, b], 1_000).unwrap(), 2);
        assert_eq!(soft_delete(&mut conn, &[a], 2_000).unwrap(), 0, "idempotent: the first hide time is kept");
        assert!(visible(&conn, View::Active).is_empty());
        assert_eq!(visible(&conn, View::Trash).len(), 2);
        assert!(dir.path().join("a.jpg").exists(), "soft delete never touches files");

        assert_eq!(undo_delete(&mut conn, &[a], 5_000, 10_000).unwrap(), 1);
        assert_eq!(visible(&conn, View::Active), vec![a]);
        assert_eq!(undo_delete(&mut conn, &[b], 20_000, 10_000).unwrap(), 0, "window elapsed");
        assert_eq!(visible(&conn, View::Trash), vec![b]);
        assert_eq!(restore(&mut conn, &[b], 20_000).unwrap(), 1, "explicit restore has no window");
        assert_eq!(actions(&conn), vec!["delete_soft", "delete_undo", "delete_restore"], "only effective actions are logged");
    }

    #[test]
    fn hard_delete_cancels_pending_queue_work_keeps_done_uploads_and_removes_files() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let mut conn = db.conn();
        conn.execute("INSERT INTO events (name) VALUES ('e')", []).unwrap();
        let c = comp(&conn, dir.path(), "c", Some(1));
        let other = comp(&conn, dir.path(), "other", Some(1));
        let (queued, failed, done) = (upload(&conn, c, "queued"), upload(&conn, c, "failed"), upload(&conn, c, "done"));
        let untouched = upload(&conn, other, "queued");
        conn.execute("INSERT INTO print_jobs (composition_id, printer, copies, state) VALUES (?1, 'P', 1, 'queued')", [c]).unwrap();
        conn.execute("INSERT INTO print_jobs (composition_id, printer, copies, state) VALUES (?1, 'P', 1, 'done')", [c]).unwrap();

        let r = hard_delete(&mut conn, &[c], 7_000).unwrap();
        assert_eq!((r.removed, r.uploads_cancelled, r.prints_cancelled), (1, 2, 1));
        let state = |id: i64| conn.query_row("SELECT state FROM uploads WHERE id = ?1", [id], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!((state(queued).as_str(), state(failed).as_str(), state(done).as_str()), ("cancelled", "cancelled", "done"));
        assert_eq!(state(untouched), "queued", "other items are not affected");
        assert!(!dir.path().join("c.jpg").exists() && !dir.path().join("c_p.jpg").exists(), "files removed");
        assert!(dir.path().join("other.jpg").exists());
        let (copies_done,): (i64,) = conn.query_row("SELECT COUNT(*) FROM print_jobs WHERE state = 'done'", [], |r| Ok((r.get(0)?,))).unwrap();
        assert_eq!(copies_done, 1, "print history survives");
        let (at, event): (i64, Option<i64>) = conn.query_row("SELECT at, event_id FROM operator_actions WHERE action = 'delete_hard'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((at, event), (7_000, Some(1)));
    }

    #[test]
    fn hard_deleting_the_head_version_promotes_the_previous_one() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let mut conn = db.conn();
        let v1 = comp(&conn, dir.path(), "v1", None);
        let v2 = comp(&conn, dir.path(), "v2", None);
        conn.execute("UPDATE compositions SET root_id = ?1, parent_id = ?1, version = 2 WHERE id = ?2", [v1, v2]).unwrap();
        conn.execute("UPDATE compositions SET is_head = 0 WHERE id = ?1", [v1]).unwrap();
        hard_delete(&mut conn, &[v2], 1).unwrap();
        assert_eq!(visible(&conn, View::Active), vec![v1]);
    }

    #[test]
    fn favorites_toggle_without_audit_noise() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let a = comp(&conn, dir.path(), "a", None);
        assert_eq!(set_favorite(&conn, &[a], true).unwrap(), 1);
        let fav: i64 = conn.query_row("SELECT favorite FROM compositions WHERE id = ?1", [a], |r| r.get(0)).unwrap();
        assert_eq!(fav, 1);
        assert!(actions(&conn).is_empty());
    }
}
