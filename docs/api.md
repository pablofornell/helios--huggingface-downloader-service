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
| 400 | `invalid_request`, `invalid_path`, `path_not_allowed`, `invalid_token` |
| 401 | `unauthorized`, `invalid_password` |
| 403 | `forbidden_origin`, `hf_forbidden` (gated/private; token or permission needed) |
| 404 | `not_found`, `hf_not_found` |
| 409 | `duplicate_job`, `invalid_state`, `not_initialized`, `form_changed` |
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
{"download_path":"/mnt/models","parallel_files":3,"hf_token_set":true,"hf_token_source":"ui","hf_user":"name","allowed_roots":["/mnt"],"version":"0.1.0"}
```

`download_path` is null until the first configuration.
`PUT /api/settings` `{"download_path":"/mnt/models","parallel_files":3}` (both optional) -> same shape.
`parallel_files` is 1 to 8, else 400 `invalid_request`. Everything is checked before anything is saved: one bad field changes nothing.
The path must be absolute, below an allowed root, and initialized (else 409 `not_initialized`). It affects new jobs only.

**Hugging Face token.**

`hf_token_source` is `ui` | `env` | null. A token saved in the interface wins over `HF_TOKEN`. `hf_token_set` is true when there is a token from either source. `hf_user` is the account name that the Hub gave when the token was saved; null for an `env` token. No route returns the token.

- `PUT /api/token` `{"token":"hf_..."}` -> 200 settings. The server checks the token with the Hub (`/api/whoami-v2`) first and saves nothing if that fails: refused by the Hub or malformed -> 400 `invalid_token`; Hub not reachable -> `hf_unavailable`. It applies at once, also to running jobs, without a restart.
- `DELETE /api/token` -> 200 settings. Removes the saved token; `HF_TOKEN` is used again, if it is set.

The saved token is in the file `hf_token` (mode 0600) in the data folder, never in the database or the log.

`POST /api/storage/test` `{"path":"/mnt/models"}` -> 200

```json
{"path":"/mnt/models","exists":true,"writable":true,"initialized":false,"filesystem":"nfs","is_network":true,"free_bytes":1,"total_bytes":2,"message":null}
```

`filesystem` is a short name such as `nfs` (NFS 3 and 4 both), `cifs`, `ext4` or `tmpfs`. `filesystem`, `free_bytes`, `total_bytes` may be null. A failed write test gives `writable:false` with `message`.
`POST /api/storage/initialize` `{"path":"/mnt/models"}` -> same shape, `initialized:true`. The folder must exist; it is never created.
`GET /api/storage` -> `{"state":"ok|not_configured|not_initialized|unavailable|stalled","path":null,"free_bytes":null,"total_bytes":null,"reserve_bytes":5368709120,"message":null}`

## Access to gated models

`GET /api/access-profile` -> the answers that fill in access forms:

```json
{"first_name":"","last_name":"","email":"","date_of_birth":"","country":"","affiliation":"","job_title":"","website":"","intended_use":"","accept_terms":false,"custom":[{"label":"Phone","value":"1"}]}
```

`PUT /api/access-profile` (the full object) -> same shape. `date_of_birth` is empty or `YYYY-MM-DD`, `country` is empty or ISO 3166-1 alpha-2, a text is at most 500 characters, `custom` at most 50 entries with unique labels; else 400 `invalid_request`. `accept_terms` (default false) ticks in advance the checkboxes that only accept the terms, not others such as a newsletter. It never sends a form.

`GET /api/access?id=org/name` ->

```json
{"id":"org/name","gated":"auto","status":"none","heading":null,"prompt":"markdown","description":null,"button":null,"fields":[{"name":"Country","type":"country","options":[],"value":"ES"}],"page_url":"https://huggingface.co/org/name","form_id":"hex"}
```

- `gated`: `auto` | `manual` | null (not gated). `status`: `open` (not gated) | `granted` | `none` (not asked yet) | `pending` | `rejected` | `no_token` | `unknown`.
- `fields` comes from `extra_gated_fields` of the model card, in the order of the card. `type`: `text` | `date_picker` | `country` | `select` | `checkbox`. `ip_location` is left out: the Hub fills it. `options` is `[{"label":"Other","value":"other"}]`. `value` is the filled-in answer (string; boolean for a checkbox), `""` when nothing matches. `custom` labels (compared without case and punctuation) win over the built-in matches. A select is filled only with one of its options.

`form_id` identifies the terms and fields that this answer shows.

`POST /api/access` `{"id":"org/name","form_id":"hex","answers":{"Country":"ES"}}` -> 200 the new `GET /api/access`. `answers` must have exactly the names of `fields`, all non-empty, checkboxes true, else 400 `invalid_request`. `form_id` is required. If the author changed the terms or fields since the GET -> 409 `form_changed`, and nothing is sent: get and show the form again. No token -> 403 `hf_forbidden`. The Hub refuses -> `hf_forbidden`. The server sends this only for this request, never by itself. Answers are never logged.

## Datasets

A repository has a `kind`: `model` (default everywhere) or `dataset`. Any other value gives 400 `invalid_request`. An id is unique only together with its kind.

- `GET /api/models`, `GET /api/model` and `GET /api/access` take an optional `kind`; `POST /api/jobs` and `POST /api/access` take an optional `"kind"`.
- Each search item, the model detail, `Job`, `JobDetail` and the access answer have `"kind"`. Jobs from before this field are `model`.
- For a dataset `pipeline_tag` and `library_name` are null. `task` filters by the tag `task_categories:<task>`, `library` by the tag `format:<library>` (for example `parquet`).
- A dataset goes to `<root>/datasets/<owner>/<name>` (`destination`). A dataset without an owner goes to `<root>/datasets/<name>`. A model keeps `<root>/<id>`. A model id whose first part is `datasets` (any case) is refused with 400 `invalid_request`.
- `duplicate_job` compares kind, id and folder. A dataset `page_url` is `https://huggingface.co/datasets/<id>`.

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
