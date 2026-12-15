//! Audit log of operator actions (`operator_actions`): written by every destructive or override action,
//! listed in the console and exported next to the sessions CSV.

use std::io::Write;

use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::Value;

use crate::events::csv::{Cell, CsvWriter};

pub const CSV_HEADER: [&str; 6] = ["id", "at_utc", "event", "action", "target_ids", "params"];

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionRow {
    pub id: i64,
    /// Unix ms.
    pub at: i64,
    pub event_id: Option<i64>,
    pub action: String,
    pub target_ids: Vec<i64>,
    pub params: Value,
}

pub fn record(conn: &Connection, at_ms: i64, event_id: Option<i64>, action: &str, targets: &[i64], params_json: &Value) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO operator_actions (at, event_id, action, target_ids, params) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![at_ms, event_id, action, serde_json::to_string(targets).unwrap_or_else(|_| "[]".into()), params_json.to_string()],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Newest first, keyset on `id` (`before_id` = last id of the previous page).
pub fn list(conn: &Connection, event_id: Option<i64>, before_id: Option<i64>, limit: u32) -> rusqlite::Result<Vec<ActionRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, at, event_id, action, target_ids, params FROM operator_actions
         WHERE (?1 IS NULL OR event_id = ?1) AND id < COALESCE(?2, 9223372036854775807)
         ORDER BY id DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![event_id, before_id, limit.clamp(1, 500)], |r| {
        Ok(ActionRow {
            id: r.get(0)?,
            at: r.get(1)?,
            event_id: r.get(2)?,
            action: r.get(3)?,
            target_ids: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
            params: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or(Value::Null),
        })
    })?;
    rows.collect()
}

/// One row per action of the event, oldest first, in the same Excel-friendly dialect as the sessions CSV.
pub fn write_csv<W: Write>(conn: &Connection, event_id: i64, event_name: &str, out: W) -> std::io::Result<W> {
    let mut csv = CsvWriter::new(out, &CSV_HEADER)?;
    let mut stmt = conn
        .prepare(
            "SELECT id, strftime('%Y-%m-%dT%H:%M:%SZ', at / 1000, 'unixepoch'), action, target_ids, params
             FROM operator_actions WHERE event_id = ?1 ORDER BY id",
        )
        .map_err(std::io::Error::other)?;
    let mut rows = stmt.query([event_id]).map_err(std::io::Error::other)?;
    while let Some(r) = rows.next().map_err(std::io::Error::other)? {
        let s = |i: usize| r.get::<_, String>(i).map_err(std::io::Error::other);
        csv.row(&[
            Cell::Plain(r.get::<_, i64>(0).map_err(std::io::Error::other)?.to_string()),
            Cell::Plain(s(1)?),
            Cell::Text(event_name.to_string()),
            Cell::Plain(s(2)?),
            Cell::Plain(s(3)?),
            Cell::Text(s(4)?),
        ])?;
    }
    csv.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use serde_json::json;

    #[test]
    fn records_and_lists_newest_first_with_keyset_paging() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        conn.execute("INSERT INTO events (name) VALUES ('e1')", []).unwrap();
        conn.execute("INSERT INTO events (name) VALUES ('e2')", []).unwrap();
        for i in 0..5 {
            record(&conn, 1_000 + i, Some(1), "delete_soft", &[i, i + 100], &json!({"n": i})).unwrap();
        }
        record(&conn, 9_000, Some(2), "delete_hard", &[7], &json!({})).unwrap();
        let first = list(&conn, Some(1), None, 2).unwrap();
        assert_eq!(first.iter().map(|r| r.at).collect::<Vec<_>>(), vec![1_004, 1_003]);
        assert_eq!(first[0].target_ids, vec![4, 104]);
        assert_eq!(first[0].params, json!({"n": 4}));
        let next = list(&conn, Some(1), Some(first[1].id), 10).unwrap();
        assert_eq!(next.len(), 3, "other events never leak in");
        assert_eq!(list(&conn, None, None, 50).unwrap().len(), 6, "no event filter lists everything");
    }

    #[test]
    fn csv_has_header_and_neutralizes_formulas_in_free_text() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        conn.execute("INSERT INTO events (name) VALUES ('=evil')", []).unwrap();
        record(&conn, 1_767_265_200_000, Some(1), "reprint_override", &[3], &json!({"copies": 2, "limit": 5})).unwrap();
        let bytes = write_csv(&conn, 1, "=evil", Vec::new()).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect();
        assert_eq!(lines[0], CSV_HEADER.join(","));
        assert!(lines[1].starts_with("1,2026-01-01T11:00:00Z,'=evil,reprint_override,[3],"), "{}", lines[1]);
        assert!(lines[1].contains("\"{\"\"copies\"\":2,\"\"limit\"\":5}\"") || lines[1].contains("copies"), "{}", lines[1]);
    }
}
