//! Offline-first cache of design overlays and thumbnails.
//!
//! Files are content-addressed (`<sha256>.png`) inside the app data dir and written atomically
//! (`.part` then rename). A `design_cache` row tracks version, size and recency for LRU eviction.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::DesignSummary;
use crate::db::{Db, DbError};
use crate::printing::queue::Clock;

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error on {path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Overlay,
    Thumb,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Overlay => "overlay",
            Kind::Thumb => "thumb",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedEntry {
    pub remote_id: String,
    pub version: u32,
    pub path: String,
    pub size: u64,
    pub last_used_at: i64,
    pub meta: Option<DesignSummary>,
}

pub struct DesignCache {
    db: Db,
    dir: PathBuf,
    clock: Arc<dyn Clock>,
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> CacheError + '_ {
    move |source| CacheError::Io { path: path.display().to_string(), source }
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

impl DesignCache {
    pub fn new(db: Db, dir: PathBuf, clock: Arc<dyn Clock>) -> Self {
        Self { db, dir, clock }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Writes `bytes` atomically and records the row; returns the stored entry.
    pub fn put(&self, remote_id: &str, kind: Kind, version: u32, bytes: &[u8], meta: Option<&DesignSummary>) -> Result<CachedEntry, CacheError> {
        fs::create_dir_all(&self.dir).map_err(io(&self.dir))?;
        let hash = hex(bytes);
        let final_path = self.dir.join(format!("{hash}.png"));
        let up_to_date = fs::metadata(&final_path).map(|m| m.len() == bytes.len() as u64).unwrap_or(false);
        if !up_to_date {
            let part = self.dir.join(format!("{hash}.png.part"));
            let write = || -> std::io::Result<()> {
                use std::io::Write;
                let mut f = fs::File::create(&part)?;
                f.write_all(bytes)?;
                f.sync_all()?;
                fs::rename(&part, &final_path)
            };
            if let Err(e) = write() {
                let _ = fs::remove_file(&part);
                return Err(io(&final_path)(e));
            }
        }
        let path = final_path.to_string_lossy().into_owned();
        let meta_json = meta.map(serde_json::to_string).transpose()?;
        let now = self.clock.now_ms();
        let old: Option<String> = {
            let conn = self.db.conn();
            let old = conn
                .query_row("SELECT path FROM design_cache WHERE remote_id=?1 AND kind=?2", params![remote_id, kind.as_str()], |r| r.get(0))
                .optional()?;
            conn.execute(
                "INSERT INTO design_cache (remote_id, kind, version, path, hash, size, meta, last_used_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
                 ON CONFLICT(remote_id, kind) DO UPDATE SET version=excluded.version, path=excluded.path, hash=excluded.hash,
                    size=excluded.size, meta=COALESCE(excluded.meta, design_cache.meta), last_used_at=excluded.last_used_at",
                params![remote_id, kind.as_str(), version, path, hash, bytes.len() as i64, meta_json, now],
            )?;
            old
        };
        if let Some(old) = old.filter(|o| *o != path) {
            self.unlink_if_unreferenced(&old)?;
        }
        Ok(self.entry(remote_id, kind)?.expect("row was just written"))
    }

    /// Row + file check without touching recency. A row whose file vanished is dropped.
    pub fn entry(&self, remote_id: &str, kind: Kind) -> Result<Option<CachedEntry>, CacheError> {
        let row = {
            let conn = self.db.conn();
            conn.query_row(
                "SELECT remote_id, version, path, size, last_used_at, meta FROM design_cache WHERE remote_id=?1 AND kind=?2",
                params![remote_id, kind.as_str()],
                row_to_entry,
            )
            .optional()?
        };
        match row {
            Some(e) if Path::new(&e.path).is_file() => Ok(Some(e)),
            Some(_) => {
                self.db.conn().execute("DELETE FROM design_cache WHERE remote_id=?1 AND kind=?2", params![remote_id, kind.as_str()])?;
                Ok(None)
            }
            None => Ok(None),
        }
    }

    /// Like [`entry`](Self::entry) but marks the entry as just used.
    pub fn touch(&self, remote_id: &str, kind: Kind) -> Result<Option<CachedEntry>, CacheError> {
        let found = self.entry(remote_id, kind)?;
        if let Some(mut e) = found {
            let now = self.clock.now_ms();
            self.db.conn().execute("UPDATE design_cache SET last_used_at=?3 WHERE remote_id=?1 AND kind=?2", params![remote_id, kind.as_str(), now])?;
            e.last_used_at = now;
            return Ok(Some(e));
        }
        Ok(None)
    }

    /// Cached overlays, most recently used first (the offline gallery).
    pub fn list_overlays(&self) -> Result<Vec<CachedEntry>, CacheError> {
        let rows = {
            let conn = self.db.conn();
            let mut st = conn.prepare("SELECT remote_id, version, path, size, last_used_at, meta FROM design_cache WHERE kind='overlay' ORDER BY last_used_at DESC, rowid DESC")?;
            let rows = st.query_map([], row_to_entry)?.collect::<Result<Vec<_>, _>>()?;
            rows
        };
        Ok(rows.into_iter().filter(|e| Path::new(&e.path).is_file()).collect())
    }

    /// Bytes on disk (shared files counted once).
    pub fn total_bytes(&self) -> Result<u64, CacheError> {
        let n: i64 = self.db.conn().query_row("SELECT COALESCE(SUM(size), 0) FROM (SELECT DISTINCT path, size FROM design_cache)", [], |r| r.get(0))?;
        Ok(n as u64)
    }

    /// Evicts least-recently-used entries until the total is within `cap_bytes`.
    /// Designs in `protected` (assigned to draft/active events) are never evicted.
    /// Returns the evicted remote ids.
    pub fn evict(&self, cap_bytes: u64, protected: &HashSet<String>) -> Result<Vec<String>, CacheError> {
        let mut evicted = Vec::new();
        let candidates: Vec<(String, String, String, i64)> = {
            let conn = self.db.conn();
            let mut st = conn.prepare("SELECT remote_id, kind, path, size FROM design_cache ORDER BY last_used_at ASC, rowid ASC")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<Vec<_>, _>>()?;
            rows
        };
        for (remote_id, kind, path, _) in candidates {
            if self.total_bytes()? <= cap_bytes {
                break;
            }
            if protected.contains(&remote_id) {
                continue;
            }
            self.db.conn().execute("DELETE FROM design_cache WHERE remote_id=?1 AND kind=?2", params![remote_id, kind])?;
            self.unlink_if_unreferenced(&path)?;
            if !evicted.contains(&remote_id) {
                evicted.push(remote_id);
            }
        }
        Ok(evicted)
    }

    /// Removes leftovers of interrupted writes. Run at startup.
    pub fn cleanup_partials(&self) -> usize {
        let Ok(rd) = fs::read_dir(&self.dir) else { return 0 };
        rd.filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "part"))
            .filter(|e| fs::remove_file(e.path()).is_ok())
            .count()
    }

    fn unlink_if_unreferenced(&self, path: &str) -> Result<(), CacheError> {
        let refs: i64 = self.db.conn().query_row("SELECT COUNT(*) FROM design_cache WHERE path=?1", [path], |r| r.get(0))?;
        if refs == 0 {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }
}

fn row_to_entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<CachedEntry> {
    let meta: Option<String> = r.get(5)?;
    Ok(CachedEntry {
        remote_id: r.get(0)?,
        version: r.get::<_, i64>(1)? as u32,
        path: r.get(2)?,
        size: r.get::<_, i64>(3)? as u64,
        last_used_at: r.get(4)?,
        meta: meta.and_then(|m| serde_json::from_str(&m).ok()),
    })
}

#[cfg(test)]
pub mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;
    use crate::design_api::fake::{fake_png, summary};

    pub struct TickClock(pub AtomicI64);
    impl Clock for TickClock {
        fn now_ms(&self) -> i64 {
            self.0.fetch_add(10, Ordering::SeqCst)
        }
    }

    pub fn cache_in(dir: &Path) -> (DesignCache, Db) {
        let db = Db::open_in_memory().unwrap();
        (DesignCache::new(db.clone(), dir.to_path_buf(), Arc::new(TickClock(AtomicI64::new(1000)))), db)
    }

    #[test]
    fn put_stores_content_addressed_file_and_row() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        let png = fake_png("one");
        let e = c.put("d1", Kind::Overlay, 2, &png, Some(&summary("d1", 2))).unwrap();
        assert_eq!(fs::read(&e.path).unwrap(), png);
        assert!(e.path.ends_with(".png") && e.path.contains(&hex(&png)));
        assert_eq!((e.version, e.size), (2, png.len() as u64));
        assert_eq!(e.meta.unwrap().id, "d1");
        assert!(fs::read_dir(dir.path()).unwrap().all(|f| f.unwrap().path().extension().is_none_or(|x| x != "part")));
    }

    #[test]
    fn new_version_replaces_row_and_unlinks_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        let old = c.put("d1", Kind::Overlay, 1, &fake_png("v1"), None).unwrap();
        let new = c.put("d1", Kind::Overlay, 2, &fake_png("v2"), None).unwrap();
        assert!(!Path::new(&old.path).exists());
        assert!(Path::new(&new.path).exists());
        assert_eq!(c.entry("d1", Kind::Overlay).unwrap().unwrap().version, 2);
    }

    #[test]
    fn identical_content_shares_one_file_and_survives_partial_unlink() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        let a = c.put("a", Kind::Overlay, 1, &fake_png("same"), None).unwrap();
        let b = c.put("b", Kind::Overlay, 1, &fake_png("same"), None).unwrap();
        assert_eq!(a.path, b.path);
        c.put("a", Kind::Overlay, 2, &fake_png("different"), None).unwrap();
        assert!(Path::new(&b.path).exists(), "still referenced by b");
    }

    #[test]
    fn missing_file_drops_the_row() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        let e = c.put("d1", Kind::Overlay, 1, &fake_png("x"), None).unwrap();
        fs::remove_file(&e.path).unwrap();
        assert!(c.entry("d1", Kind::Overlay).unwrap().is_none());
        assert_eq!(c.total_bytes().unwrap(), 0);
    }

    #[test]
    fn truncated_existing_file_is_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        let png = fake_png("payload");
        let e = c.put("d1", Kind::Overlay, 1, &png, None).unwrap();
        fs::write(&e.path, &png[..4]).unwrap();
        let again = c.put("d1", Kind::Overlay, 1, &png, None).unwrap();
        assert_eq!(fs::read(&again.path).unwrap(), png);
    }

    #[test]
    fn interrupted_write_leaves_only_part_file_that_cleanup_removes() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        fs::write(dir.path().join("deadbeef.png.part"), b"half").unwrap();
        assert!(c.list_overlays().unwrap().is_empty(), "a .part file is never served");
        assert_eq!(c.cleanup_partials(), 1);
        assert!(!dir.path().join("deadbeef.png.part").exists());
    }

    #[test]
    fn failed_write_cleans_its_part_file_and_keeps_old_entry() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        let ok = c.put("d1", Kind::Overlay, 1, &fake_png("good"), None).unwrap();
        // A directory squatting on the destination name makes the rename fail.
        let blocked = fake_png("blocked");
        fs::create_dir(dir.path().join(format!("{}.png", hex(&blocked)))).unwrap();
        assert!(c.put("d1", Kind::Overlay, 2, &blocked, None).is_err());
        assert!(!dir.path().join(format!("{}.png.part", hex(&blocked))).exists());
        let still = c.entry("d1", Kind::Overlay).unwrap().unwrap();
        assert_eq!((still.version, still.path), (1, ok.path));
    }

    #[test]
    fn lru_evicts_oldest_first_until_under_cap() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        for id in ["a", "b", "c"] {
            c.put(id, Kind::Overlay, 1, &fake_png(&format!("{id}-{}", "x".repeat(90))), None).unwrap(); // 100 bytes each
        }
        c.touch("a", Kind::Overlay).unwrap(); // a is now the freshest
        let gone = c.evict(200, &HashSet::new()).unwrap();
        assert_eq!(gone, vec!["b".to_string()]);
        assert_eq!(c.total_bytes().unwrap(), 200);
        assert!(c.entry("b", Kind::Overlay).unwrap().is_none());
        assert!(c.entry("a", Kind::Overlay).unwrap().is_some() && c.entry("c", Kind::Overlay).unwrap().is_some());
    }

    #[test]
    fn eviction_spares_protected_designs_even_over_cap() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        c.put("keep", Kind::Overlay, 1, &fake_png(&"k".repeat(100)), None).unwrap();
        c.put("drop", Kind::Overlay, 1, &fake_png(&"d".repeat(100)), None).unwrap();
        let protected: HashSet<String> = ["keep".to_string()].into();
        let gone = c.evict(10, &protected).unwrap();
        assert_eq!(gone, vec!["drop".to_string()]);
        assert!(c.entry("keep", Kind::Overlay).unwrap().is_some());
    }

    #[test]
    fn list_overlays_orders_by_recency_and_skips_thumbs() {
        let dir = tempfile::tempdir().unwrap();
        let (c, _) = cache_in(dir.path());
        c.put("a", Kind::Overlay, 1, &fake_png("a"), Some(&summary("a", 1))).unwrap();
        c.put("b", Kind::Overlay, 1, &fake_png("b"), Some(&summary("b", 1))).unwrap();
        c.put("b", Kind::Thumb, 1, &fake_png("bt"), None).unwrap();
        c.touch("a", Kind::Overlay).unwrap();
        let ids: Vec<_> = c.list_overlays().unwrap().into_iter().map(|e| e.remote_id).collect();
        assert_eq!(ids, ["a", "b"]);
    }
}
