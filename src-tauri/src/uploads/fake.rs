//! In-memory Google/platform stand-in with scripted failures, plus an in-memory file reader.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use sha2::{Digest, Sha256};

use super::reader::FileReader;
use super::resumable::ALIGN;
use super::{ChunkOutcome, ChunkRange, CreateUploadRequest, EventFolderRequest, FolderRef, ShareInfo, UploadApi, UploadError, UploadSession};

/// One scripted misbehaviour, consumed by the next `put_chunk`.
#[derive(Debug, Clone)]
pub enum Fault {
    /// Behaves normally (lets a script skip ahead to a later request).
    Pass,
    /// The request fails before Google persists anything.
    Err(UploadError),
    /// Google persists the chunk but the response is lost (the client sees an offline error).
    LostResponse,
}

#[derive(Debug, Default)]
struct Session {
    total: u64,
    received: u64,
    done: Option<String>,
    expired: bool,
}

#[derive(Default)]
struct Inner {
    offline: bool,
    folder_calls: Vec<EventFolderRequest>,
    folder_faults: VecDeque<UploadError>,
    created: Vec<CreateUploadRequest>,
    create_faults: VecDeque<UploadError>,
    sessions: HashMap<String, Session>,
    put_faults: VecDeque<Fault>,
    put_calls: Vec<ChunkRange>,
    query_calls: u32,
    completes: Vec<(String, String)>,
    complete_faults: VecDeque<UploadError>,
    next_id: u32,
    calls: u32,
    session_share_url: Option<String>,
}

#[derive(Clone, Default)]
pub struct FakeDrive(Arc<Mutex<Inner>>);

impl FakeDrive {
    pub fn new() -> Self {
        Self::default()
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What `complete` answers as the session-wide link.
    pub fn set_session_share_url(&self, url: Option<&str>) {
        self.lock().session_share_url = url.map(str::to_string);
    }
    /// While offline every call fails with [`UploadError::Offline`].
    pub fn set_offline(&self, offline: bool) {
        self.lock().offline = offline;
    }
    pub fn script_puts(&self, faults: Vec<Fault>) {
        self.lock().put_faults.extend(faults);
    }
    pub fn script_create(&self, faults: Vec<UploadError>) {
        self.lock().create_faults.extend(faults);
    }
    pub fn script_folder(&self, faults: Vec<UploadError>) {
        self.lock().folder_faults.extend(faults);
    }
    pub fn script_complete(&self, faults: Vec<UploadError>) {
        self.lock().complete_faults.extend(faults);
    }
    /// Every existing session now answers 404.
    pub fn expire_sessions(&self) {
        self.lock().sessions.values_mut().for_each(|s| s.expired = true);
    }
    pub fn folder_calls(&self) -> Vec<EventFolderRequest> {
        self.lock().folder_calls.clone()
    }
    pub fn created(&self) -> Vec<CreateUploadRequest> {
        self.lock().created.clone()
    }
    pub fn put_calls(&self) -> Vec<ChunkRange> {
        self.lock().put_calls.clone()
    }
    pub fn query_calls(&self) -> u32 {
        self.lock().query_calls
    }
    pub fn completes(&self) -> Vec<(String, String)> {
        self.lock().completes.clone()
    }
    /// Every API call made, including failed ones.
    pub fn calls(&self) -> u32 {
        self.lock().calls
    }
    /// Bytes Google holds for the session (test assertions).
    pub fn received(&self, session_uri: &str) -> u64 {
        self.lock().sessions.get(session_uri).map(|s| s.received).unwrap_or(0)
    }
}

fn offline() -> UploadError {
    UploadError::Offline("no connection".into())
}

#[async_trait]
impl UploadApi for FakeDrive {
    async fn ensure_event_folder(&self, req: &EventFolderRequest) -> Result<FolderRef, UploadError> {
        let mut g = self.lock();
        g.calls += 1;
        if g.offline {
            return Err(offline());
        }
        if let Some(e) = g.folder_faults.pop_front() {
            return Err(e);
        }
        g.folder_calls.push(req.clone());
        // Idempotent on the remote event id, like the real server.
        Ok(FolderRef { folder_id: format!("folder-{}", req.event_id), folder_url: format!("https://drive.test/folders/{}", req.event_id) })
    }

    async fn create_upload(&self, req: &CreateUploadRequest) -> Result<UploadSession, UploadError> {
        let mut g = self.lock();
        g.calls += 1;
        if g.offline {
            return Err(offline());
        }
        if let Some(e) = g.create_faults.pop_front() {
            return Err(e);
        }
        g.next_id += 1;
        let n = g.next_id;
        let uri = format!("https://upload.test/session/{n}");
        g.sessions.insert(uri.clone(), Session { total: req.size, ..Session::default() });
        g.created.push(req.clone());
        Ok(UploadSession { upload_id: format!("up-{n}"), session_uri: uri, expires_at: None })
    }

    async fn put_chunk(&self, session_uri: &str, range: &ChunkRange, _data: Vec<u8>) -> Result<ChunkOutcome, UploadError> {
        let mut g = self.lock();
        g.calls += 1;
        if g.offline {
            return Err(offline());
        }
        let fault = g.put_faults.pop_front();
        if let Some(Fault::Err(e)) = &fault {
            return Err(e.clone());
        }
        g.put_calls.push(*range);
        let id_n = g.next_id;
        let s = g.sessions.get_mut(session_uri).ok_or(UploadError::SessionExpired)?;
        if s.expired {
            return Err(UploadError::SessionExpired);
        }
        if let Some(id) = &s.done {
            return Ok(ChunkOutcome::Done { file_id: id.clone() });
        }
        let outcome = if range.start != s.received {
            // Google answers with what it actually has.
            ChunkOutcome::Continue { next_offset: s.received }
        } else {
            let is_last = range.end + 1 == s.total;
            if !is_last && range.len() % ALIGN != 0 {
                return Err(UploadError::Permanent("chunk size is not a multiple of 256 KiB".into()));
            }
            s.received = range.end + 1;
            if is_last {
                let id = format!("drive-file-{id_n}");
                s.done = Some(id.clone());
                ChunkOutcome::Done { file_id: id }
            } else {
                ChunkOutcome::Continue { next_offset: s.received }
            }
        };
        if matches!(fault, Some(Fault::LostResponse)) {
            return Err(offline());
        }
        Ok(outcome)
    }

    async fn query_progress(&self, session_uri: &str, _total: u64) -> Result<ChunkOutcome, UploadError> {
        let mut g = self.lock();
        g.calls += 1;
        if g.offline {
            return Err(offline());
        }
        g.query_calls += 1;
        let s = g.sessions.get(session_uri).ok_or(UploadError::SessionExpired)?;
        if s.expired {
            return Err(UploadError::SessionExpired);
        }
        Ok(match &s.done {
            Some(id) => ChunkOutcome::Done { file_id: id.clone() },
            None => ChunkOutcome::Continue { next_offset: s.received },
        })
    }

    async fn complete(&self, upload_id: &str, drive_file_id: &str) -> Result<ShareInfo, UploadError> {
        let mut g = self.lock();
        g.calls += 1;
        if g.offline {
            return Err(offline());
        }
        if let Some(e) = g.complete_faults.pop_front() {
            return Err(e);
        }
        g.completes.push((upload_id.into(), drive_file_id.into()));
        Ok(ShareInfo {
            share_id: format!("share-{upload_id}"),
            share_url: format!("https://share.test/s/{upload_id}"),
            drive_file_id: Some(drive_file_id.into()),
            session_share_url: g.session_share_url.clone(),
        })
    }
}

/// Files held in memory, keyed by path.
#[derive(Clone, Default)]
pub struct MemReader(Arc<Mutex<HashMap<String, Vec<u8>>>>);

impl MemReader {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn put(&self, path: &str, bytes: Vec<u8>) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).insert(path.into(), bytes);
    }
    pub fn remove(&self, path: &str) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(path);
    }
    fn with<T>(&self, path: &str, f: impl FnOnce(&Vec<u8>) -> T) -> std::io::Result<T> {
        let g = self.0.lock().unwrap_or_else(|p| p.into_inner());
        g.get(path).map(f).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("{path} not found")))
    }
}

impl FileReader for MemReader {
    fn size(&self, path: &str) -> std::io::Result<u64> {
        self.with(path, |b| b.len() as u64)
    }
    fn read_at(&self, path: &str, offset: u64, len: u64) -> std::io::Result<Vec<u8>> {
        self.with(path, |b| {
            let start = (offset as usize).min(b.len());
            let end = (start + len as usize).min(b.len());
            b[start..end].to_vec()
        })
    }
    fn sha256(&self, path: &str) -> std::io::Result<String> {
        self.with(path, |b| Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect())
    }
}
