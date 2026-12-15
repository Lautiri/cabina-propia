//! Event gallery for the operator console: keyset pagination and the filter builder, kept as pure SQL
//! construction so the ordering contract and the index usage are unit-testable.
//!
//! Order is `created_at DESC, id DESC`. `created_at` has one-second resolution, so many rows tie; the rowid is the
//! tie-break and the cursor carries both, which makes pages stable under inserts and ties.

use rusqlite::types::Value;
use rusqlite::{Connection, ToSql};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Every event, including "no event".
    #[default]
    All,
    NoEvent,
    #[serde(untagged)]
    Event(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    #[default]
    Active,
    /// Soft-deleted items.
    Trash,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GalleryFilter {
    pub scope: Scope,
    pub view: View,
    /// Unix ms, inclusive lower bound on `created_at`.
    pub from_ms: Option<i64>,
    /// Unix ms, exclusive upper bound.
    pub to_ms: Option<i64>,
    pub layout_id: Option<String>,
    /// `guest` | `manual`.
    pub source: Option<String>,
    /// At least one finished print job.
    pub printed: Option<bool>,
    /// The strip upload finished.
    pub uploaded: Option<bool>,
    /// A print job or an upload ended in `failed`.
    pub failed: Option<bool>,
    pub favorite: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub created_at: String,
    pub id: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GalleryItem {
    pub id: i64,
    pub root_id: i64,
    pub version: i64,
    pub event_id: Option<i64>,
    pub session_id: Option<i64>,
    pub layout_id: String,
    pub source: String,
    pub path: String,
    pub preview_path: String,
    pub width: u32,
    pub height: u32,
    pub created_at: String,
    pub favorite: bool,
    pub hidden_at: Option<i64>,
    pub printed_copies: i64,
    /// Latest strip upload state (`queued`, `done`, `failed`, ...), if any.
    pub upload_state: Option<String>,
    pub has_failure: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub items: Vec<GalleryItem>,
    /// `None` on the last page.
    pub next: Option<Cursor>,
}

pub const MAX_PAGE: u32 = 200;

#[derive(Debug)]
pub struct BuiltQuery {
    pub sql: String,
    pub params: Vec<Value>,
}

const PRINTED: &str = "EXISTS (SELECT 1 FROM print_jobs p WHERE p.composition_id = c.id AND p.state = 'done')";
const UPLOADED: &str = "EXISTS (SELECT 1 FROM uploads u WHERE u.composition_id = c.id AND u.kind = 'strip' AND u.state = 'done')";
const FAILED: &str = "(EXISTS (SELECT 1 FROM print_jobs p WHERE p.composition_id = c.id AND p.state = 'failed') \
                      OR EXISTS (SELECT 1 FROM uploads u WHERE u.composition_id = c.id AND u.state = 'failed'))";

fn tri(sql: &mut Vec<String>, expr: &str, want: Option<bool>) {
    match want {
        Some(true) => sql.push(expr.to_string()),
        Some(false) => sql.push(format!("NOT {expr}")),
        None => {}
    }
}

/// Builds the page query. Only the first `limit + 1` rows are ever produced; the extra one tells whether
/// another page exists.
pub fn build_query(f: &GalleryFilter, cursor: Option<&Cursor>, limit: u32) -> BuiltQuery {
    let limit = limit.clamp(1, MAX_PAGE);
    let mut params: Vec<Value> = Vec::new();
    let mut wh: Vec<String> = Vec::new();
    match f.scope {
        Scope::All => {}
        Scope::NoEvent => wh.push("c.event_id IS NULL".into()),
        Scope::Event(id) => {
            params.push(Value::Integer(id));
            wh.push(format!("c.event_id = ?{}", params.len()));
        }
    }
    match f.view {
        View::Active => {
            wh.push("c.hidden_at IS NULL".into());
            wh.push("c.is_head = 1".into());
        }
        View::Trash => wh.push("c.hidden_at IS NOT NULL".into()),
    }
    if let Some(ms) = f.from_ms {
        params.push(Value::Integer(ms));
        wh.push(format!("c.created_at >= datetime(?{} / 1000, 'unixepoch')", params.len()));
    }
    if let Some(ms) = f.to_ms {
        params.push(Value::Integer(ms));
        wh.push(format!("c.created_at < datetime(?{} / 1000, 'unixepoch')", params.len()));
    }
    if let Some(l) = &f.layout_id {
        params.push(Value::Text(l.clone()));
        wh.push(format!("c.layout_id = ?{}", params.len()));
    }
    if let Some(s) = &f.source {
        params.push(Value::Text(s.clone()));
        wh.push(format!("c.source = ?{}", params.len()));
    }
    tri(&mut wh, PRINTED, f.printed);
    tri(&mut wh, UPLOADED, f.uploaded);
    tri(&mut wh, FAILED, f.failed);
    if let Some(fav) = f.favorite {
        wh.push(format!("c.favorite = {}", i32::from(fav)));
    }
    if let Some(c) = cursor {
        params.push(Value::Text(c.created_at.clone()));
        let a = params.len();
        params.push(Value::Integer(c.id));
        wh.push(format!("(c.created_at, c.id) < (?{a}, ?{})", params.len()));
    }
    let where_sql = if wh.is_empty() { String::new() } else { format!("WHERE {}", wh.join(" AND ")) };
    let sql = format!(
        "SELECT c.id, COALESCE(c.root_id, c.id), c.version, c.event_id, c.session_id, c.layout_id, c.source, c.path, c.preview_path,
                c.width, c.height, c.created_at, c.favorite, c.hidden_at,
                (SELECT COALESCE(SUM(p.copies), 0) FROM print_jobs p WHERE p.composition_id = c.id AND p.state = 'done'),
                (SELECT u.state FROM uploads u WHERE u.composition_id = c.id AND u.kind = 'strip' AND u.state != 'cancelled' ORDER BY u.id DESC LIMIT 1),
                {FAILED}
         FROM compositions c {where_sql}
         ORDER BY c.created_at DESC, c.id DESC LIMIT {}",
        limit + 1
    );
    BuiltQuery { sql, params }
}

pub fn list_page(conn: &Connection, f: &GalleryFilter, cursor: Option<&Cursor>, limit: u32) -> rusqlite::Result<Page> {
    let limit = limit.clamp(1, MAX_PAGE);
    let q = build_query(f, cursor, limit);
    let mut stmt = conn.prepare_cached(&q.sql)?;
    let refs: Vec<&dyn ToSql> = q.params.iter().map(|v| v as &dyn ToSql).collect();
    let mut items = stmt
        .query_map(refs.as_slice(), |r| {
            Ok(GalleryItem {
                id: r.get(0)?,
                root_id: r.get(1)?,
                version: r.get(2)?,
                event_id: r.get(3)?,
                session_id: r.get(4)?,
                layout_id: r.get(5)?,
                source: r.get(6)?,
                path: r.get(7)?,
                preview_path: r.get(8)?,
                width: r.get(9)?,
                height: r.get(10)?,
                created_at: r.get(11)?,
                favorite: r.get::<_, i64>(12)? != 0,
                hidden_at: r.get(13)?,
                printed_copies: r.get(14)?,
                upload_state: r.get(15)?,
                has_failure: r.get::<_, i64>(16)? != 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let next = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(|i| Cursor { created_at: i.created_at.clone(), id: i.id })
    } else {
        None
    };
    Ok(Page { items, next })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use std::time::Instant;

    fn add(conn: &Connection, event: Option<i64>, created: &str, layout: &str) -> i64 {
        conn.execute(
            "INSERT INTO compositions (event_id, layout_id, capture_ids, options, path, preview_path, width, height, created_at)
             VALUES (?1, ?2, '[]', '{}', 'p.jpg', 'pp.jpg', 10, 10, ?3)",
            rusqlite::params![event, layout, created],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        conn.execute("UPDATE compositions SET root_id = id WHERE id = ?1", [id]).unwrap();
        id
    }

    fn add_event(conn: &Connection) -> i64 {
        conn.execute("INSERT INTO events (name) VALUES ('e')", []).unwrap();
        conn.last_insert_rowid()
    }

    fn ids(p: &Page) -> Vec<i64> {
        p.items.iter().map(|i| i.id).collect()
    }

    fn walk(conn: &Connection, f: &GalleryFilter, limit: u32) -> Vec<i64> {
        let (mut out, mut cur) = (vec![], None);
        loop {
            let p = list_page(conn, f, cur.as_ref(), limit).unwrap();
            out.extend(ids(&p));
            match p.next {
                Some(c) => cur = Some(c),
                None => return out,
            }
        }
    }

    #[test]
    fn equal_timestamps_page_in_a_stable_total_order_without_gaps_or_repeats() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let ev = add_event(&conn);
        // 50 rows, only 3 distinct timestamps.
        for i in 0..50 {
            add(&conn, Some(ev), ["2026-01-01 10:00:00", "2026-01-01 10:00:01", "2026-01-01 10:00:02"][i % 3], "L");
        }
        let f = GalleryFilter { scope: Scope::Event(ev), ..Default::default() };
        let all = walk(&conn, &f, 7);
        assert_eq!(all.len(), 50);
        let mut sorted = all.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 50, "no repeats");
        // Same order as one big page: created_at DESC, id DESC.
        let one = list_page(&conn, &f, None, 200).unwrap();
        assert_eq!(all, ids(&one));
        let keys: Vec<(String, i64)> = one.items.iter().map(|i| (i.created_at.clone(), i.id)).collect();
        assert!(keys.windows(2).all(|w| w[0] > w[1]), "strictly descending (created_at, id)");
        // A row inserted mid-walk (newer) does not disturb the pages that follow the cursor.
        let first = list_page(&conn, &f, None, 10).unwrap();
        add(&conn, Some(ev), "2026-01-01 10:00:09", "L");
        let second = list_page(&conn, &f, first.next.as_ref(), 10).unwrap();
        assert_eq!(ids(&second), all[10..20]);
    }

    #[test]
    fn five_thousand_rows_use_the_index_and_stay_fast() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let ev = add_event(&conn);
        let other = add_event(&conn);
        conn.execute_batch("BEGIN").unwrap();
        for i in 0..5000 {
            let ts = format!("2026-01-{:02} {:02}:{:02}:{:02}", 1 + i / 1000, (i / 60) % 24, i % 60, i % 7);
            add(&conn, Some(if i % 10 == 0 { other } else { ev }), &ts, "L");
        }
        conn.execute_batch("COMMIT").unwrap();

        let f = GalleryFilter { scope: Scope::Event(ev), ..Default::default() };
        let deep = Cursor { created_at: "2026-01-02 00:00:00".into(), id: 100_000 };
        for cursor in [None, Some(&deep)] {
            let q = build_query(&f, cursor, 50);
            let refs: Vec<&dyn ToSql> = q.params.iter().map(|v| v as &dyn ToSql).collect();
            let plan: Vec<String> = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {}", q.sql))
                .unwrap()
                .query_map(refs.as_slice(), |r| r.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let top = plan.iter().find(|d| d.contains("compositions")).expect("plan mentions the table");
            assert!(top.contains("USING INDEX idx_compositions_event_created") || top.contains("USING COVERING INDEX"), "plan: {plan:?}");
            assert!(!plan.iter().any(|d| d.contains("TEMP B-TREE")), "no sort needed: {plan:?}");
            assert!(!plan.iter().any(|d| d.starts_with("SCAN c") && !d.contains("USING")), "no table scan: {plan:?}");
        }
        let all_scope = build_query(&GalleryFilter::default(), None, 50);
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {}", all_scope.sql))
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(plan.iter().any(|d| d.contains("idx_compositions_created")), "all-events scope: {plan:?}");
        assert!(!plan.iter().any(|d| d.contains("TEMP B-TREE")), "{plan:?}");

        let t = Instant::now();
        let mut cur = None;
        let mut total = 0;
        for _ in 0..20 {
            let p = list_page(&conn, &f, cur.as_ref(), 50).unwrap();
            total += p.items.len();
            cur = p.next;
        }
        assert_eq!(total, 1000);
        // 20 pages, each independent of how deep it is: far below what an OFFSET scan of 5k rows x 20 would cost.
        assert!(t.elapsed().as_millis() < 500, "20 pages took {:?}", t.elapsed());
    }

    #[test]
    fn filters_combine_and_only_heads_of_active_items_show() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let ev = add_event(&conn);
        let a = add(&conn, Some(ev), "2026-01-01 10:00:00", "L1");
        let b = add(&conn, Some(ev), "2026-01-01 11:00:00", "L2");
        let c = add(&conn, Some(ev), "2026-01-01 12:00:00", "L1");
        let d = add(&conn, None, "2026-01-01 13:00:00", "L1");
        conn.execute("INSERT INTO print_jobs (composition_id, printer, copies, state) VALUES (?1, 'P', 2, 'done')", [a]).unwrap();
        conn.execute("INSERT INTO print_jobs (composition_id, printer, copies, state) VALUES (?1, 'P', 1, 'failed')", [b]).unwrap();
        conn.execute("INSERT INTO uploads (composition_id, kind, state) VALUES (?1, 'strip', 'done')", [a]).unwrap();
        conn.execute("INSERT INTO uploads (composition_id, kind, state) VALUES (?1, 'strip', 'failed')", [c]).unwrap();
        conn.execute("UPDATE compositions SET favorite = 1, source = 'manual' WHERE id = ?1", [c]).unwrap();
        // `b` was superseded by a newer version; `d` is soft-deleted.
        let b2 = add(&conn, Some(ev), "2026-01-01 11:30:00", "L2");
        conn.execute("UPDATE compositions SET is_head = 0 WHERE id = ?1", [b]).unwrap();
        conn.execute("UPDATE compositions SET hidden_at = 5 WHERE id = ?1", [d]).unwrap();

        let q = |f: GalleryFilter| ids(&list_page(&conn, &f, None, 50).unwrap());
        let base = GalleryFilter { scope: Scope::Event(ev), ..Default::default() };
        assert_eq!(q(base.clone()), vec![c, b2, a], "newest first, heads only, trash hidden");
        assert_eq!(q(GalleryFilter { printed: Some(true), ..base.clone() }), vec![a]);
        assert_eq!(q(GalleryFilter { printed: Some(false), ..base.clone() }), vec![c, b2]);
        assert_eq!(q(GalleryFilter { uploaded: Some(true), ..base.clone() }), vec![a]);
        assert_eq!(q(GalleryFilter { failed: Some(true), ..base.clone() }), vec![c]);
        assert_eq!(q(GalleryFilter { favorite: Some(true), ..base.clone() }), vec![c]);
        assert_eq!(q(GalleryFilter { source: Some("manual".into()), ..base.clone() }), vec![c]);
        assert_eq!(q(GalleryFilter { layout_id: Some("L2".into()), ..base.clone() }), vec![b2]);
        // 2026-01-01 11:00:00 UTC in ms; the range is [from, to).
        let t11 = 1_767_265_200_000_i64;
        assert_eq!(q(GalleryFilter { from_ms: Some(t11), to_ms: Some(t11 + 3_600_000), ..base.clone() }), vec![b2]);
        assert_eq!(q(GalleryFilter { scope: Scope::NoEvent, view: View::Trash, ..Default::default() }), vec![d]);
        assert_eq!(q(GalleryFilter { scope: Scope::NoEvent, ..Default::default() }), Vec::<i64>::new());
        let item = &list_page(&conn, &GalleryFilter { printed: Some(true), ..base }, None, 5).unwrap().items[0];
        assert_eq!((item.printed_copies, item.upload_state.as_deref()), (2, Some("done")));
    }
}
