import type { JobDetail, Snapshot, Storage } from './types';

export interface EventHandlers {
  onOpen(): void;
  /** The stream dropped. `probe` results arrive through the normal API client. */
  onLost(): void;
  /** Called before a manual reconnect. Returns false when the session is over. */
  probe(): Promise<boolean>;
  onSnapshot(snapshot: Snapshot): void;
  onJob(job: JobDetail): void;
  onJobRemoved(id: string): void;
  onStorage(storage: Storage): void;
}

const FIRST_DELAY_MS = 1000;
const MAX_DELAY_MS = 15_000;
/** A tab hidden for this long may hold a dead connection after a laptop sleep. */
const STALE_AFTER_MS = 60_000;

/**
 * Keeps one EventSource open. The browser reconnects by itself after a network error, but not
 * after an HTTP error (401, 502 from a proxy), so those are retried here with a growing delay.
 */
export function connectEvents(handlers: EventHandlers): () => void {
  let source: EventSource | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let delay = FIRST_DELAY_MS;
  let stopped = false;
  let hiddenAt = 0;

  function listen<T>(target: EventSource, name: string, apply: (data: T) => void) {
    target.addEventListener(name, (event) => {
      if (target !== source) return;
      let data: T;
      try {
        data = JSON.parse((event as MessageEvent<string>).data) as T;
      } catch {
        return; // One broken message must not stop the stream.
      }
      apply(data);
    });
  }

  function open() {
    clearTimeout(timer);
    source?.close();
    const next = new EventSource('/api/events');
    source = next;
    next.onopen = () => {
      if (next !== source) return;
      delay = FIRST_DELAY_MS;
      handlers.onOpen();
    };
    next.onerror = () => {
      if (next !== source || stopped) return;
      handlers.onLost();
      if (next.readyState === EventSource.CLOSED) schedule();
    };
    listen<Snapshot>(next, 'snapshot', handlers.onSnapshot);
    listen<JobDetail>(next, 'job', handlers.onJob);
    listen<{ id: string }>(next, 'job_removed', ({ id }) => handlers.onJobRemoved(id));
    listen<Storage>(next, 'storage', handlers.onStorage);
  }

  function schedule() {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const keepGoing = await handlers.probe();
      if (stopped || !keepGoing) return;
      open();
    }, delay);
    delay = Math.min(delay * 2, MAX_DELAY_MS);
  }

  function onOnline() {
    delay = FIRST_DELAY_MS;
    open();
  }

  function onVisibility() {
    if (document.visibilityState === 'hidden') hiddenAt = Date.now();
    else if (hiddenAt && Date.now() - hiddenAt > STALE_AFTER_MS) onOnline();
  }

  window.addEventListener('online', onOnline);
  document.addEventListener('visibilitychange', onVisibility);
  open();

  return () => {
    stopped = true;
    clearTimeout(timer);
    source?.close();
    source = null;
    window.removeEventListener('online', onOnline);
    document.removeEventListener('visibilitychange', onVisibility);
  };
}
