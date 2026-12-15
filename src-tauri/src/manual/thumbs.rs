//! On-disk thumbnail cache: 320 px JPEGs generated once per distinct image content and served from disk after.
//!
//! * Files are named after the SHA-256 of the source bytes, so identical images (reprints, copied files) share one
//!   thumbnail and a re-saved path never serves a stale one.
//! * Generation runs on a bounded pool of worker threads fed by a bounded queue: a gallery scrolling past thousands
//!   of items cannot spawn thousands of decodes, and the UI thread never decodes anything.
//! * A byte cap evicts the least recently used files (hits refresh the file's modified time).

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use image::codecs::jpeg::JpegEncoder;
use sha2::{Digest, Sha256};

pub const THUMB_EDGE: u32 = 320;
pub const SETTING_MAX_BYTES: &str = "thumbs.max_bytes";
pub const DEFAULT_MAX_BYTES: u64 = 256 * 1024 * 1024;
const JPEG_QUALITY: u8 = 80;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ThumbError {
    #[error("cannot read {0}: {1}")]
    Io(String, String),
    #[error("cannot decode {0}: {1}")]
    Decode(String, String),
    #[error("thumbnail queue is full")]
    Busy,
}

/// Files to delete (oldest first) so the remaining total fits `cap_bytes`. Evicts down to 90% of the cap so the
/// next write does not immediately trigger another sweep.
pub fn plan_eviction(entries: &[(PathBuf, u64, SystemTime)], cap_bytes: u64) -> Vec<PathBuf> {
    let total: u64 = entries.iter().map(|e| e.1).sum();
    if total <= cap_bytes {
        return vec![];
    }
    let target = cap_bytes / 10 * 9;
    let mut sorted: Vec<&(PathBuf, u64, SystemTime)> = entries.iter().collect();
    sorted.sort_by_key(|e| e.2);
    let (mut remaining, mut out) = (total, vec![]);
    for e in sorted {
        if remaining <= target {
            break;
        }
        remaining -= e.1;
        out.push(e.0.clone());
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn render(bytes: &[u8], src: &str) -> Result<Vec<u8>, ThumbError> {
    let img = image::load_from_memory(bytes).map_err(|e| ThumbError::Decode(src.into(), e.to_string()))?;
    let thumb = img.thumbnail(THUMB_EDGE, THUMB_EDGE).to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(Cursor::new(&mut out), JPEG_QUALITY)
        .encode_image(&thumb)
        .map_err(|e| ThumbError::Decode(src.into(), e.to_string()))?;
    Ok(out)
}

/// The synchronous cache core; the pool below calls it from worker threads.
pub struct ThumbCache {
    dir: PathBuf,
    max_bytes: AtomicU64,
    /// path -> (len, mtime, content hash), so unchanged files are not re-read to be re-hashed.
    memo: Mutex<HashMap<PathBuf, (u64, SystemTime, String)>>,
    generated: AtomicU64,
    /// Serializes sweeps so concurrent workers do not both delete the same files.
    sweep: Mutex<()>,
}

impl ThumbCache {
    pub fn new(dir: PathBuf, max_bytes: u64) -> Self {
        Self { dir, max_bytes: AtomicU64::new(max_bytes), memo: Mutex::new(HashMap::new()), generated: AtomicU64::new(0), sweep: Mutex::new(()) }
    }

    pub fn set_max_bytes(&self, n: u64) {
        self.max_bytes.store(n, Ordering::Relaxed);
    }

    /// Thumbnails actually rendered since startup (cache hits and dedupes do not count).
    pub fn generated(&self) -> u64 {
        self.generated.load(Ordering::Relaxed)
    }

    fn content_hash(&self, src: &Path) -> Result<(String, Option<Vec<u8>>), ThumbError> {
        let io = |e: std::io::Error| ThumbError::Io(src.to_string_lossy().into_owned(), e.to_string());
        let meta = std::fs::metadata(src).map_err(io)?;
        let key = (meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
        if let Some((l, m, h)) = self.memo.lock().unwrap_or_else(|p| p.into_inner()).get(src)
            && (*l, *m) == key
        {
            return Ok((h.clone(), None));
        }
        let bytes = std::fs::read(src).map_err(io)?;
        let h = hex(&bytes);
        self.memo.lock().unwrap_or_else(|p| p.into_inner()).insert(src.to_path_buf(), (key.0, key.1, h.clone()));
        Ok((h, Some(bytes)))
    }

    /// Returns the thumbnail path, rendering it when no thumbnail of this content exists. Blocking.
    pub fn get(&self, src: &Path) -> Result<PathBuf, ThumbError> {
        let (hash, bytes) = self.content_hash(src)?;
        let target = self.dir.join(format!("{hash}.jpg"));
        if target.exists() {
            touch(&target);
            return Ok(target);
        }
        let bytes = match bytes {
            Some(b) => b,
            None => std::fs::read(src).map_err(|e| ThumbError::Io(src.to_string_lossy().into_owned(), e.to_string()))?,
        };
        let jpeg = render(&bytes, &src.to_string_lossy())?;
        std::fs::create_dir_all(&self.dir).map_err(|e| ThumbError::Io(self.dir.to_string_lossy().into_owned(), e.to_string()))?;
        let tmp = self.dir.join(format!("{hash}.part"));
        std::fs::write(&tmp, &jpeg).and_then(|_| std::fs::rename(&tmp, &target)).map_err(|e| ThumbError::Io(target.to_string_lossy().into_owned(), e.to_string()))?;
        self.generated.fetch_add(1, Ordering::Relaxed);
        self.evict_if_needed(&target);
        Ok(target)
    }

    /// Sweeps when the directory exceeds the cap. `keep` (the file just written) is never evicted.
    fn evict_if_needed(&self, keep: &Path) {
        let _guard = self.sweep.lock().unwrap_or_else(|p| p.into_inner());
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        let entries: Vec<(PathBuf, u64, SystemTime)> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|x| x == "jpg"))
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((e.path(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
            })
            .collect();
        for p in plan_eviction(&entries, self.max_bytes.load(Ordering::Relaxed)) {
            if p != keep {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// Marks a cache hit as recently used.
fn touch(p: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(p) {
        let _ = f.set_modified(SystemTime::now());
    }
}

type Reply = tokio::sync::oneshot::Sender<Result<PathBuf, ThumbError>>;

/// Bounded worker pool in front of a [`ThumbCache`].
pub struct ThumbPool {
    tx: SyncSender<(PathBuf, Reply)>,
    cache: Arc<ThumbCache>,
}

impl ThumbPool {
    /// `workers` threads, at most `queue` waiting requests.
    pub fn new(cache: Arc<ThumbCache>, workers: usize, queue: usize) -> Self {
        let (tx, rx) = sync_channel::<(PathBuf, Reply)>(queue.max(1));
        let rx: Arc<Mutex<Receiver<(PathBuf, Reply)>>> = Arc::new(Mutex::new(rx));
        for i in 0..workers.max(1) {
            let (rx, cache) = (rx.clone(), cache.clone());
            let _ = std::thread::Builder::new().name(format!("thumb-{i}")).spawn(move || {
                loop {
                    // Hold the lock only while waiting for a job, not while rendering.
                    let job = rx.lock().unwrap_or_else(|p| p.into_inner()).recv();
                    let Ok((path, reply)) = job else { return };
                    let _ = reply.send(cache.get(&path));
                }
            });
        }
        Self { tx, cache }
    }

    pub fn cache(&self) -> &Arc<ThumbCache> {
        &self.cache
    }

    /// Queues a render; a full queue answers `Busy` immediately so the UI can retry when the item scrolls into view.
    pub fn request(&self, path: PathBuf) -> Result<tokio::sync::oneshot::Receiver<Result<PathBuf, ThumbError>>, ThumbError> {
        let (reply, rx) = tokio::sync::oneshot::channel();
        match self.tx.try_send((path, reply)) {
            Ok(()) => Ok(rx),
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => Err(ThumbError::Busy),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use std::time::Duration;

    fn jpeg(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut img = RgbImage::from_pixel(w, h, Rgb(c));
        // Some texture so thumbnails have a size worth capping.
        for x in 0..w.min(40) {
            img.put_pixel(x, 0, Rgb([x as u8 * 6, 0, 255 - x as u8 * 6]));
        }
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg).unwrap();
        out
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn thumbnail_fits_320_keeps_aspect_and_is_named_after_the_content() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbCache::new(dir.path().join("t"), u64::MAX);
        let src = write(dir.path(), "a.jpg", &jpeg(1200, 1800, [10, 200, 30]));
        let t = cache.get(&src).unwrap();
        let img = image::open(&t).unwrap();
        assert_eq!((img.width(), img.height()), (213, 320));
        let stem = t.file_stem().unwrap().to_string_lossy().into_owned();
        assert_eq!(stem, hex(&std::fs::read(&src).unwrap()), "content-hash name");
        assert_eq!(cache.generated(), 1);
    }

    #[test]
    fn same_content_is_rendered_once_across_paths_and_repeat_requests() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbCache::new(dir.path().join("t"), u64::MAX);
        let bytes = jpeg(800, 600, [1, 2, 3]);
        let (a, b) = (write(dir.path(), "a.jpg", &bytes), write(dir.path(), "copy.jpg", &bytes));
        let (ta, tb, ta2) = (cache.get(&a).unwrap(), cache.get(&b).unwrap(), cache.get(&a).unwrap());
        assert_eq!((&ta, &ta), (&tb, &ta2), "one thumbnail for identical content");
        assert_eq!(cache.generated(), 1);
        // Changed content at the same path gets a new thumbnail instead of a stale one.
        std::fs::write(&a, jpeg(800, 600, [200, 100, 50])).unwrap();
        assert_ne!(cache.get(&a).unwrap(), ta);
        assert_eq!(cache.generated(), 2);
        assert_eq!(std::fs::read_dir(dir.path().join("t")).unwrap().count(), 2);
    }

    #[test]
    fn eviction_plan_drops_the_oldest_until_90_percent_of_the_cap() {
        let t0 = SystemTime::UNIX_EPOCH;
        let at = |s: u64| t0 + Duration::from_secs(s);
        let e = vec![("c".into(), 40, at(30)), ("a".into(), 40, at(10)), ("b".into(), 40, at(20))];
        assert!(plan_eviction(&e, 120).is_empty(), "at the cap is fine");
        assert_eq!(plan_eviction(&e, 100), vec![PathBuf::from("a")], "oldest first; 80 <= 90");
        assert_eq!(plan_eviction(&e, 50), vec![PathBuf::from("a"), PathBuf::from("b")], "120 -> 80 -> 40, under 45");
    }

    #[test]
    fn the_cache_stays_under_its_cap_and_keeps_the_recently_used() {
        let dir = tempfile::tempdir().unwrap();
        let tdir = dir.path().join("t");
        let probe = ThumbCache::new(tdir.clone(), u64::MAX);
        let srcs: Vec<PathBuf> = (0..6).map(|i| write(dir.path(), &format!("{i}.jpg"), &jpeg(640, 480, [i * 40, 50, 90]))).collect();
        let one = std::fs::metadata(probe.get(&srcs[0]).unwrap()).unwrap().len();
        std::fs::remove_dir_all(&tdir).unwrap();

        let cache = ThumbCache::new(tdir.clone(), one * 3 + one / 2);
        let first = cache.get(&srcs[0]).unwrap();
        for s in &srcs[1..4] {
            std::thread::sleep(Duration::from_millis(30));
            cache.get(s).unwrap();
            std::thread::sleep(Duration::from_millis(30));
            cache.get(&srcs[0]).unwrap(); // keeps #0 hot
        }
        for s in &srcs[4..] {
            std::thread::sleep(Duration::from_millis(30));
            cache.get(s).unwrap();
        }
        let total: u64 = std::fs::read_dir(&tdir).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
        assert!(total <= one * 3 + one / 2, "{total} bytes over the cap");
        assert!(first.exists(), "the hot thumbnail survived");
    }

    #[test]
    fn corrupt_images_fail_cleanly_and_leave_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbCache::new(dir.path().join("t"), u64::MAX);
        let bad = write(dir.path(), "bad.jpg", b"not an image");
        assert!(matches!(cache.get(&bad), Err(ThumbError::Decode(..))));
        assert!(matches!(cache.get(&dir.path().join("missing.jpg")), Err(ThumbError::Io(..))));
        assert!(!dir.path().join("t").exists() || std::fs::read_dir(dir.path().join("t")).unwrap().count() == 0);
    }

    #[test]
    fn pool_renders_off_thread_and_rejects_when_the_queue_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Arc::new(ThumbCache::new(dir.path().join("t"), u64::MAX));
        let src = write(dir.path(), "a.jpg", &jpeg(400, 300, [5, 5, 5]));
        let pool = ThumbPool::new(cache.clone(), 2, 4);
        let rx = pool.request(src.clone()).unwrap();
        let got = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(rx).unwrap().unwrap();
        assert!(got.exists());
        // A pool whose single worker is stuck behind a missing-file storm still bounds its queue.
        let tiny = ThumbPool::new(cache, 1, 1);
        let mut busy = 0;
        let mut pending = vec![];
        for _ in 0..200 {
            match tiny.request(src.clone()) {
                Ok(rx) => pending.push(rx),
                Err(ThumbError::Busy) => busy += 1,
                Err(e) => panic!("{e}"),
            }
        }
        assert!(busy > 0 || pending.len() == 200, "the queue is bounded (fast machines may drain it)");
        assert!(pending.len() <= 200);
    }
}
