# HGDS API contract

JSON uses snake_case. Times are RFC 3339 UTC strings. Sizes are bytes (integers below 2^53).
Except `POST /api/login`, `GET /api/health` and `GET /api/download/...`, every `/api/*` route needs the session cookie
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
| 422 | `unreadable_file` (the file is not valid Parquet, or its encoding is not supported) |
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

**Authors.** An author is a user or an organization of the Hub. An author name has 1 to 96 characters: ASCII letters, digits, `-`, `_`, `.`. It does not start with `.` or `-`, and it does not contain `..`. Another name gives 400 `invalid_request`, and the server does not ask the Hub.

- `GET /api/models?author=Qwen` (also with `kind=dataset`) shows only the repositories of this author. It works together with `q`, `sort`, `task`, `library` and `cursor`. An empty `author` is no filter.
- `GET /api/author?name=Qwen` -> the profile of the author:

```json
{"name":"Qwen","fullname":"Qwen","kind":"org","num_models":471,"num_datasets":13,"num_followers":124125,"verified":false,"pro":false}
```

`kind`: `org` | `user`. `name` is the name with the case that the Hub uses: from the answer of the Hub, else from the address after its redirect, else the name of the request. Use this `name` for the `author` filter: the filter needs the correct case. `fullname`, `num_models`, `num_datasets`, `num_followers` may be null. `verified` and `pro` are false when the Hub does not give them. The server asks the Hub for an organization first, then for a user. Neither is found -> 404 `hf_not_found`. Other Hub errors are as for `GET /api/model`.

## Jobs

`Job`:

```json
{"id":"uuid","model_id":"org/name","revision":"main","commit":"40hex","root":"/mnt/models","destination":"/mnt/models/org/name","state":"running","wait_reason":null,"error":null,"total_bytes":100,"done_bytes":40,"speed_bps":1000,"eta_seconds":60,"file_count":2,"files_done":1,"parquet_count":0,"created_at":"...","started_at":null,"finished_at":null}
```

- `state`: `queued|running|paused|done|failed|cancelled`
- `wait_reason`: null | `storage_unavailable` | `storage_stalled` | `hf_rate_limited` | `network_retry`
- `error`: null or `{"code":"...","message":"..."}`; codes as above plus `hash_mismatch`, `network`
- `commit` is resolved at creation (the job is pinned from then on). `eta_seconds` may be null.

`JobDetail` = `Job` + `"files":[{"path":"a","size":10,"done_bytes":5,"state":"pending|downloading|verifying|done|skipped|failed","error":null}]` (`error` as a string).

- `checked_bytes` (optional, number): only on a `verifying` file of a running job while the server reads the whole file for its checksum, as it does for a file that already exists and for a file that was resumed. It counts the bytes read so far, from 0 to `size`. It is absent otherwise; a client may ignore it.

- `GET /api/jobs` -> `{"jobs":[Job]}` newest first.
- `POST /api/jobs` `{"model_id":"org/name","revision":"main","files":["a"]}` -> 201 `JobDetail`. `files` null/absent = all. Unknown or empty list -> 400. Same model and destination unfinished -> 409 `duplicate_job`; a failed job counts as unfinished, so delete or cancel it first. No configured download path (for a dataset: no download path and no dataset folder) -> 409 `not_initialized`. Optional `commit` (40 hex): the job uses exactly this commit, and `revision` stays the label that is shown. It must be the commit the client showed to the user. An unknown commit -> `hf_not_found`; not 40 hex -> `invalid_request`.
- `GET /api/jobs/{id}` -> `JobDetail`
- `POST /api/jobs/{id}/pause` (queued, running) · `resume` (paused) · `retry` (failed) · `cancel` (queued, running, paused, failed) -> 200 `Job`; otherwise 409 `invalid_state`. `cancel` deletes the partial files of that job (its temporary folder, in the background). Files that were already complete stay in the model folder.
- `DELETE /api/jobs/{id}` (done, failed, cancelled) -> 204; model files stay. A failed job's temporary folder is removed.
- `DELETE /api/jobs/{id}?files=true` (done only, else 409 `invalid_state`) -> 200 `{"removed_files":12,"kept_files":0,"freed_bytes":123}`. Deletes the files of the job from the storage, then the folders that are empty after that, then the job. `freed_bytes` is the size of the deleted files: snapshots on the file server can still keep the space in use.
  - Only files that the job lists are deleted, also when they were there before the download. A file that another job in the same folder lists stays (`kept_files`), except when that job was cancelled. The folder can have another name there (a link, or a second mount). Other files in the folder stay too.
  - A file that is already gone is not an error. A symlink is removed, never followed; a linked folder gives 400 `invalid_path`.
  - On an error, for example 503 `storage_unavailable`, the job stays, and the same request can finish the work. The message says what failed.
  - While it runs, a new job and a second deletion for the same repository give 409 `invalid_state`. It goes on when the client goes away. It can take minutes when there are many files. Downloads that use a link of the job end first.

## Download links

`POST /api/jobs/{id}/link` `{}` (done only, else 409 `invalid_state`) -> 200

```json
{"path":"/api/download/<64 hex>/org--name.tar","name":"org--name.tar","size":16400000000,"archive":true,"expires_at":"2026-01-02T00:00:00Z"}
```

- The link needs no session: whoever has it can download these files. It works for 24 hours and until the server stops. A second request for the same job gives the same link, with the full time again, as long as its files did not change. Its token is never logged.
- A job with one file gives that file (`archive` is false). Other jobs give an uncompressed tar with one folder, named as the folder of the job. `name` has only ASCII letters, digits, `.`, `_` and `-`.
- The server checks first that each file is there with its size, and that no later download replaced it. Else 404 `not_found`.

`GET` or `HEAD /api/download/{token}/{name}` -> 200, or 206 for one `Range`. The bytes are the same for every request, also in a tar, so a download can continue and can use many connections. `If-Range` takes the `ETag`. Several ranges in one request give 200 with everything. A range after the end gives 416. An unknown or expired token, or a deleted job, gives 404 `not_found`. At most 64 downloads are sent at the same time, else 503 `storage_unavailable` with `Retry-After`. When a file was replaced after the link was made, the answer is 404, or the connection breaks if the answer has started. The connection also breaks when the client reads nothing for 5 minutes: it can continue with a `Range`.

## Settings and storage

`GET /api/settings` ->

```json
{"download_path":"/mnt/models","datasets_path":null,"datasets_elsewhere":0,"parallel_files":3,"hf_token_set":true,"hf_token_source":"ui","hf_user":"name","allowed_roots":["/mnt"],"version":"0.1.0"}
```

`download_path` is null until the first configuration.
`datasets_path` is the folder for datasets. Null means `<download_path>/datasets`.
`datasets_elsewhere` is the number of folders that `POST /api/storage/move-datasets` would move now. It is 0 when `datasets_path` is null.
`PUT /api/settings` `{"download_path":"/mnt/models","datasets_path":"/mnt/datasets","parallel_files":3}` (all optional) -> same shape.
`parallel_files` is 1 to 8, else 400 `invalid_request`. Everything is checked before anything is saved: one bad field changes nothing.
A path must be absolute, below an allowed root, and initialized (else 409 `not_initialized`). It affects new jobs only.
`"datasets_path":""` removes the dataset folder: new datasets go to `<download_path>/datasets` again.
The dataset folder and the download folder must be apart: the same folder, or one inside the other, gives 400 `invalid_request`. This is checked against the saved value of the other folder, or against its new value when both change in one request, both as written and with symlinks resolved.
A dataset folder has the same layout as a model folder, so two more cases give 400 `invalid_request`: a new `datasets_path` that is the `root` of a model job, and a new `download_path` that is the `root` of a dataset job made with a dataset folder.
While datasets are moved, a change of `download_path` or `datasets_path` gives 409 `invalid_state`.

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
`GET /api/storage` -> `{"state":"ok|not_configured|not_initialized|unavailable|stalled","path":null,"free_bytes":null,"total_bytes":null,"reserve_bytes":5368709120,"message":null}` (the download folder)

The server measures the space every 15 seconds. `POST /api/storage/refresh` `{}` measures it now -> same shape as `GET /api/storage`. The number comes from the file server, which can need some seconds after a deletion.

`POST /api/storage/move-datasets` `{}` -> 200

```json
{"moved":1,"skipped":0,"failed":[{"model_id":"org/name","message":"The folders are on different file systems. Move it by hand."}]}
```

Moves the datasets of done and cancelled jobs that are not in the dataset folder to `<datasets_path>/<owner>/<name>`, and changes `root` and `destination` of those jobs (a `job` event for each).
- A folder that an unfinished job (queued, running, paused, failed) uses is skipped. So is a folder whose new place an unfinished job uses.
- A folder is moved with one rename: both folders must be on the same file system. The old `<owner>` and `datasets` folders are removed when they are empty.
- A folder that already exists in the new place is never replaced: that dataset fails. If the old folder is gone and the new one is there (a move by hand, or a crash), only the jobs change. If neither is there (a job that never saved a file), only the jobs change too. Both count as moved.
- A dataset folder inside the folder to move fails that dataset.
- No dataset folder, or one without its marker -> 409 `not_initialized`. A dataset folder that does not answer -> 503 `storage_unavailable`. A storage call that hangs fails that dataset with a message after the time limit, and the rest fail at once. A second move while one runs, or while a change of the folder settings runs, -> 409 `invalid_state`.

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
- A dataset goes to `<datasets_path>/<owner>/<name>` (`destination`) when the dataset folder is set, else to `<root>/datasets/<owner>/<name>`. A dataset without an owner goes to `<datasets_path>/<name>` or `<root>/datasets/<name>`. A model keeps `<root>/<id>`. A job keeps its folder when the settings change. A model id whose first part is `datasets` (any case) is refused with 400 `invalid_request`.
- `duplicate_job` compares kind, id and folder. A dataset `page_url` is `https://huggingface.co/datasets/<id>`.

## Data preview

`GET /api/jobs/{id}/preview?path=data/train.parquet&offset=0&limit=50` shows the schema and one page of rows of a downloaded Parquet file.

- `path`: a file of the job (as in `JobDetail.files`) in the state `done` or `skipped`, with the extension `.parquet` or `.pq` (any case). Else 400 `invalid_request`. The server reads `<destination>/<path>` and never follows a symlink: a symlink gives 400 `invalid_path`.
- `offset` (default 0) and `limit` (default 50, clamped to 1..200) are integers, else 400 `invalid_request`.
- Unknown job, or the file is not on the storage -> 404 `not_found`.
- 422 `unreadable_file`: the file is not valid Parquet (the message gives the reason of the parser), it has more than 10000 columns, its schema is nested more than 64 levels deep, a column chunk is larger than 512 MiB or outside the file, the parse needs too much memory or time, or the answer is larger than 16 MiB.
- The time limit is 3 times the probe timeout (30 s by default). At most 4 previews read at the same time. The storage hangs or is not mounted -> 503 `storage_unavailable`; a request that gets no turn in its limit also gets 503. The limit ends after the file is open -> 422 `unreadable_file` ("Reading the file at this row took too long"): try a smaller `offset`.
- A separate process of the server parses the file, with 1 GiB of address space and a CPU limit. A bad file cannot stop the server.

```json
{"path":"data/train.parquet","size":16097,"num_rows":256,"row_groups":3,"created_by":"parquet-cpp-arrow version 14.0.1","columns":[{"name":"text","type":"string","physical":"BYTE_ARRAY","logical":"String","nullable":true,"compression":"SNAPPY","compressed_bytes":1578,"uncompressed_bytes":5577,"null_count":1}],"offset":0,"rows":[["row 0"]],"truncated":false}
```

- `columns`: the top-level fields; a struct or list is one column. `type` is short: `string`, `int8`..`int64`, `uint8`..`uint64`, `float`, `double`, `bool`, `binary`, `date`, `time`, `timestamp[ms|us|ns(, UTC)]`, `decimal(p,s)`, `list<t>`, `struct<a: t>`, `map<k, v>`. `physical` and `logical` are null for a group. `nullable`: the field is `OPTIONAL`. `compression` (codec of the first chunk), `compressed_bytes`, `uncompressed_bytes` and `null_count` are summed over all row groups and leaves. `null_count` is null for a group and when a chunk has no statistics. `created_by` may be null.
- `rows`: arrays in the order of `columns`. `offset` past the end gives `[]`.
- Cells: null, bool, number, string, array, object (struct). An integer outside ±(2^53-1) is a string. A float NaN or infinity is `"NaN"`, `"Infinity"`, `"-Infinity"`. A date is `"YYYY-MM-DD"`, a timestamp an RFC 3339 string, a time `"HH:MM:SS.fff"`, a decimal a string.
- Binary: `{"$bytes":2048,"mime":"image/png"}`. `mime` comes from the first bytes: `image/png|jpeg|webp|gif`, `audio/wav|mpeg|flac`, else null.
- A string longer than 2000 characters: `{"$text":"<first 2000>","length":2500}`. A list longer than 100 items: `{"$list":[<first 100>],"length":150}`. A map is a list of `{"key":k,"value":v}`. A value nested deeper than 8 levels is `"…"`. A struct field whose name starts with `$` gets one more `$` (`$bytes` -> `$$bytes`), so that it is not a marker.
- The rows of one answer have at most about 2 MiB of JSON. A row that does not fit goes to the next page, so the answer has fewer rows than `limit` and `"truncated":true`. Get the next page with `offset + rows.length`.
- A row that alone is larger than 2 MiB comes alone and cut: after the budget, each value is `"…"` (a struct gets the key `"…"` and stops; a list stops with `"…"`). The answer then has `"truncated":true` too.
- The server does not read the row groups before `offset`. In the row group of `offset`, it decodes the rows before `offset` too.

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
