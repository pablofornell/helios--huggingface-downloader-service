# HGDS API contract

JSON uses snake_case. Times are RFC 3339 UTC strings. Sizes are bytes (integers below 2^53).
Except `POST /api/login` and `GET /api/health`, every `/api/*` route needs the session cookie
(`hgds_session`, HttpOnly, SameSite=Strict), else `401 unauthorized`. A route with a method that
it does not have, and an unknown `/api/*` path, give `404 not_found`. Every `/api/*` answer has
`Cache-Control: no-store`.

Every non-GET request needs `Content-Type: application/json` (send `{}` when there is no body),
else `415 unsupported_media_type`. A foreign `Origin` (host:port differs from `Host`) or a
`Sec-Fetch-Site` other than `same-origin`/`none` gives `403 forbidden_origin`.

## Errors

`{"error":{"code":"storage_unavailable","message":"The marker file is missing."}}`

| Status | Codes |
|---|---|
| 400 | `invalid_request`, `invalid_path`, `path_not_allowed` |
| 401 | `unauthorized`, `invalid_password` |
| 403 | `forbidden_origin`, `hf_forbidden` (gated/private; token or permission needed) |
| 404 | `not_found`, `hf_not_found` |
| 409 | `duplicate_job`, `invalid_state`, `not_initialized` |
| 415 | `unsupported_media_type` |
| 429 | `rate_limited` (with `Retry-After`) |
| 502 | `hf_unavailable` |
| 503 | `storage_unavailable`, `hf_rate_limited` (with `Retry-After`) |
| 507 | `insufficient_space` |
| 500 | `internal` |

The Hub answers 401 for missing repos when no token is set: report `hf_forbidden` for 401/403.

## Session and health

- `POST /api/login` `{"password":"..."}` -> 204 + cookie. 401 `invalid_password`. 5 wrong tries/minute/address -> 429.
- `POST /api/logout` -> 204, clears the cookie.
- `GET /api/health` -> `{"status":"ok","version":"0.1.0"}`

## Models

`GET /api/models?q=llama&sort=downloads&cursor=...` — `sort`: `trending` (default) | `downloads` | `likes` | `modified`.
Optional `task` (Hub pipeline tag) and `library` (Hub tag, for example `gguf`, `safetensors`).

```json
{"items":[{"id":"org/name","author":"org","downloads":1,"likes":1,"last_modified":"2026-01-01T00:00:00Z","pipeline_tag":"text-generation","library_name":"transformers","tags":["gguf"],"gated":false,"private":false}],"next_cursor":null}
```

`author`, `last_modified`, `pipeline_tag`, `library_name` may be null. `gated` is a boolean here.

`GET /api/model?id=org/name&revision=main` (`revision` default `main`)

```json
{"id":"org/name","author":"org","commit":"40hex","revision":"main","downloads":1,"likes":1,"last_modified":"2026-01-01T00:00:00Z","pipeline_tag":null,"library_name":null,"license":"mit","tags":[],"gated":false,"private":false,"total_size":10,"files":[{"path":"a/model.safetensors","size":10,"lfs":true}]}
```

`license` may be null (from the `license:` tag).

## Jobs

`Job`:

```json
{"id":"uuid","model_id":"org/name","revision":"main","commit":"40hex","root":"/mnt/models","destination":"/mnt/models/org/name","state":"running","wait_reason":null,"error":null,"total_bytes":100,"done_bytes":40,"speed_bps":1000,"eta_seconds":60,"file_count":2,"files_done":1,"created_at":"...","started_at":null,"finished_at":null}
```

- `state`: `queued|running|paused|done|failed|cancelled`
- `wait_reason`: null | `storage_unavailable` | `storage_stalled` | `hf_rate_limited` | `network_retry`
- `error`: null or `{"code":"...","message":"..."}`; codes as above plus `hash_mismatch`, `network`
- `commit` is resolved at creation (the job is pinned from then on). `eta_seconds` may be null.

`JobDetail` = `Job` + `"files":[{"path":"a","size":10,"done_bytes":5,"state":"pending|downloading|verifying|done|skipped|failed","error":null}]` (`error` as a string).

- `GET /api/jobs` -> `{"jobs":[Job]}` newest first.
- `POST /api/jobs` `{"model_id":"org/name","revision":"main","files":["a"]}` -> 201 `JobDetail`. `files` null/absent = all. Unknown or empty list -> 400. Same model and destination unfinished -> 409 `duplicate_job`; a failed job counts as unfinished, so delete or cancel it first. No configured download path -> 409 `not_initialized`. Optional `commit` (40 hex): the job uses exactly this commit, and `revision` stays the label that is shown. It must be the commit the client showed to the user. An unknown commit -> `hf_not_found`; not 40 hex -> `invalid_request`.
- `GET /api/jobs/{id}` -> `JobDetail`
- `POST /api/jobs/{id}/pause` (queued, running) · `resume` (paused) · `retry` (failed) · `cancel` (queued, running, paused, failed) -> 200 `Job`; otherwise 409 `invalid_state`. `cancel` deletes the partial files of that job (its temporary folder, in the background). Files that were already complete stay in the model folder.
- `DELETE /api/jobs/{id}` (done, failed, cancelled) -> 204; model files stay. A failed job's temporary folder is removed.

## Settings and storage

`GET /api/settings` ->

```json
{"download_path":"/mnt/models","parallel_files":3,"hf_token_set":true,"allowed_roots":["/mnt"],"version":"0.1.0"}
```

`download_path` is null until the first configuration.
`PUT /api/settings` `{"download_path":"/mnt/models","parallel_files":3}` (both optional) -> same shape.
`parallel_files` is 1 to 8, else 400 `invalid_request`. Everything is checked before anything is saved: one bad field changes nothing.
The path must be absolute, below an allowed root, and initialized (else 409 `not_initialized`). It affects new jobs only.

`POST /api/storage/test` `{"path":"/mnt/models"}` -> 200

```json
{"path":"/mnt/models","exists":true,"writable":true,"initialized":false,"filesystem":"nfs","is_network":true,"free_bytes":1,"total_bytes":2,"message":null}
```

`filesystem` is a short name such as `nfs` (NFS 3 and 4 both), `cifs`, `ext4` or `tmpfs`. `filesystem`, `free_bytes`, `total_bytes` may be null. A failed write test gives `writable:false` with `message`.
`POST /api/storage/initialize` `{"path":"/mnt/models"}` -> same shape, `initialized:true`. The folder must exist; it is never created.
`GET /api/storage` -> `{"state":"ok|not_configured|not_initialized|unavailable|stalled","path":null,"free_bytes":null,"total_bytes":null,"reserve_bytes":5368709120,"message":null}`

## Events

`GET /api/events` (`text/event-stream`). At most 2 updates/second; keep-alive comment every 15 s.

- `event: snapshot` `{"jobs":[Job],"storage":<GET /api/storage>}` — first on every connection, and again after a lagged client.
- `event: job` `<JobDetail>` — job created or changed.
- `event: job_removed` `{"id":"uuid"}`
- `event: storage` `<GET /api/storage>`
- `event: ping` `{}` — every 15 s on an otherwise quiet or busy stream, so that a client can detect a frozen server.

The stream ends when the session ends (logout or expiry) and when the server stops. The answer has `Cache-Control: no-store` and `X-Accel-Buffering: no`.

## Web interface

Every path outside `/api` is a file of the web interface, served from the binary: `/` is `index.html`, other paths must name a real file, else `404` (the interface uses a hash router). `/assets/*` is cached for a year (`immutable`), other files are revalidated. Every response has a strict `Content-Security-Policy` and the headers `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`.
