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
"#,
// Print queue: print_jobs now references compositions and carries retry bookkeeping.
// Times used for scheduling are unix milliseconds so the worker clock is injectable.
r#"
ALTER TABLE print_jobs RENAME COLUMN status TO state;
ALTER TABLE print_jobs RENAME COLUMN error TO last_error;
ALTER TABLE print_jobs ADD COLUMN composition_id INTEGER REFERENCES compositions(id) ON DELETE SET NULL;
ALTER TABLE print_jobs ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE print_jobs ADD COLUMN next_attempt_at INTEGER;
ALTER TABLE print_jobs ADD COLUMN enqueued_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE print_jobs ADD COLUMN finished_at TEXT;
UPDATE print_jobs SET state = 'queued' WHERE state = 'pending';
CREATE INDEX idx_print_jobs_composition ON print_jobs(composition_id);
"#,
// Events + statistics. Rows created before this migration keep event_id NULL, which means
// "no event"; print jobs inherit the event of their composition. Times on sessions are unix ms.
r#"
ALTER TABLE events ADD COLUMN client_name TEXT NOT NULL DEFAULT '';
ALTER TABLE events ADD COLUMN layout_id TEXT NOT NULL DEFAULT '';
ALTER TABLE events ADD COLUMN design_remote_id TEXT;
ALTER TABLE events ADD COLUMN design_overlay_path TEXT;
ALTER TABLE events ADD COLUMN overrides TEXT NOT NULL DEFAULT '{}';
ALTER TABLE events ADD COLUMN max_prints INTEGER;
ALTER TABLE events ADD COLUMN max_sessions INTEGER;
ALTER TABLE events ADD COLUMN hard_stop_at INTEGER;
ALTER TABLE events ADD COLUMN status TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'active', 'closed'));
ALTER TABLE events ADD COLUMN drive_folder_id TEXT;
CREATE UNIQUE INDEX idx_events_one_active ON events(status) WHERE status = 'active';

ALTER TABLE print_jobs ADD COLUMN event_id INTEGER REFERENCES events(id) ON DELETE SET NULL;
UPDATE print_jobs SET event_id = (SELECT c.event_id FROM compositions c WHERE c.id = print_jobs.composition_id);

DROP INDEX idx_captures_event;
DROP INDEX idx_compositions_event;
CREATE INDEX idx_captures_event_created ON captures(event_id, created_at);
CREATE INDEX idx_compositions_event_created ON compositions(event_id, created_at);
CREATE INDEX idx_print_jobs_event_created ON print_jobs(event_id, created_at);

CREATE TABLE sessions (
    id             INTEGER PRIMARY KEY,
    event_id       INTEGER REFERENCES events(id) ON DELETE SET NULL,
    started_at     INTEGER NOT NULL,
    ended_at       INTEGER,
    outcome        TEXT CHECK (outcome IN ('completed', 'abandoned', 'error')),
    error_kind     TEXT,
    shots_taken    INTEGER NOT NULL DEFAULT 0,
    retakes        INTEGER NOT NULL DEFAULT 0,
    printed_copies INTEGER NOT NULL DEFAULT 0,
    created_at     TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at     TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX idx_sessions_event_started ON sessions(event_id, started_at);

CREATE TABLE event_summaries (
    event_id   INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
    closed_at  INTEGER NOT NULL,
    stats      TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
"#,
// Offline-first design cache: one row per (remote design, kind). Files are content-addressed;
// `version` is the platform's design version (its only change validator).
r#"
CREATE TABLE design_cache (
    remote_id    TEXT NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('overlay', 'thumb')),
    version      INTEGER NOT NULL,
    path         TEXT NOT NULL,
    hash         TEXT NOT NULL,
    size         INTEGER NOT NULL,
    meta         TEXT,
    last_used_at INTEGER NOT NULL,
    created_at   TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (remote_id, kind)
);
CREATE INDEX idx_design_cache_lru ON design_cache(last_used_at);
"#,
// Drive delivery: `uploads` becomes a persistent resumable-upload queue (same shape as print_jobs;
// times are unix ms). The session URI and bytes_sent survive restarts so a transfer resumes.
r#"
ALTER TABLE uploads RENAME COLUMN status TO state;
ALTER TABLE uploads RENAME COLUMN error TO last_error;
ALTER TABLE uploads ADD COLUMN event_id INTEGER REFERENCES events(id) ON DELETE SET NULL;
ALTER TABLE uploads ADD COLUMN composition_id INTEGER REFERENCES compositions(id) ON DELETE SET NULL;
ALTER TABLE uploads ADD COLUMN kind TEXT NOT NULL DEFAULT 'strip';
ALTER TABLE uploads ADD COLUMN file_path TEXT NOT NULL DEFAULT '';
ALTER TABLE uploads ADD COLUMN file_name TEXT NOT NULL DEFAULT '';
ALTER TABLE uploads ADD COLUMN mime_type TEXT NOT NULL DEFAULT 'application/octet-stream';
ALTER TABLE uploads ADD COLUMN size INTEGER NOT NULL DEFAULT 0;
ALTER TABLE uploads ADD COLUMN sha256 TEXT;
ALTER TABLE uploads ADD COLUMN next_attempt_at INTEGER;
ALTER TABLE uploads ADD COLUMN session_uri TEXT;
ALTER TABLE uploads ADD COLUMN bytes_sent INTEGER NOT NULL DEFAULT 0;
ALTER TABLE uploads ADD COLUMN upload_id TEXT;
ALTER TABLE uploads ADD COLUMN drive_file_id TEXT;
ALTER TABLE uploads ADD COLUMN share_id TEXT;
ALTER TABLE uploads ADD COLUMN share_url TEXT;
ALTER TABLE uploads ADD COLUMN enqueued_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE uploads ADD COLUMN finished_at TEXT;
UPDATE uploads SET state = 'queued' WHERE state = 'pending';
CREATE INDEX idx_uploads_event_sha ON uploads(event_id, sha256);
CREATE INDEX idx_uploads_composition ON uploads(composition_id);
CREATE INDEX idx_uploads_event_state ON uploads(event_id, state);

ALTER TABLE events ADD COLUMN drive_folder_url TEXT;
-- Stable remote key sent as `eventId` so the call is idempotent across retries (and unique across booths).
ALTER TABLE events ADD COLUMN drive_event_key TEXT;
"#,
// Video / GIF / boomerang clips. `media_jobs` is the persistent encode queue (times are unix ms; `pid` is the
// running ffmpeg, kept so a crash can kill the orphan); `media` registers the finished files.
r#"
CREATE TABLE media_jobs (
    id          INTEGER PRIMARY KEY,
    event_id    INTEGER REFERENCES events(id) ON DELETE SET NULL,
    session_id  INTEGER,
    kind        TEXT NOT NULL CHECK (kind IN ('video', 'gif', 'boomerang')),
    spec        TEXT NOT NULL,
    state       TEXT NOT NULL DEFAULT 'queued',
    phase       TEXT,
    progress    INTEGER NOT NULL DEFAULT 0,
    pid         INTEGER,
    last_error  TEXT,
    enqueued_at INTEGER NOT NULL DEFAULT 0,
    started_at  INTEGER,
    finished_at INTEGER,
    encode_ms   INTEGER,
    created_at  TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX idx_media_jobs_state ON media_jobs(state, id);
CREATE INDEX idx_media_jobs_event_kind ON media_jobs(event_id, kind);

CREATE TABLE media (
    id          INTEGER PRIMARY KEY,
    event_id    INTEGER REFERENCES events(id) ON DELETE SET NULL,
    job_id      INTEGER REFERENCES media_jobs(id) ON DELETE SET NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('video', 'gif')),
    path        TEXT NOT NULL,
    width       INTEGER NOT NULL DEFAULT 0,
    height      INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    size        INTEGER NOT NULL DEFAULT 0,
    upload_id   INTEGER REFERENCES uploads(id) ON DELETE SET NULL,
    created_at  INTEGER NOT NULL
);
CREATE INDEX idx_media_job ON media(job_id);
CREATE INDEX idx_media_event ON media(event_id, created_at);
"#,
// Operator manual mode: sessions know who ran them, captures/compositions know their session, and compositions are
// versioned (a recompose adds a row, never rewrites one). `hidden_at` is the soft delete (unix ms).
r#"
ALTER TABLE sessions ADD COLUMN source TEXT NOT NULL DEFAULT 'guest';
ALTER TABLE captures ADD COLUMN session_id INTEGER REFERENCES sessions(id) ON DELETE SET NULL;
-- A photo retaken from the live camera for one strip: usable as a swap source for that strip only.
ALTER TABLE captures ADD COLUMN attached_root INTEGER;
ALTER TABLE compositions ADD COLUMN session_id INTEGER REFERENCES sessions(id) ON DELETE SET NULL;
ALTER TABLE compositions ADD COLUMN source TEXT NOT NULL DEFAULT 'guest';
ALTER TABLE compositions ADD COLUMN overlay_path TEXT;
ALTER TABLE compositions ADD COLUMN texts TEXT NOT NULL DEFAULT '[]';
ALTER TABLE compositions ADD COLUMN root_id INTEGER;
ALTER TABLE compositions ADD COLUMN parent_id INTEGER REFERENCES compositions(id) ON DELETE SET NULL;
ALTER TABLE compositions ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE compositions ADD COLUMN is_head INTEGER NOT NULL DEFAULT 1;
ALTER TABLE compositions ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0;
ALTER TABLE compositions ADD COLUMN hidden_at INTEGER;
UPDATE compositions SET root_id = id;
-- Keyset gallery: (event_id, created_at) is already indexed and the rowid tie-break rides along, so a backwards scan
-- yields `created_at DESC, id DESC` with no sort. This one serves the "all events" scope.
CREATE INDEX idx_compositions_created ON compositions(created_at);
CREATE INDEX idx_compositions_root ON compositions(root_id);
CREATE INDEX idx_captures_session ON captures(session_id);
CREATE INDEX idx_captures_attached ON captures(attached_root);

CREATE TABLE operator_actions (
    id         INTEGER PRIMARY KEY,
    at         INTEGER NOT NULL,
    event_id   INTEGER REFERENCES events(id) ON DELETE SET NULL,
    action     TEXT NOT NULL,
    target_ids TEXT NOT NULL DEFAULT '[]',
    params     TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX idx_operator_actions_event ON operator_actions(event_id, id);
"#,
// Fleet sync agent: persistent outbox (the key is the idempotency key the server dedupes on) and one monotonic
// watermark per producer kind, so only what changed since the last scan is queued.
r#"
CREATE TABLE sync_outbox (
    id              INTEGER PRIMARY KEY,
    key             TEXT NOT NULL UNIQUE,
    kind            TEXT NOT NULL CHECK (kind IN ('event_upsert', 'event_summary', 'session_counts')),
    payload         TEXT NOT NULL,
    occurred_at     TEXT NOT NULL,
    state           TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'sent', 'rejected')),
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER,
    reject_code     TEXT,
    created_at      INTEGER NOT NULL,
    sent_at         INTEGER
);
CREATE INDEX idx_sync_outbox_due ON sync_outbox(state, next_attempt_at, id);
CREATE INDEX idx_sync_outbox_sent ON sync_outbox(state, sent_at);

CREATE TABLE sync_watermarks (
    kind  TEXT PRIMARY KEY,
    value INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX idx_sessions_ended ON sessions(ended_at);
"#,
// Event types and themes, per-event print templates, and the 'session' clip kind.
// SQLite cannot alter a CHECK, so both media tables are rebuilt. `media` (the child) is dropped before
// `media_jobs`: dropping a referenced table would fire ON DELETE SET NULL and lose the job links.
r#"
ALTER TABLE events ADD COLUMN event_type TEXT;
ALTER TABLE events ADD COLUMN theme TEXT;
ALTER TABLE uploads ADD COLUMN session_key TEXT;

CREATE TABLE event_templates (
    event_id   INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
    doc        TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE template_assets (
    id         TEXT PRIMARY KEY,
    event_id   INTEGER NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    path       TEXT NOT NULL,
    width      INTEGER NOT NULL,
    height     INTEGER NOT NULL,
    sha256     TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX idx_template_assets_event ON template_assets(event_id);

CREATE TABLE media_jobs_new (
    id          INTEGER PRIMARY KEY,
    event_id    INTEGER REFERENCES events(id) ON DELETE SET NULL,
    session_id  INTEGER,
    kind        TEXT NOT NULL CHECK (kind IN ('video', 'gif', 'boomerang', 'session')),
    spec        TEXT NOT NULL,
    state       TEXT NOT NULL DEFAULT 'queued',
    phase       TEXT,
    progress    INTEGER NOT NULL DEFAULT 0,
    pid         INTEGER,
    last_error  TEXT,
    enqueued_at INTEGER NOT NULL DEFAULT 0,
    started_at  INTEGER,
    finished_at INTEGER,
    encode_ms   INTEGER,
    created_at  TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
INSERT INTO media_jobs_new (id, event_id, session_id, kind, spec, state, phase, progress, pid, last_error, enqueued_at, started_at, finished_at, encode_ms, created_at, updated_at)
    SELECT id, event_id, session_id, kind, spec, state, phase, progress, pid, last_error, enqueued_at, started_at, finished_at, encode_ms, created_at, updated_at FROM media_jobs;

CREATE TABLE media_new (
    id          INTEGER PRIMARY KEY,
    event_id    INTEGER REFERENCES events(id) ON DELETE SET NULL,
    job_id      INTEGER REFERENCES media_jobs_new(id) ON DELETE SET NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('video', 'gif', 'session')),
    path        TEXT NOT NULL,
    width       INTEGER NOT NULL DEFAULT 0,
    height      INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    size        INTEGER NOT NULL DEFAULT 0,
    upload_id   INTEGER REFERENCES uploads(id) ON DELETE SET NULL,
    created_at  INTEGER NOT NULL
);
INSERT INTO media_new (id, event_id, job_id, kind, path, width, height, duration_ms, size, upload_id, created_at)
    SELECT id, event_id, job_id, kind, path, width, height, duration_ms, size, upload_id, created_at FROM media;

DROP TABLE media;
DROP TABLE media_jobs;
ALTER TABLE media_jobs_new RENAME TO media_jobs;
ALTER TABLE media_new RENAME TO media;
CREATE INDEX idx_media_jobs_state ON media_jobs(state, id);
CREATE INDEX idx_media_jobs_event_kind ON media_jobs(event_id, kind);
CREATE INDEX idx_media_job ON media(job_id);
CREATE INDEX idx_media_event ON media(event_id, created_at);
"#,
// The link the platform may return for all the files of one guest session.
r#"
ALTER TABLE uploads ADD COLUMN session_share_url TEXT;
"#,
// The guest's acceptance of a session video must survive a restart: `accepted` is set when they keep the take,
// `handed_off` once its file was given to the upload queue. The partial index holds only the few pending ones.
r#"
ALTER TABLE media_jobs ADD COLUMN accepted INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media_jobs ADD COLUMN handed_off INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_media_jobs_handoff ON media_jobs(id) WHERE accepted = 1 AND handed_off = 0;
"#];

pub fn schema_version(conn: &Connection) -> Result<u32, DbError> {
    Ok(conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

pub fn run_migrations(conn: &mut Connection) -> Result<(), DbError> {
    run_migrations_to(conn, MIGRATIONS.len())
}

/// Applies pending migrations up to and including schema version `target` (tests use this to seed old data).
pub fn run_migrations_to(conn: &mut Connection, target: usize) -> Result<(), DbError> {
    let current = schema_version(conn)? as usize;
    for (i, sql) in MIGRATIONS.iter().enumerate().take(target).skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as u32)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn backfill_keeps_old_rows_as_no_event_and_print_jobs_inherit_composition_event() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations_to(&mut conn, 3).unwrap();
        conn.execute("INSERT INTO events (name) VALUES ('old party')", []).unwrap();
        conn.execute("INSERT INTO captures (path, width, height, kind) VALUES ('a.jpg', 1, 1, 'still')", []).unwrap();
        for (id, event) in [(1, Some(1)), (2, None)] {
            conn.execute(
                "INSERT INTO compositions (id, event_id, layout_id, capture_ids, options, path, preview_path, width, height)
                 VALUES (?1, ?2, 'l', '[]', '{}', 'p', 'pp', 1, 1)",
                rusqlite::params![id, event],
            )
            .unwrap();
            conn.execute("INSERT INTO print_jobs (composition_id, printer, state) VALUES (?1, 'P', 'done')", [id]).unwrap();
        }
        conn.execute("INSERT INTO print_jobs (printer, state) VALUES ('P', 'done')", []).unwrap();

        run_migrations(&mut conn).unwrap();

        assert_eq!(count(&conn, "SELECT COUNT(*) FROM captures WHERE event_id IS NULL"), 1, "old captures stay 'no event'");
        assert_eq!(count(&conn, "SELECT event_id FROM print_jobs WHERE composition_id = 1"), 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM print_jobs WHERE event_id IS NULL"), 2);
        assert_eq!(
            conn.query_row("SELECT status FROM events WHERE id = 1", [], |r| r.get::<_, String>(0)).unwrap(),
            "draft",
            "pre-existing events become drafts"
        );
    }

    #[test]
    fn uploads_table_becomes_a_resumable_queue_and_keeps_old_rows() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations_to(&mut conn, 5).unwrap();
        conn.execute("INSERT INTO uploads (status) VALUES ('pending')", []).unwrap();
        run_migrations(&mut conn).unwrap();
        let (state, bytes, kind): (String, i64, String) =
            conn.query_row("SELECT state, bytes_sent, kind FROM uploads", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((state.as_str(), bytes, kind.as_str()), ("queued", 0, "strip"));
        for col in ["session_uri", "upload_id", "drive_file_id", "share_url", "sha256", "next_attempt_at"] {
            conn.prepare(&format!("SELECT {col} FROM uploads")).unwrap();
        }
        conn.prepare("SELECT drive_folder_url, drive_event_key FROM events").unwrap();
    }

    #[test]
    fn media_tables_exist_and_keep_old_data() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations_to(&mut conn, 6).unwrap();
        conn.execute("INSERT INTO events (name) VALUES ('old')", []).unwrap();
        run_migrations(&mut conn).unwrap();
        conn.prepare("SELECT id, event_id, session_id, kind, spec, state, phase, progress, pid, last_error, encode_ms FROM media_jobs").unwrap();
        conn.prepare("SELECT id, event_id, job_id, kind, path, width, height, duration_ms, size, upload_id, created_at FROM media").unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM events"), 1);
        assert!(conn.execute("INSERT INTO media_jobs (kind, spec) VALUES ('mp3', '{}')", []).is_err(), "kind is constrained");
    }

    #[test]
    fn version_12_adds_session_video_acceptance_to_existing_jobs_as_not_accepted() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations_to(&mut conn, 11).unwrap();
        conn.execute("INSERT INTO media_jobs (kind, spec) VALUES ('session', '{}')", []).unwrap();
        run_migrations_to(&mut conn, 12).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), 12);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM media_jobs WHERE accepted=0 AND handed_off=0"), 1);
    }

    #[test]
    fn version_10_keeps_rows_links_and_indexes_of_the_rebuilt_media_tables() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_migrations_to(&mut conn, 9).unwrap();
        conn.execute_batch(
            "INSERT INTO events (id, name, overrides) VALUES (1, 'old', '{\"copies\":2}');
             INSERT INTO uploads (id, state) VALUES (4, 'done');
             INSERT INTO media_jobs (id, event_id, session_id, kind, spec, state, progress, enqueued_at, encode_ms)
                 VALUES (7, 1, 3, 'boomerang', '{}', 'done', 100, 5, 9);
             INSERT INTO media (id, event_id, job_id, kind, path, width, height, duration_ms, size, upload_id, created_at)
                 VALUES (8, 1, 7, 'gif', 'a.gif', 2, 3, 4, 5, 4, 6);",
        )
        .unwrap();

        run_migrations_to(&mut conn, 10).unwrap();

        assert_eq!(schema_version(&conn).unwrap(), 10);
        let job = "SELECT COUNT(*) FROM media_jobs WHERE id=7 AND event_id=1 AND session_id=3 AND kind='boomerang' AND state='done' AND progress=100 AND enqueued_at=5 AND encode_ms=9";
        assert_eq!(count(&conn, job), 1);
        let media = "SELECT COUNT(*) FROM media WHERE id=8 AND event_id=1 AND job_id=7 AND kind='gif' AND path='a.gif' AND width=2 AND height=3 AND duration_ms=4 AND size=5 AND upload_id=4 AND created_at=6";
        assert_eq!(count(&conn, media), 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM pragma_foreign_key_check"), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM events WHERE event_type IS NULL AND theme IS NULL AND overrides='{\"copies\":2}'"), 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM uploads WHERE session_key IS NULL"), 1);
        for idx in ["idx_media_jobs_state", "idx_media_jobs_event_kind", "idx_media_job", "idx_media_event"] {
            assert_eq!(count(&conn, &format!("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='{idx}'")), 1, "{idx}");
        }

        conn.execute("INSERT INTO media_jobs (id, kind, spec) VALUES (10, 'session', '{}')", []).unwrap();
        conn.execute("INSERT INTO media (job_id, kind, path, created_at) VALUES (10, 'session', 's.mp4', 1)", []).unwrap();
        assert!(conn.execute("INSERT INTO media_jobs (kind, spec) VALUES ('mp3', '{}')", []).is_err());
        assert!(conn.execute("INSERT INTO media (kind, path, created_at) VALUES ('mp3', 'x', 1)", []).is_err());
        assert!(conn.execute("INSERT INTO media (job_id, kind, path, created_at) VALUES (999, 'gif', 'x', 1)", []).is_err(), "job_id still references media_jobs");

        // The rebuilt tables keep their ON DELETE SET NULL links.
        conn.execute_batch("DELETE FROM media_jobs WHERE id=7; DELETE FROM uploads WHERE id=4; DELETE FROM events WHERE id=1;").unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM media WHERE id=8 AND job_id IS NULL AND upload_id IS NULL AND event_id IS NULL"), 1);
    }

    #[test]
    fn event_templates_go_away_with_their_event() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run_migrations(&mut conn).unwrap();
        conn.execute_batch(
            "INSERT INTO events (id, name) VALUES (1, 'a');
             INSERT INTO event_templates (event_id, doc) VALUES (1, '{}');
             INSERT INTO template_assets (id, event_id, name, path, width, height, sha256) VALUES ('x', 1, 'n', 'p', 1, 1, 'h');",
        )
        .unwrap();
        assert!(conn.execute("INSERT INTO event_templates (event_id, doc) VALUES (2, '{}')", []).is_err());
        conn.execute("DELETE FROM events WHERE id=1", []).unwrap();
        assert_eq!(count(&conn, "SELECT (SELECT COUNT(*) FROM event_templates) + (SELECT COUNT(*) FROM template_assets)"), 0);
    }

    #[test]
    fn at_most_one_event_can_be_active() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&mut conn).unwrap();
        conn.execute("INSERT INTO events (name, status) VALUES ('a', 'active')", []).unwrap();
        conn.execute("INSERT INTO events (name, status) VALUES ('b', 'closed')", []).unwrap();
        conn.execute("INSERT INTO events (name, status) VALUES ('c', 'draft')", []).unwrap();
        assert!(conn.execute("INSERT INTO events (name, status) VALUES ('d', 'active')", []).is_err());
    }

    #[test]
    fn stats_tables_have_the_event_indexes() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&mut conn).unwrap();
        for idx in ["idx_sessions_event_started", "idx_print_jobs_event_created", "idx_captures_event_created", "idx_compositions_event_created"] {
            assert_eq!(count(&conn, &format!("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='{idx}'")), 1, "{idx}");
        }
    }
    #[test]
    fn fleet_outbox_tables_exist_with_unique_keys() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations_to(&mut conn, 8).unwrap();
        conn.execute("INSERT INTO events (name) VALUES ('old')", []).unwrap();
        run_migrations(&mut conn).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM events"), 1, "old data survives");
        conn.execute("INSERT INTO sync_outbox (key, kind, payload, occurred_at, created_at) VALUES ('k', 'event_upsert', '{}', 't', 1)", []).unwrap();
        assert!(conn.execute("INSERT INTO sync_outbox (key, kind, payload, occurred_at, created_at) VALUES ('k', 'event_upsert', '{}', 't', 1)", []).is_err(), "key is unique");
        assert!(conn.execute("INSERT INTO sync_outbox (key, kind, payload, occurred_at, created_at) VALUES ('j', 'bogus', '{}', 't', 1)", []).is_err(), "kind is constrained");
        conn.prepare("SELECT kind, value FROM sync_watermarks").unwrap();
    }
}
