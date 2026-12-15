# Design platform API contract (as read from the server code)

Source: `disenos-cabina-apikey`, branch `feat/service-api-key` (read only). The real server was never called.

## Auth
`Authorization: Bearer <key>`. Eight routes accept it: `GET /api/designs`, `/api/designs/:id`, `/:id/thumb`, `/:id/export`, `GET|POST /api/platform/design`, `GET /api/platform/design/:id` and `/:id/thumb`.
- 401 `{ "error": "Clave de servicio inválida o revocada." }`
- 429 `{ "error": "Demasiados pedidos..." }` + `Retry-After` (integer seconds). Limit per key: burst 30, 5 req/s.
- Other errors use `{ "error": "<Spanish text>" }` (400 / 404 / 5xx).

## What the booth uses
The booth needs a transparent PNG frame, which is the "platform" product (`/api/platform/design`). The `/api/designs` family is the legacy layout/`.chfd` product and is not used.

| Call | Route | Response |
|---|---|---|
| list | `GET /api/platform/design` | `{ designs: [{ id, name, age, date, theme, category?, createdAt, version }] }` |
| detail + overlay | `GET /api/platform/design/:id[?version=n]` | `{ ...summary, version, currentVersion, pngDataUrl }` (`data:image/png;base64,...`) |
| thumb | `GET /api/platform/design/:id/thumb` | raw `image/png` (the full overlay, current version) |
| generate | `POST /api/platform/design` body `{ name, age, date, theme, category?, referenceImages? }` | `{ id, pngDataUrl }` |

`category` is one of: quinceanos, casamiento, 18anos, cumple-infantil, cumpleanos, aniversario, cumple-50, bautismo, egresados, baby-shower. Name, age, date and theme are required (400 otherwise).

## Decisions where the contract is thin
- **Generation is synchronous.** `POST /api/platform/design` blocks until the image is ready (no job id). `/api/jobs*` exists but is NOT reachable with a service key, so there is no polling. The client uses a long timeout (180 s), emits a heartbeat as progress, and supports cancel (drops the connection; the server may still finish and store the design).
- **POST is never retried** on 5xx/network errors (it spends model quota and could create duplicates). It only waits and retries on 429.
- **No ETag / Last-Modified / updated_at.** The validator is `version` from the list: a cached overlay is fresh when `cached.version >= remote.version`. Conditional requests are not used.
- **Thumb == overlay.** The platform serves the overlay as the thumbnail, so the booth stores one file for both (content-addressed, de-duplicated).
- **No `.chfd` / PNG export** is needed for the booth; `/api/designs/:id/export` returns a `.chfd` XML and is ignored.
- Design ids are UUIDs or 64 hex chars; the client rejects anything outside `[A-Za-z0-9-]` before building a URL.
- Not verified against a live server: header casing of `Retry-After` on Cloud Run, real latency of generation, maximum overlay size.
