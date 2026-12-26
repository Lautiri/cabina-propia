//! Google resumable-upload protocol as a small state machine plus an async driver.
//!
//! Rules (from the Drive resumable-upload docs): chunks other than the last are multiples of
//! 256 KiB; `Content-Range: bytes a-b/total`; `308` means "continue" and its `Range` header says how
//! much is persisted; `200/201` ends the upload with the Drive file in the JSON body; after a failure an
//! empty `PUT` with `Content-Range: bytes */total` asks for the persisted offset; `404/410` mean the
//! session is gone.

use std::time::Duration;

use super::reader::FileReader;
use super::{ChunkOutcome, ChunkRange, UploadApi, UploadError};

pub const ALIGN: u64 = 256 * 1024;
pub const DEFAULT_CHUNK: u64 = 1024 * 1024;

/// Largest multiple of 256 KiB not above `bytes`, never below one unit.
pub fn normalize_chunk(bytes: u64) -> u64 {
    (bytes / ALIGN).max(1) * ALIGN
}

/// `Content-Range` for a chunk: `bytes 0-262143/1000000`.
pub fn content_range(range: &ChunkRange) -> String {
    format!("bytes {}-{}/{}", range.start, range.end, range.total)
}

/// `Content-Range` for the "how much do you have?" probe: `bytes */1000000`.
pub fn status_content_range(total: u64) -> String {
    format!("bytes */{total}")
}

/// Parses the `Range` header of a 308 (`bytes=0-524287`) into the next offset to send (`524288`).
pub fn parse_range_header(value: &str) -> Result<u64, UploadError> {
    let bad = || UploadError::Transient(format!("unexpected Range header: {value:?}"));
    let rest = value.trim().strip_prefix("bytes=").ok_or_else(bad)?;
    let (start, end) = rest.split_once('-').ok_or_else(bad)?;
    let (start, end) = (start.trim().parse::<u64>().map_err(|_| bad())?, end.trim().parse::<u64>().map_err(|_| bad())?);
    // Google always persists a prefix of the file.
    if start != 0 || end < start {
        return Err(bad());
    }
    Ok(end + 1)
}

/// Maps Google's answer to a chunk (or probe) onto a [`ChunkOutcome`] or a typed error.
pub fn interpret_response(status: u16, range: Option<&str>, retry_after_secs: Option<u64>, body: &[u8], total: u64) -> Result<ChunkOutcome, UploadError> {
    match status {
        308 => {
            let next_offset = match range {
                Some(r) => parse_range_header(r)?,
                // No Range header: nothing persisted yet.
                None => 0,
            };
            if next_offset > total {
                return Err(UploadError::Transient(format!("Google reports {next_offset} bytes for a {total}-byte file")));
            }
            Ok(ChunkOutcome::Continue { next_offset })
        }
        200 | 201 => {
            #[derive(serde::Deserialize)]
            struct DriveFile {
                id: String,
            }
            let file: DriveFile = serde_json::from_slice(body).map_err(|e| UploadError::Transient(format!("Google answered without a file id: {e}")))?;
            Ok(ChunkOutcome::Done { file_id: file.id })
        }
        404 | 410 => Err(UploadError::SessionExpired),
        429 => Err(UploadError::RateLimited { retry_after: Duration::from_secs(retry_after_secs.unwrap_or(30)), message: "Google asked to slow down".into() }),
        408 | 500..=599 => Err(UploadError::Transient(format!("Google answered {status}"))),
        s => Err(UploadError::Permanent(format!("Google rejected the upload ({s}): {}", String::from_utf8_lossy(body).chars().take(200).collect::<String>()))),
    }
}

/// Progress of one transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub total: u64,
    pub chunk: u64,
    pub sent: u64,
}

impl Transfer {
    pub fn new(total: u64, chunk: u64, sent: u64) -> Self {
        Self { total, chunk: normalize_chunk(chunk), sent: sent.min(total) }
    }

    /// The next chunk to send, or `None` when everything was sent.
    pub fn next_range(&self) -> Option<ChunkRange> {
        if self.sent >= self.total {
            return None;
        }
        let end = (self.sent + self.chunk).min(self.total) - 1;
        Some(ChunkRange { start: self.sent, end, total: self.total })
    }

    /// Folds an answer in: `Some(file_id)` when the upload finished.
    pub fn apply(&mut self, outcome: ChunkOutcome) -> Result<Option<String>, UploadError> {
        match outcome {
            ChunkOutcome::Done { file_id } => {
                self.sent = self.total;
                Ok(Some(file_id))
            }
            ChunkOutcome::Continue { next_offset } => {
                if next_offset >= self.total {
                    return Err(UploadError::Transient(format!("Google reports {next_offset} of {} bytes but did not finish the file", self.total)));
                }
                // Google's count is the truth, even when it is lower than what we sent.
                self.sent = next_offset;
                Ok(None)
            }
        }
    }
}

/// Runs the transfer to completion. `resuming` asks Google for the persisted offset first (the session
/// existed before this run, so bytes may have landed without us noticing). `on_progress(sent)` is
/// called after every accepted chunk and returns `false` to stop (cancellation).
pub async fn run_transfer(
    api: &dyn UploadApi,
    reader: &dyn FileReader,
    path: &str,
    session_uri: &str,
    transfer: &mut Transfer,
    resuming: bool,
    on_progress: &mut (dyn FnMut(u64) -> bool + Send),
) -> Result<String, UploadError> {
    if resuming {
        let outcome = api.query_progress(session_uri, transfer.total).await?;
        if let Some(file_id) = transfer.apply(outcome)? {
            return Ok(file_id);
        }
        if !on_progress(transfer.sent) {
            return Err(UploadError::Cancelled);
        }
    }
    loop {
        let range = transfer.next_range().ok_or_else(|| UploadError::Transient("nothing left to send".into()))?;
        let data = reader.read_at(path, range.start, range.len()).map_err(|e| UploadError::Permanent(format!("cannot read {path}: {e}")))?;
        if data.len() as u64 != range.len() {
            return Err(UploadError::Permanent("the file changed during the upload".into()));
        }
        let outcome = api.put_chunk(session_uri, &range, data).await?;
        if let Some(file_id) = transfer.apply(outcome)? {
            return Ok(file_id);
        }
        if !on_progress(transfer.sent) {
            return Err(UploadError::Cancelled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uploads::fake::{FakeDrive, Fault, MemReader};
    use crate::uploads::{CreateUploadRequest, UploadKind};

    const KIB: u64 = 1024;

    fn r(start: u64, end: u64, total: u64) -> ChunkRange {
        ChunkRange { start, end, total }
    }

    #[test]
    fn chunk_size_is_rounded_down_to_256_kib_with_a_floor() {
        assert_eq!(normalize_chunk(1024 * KIB), 1024 * KIB);
        assert_eq!(normalize_chunk(1000 * KIB), 768 * KIB);
        assert_eq!(normalize_chunk(10), ALIGN);
        assert_eq!(normalize_chunk(0), ALIGN);
    }

    #[test]
    fn headers_are_formatted_as_google_expects() {
        assert_eq!(content_range(&r(0, 262_143, 1_000_000)), "bytes 0-262143/1000000");
        assert_eq!(status_content_range(1_000_000), "bytes */1000000");
    }

    #[test]
    fn range_header_gives_the_next_offset() {
        assert_eq!(parse_range_header("bytes=0-524287").unwrap(), 524_288);
        assert_eq!(parse_range_header(" bytes=0-0 ").unwrap(), 1);
        for bad in ["", "bytes=5-10", "0-10", "bytes=0-", "bytes=0-x"] {
            assert!(parse_range_header(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn chunk_boundaries_with_a_short_last_chunk() {
        let t = Transfer::new(600 * KIB, 256 * KIB, 0);
        assert_eq!(t.next_range(), Some(r(0, 256 * KIB - 1, 600 * KIB)));
        let t = Transfer::new(600 * KIB, 256 * KIB, 512 * KIB);
        let last = t.next_range().unwrap();
        assert_eq!((last.start, last.end, last.len()), (512 * KIB, 600 * KIB - 1, 88 * KIB), "last chunk is short");
    }

    #[test]
    fn chunk_boundaries_with_an_exact_multiple() {
        let mut t = Transfer::new(512 * KIB, 256 * KIB, 0);
        assert_eq!(t.next_range(), Some(r(0, 256 * KIB - 1, 512 * KIB)));
        t.apply(ChunkOutcome::Continue { next_offset: 256 * KIB }).unwrap();
        assert_eq!(t.next_range(), Some(r(256 * KIB, 512 * KIB - 1, 512 * KIB)), "last chunk is full size, no empty extra chunk");
        assert_eq!(t.apply(ChunkOutcome::Done { file_id: "f".into() }).unwrap(), Some("f".into()));
    }

    #[test]
    fn file_smaller_than_one_chunk_is_a_single_request() {
        let t = Transfer::new(10, 1024 * KIB, 0);
        assert_eq!(t.next_range(), Some(r(0, 9, 10)));
    }

    #[test]
    fn nothing_left_to_send_gives_no_range() {
        assert_eq!(Transfer::new(100, ALIGN, 100).next_range(), None);
    }

    #[test]
    fn progress_follows_the_server_even_when_it_has_less_than_we_sent() {
        let mut t = Transfer::new(MIB(3), ALIGN, MIB(1));
        assert_eq!(t.apply(ChunkOutcome::Continue { next_offset: 512 * KIB }).unwrap(), None);
        assert_eq!(t.sent, 512 * KIB, "resend from what Google actually persisted");
    }

    #[allow(non_snake_case)]
    fn MIB(n: u64) -> u64 {
        n * 1024 * KIB
    }

    #[test]
    fn impossible_progress_is_rejected() {
        let mut t = Transfer::new(1000, ALIGN, 0);
        assert!(matches!(t.apply(ChunkOutcome::Continue { next_offset: 2000 }), Err(UploadError::Transient(_))));
        let mut t = Transfer::new(1000, ALIGN, 0);
        assert!(t.apply(ChunkOutcome::Continue { next_offset: 1000 }).is_err(), "all bytes received but no final answer");
    }

    #[test]
    fn response_308_with_range_continues() {
        let o = interpret_response(308, Some("bytes=0-262143"), None, b"", 1_000_000).unwrap();
        assert_eq!(o, ChunkOutcome::Continue { next_offset: 262_144 });
    }

    #[test]
    fn response_308_without_range_means_nothing_persisted_yet() {
        assert_eq!(interpret_response(308, None, None, b"", 1_000_000).unwrap(), ChunkOutcome::Continue { next_offset: 0 });
    }

    #[test]
    fn response_200_and_201_carry_the_drive_file_id() {
        for s in [200, 201] {
            let o = interpret_response(s, None, None, br#"{"kind":"drive#file","id":"1AbC","name":"x.jpg"}"#, 10).unwrap();
            assert_eq!(o, ChunkOutcome::Done { file_id: "1AbC".into() });
        }
        assert!(interpret_response(200, None, None, b"not json", 10).is_err());
        assert!(interpret_response(200, None, None, br#"{"name":"x"}"#, 10).is_err());
    }

    #[test]
    fn response_errors_are_classified() {
        assert_eq!(interpret_response(404, None, None, b"", 10), Err(UploadError::SessionExpired));
        assert_eq!(interpret_response(410, None, None, b"", 10), Err(UploadError::SessionExpired));
        assert!(matches!(interpret_response(500, None, None, b"", 10), Err(UploadError::Transient(_))));
        assert!(matches!(interpret_response(503, None, None, b"", 10), Err(UploadError::Transient(_))));
        assert!(matches!(interpret_response(400, None, None, b"bad", 10), Err(UploadError::Permanent(_))));
        match interpret_response(429, None, Some(7), b"", 10) {
            Err(UploadError::RateLimited { retry_after, .. }) => assert_eq!(retry_after.as_secs(), 7),
            other => panic!("{other:?}"),
        }
    }

    // ---- driver against the fake -------------------------------------------------------------

    async fn session(api: &FakeDrive, size: u64) -> String {
        let req = CreateUploadRequest { event_id: "e".into(), file_name: "a.jpg".into(), mime_type: "image/jpeg".into(), size, sha256: None, kind: UploadKind::Strip, session_key: None };
        use crate::uploads::UploadApi;
        api.create_upload(&req).await.unwrap().session_uri
    }

    fn file(len: usize) -> (MemReader, String) {
        let reader = MemReader::new();
        reader.put("f", (0..len).map(|i| (i % 251) as u8).collect());
        (reader, "f".into())
    }

    #[tokio::test]
    async fn uploads_a_file_in_chunks_and_reports_progress() {
        let api = FakeDrive::new();
        let (reader, path) = file(600 * 1024);
        let uri = session(&api, 600 * 1024).await;
        let mut t = Transfer::new(600 * KIB, 256 * KIB, 0);
        let mut seen = Vec::new();
        let id = run_transfer(&api, &reader, &path, &uri, &mut t, false, &mut |sent| {
            seen.push(sent);
            true
        })
        .await
        .unwrap();
        assert!(id.starts_with("drive-file"));
        assert_eq!(api.put_calls().len(), 3);
        assert_eq!(seen, vec![256 * KIB, 512 * KIB], "progress after each non-final chunk");
        assert_eq!(api.query_calls(), 0, "fresh session needs no probe");
    }

    #[tokio::test]
    async fn resumes_after_a_failure_from_what_google_has() {
        let api = FakeDrive::new();
        let (reader, path) = file(768 * 1024);
        let uri = session(&api, 768 * 1024).await;
                api.script_puts(vec![Fault::Err(UploadError::Offline("x".into()))]);
        let mut t = Transfer::new(768 * KIB, 256 * KIB, 0);
        let err = run_transfer(&api, &reader, &path, &uri, &mut t, false, &mut |_| true).await.unwrap_err();
        assert!(matches!(err, UploadError::Offline(_)));
        api.script_puts(vec![Fault::LostResponse]);
        // A later run (even after an app restart, with a stale local offset of 0) asks Google first.
        let mut t = Transfer::new(768 * KIB, 256 * KIB, 0);
        let err = run_transfer(&api, &reader, &path, &uri, &mut t, true, &mut |_| true).await.unwrap_err();
        assert!(matches!(err, UploadError::Offline(_)));
        assert_eq!(api.received(&uri), 256 * KIB, "the lost-response chunk landed");
        let mut t = Transfer::new(768 * KIB, 256 * KIB, 0);
        let id = run_transfer(&api, &reader, &path, &uri, &mut t, true, &mut |_| true).await.unwrap();
        assert!(id.starts_with("drive-file"));
        let calls = api.put_calls();
        assert_eq!(calls.last().unwrap().start, 512 * KIB, "resumed at the persisted offset, not at 0");
    }

    #[tokio::test]
    async fn a_session_that_already_finished_returns_its_file_without_sending() {
        let api = FakeDrive::new();
        let (reader, path) = file(300 * 1024);
        let uri = session(&api, 300 * 1024).await;
        let mut t = Transfer::new(300 * KIB, 256 * KIB, 0);
        let first = run_transfer(&api, &reader, &path, &uri, &mut t, false, &mut |_| true).await.unwrap();
        let puts = api.put_calls().len();
        let mut t = Transfer::new(300 * KIB, 256 * KIB, 0);
        let again = run_transfer(&api, &reader, &path, &uri, &mut t, true, &mut |_| true).await.unwrap();
        assert_eq!(first, again);
        assert_eq!(api.put_calls().len(), puts, "nothing re-sent");
    }

    #[tokio::test]
    async fn an_expired_session_surfaces_as_session_expired() {
        let api = FakeDrive::new();
        let (reader, path) = file(600 * 1024);
        let uri = session(&api, 600 * 1024).await;
        api.expire_sessions();
        let mut t = Transfer::new(600 * KIB, 256 * KIB, 0);
        assert_eq!(run_transfer(&api, &reader, &path, &uri, &mut t, true, &mut |_| true).await, Err(UploadError::SessionExpired));
    }

    #[tokio::test]
    async fn stops_when_progress_callback_says_so() {
        let api = FakeDrive::new();
        let (reader, path) = file(900 * 1024);
        let uri = session(&api, 900 * 1024).await;
        let mut t = Transfer::new(900 * KIB, 256 * KIB, 0);
        let r = run_transfer(&api, &reader, &path, &uri, &mut t, false, &mut |_| false).await;
        assert_eq!(r, Err(UploadError::Cancelled));
        assert_eq!(api.put_calls().len(), 1);
    }

    #[tokio::test]
    async fn a_file_that_shrank_is_a_permanent_error() {
        let api = FakeDrive::new();
        let (reader, path) = file(100);
        let uri = session(&api, 600 * 1024).await;
        let mut t = Transfer::new(600 * KIB, 256 * KIB, 0);
        assert!(matches!(run_transfer(&api, &reader, &path, &uri, &mut t, false, &mut |_| true).await, Err(UploadError::Permanent(_))));
    }
}
