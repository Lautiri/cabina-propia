# Fleet agent contract

Client side of the central panel. Both endpoints use the same base URL and bearer key as the design API.

## POST /api/fleet/heartbeat

Request: `machineId`, `label?`, `appVersion`, `mode` (`booth|mirror|manual|idle`), `activeEventId?`, `uptimeSec`,
`status{camera, printer{name?, state}, diskFreeMb, queues{print, uploads, media}, lastError?}`, `configVersion`,
`ackedCommands[]`.

Response: `serverTime`, `config?{version, settings}`, `commands[{id, type}]`.

- Interval 30 s plus up to 20% jitter; consecutive failures double the interval up to 5 min.
- `config` is applied only when `version > configVersion` and only through the allowlist in `fleet/config.rs`
  (`copies`, `countdownSeconds`, `shotsPerSession`, `delayBetweenShotsMs`, `inactivityTimeoutSeconds`, `maxRetakes`,
  `flash`, `welcomeText`, `thanksText`, `language`). Everything else is ignored.
- Commands: `refresh_config`, `prefetch_designs`, `flush_uploads`, `lock_guest_flow`, `unlock_guest_flow`.
  Each id runs once, is acked in the next heartbeat, and unknown types are acked without running.
- Never sent: PIN, API key, file paths, calibration.

## POST /api/fleet/sync

Request: `machineId`, `batchId`, `items[{key, kind, payload, occurredAt}]` (max 200).
Response: `accepted[]` (keys), `rejected[{key, code}]`.

Kinds and keys (idempotent, the server dedupes by `key`):

| kind | key | payload |
| --- | --- | --- |
| `event_upsert` | `ev:{eventId}:{updatedAtEpoch}` | name, client, status, dates, layout, design id, limits |
| `event_summary` | `sum:{eventId}:{closedAtMs}` | final stats of a closed event |
| `session_counts` | `cnt:{eventId}:{fromMs}-{toMs}` | sessions/outcomes/shots/retakes/printed copies of that window |

The outbox lives in SQLite (`sync_outbox`). Producers scan only what changed since a per-kind watermark.
Unanswered or failed items back off 5 s doubling up to 5 min; after 12 failed attempts they are parked as
`rejected` (`max_attempts`) until the operator forces a resync. Rejected-by-server items are never retried.
HTTP 401/403 do not consume the attempt budget.
