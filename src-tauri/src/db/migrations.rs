use rusqlite::Connection;

use super::DbError;

/// Ordered, append-only list. Index + 1 is the schema version.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE events (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    starts_at  TEXT,
    ends_at    TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE captures (
    id         INTEGER PRIMARY KEY,
    event_id   INTEGER REFERENCES events(id) ON DELETE SET NULL,
    path       TEXT NOT NULL,
    width      INTEGER NOT NULL,
    height     INTEGER NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('still', 'burst')),
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX idx_captures_event ON captures(event_id);

CREATE TABLE print_jobs (
    id         INTEGER PRIMARY KEY,
    capture_id INTEGER REFERENCES captures(id) ON DELETE SET NULL,
    printer    TEXT,
    copies     INTEGER NOT NULL DEFAULT 1,
    status     TEXT NOT NULL DEFAULT 'pending',
    error      TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX idx_print_jobs_status ON print_jobs(status);

CREATE TABLE uploads (
    id         INTEGER PRIMARY KEY,
    capture_id INTEGER REFERENCES captures(id) ON DELETE SET NULL,
    remote_url TEXT,
    status     TEXT NOT NULL DEFAULT 'pending',
    attempts   INTEGER NOT NULL DEFAULT 0,
    error      TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX idx_uploads_status ON uploads(status);

CREATE TABLE settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
"#,
r#"
CREATE TABLE compositions (
    id           INTEGER PRIMARY KEY,
    event_id     INTEGER REFERENCES events(id) ON DELETE SET NULL,
    layout_id    TEXT NOT NULL,
    capture_ids  TEXT NOT NULL,
    options      TEXT NOT NULL,
    path         TEXT NOT NULL,
    preview_path TEXT NOT NULL,
    width        INTEGER NOT NULL,
    height       INTEGER NOT NULL,
    created_at   TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at   TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX idx_compositions_event ON compositions(event_id);
"#];

pub fn schema_version(conn: &Connection) -> Result<u32, DbError> {
    Ok(conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

pub fn run_migrations(conn: &mut Connection) -> Result<(), DbError> {
    let current = schema_version(conn)? as usize;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as u32)?;
        tx.commit()?;
    }
    Ok(())
}
