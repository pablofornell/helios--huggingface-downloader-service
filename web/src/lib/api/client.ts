import type {
  Access,
  AccessAnswers,
  AccessProfile,
  AuthorProfile,
  DeleteFilesResult,
  DownloadLink,
  ErrorCode,
  Job,
  JobAction,
  MoveDatasetsResult,
  JobDetail,
  ModelDetail,
  ModelPage,
  Preview,
  RepoKind,
  Settings,
  SortKey,
  Storage,
  StorageTest,
} from './types';

/** `offline`, `timeout` and `bad_response` are made by the client; the rest come from the server. */
export type ClientErrorCode = ErrorCode | 'offline' | 'timeout' | 'bad_response' | (string & {});

export class ApiError extends Error {
  constructor(
    readonly code: ClientErrorCode,
    message: string,
    readonly status = 0,
    /** Seconds from `Retry-After`, if the server sent it. */
    readonly retryAfter: number | null = null,
  ) {
    super(message);
    this.name = 'ApiError';
  }
}

let onUnauthorized: () => void = () => {};

/** The session store registers here, so every 401 leads to the login screen. */
export function setUnauthorizedHandler(handler: () => void): void {
  onUnauthorized = handler;
}

function retryAfterSeconds(response: Response): number | null {
  const raw = response.headers.get('Retry-After');
  if (!raw) return null;
  const seconds = Number(raw);
  if (Number.isFinite(seconds)) return Math.max(0, Math.ceil(seconds));
  const date = Date.parse(raw);
  return Number.isNaN(date) ? null : Math.max(0, Math.ceil((date - Date.now()) / 1000));
}

async function toError(response: Response): Promise<ApiError> {
  let code: ClientErrorCode = 'bad_response';
  let message = `HTTP ${response.status}`;
  try {
    const body = (await response.json()) as { error?: { code?: string; message?: string } };
    if (body.error?.code) code = body.error.code;
    if (body.error?.message) message = body.error.message;
  } catch {
    // A proxy can answer with HTML. Keep the generic error.
  }
  return new ApiError(code, message, response.status, retryAfterSeconds(response));
}

/** How long one request may take, in milliseconds. */
export interface SettingsChange {
  download_path?: string;
  /** `""` clears it: datasets go to `<download_path>/datasets` again. */
  datasets_path?: string;
  parallel_files?: number;
}

const LIMIT = {
  normal: 15_000,
  /** The server tests a folder. A network share can take its time. */
  storage: 60_000,
  /** The server asks Hugging Face, which can be slow or ask to wait. */
  hub: 90_000,
  /** The server moves, deletes or checks whole datasets, with many files on a network share. */
  move: 30 * 60_000,
} as const;

interface RequestOptions {
  body?: unknown;
  /** The caller gave up. This is an AbortError, not a failure. */
  signal?: AbortSignal;
  limit?: number;
}

async function request<T>(
  method: 'GET' | 'POST' | 'PUT' | 'DELETE',
  path: string,
  options: RequestOptions = {},
): Promise<T> {
  const { signal, limit = LIMIT.normal } = options;
  const control = new AbortController();
  let late = false;
  const timer = setTimeout(() => {
    late = true;
    control.abort();
  }, limit);
  const giveUp = () => control.abort();
  if (signal?.aborted) giveUp();
  signal?.addEventListener('abort', giveUp, { once: true });
  try {
    // The limit also covers the body of the answer.
    return await send<T>(method, path, options.body, control.signal);
  } catch (cause) {
    if (late && !signal?.aborted) throw new ApiError('timeout', 'The server took too long to answer.');
    throw cause;
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener('abort', giveUp);
  }
}

async function send<T>(method: string, path: string, body: unknown, signal: AbortSignal): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`/api${path}`, {
      method,
      credentials: 'same-origin',
      cache: 'no-store',
      signal,
      ...(method === 'GET'
        ? {}
        : {
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(body ?? {}),
          }),
    });
  } catch (cause) {
    if (cause instanceof DOMException && cause.name === 'AbortError') throw cause;
    throw new ApiError('offline', 'The server did not answer.');
  }
  if (!response.ok) {
    const error = await toError(response);
    if (response.status === 401 && error.code !== 'invalid_password') onUnauthorized();
    throw error;
  }
  if (response.status === 204) return undefined as T;
  try {
    return (await response.json()) as T;
  } catch (cause) {
    if (cause instanceof DOMException && cause.name === 'AbortError') throw cause;
    throw new ApiError('bad_response', 'The answer is not valid JSON.', response.status);
  }
}

function query(params: Record<string, string | null | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) if (value) search.set(key, value);
  const text = search.toString();
  return text ? `?${text}` : '';
}

export interface ModelQuery {
  kind?: RepoKind;
  q?: string;
  sort?: SortKey;
  task?: string;
  library?: string;
  /** Only the repositories of this user or organization. */
  author?: string;
  cursor?: string | null;
}

/** `model` is what the server takes without a kind. */
const other = (kind: RepoKind | undefined): RepoKind | undefined => (kind === 'model' ? undefined : kind);

export const api = {
  login: (password: string) => request<void>('POST', '/login', { body: { password } }),
  logout: () => request<void>('POST', '/logout'),

  models: (params: ModelQuery, signal?: AbortSignal) =>
    request<ModelPage>('GET', `/models${query({ ...params, kind: other(params.kind) })}`, { signal, limit: LIMIT.hub }),
  /** A model or a dataset, with its files. */
  model: (kind: RepoKind, id: string, revision: string | null, signal?: AbortSignal) =>
    request<ModelDetail>('GET', `/model${query({ kind: other(kind), id, revision })}`, { signal, limit: LIMIT.hub }),

  /** A user or an organization. An older server has no such route and answers `not_found`. */
  author: (name: string, signal?: AbortSignal) =>
    request<AuthorProfile>('GET', `/author${query({ name })}`, { signal, limit: LIMIT.hub }),

  jobs: () => request<{ jobs: Job[] }>('GET', '/jobs'),
  job: (id: string) => request<JobDetail>('GET', `/jobs/${encodeURIComponent(id)}`),
  /** `commit` is what the page showed. `revision` can be at another commit by now. */
  createJob: (job: { kind: RepoKind; model_id: string; revision: string; commit: string; files: string[] | null }) =>
    request<JobDetail>('POST', '/jobs', { body: { ...job, kind: other(job.kind) }, limit: LIMIT.hub }),
  jobAction: (id: string, action: JobAction) =>
    request<Job>('POST', `/jobs/${encodeURIComponent(id)}/${action}`),
  /** Removes the entry only. Finished files stay. */
  deleteJob: (id: string) => request<void>('DELETE', `/jobs/${encodeURIComponent(id)}`),
  /** Deletes the files of a finished download, then its entry. After an error the entry is still there. */
  deleteJobFiles: (id: string) =>
    request<DeleteFilesResult>('DELETE', `/jobs/${encodeURIComponent(id)}?files=true`, { limit: LIMIT.move }),
  /** The server checks every file first, so it can take its time. */
  downloadLink: (id: string, signal?: AbortSignal) =>
    request<DownloadLink>('POST', `/jobs/${encodeURIComponent(id)}/link`, { signal, limit: LIMIT.move }),
  /** Rows of a Parquet file of a job. The server reads the network share, so it can take its time. */
  preview: (id: string, path: string, offset: number, limit: number, signal?: AbortSignal) =>
    request<Preview>('GET', `/jobs/${encodeURIComponent(id)}/preview?${new URLSearchParams({ path, offset: String(offset), limit: String(limit) })}`, {
      signal,
      limit: LIMIT.storage,
    }),

  settings: () => request<Settings>('GET', '/settings'),
  saveSettings: (change: SettingsChange) =>
    request<Settings>('PUT', '/settings', { body: change, limit: LIMIT.storage }),
  /** The server asks the Hub before it saves the token. */
  saveToken: (token: string) => request<Settings>('PUT', '/token', { body: { token }, limit: LIMIT.hub }),
  removeToken: () => request<Settings>('DELETE', '/token'),

  accessProfile: (signal?: AbortSignal) => request<AccessProfile>('GET', '/access-profile', { signal }),
  saveAccessProfile: (profile: AccessProfile) =>
    request<AccessProfile>('PUT', '/access-profile', { body: profile }),
  access: (kind: RepoKind, id: string, signal?: AbortSignal) =>
    request<Access>('GET', `/access${query({ kind: other(kind), id })}`, { signal, limit: LIMIT.hub }),
  /** Sends the form. This accepts terms in the name of the user: call it only for a click. */
  /** `form` is the one that the user read. */
  requestAccess: (kind: RepoKind, form: Pick<Access, 'id' | 'form_id'>, answers: AccessAnswers) =>
    request<Access>('POST', '/access', { body: { kind: other(kind), id: form.id, form_id: form.form_id, answers }, limit: LIMIT.hub }),

  storage: () => request<Storage>('GET', '/storage'),
  /** The server measures the free space now. */
  refreshStorage: () => request<Storage>('POST', '/storage/refresh', { limit: LIMIT.storage }),
  testStorage: (path: string) =>
    request<StorageTest>('POST', '/storage/test', { body: { path }, limit: LIMIT.storage }),
  initializeStorage: (path: string) =>
    request<StorageTest>('POST', '/storage/initialize', { body: { path }, limit: LIMIT.storage }),
  /** Moves the finished datasets into the dataset folder. Unfinished downloads stay. */
  moveDatasets: () =>
    request<MoveDatasetsResult>('POST', '/storage/move-datasets', { body: {}, limit: LIMIT.move }),
};
