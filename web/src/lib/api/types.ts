// Types of the HTTP API. The source of truth is docs/api.md.

export type ErrorCode =
  | 'invalid_request'
  | 'invalid_path'
  | 'path_not_allowed'
  | 'invalid_token'
  | 'unauthorized'
  | 'invalid_password'
  | 'forbidden_origin'
  | 'hf_forbidden'
  | 'not_found'
  | 'hf_not_found'
  | 'duplicate_job'
  | 'invalid_state'
  | 'not_initialized'
  | 'unsupported_media_type'
  | 'rate_limited'
  | 'hf_unavailable'
  | 'storage_unavailable'
  | 'hf_rate_limited'
  | 'insufficient_space'
  | 'unreadable_file'
  | 'internal';

/** Codes that only appear inside a job. */
export type JobErrorCode = ErrorCode | 'hash_mismatch' | 'network';

export type SortKey = 'trending' | 'downloads' | 'likes' | 'modified';

/** An id is unique only together with its kind. */
export type RepoKind = 'model' | 'dataset';

/** A model or a dataset in the search. A dataset has no `pipeline_tag` and no `library_name`. */
export interface ModelSummary {
  kind: RepoKind;
  id: string;
  author: string | null;
  downloads: number;
  likes: number;
  last_modified: string | null;
  pipeline_tag: string | null;
  library_name: string | null;
  tags: string[];
  gated: boolean;
  private: boolean;
}

/** A user or an organization on the Hub: the publisher of models and datasets. */
export interface AuthorProfile {
  name: string;
  fullname: string | null;
  kind: 'org' | 'user';
  num_models: number | null;
  num_datasets: number | null;
  num_followers: number | null;
  verified: boolean;
  pro: boolean;
}

export interface ModelPage {
  items: ModelSummary[];
  next_cursor: string | null;
}

export interface ModelFile {
  path: string;
  size: number;
  lfs: boolean;
}

export interface ModelDetail extends ModelSummary {
  commit: string;
  revision: string;
  license: string | null;
  total_size: number;
  files: ModelFile[];
}

export type JobState = 'queued' | 'running' | 'paused' | 'done' | 'failed' | 'cancelled';
export type WaitReason =
  | 'storage_unavailable'
  | 'storage_stalled'
  | 'hf_rate_limited'
  | 'network_retry';

export interface JobError {
  code: JobErrorCode | (string & {});
  message: string;
}

export interface Job {
  id: string;
  /** Jobs from before this field are models: see `live`. */
  kind: RepoKind;
  /** The id of the model or dataset. */
  model_id: string;
  revision: string;
  commit: string;
  root: string;
  destination: string;
  state: JobState;
  wait_reason: WaitReason | null;
  error: JobError | null;
  total_bytes: number;
  done_bytes: number;
  speed_bps: number;
  eta_seconds: number | null;
  file_count: number;
  files_done: number;
  /** Files named *.parquet or *.pq, whatever their state. */
  parquet_count: number;
  created_at: string;
  started_at: string | null;
  finished_at: string | null;
}

export type FileState = 'pending' | 'downloading' | 'verifying' | 'done' | 'skipped' | 'failed';

export interface JobFile {
  path: string;
  size: number;
  done_bytes: number;
  state: FileState;
  error: string | null;
  /** Only while a `verifying` file is read whole for its check: the bytes read so far. Older servers never send it. */
  checked_bytes?: number;
}

export interface JobDetail extends Job {
  files: JobFile[];
}

/** `ui`: saved in the interface. `env`: HF_TOKEN of the service. */
export type TokenSource = 'ui' | 'env';

export interface Settings {
  download_path: string | null;
  parallel_files: number;
  hf_token_set: boolean;
  /** Missing in the answer of an older server. */
  hf_token_source?: TokenSource | null;
  hf_user?: string | null;
  allowed_roots: string[];
  version: string;
  /** Where datasets go. `null`: `<download_path>/datasets`. Missing in the answer of an older server. */
  datasets_path?: string | null;
  /** Downloaded dataset folders that are not in `datasets_path` and can be moved there. 0 without `datasets_path`. */
  datasets_elsewhere?: number;
}

/** The answer to `POST /storage/move-datasets`. */
export interface MoveDatasetsResult {
  moved: number;
  skipped: number;
  failed: { model_id: string; message: string }[];
}

/** The answer to `DELETE /jobs/{id}?files=true`. */
export interface DeleteFilesResult {
  removed_files: number;
  /** Files that another download in the same folder also has. */
  kept_files: number;
  freed_bytes: number;
}

/** The answer to `POST /jobs/{id}/link`: a link that needs no login. */
export interface DownloadLink {
  /** Relative to the origin of this page. */
  path: string;
  name: string;
  size: number;
  /** `true`: an uncompressed .tar of all files. `false`: the one file itself. */
  archive: boolean;
  expires_at: string;
}

export interface StorageTest {
  path: string;
  exists: boolean;
  writable: boolean;
  initialized: boolean;
  filesystem: string | null;
  is_network: boolean;
  free_bytes: number | null;
  total_bytes: number | null;
  message: string | null;
}

export type StorageState = 'ok' | 'not_configured' | 'not_initialized' | 'unavailable' | 'stalled';

export interface Storage {
  state: StorageState;
  path: string | null;
  free_bytes: number | null;
  total_bytes: number | null;
  reserve_bytes: number;
  message: string | null;
}

export interface Snapshot {
  jobs: Job[];
  storage: Storage;
}

export type JobAction = 'pause' | 'resume' | 'retry' | 'cancel';

/** The answers that fill in access forms. */
export interface AccessProfile {
  first_name: string;
  last_name: string;
  email: string;
  date_of_birth: string;
  country: string;
  affiliation: string;
  job_title: string;
  website: string;
  intended_use: string;
  accept_terms: boolean;
  custom: { label: string; value: string }[];
}

export type AccessStatus = 'open' | 'granted' | 'none' | 'pending' | 'rejected' | 'no_token' | 'unknown';

export interface AccessField {
  name: string;
  type: 'text' | 'date_picker' | 'country' | 'select' | 'checkbox' | (string & {});
  options: { label: string; value: string }[];
  value: string | boolean;
}

/** `heading`, `prompt`, `description`, `button` and `fields` are written by strangers. */
export interface Access {
  kind: RepoKind;
  id: string;
  gated: 'auto' | 'manual' | null;
  status: AccessStatus;
  heading: string | null;
  prompt: string | null;
  description: string | null;
  button: string | null;
  fields: AccessField[];
  page_url: string;
  /** Names the terms and fields of this answer. The request sends it back. */
  form_id: string;
}

export type AccessAnswers = Record<string, string | boolean>;

/** A column of a Parquet file. `physical` and `logical` are null for nested columns. */
export interface PreviewColumn {
  name: string;
  /** A short type: string, int64, timestamp[us, UTC], list<string>, struct<a: int32>... */
  type: string;
  physical: string | null;
  logical: string | null;
  nullable: boolean;
  compression: string | null;
  compressed_bytes: number | null;
  uncompressed_bytes: number | null;
  null_count: number | null;
}

/** Binary data. Only its size and type come. */
export interface BytesCell {
  $bytes: number;
  mime: string | null;
}
/** The first characters of a long string. */
export interface TextCell {
  $text: string;
  length: number;
}
/** The first items of a long list. */
export interface ListCell {
  $list: Cell[];
  length: number;
}

/** Big integers, decimals, dates, times and NaN come as strings. Too deep values are "…". */
export type Cell = null | boolean | number | string | Cell[] | BytesCell | TextCell | ListCell | { [key: string]: Cell };

/** One page of rows of a Parquet file, with its metadata. */
export interface Preview {
  path: string;
  size: number;
  num_rows: number;
  row_groups: number;
  created_by: string | null;
  columns: PreviewColumn[];
  offset: number;
  rows: Cell[][];
  /** The server stopped early because the rows are large. The next page starts at offset + rows.length. */
  truncated: boolean;
}
