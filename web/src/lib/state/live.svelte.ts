import { untrack } from 'svelte';
import { api, ApiError } from '../api/client';
import { connectEvents } from '../api/events';
import type { DeleteFilesResult, Job, JobAction, JobDetail, JobFile, Storage } from '../api/types';
import { repoKey } from '../modelref';
import { explain, repoLabel, S } from '../strings';
import { href } from './router.svelte';
import { toasts } from './toasts.svelte';

const UNFINISHED = new Set(['queued', 'running', 'paused']);
const HISTORY = 60;
/** Counts the news about the storage in `#jobEvents`. Never the id of a job. */
const STORAGE = '(storage)';

/** Jobs and storage, kept current by the event stream. */
class Live {
  jobs = $state.raw<Job[]>([]);
  files = $state.raw<Record<string, JobFile[]>>({});
  storage = $state.raw<Storage | null>(null);
  /** False until the first list of jobs arrived. */
  loaded = $state(false);
  error = $state.raw<ApiError | null>(null);
  connection = $state<'connecting' | 'live' | 'lost'>('connecting');
  /** The tab is hidden and gets no news, so fast numbers are not current. */
  asleep = $state(false);
  /** Grows with every snapshot: file lists from before may be old. */
  epoch = $state(0);
  /** Ids with a request in flight. */
  busy = $state.raw<ReadonlySet<string>>(new Set());
  /** The server measures the free space now. */
  measuring = $state(false);
  /** Total speed, one value per second. */
  speeds = $state.raw<number[]>([]);

  #disconnect: (() => void) | null = null;
  #sampler: ReturnType<typeof setInterval> | undefined;
  #lostTimer: ReturnType<typeof setTimeout> | undefined;
  /** How many events arrived, in total, per job and about the storage. See `#unseen`. */
  #events = 0;
  #jobEvents = new Map<string, number>();

  start(): void {
    if (this.#disconnect) return;
    this.#disconnect = connectEvents({
      onOpen: () => {
        this.#forgetLost();
        if (this.asleep) this.speeds = [];
        this.asleep = false;
        if (this.connection === 'lost') toasts.announce(S.connection.back);
        this.connection = 'live';
        this.error = null;
      },
      onLost: () => {
        // A short drop is normal after a server restart. Do not flash the banner.
        this.#lostTimer ??= setTimeout(() => {
          this.connection = 'lost';
        }, 1500);
      },
      onPause: () => {
        // Closed on purpose. This is not a lost connection.
        this.#forgetLost();
        this.connection = 'connecting';
        this.asleep = true;
      },
      probe: () => this.refresh(),
      onSnapshot: ({ jobs, storage }) => {
        this.#count(STORAGE);
        this.#replace(jobs, storage);
      },
      onJob: (job) => {
        this.#count(job.id);
        this.#put(job);
      },
      onJobRemoved: (id) => {
        this.#count(id);
        this.#drop(id);
      },
      onStorage: (storage) => {
        this.#count(STORAGE);
        this.storage = storage;
      },
    });
    this.#sampler = setInterval(() => {
      if (this.asleep) return;
      this.speeds = [...this.speeds.slice(-(HISTORY - 1)), this.totalSpeed];
    }, 1000);
  }

  stop(): void {
    this.#disconnect?.();
    this.#disconnect = null;
    clearInterval(this.#sampler);
    this.#forgetLost();
    this.asleep = false;
    this.jobs = [];
    this.files = {};
    this.storage = null;
    this.loaded = false;
    this.error = null;
    this.connection = 'connecting';
    this.speeds = [];
    this.busy = new Set();
    this.#jobEvents.clear();
  }

  #forgetLost(): void {
    clearTimeout(this.#lostTimer);
    this.#lostTimer = undefined;
  }

  #count(id?: string): void {
    this.#events += 1;
    if (id) this.#jobEvents.set(id, (this.#jobEvents.get(id) ?? 0) + 1);
  }

  /**
   * Call before a request. The returned function says if the answer is still the newest news:
   * an event that arrived in between is newer, and the stream will also bring this change.
   */
  #unseen(id?: string): () => boolean {
    const now = () => (id ? (this.#jobEvents.get(id) ?? 0) : this.#events);
    const before = now();
    return () => now() === before;
  }

  /** Loads the same data without the stream. Returns false when the session is over. */
  async refresh(): Promise<boolean> {
    const current = this.#unseen();
    try {
      const [{ jobs }, storage] = await Promise.all([api.jobs(), api.storage()]);
      if (!this.#disconnect) return false;
      if (current()) this.#replace(jobs, storage);
      this.error = null;
      return true;
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      if (error.status === 401) return false;
      this.error = error;
      return true;
    }
  }

  /**
   * Asks the server to measure the free space now, for every button that does this.
   * Returns the new state, or null if there is none: it runs already, or it failed.
   */
  async measureStorage(): Promise<Storage | null> {
    if (this.measuring) return null;
    this.measuring = true;
    const stream = this.#disconnect;
    // Only news about the storage is newer. Jobs send events all the time.
    const current = this.#unseen(STORAGE);
    try {
      const storage = await api.refreshStorage();
      if (stream !== this.#disconnect) return null; // Signed out, maybe in again.
      if (current()) this.storage = storage;
      return this.storage;
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      if (error.code !== 'unauthorized' && stream === this.#disconnect) {
        const { title, text } = explain(error.code);
        toasts.show({ kind: 'error', title: S.storage.refreshFailed, text: `${title}. ${text}` });
      }
      return null;
    } finally {
      this.measuring = false;
    }
  }

  /* ---------------------------------------------------------- derived */

  running = $derived(this.jobs.filter((job) => job.state === 'running'));
  /** Oldest first: the order in which the queue works. */
  queued = $derived(this.jobs.filter((job) => job.state === 'queued').reverse());
  paused = $derived(this.jobs.filter((job) => job.state === 'paused'));
  failed = $derived(this.jobs.filter((job) => job.state === 'failed'));
  cancelled = $derived(this.jobs.filter((job) => job.state === 'cancelled'));
  done = $derived(
    this.jobs
      .filter((job) => job.state === 'done')
      .sort((a, b) => (b.finished_at ?? '').localeCompare(a.finished_at ?? '')),
  );
  unfinished = $derived(this.jobs.filter((job) => UNFINISHED.has(job.state)));
  totalSpeed = $derived(this.running.reduce((sum, job) => sum + job.speed_bps, 0));
  /** Bytes that running and queued jobs still need. */
  remaining = $derived(
    [...this.running, ...this.queued].reduce(
      (sum, job) => sum + Math.max(0, job.total_bytes - job.done_bytes),
      0,
    ),
  );
  /** Bytes that every unfinished job will still write, paused ones included. */
  reserved = $derived(
    this.unfinished.reduce((sum, job) => sum + Math.max(0, job.total_bytes - job.done_bytes), 0),
  );
  /** Free space that a new download can use. Null when not known. */
  available = $derived(
    this.storage?.free_bytes == null
      ? null
      : Math.max(0, this.storage.free_bytes - this.storage.reserve_bytes - this.reserved),
  );

  /** By `repoKey`. */
  byRepo = $derived.by(() => {
    const map = new Map<string, { active: Job | null; done: Job | null }>();
    for (const job of this.jobs) {
      const key = repoKey(job.kind, job.model_id);
      const entry = map.get(key) ?? { active: null, done: null };
      if (job.state === 'done') entry.done ??= job;
      else if (job.state !== 'cancelled') entry.active ??= job;
      map.set(key, entry);
    }
    return map;
  });

  /* ---------------------------------------------------------- actions */

  async loadFiles(id: string): Promise<void> {
    const current = this.#unseen(id);
    const detail = await api.job(id);
    if (current()) this.files = { ...this.files, [id]: detail.files };
  }

  /** A job that this page has just created. The stream may have brought it first. */
  add(job: JobDetail): void {
    if (!this.#jobEvents.has(job.id)) this.#put(job);
  }

  async act(job: Job, action: JobAction): Promise<void> {
    await this.#run(job.id, async () => {
      const current = this.#unseen(job.id);
      const next = await api.jobAction(job.id, action);
      if (current()) this.#put(next);
    });
  }

  async remove(job: Job): Promise<boolean> {
    return this.#run(job.id, async () => {
      try {
        await api.deleteJob(job.id);
      } catch (error) {
        // Someone else removed it. The result is what the user wanted.
        if (!(error instanceof ApiError && error.code === 'not_found')) throw error;
      }
      this.#drop(job.id);
    });
  }

  /**
   * Deletes the files and the entry. Returns null if that failed, or if the entry was gone before.
   * `refused` gets the reason when the server answered that it did not delete the files.
   */
  async deleteFiles(job: Job, refused: (reason: string) => void): Promise<DeleteFilesResult | null> {
    const name = repoLabel(job.kind, job.model_id);
    const stream = this.#disconnect;
    let result: DeleteFilesResult | null = null;
    await this.#run(
      job.id,
      async () => {
        const answer = await api.deleteJobFiles(job.id);
        if (stream !== this.#disconnect) return; // Signed out, maybe in again.
        result = answer;
        this.#drop(job.id);
      },
      (error) => {
        if (stream !== this.#disconnect) return;
        if (error.code === 'not_found') {
          this.#drop(job.id);
          toasts.show({ kind: 'info', title: S.library.removedBefore(name) });
          return;
        }
        // The page or a proxy gave up waiting. The server can still do it, or it did.
        if (error.status === 0 || error.code === 'bad_response') {
          if (!this.jobs.some((other) => other.id === job.id)) toasts.show({ kind: 'ok', title: S.library.removed(name) });
          else toasts.show({ kind: 'error', title: S.library.removeUnclear(name), text: `${explain(error.code).title}. ${S.library.removeUnclearText}` });
          return;
        }
        // One code has many causes, such as no permission. Only the message of the server tells which.
        refused(error.message);
      },
    );
    return result;
  }

  /** `failed` tells the user about an error in other words. */
  async #run(id: string, task: () => Promise<void>, failed?: (error: ApiError) => void): Promise<boolean> {
    if (this.busy.has(id)) return false;
    this.busy = new Set([...this.busy, id]);
    try {
      await task();
      return true;
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      if (error.code === 'unauthorized') return false; // The login screen explains it.
      if (failed) failed(error);
      else toasts.show({ kind: 'error', ...explain(error.code) });
      // The list here may be behind the server.
      if (error.code === 'invalid_state' || error.code === 'not_found') void this.refresh();
      return false;
    } finally {
      this.busy = new Set([...this.busy].filter((other) => other !== id));
    }
  }

  /* ---------------------------------------------------------- updates */

  #replace(jobs: Job[], storage: Storage): void {
    const known = new Map(this.jobs.map((job) => [job.id, job]));
    const wasLoaded = this.loaded;
    this.jobs = jobs.map(withKind).sort(newestFirst);
    this.storage = storage;
    this.loaded = true;
    this.epoch = untrack(() => this.epoch) + 1;
    const ids = new Set(jobs.map((job) => job.id));
    this.files = Object.fromEntries(Object.entries(this.files).filter(([id]) => ids.has(id)));
    if (wasLoaded) for (const job of this.jobs) this.#announce(known.get(job.id), job);
  }

  #put(job: Job | JobDetail): void {
    const { files, ...wire } = job as JobDetail;
    const rest = withKind(wire);
    if (files) this.files = { ...this.files, [job.id]: files };
    const index = this.jobs.findIndex((other) => other.id === job.id);
    const before = this.jobs[index];
    if (index < 0) this.jobs = [rest, ...this.jobs].sort(newestFirst);
    else this.jobs = this.jobs.with(index, rest);
    this.#announce(before, rest);
  }

  #drop(id: string): void {
    this.jobs = this.jobs.filter((job) => job.id !== id);
    const { [id]: _, ...others } = this.files;
    this.files = others;
  }

  #announce(before: Job | undefined, job: Job): void {
    if (!before || before.state === job.state) return;
    if (job.state === 'done') {
      toasts.show(
        {
          kind: 'ok',
          title: S.downloads.toastDone,
          text: repoLabel(job.kind, job.model_id),
          action: { label: S.model.viewLibrary, href: href.library() },
        },
        false,
      );
      toasts.announce(S.downloads.announceDone(repoLabel(job.kind, job.model_id)));
    } else if (job.state === 'failed') {
      toasts.show(
        {
          kind: 'error',
          title: S.downloads.toastFailed,
          text: repoLabel(job.kind, job.model_id),
          action: { label: S.model.viewJob, href: href.downloads(job.id) },
        },
        false,
      );
      toasts.announce(S.downloads.announceFailed(repoLabel(job.kind, job.model_id)));
    }
  }
}

/** A job from before datasets has no kind. */
function withKind(job: Job): Job {
  return job.kind ? job : { ...job, kind: 'model' };
}

function newestFirst(a: Job, b: Job): number {
  return b.created_at.localeCompare(a.created_at);
}

export const live = new Live();
