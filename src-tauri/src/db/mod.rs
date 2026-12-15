//! Local SQLite persistence: connection wrapper, migrations and typed settings.

mod migrations;
mod settings;

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::Connection;

pub use migrations::{run_migrations, run_migrations_to, schema_version};

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Cheaply cloneable handle to a single SQLite connection.
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn open_in_memory() -> Result<Self, DbError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    pub fn open(path: &Path) -> Result<Self, DbError> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::from_connection(conn)
    }

    fn from_connection(mut conn: Connection) -> Result<Self, DbError> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        run_migrations(&mut conn)?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_in_memory_applies_all_migrations() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        for table in ["events", "captures", "print_jobs", "uploads", "settings", "compositions"] {
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "missing table {table}");
        }
    }

    #[test]
    fn migrations_are_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&mut conn).unwrap();
        let v1 = schema_version(&conn).unwrap();
        run_migrations(&mut conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), v1);
        assert!(v1 >= 1);
    }

    #[test]
    fn tables_have_timestamps() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        for table in ["events", "captures", "print_jobs", "uploads", "settings", "compositions"] {
            let cols: Vec<String> = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap()
                .query_map([], |r| r.get::<_, String>(1))
                .unwrap()
                .map(|c| c.unwrap())
                .collect();
            assert!(cols.contains(&"created_at".to_string()), "{table} created_at");
            assert!(cols.contains(&"updated_at".to_string()), "{table} updated_at");
        }
    }

    #[test]
    fn print_jobs_has_queue_columns() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&mut conn).unwrap();
        let cols: Vec<String> = conn
            .prepare("PRAGMA table_info(print_jobs)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .map(|c| c.unwrap())
            .collect();
        for c in ["composition_id", "printer", "copies", "state", "attempts", "last_error", "next_attempt_at", "enqueued_at", "finished_at"] {
            assert!(cols.contains(&c.to_string()), "missing column {c}");
        }
    }

    #[test]
    fn capture_requires_existing_event_when_set() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let err = conn.execute(
            "INSERT INTO captures (event_id, path, width, height, kind) VALUES (999, 'a.jpg', 1, 1, 'still')",
            [],
        );
        assert!(err.is_err(), "foreign key must be enforced");
    }

    #[test]
    fn file_database_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        {
            let db = Db::open(&path).unwrap();
            db.set_setting("k", &42_i64).unwrap();
        }
        let db = Db::open(&path).unwrap();
        assert_eq!(db.get_setting::<i64>("k").unwrap(), Some(42));
    }
}
