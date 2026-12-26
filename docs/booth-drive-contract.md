# Booth Drive delivery contract

Client side of the Drive delivery slice. The server is built in a separate repo; this is the contract the booth codes against. It is isolated behind `UploadApi` (`src-tauri/src/uploads/mod.rs`) so the wire format can change without touching the queue. Neither the real server nor real Google was ever called: everything is tested against a fake and a local scripted HTTP server.

## Auth and errors
Same base URL and API key as the design API (Settings > design API). Platform calls send `Authorization: Bearer <key>`. The resumable `PUT`s go straight to Google and never carry the key.
- 401 -> the queue blocks (no attempt consumed) until the operator fixes the key.
- 429 + `Retry-After` (seconds) -> the job waits at least that long; no attempt consumed.
- 5xx / 408 -> retried with exponential backoff + jitter (base 5 s, cap 5 min, 8 attempts).
- Other 4xx -> permanent failure; the Spanish `{ "error": "..." }` body is stored as the job's last error.
- Network error / timeout -> "offline": the queue pauses, probes every 15 s, consumes no attempts.
- All calls are idempotent: any of them may be repeated after a lost response.

## Calls
| Call | Request | Response |
|---|---|---|
| Ensure event folder | `POST /api/booth/events` `{ eventId, name, clientName, date }` | `{ folderId, folderUrl }` |
| Create upload | `POST /api/booth/uploads` `{ eventId, fileName, mimeType, size, sha256?, kind, sessionKey? }` | `{ uploadId, sessionUri, expiresAt }` |
| Upload bytes | `PUT <sessionUri>` (Google resumable) | see below |
| Complete | `POST /api/booth/uploads/{uploadId}/complete` `{ driveFileId }` | `{ shareId, shareUrl, driveFileId, sessionShareUrl? }` |

- `eventId` is a stable remote key the booth generates once per event (`cab-<24 hex>`), persisted before the first call so retries reach the same folder. It is not the local row id.
- `date` is the date part of the event start (`YYYY-MM-DD`), empty when the event has none.
- `kind` is `photo | strip | video | gif`. `sha256` is lowercase hex of the file.

## Guest sessions (optional)
Both fields are optional in each direction, so a server that ignores `sessionKey` and omits `sessionShareUrl` keeps working unchanged.
- `sessionKey` (request): the same string for every file of one guest session (photos, strip, clips, session video), absent for files outside a session. It is `<eventId>-s<n>`: unique across booths, at most 120 characters of `[A-Za-z0-9_-]`, and stable across retries. A server may group files by it; it must not require it.
- `sessionShareUrl` (complete response): one link to every file of the session. Because files finish in any order, the page behind it should also show files that complete later. Return it on every `complete` of the session.
- When present, the booth shows that link as a single QR (`coversSession: true` on share events and share status). When absent or empty, each code leads to its own file and the booth shows separate, labeled codes for photos and video.
- The session video is uploaded with `kind: "video"` and follows the event's `upload.sessionVideo` switch (on by default), not the videos/GIFs opt-in.

## Resumable PUT (Google)
- Chunks are multiples of 256 KiB (default 1 MiB, setting `uploads.chunk_bytes`); only the last chunk may be shorter. Header `Content-Range: bytes a-b/total`.
- `308` = continue. The `Range` header (`bytes=0-N`) says how much Google persisted; no `Range` means nothing yet. The next chunk starts at `N+1`, even if that is less than what was sent.
- `200` / `201` = done; the JSON body has the Drive file `id`.
- After a failure, a restart, or any doubt: empty `PUT` with `Content-Range: bytes */total` and continue from the answer (it may also answer 200/201 if the file already finished).
- `404` / `410` = session expired: request a new session (`POST /api/booth/uploads`) and start over (up to 3 fresh sessions per attempt).
- `5xx` / `429` are transient.

## Booth behavior
- Activating an event (and app start, for the active event) ensures its Drive folder; if offline, the worker retries every minute and any upload creates it lazily first.
- Each composed strip is enqueued automatically (per-event choices: strips on by default, raw photos and videos/GIFs opt-in). Nothing is enqueued when the booth has no API configured or the file has no event.
- Dedupe: the same file hash in the same event is queued once.
- The guest Thanks screen shows a QR (rendered by Rust from `shareUrl`) as soon as `complete` returns, pushed through a Tauri channel; after 12 s of waiting, or when offline, it shows "your photo uploads when there is internet; ask the operator".

## Not verified
Real server behavior, Google's session lifetime and `Range` edge cases, header casing, and the exact error codes the server uses for an unknown event or upload.
