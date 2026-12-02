// Types of the HTTP API. The source of truth is docs/api.md.

export type ErrorCode =
  | 'invalid_request'
  | 'invalid_path'
  | 'path_not_allowed'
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
  | 'internal';

/** Codes that only appear inside a job. */
export type JobErrorCode = ErrorCode | 'hash_mismatch' | 'network';

export type SortKey = 'trending' | 'downloads' | 'likes' | 'modified';

export interface ModelSummary {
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
}

export interface JobDetail extends Job {
  files: JobFile[];
}

export interface Settings {
  download_path: string | null;
  parallel_files: number;
  hf_token_set: boolean;
  allowed_roots: string[];
  version: string;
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
