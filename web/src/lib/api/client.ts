import type {
  ErrorCode,
  Job,
  JobAction,
  JobDetail,
  ModelDetail,
  ModelPage,
  Settings,
  SortKey,
  Storage,
  StorageTest,
} from './types';

/** `offline` and `bad_response` are made by the client; the rest come from the server. */
export type ClientErrorCode = ErrorCode | 'offline' | 'bad_response' | (string & {});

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

async function request<T>(
  method: 'GET' | 'POST' | 'PUT' | 'DELETE',
  path: string,
  body?: unknown,
  signal?: AbortSignal,
): Promise<T> {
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
  q?: string;
  sort?: SortKey;
  task?: string;
  library?: string;
  cursor?: string | null;
}

export const api = {
  login: (password: string) => request<void>('POST', '/login', { password }),
  logout: () => request<void>('POST', '/logout'),

  models: (params: ModelQuery, signal?: AbortSignal) =>
    request<ModelPage>('GET', `/models${query({ ...params })}`, undefined, signal),
  model: (id: string, revision: string | null, signal?: AbortSignal) =>
    request<ModelDetail>('GET', `/model${query({ id, revision })}`, undefined, signal),

  jobs: () => request<{ jobs: Job[] }>('GET', '/jobs'),
  job: (id: string) => request<JobDetail>('GET', `/jobs/${encodeURIComponent(id)}`),
  createJob: (model_id: string, revision: string, files: string[] | null) =>
    request<JobDetail>('POST', '/jobs', { model_id, revision, files }),
  jobAction: (id: string, action: JobAction) =>
    request<Job>('POST', `/jobs/${encodeURIComponent(id)}/${action}`),
  deleteJob: (id: string) => request<void>('DELETE', `/jobs/${encodeURIComponent(id)}`),

  settings: () => request<Settings>('GET', '/settings'),
  saveSettings: (change: { download_path?: string; parallel_files?: number }) =>
    request<Settings>('PUT', '/settings', change),

  storage: () => request<Storage>('GET', '/storage'),
  testStorage: (path: string) => request<StorageTest>('POST', '/storage/test', { path }),
  initializeStorage: (path: string) =>
    request<StorageTest>('POST', '/storage/initialize', { path }),
};
