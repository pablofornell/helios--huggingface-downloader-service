import type { JobDetail, Snapshot, Storage } from './types';

export interface EventHandlers {
  /** The first message of a connection arrived. An open connection alone proves nothing. */
  onOpen(): void;
  /** The stream dropped or went silent. `probe` results arrive through the normal API client. */
  onLost(): void;
  /** The stream was closed on purpose, because nobody sees this tab. */
  onPause(): void;
  /** Called before a manual reconnect. Returns false when the session is over. */
  probe(): Promise<boolean>;
  onSnapshot(snapshot: Snapshot): void;
  onJob(job: JobDetail): void;
  onJobRemoved(id: string): void;
  onStorage(storage: Storage): void;
}

const FIRST_DELAY_MS = 1000;
const MAX_DELAY_MS = 15_000;
/** A short look at another tab does not cost a new connection. */
const HIDE_AFTER_MS = 5000;
/** The server sends a `ping` every 15 s, so this is more than two lost ones. */
const SILENT_AFTER_MS = 40_000;
/** A tab that is shown again has old numbers: it must not wait for the long limit. */
const RESUME_WITHIN_MS = 5000;
const CHECK_EVERY_MS = 2000;

const visible = () => document.visibilityState !== 'hidden';

/**
 * Keeps one EventSource open while the tab is visible. A browser allows six connections per server
 * (HTTP/1.1) for all its tabs together, so a hidden tab must not hold one.
 *
 * The browser reconnects by itself after a network error, but not after an HTTP error (401, 502 from
 * a proxy), so those are retried here with a growing delay.
 */
export function connectEvents(handlers: EventHandlers): () => void {
  let source: EventSource | null = null;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let hide: ReturnType<typeof setTimeout> | undefined;
  let welcome: ReturnType<typeof setTimeout> | undefined;
  let delay = FIRST_DELAY_MS;
  let stopped = false;
  let paused = true;
  let greeted = false;
  let heardAt = 0;

  function close() {
    clearTimeout(retry);
    clearTimeout(welcome);
    source?.close();
    source = null;
  }

  function open() {
    close();
    paused = false;
    greeted = false;
    heardAt = Date.now();
    const next = new EventSource('/api/events');
    source = next;

    const listen = <T>(name: string, apply: (data: T) => void) =>
      next.addEventListener(name, (event) => {
        if (next !== source) return;
        heardAt = Date.now();
        if (!greeted) {
          greeted = true;
          clearTimeout(welcome);
          delay = FIRST_DELAY_MS;
          handlers.onOpen();
        }
        let data: T;
        try {
          data = JSON.parse((event as MessageEvent<string>).data) as T;
        } catch {
          return; // One broken message must not stop the stream.
        }
        apply(data);
      });

    next.onerror = () => {
      if (next !== source || stopped) return;
      greeted = false;
      handlers.onLost();
      if (next.readyState === EventSource.CLOSED) schedule();
    };
    listen<Snapshot>('snapshot', handlers.onSnapshot);
    listen<JobDetail>('job', handlers.onJob);
    listen<{ id: string }>('job_removed', ({ id }) => handlers.onJobRemoved(id));
    listen<Storage>('storage', handlers.onStorage);
    listen<unknown>('ping', () => {});
  }

  function schedule() {
    clearTimeout(retry);
    retry = setTimeout(async () => {
      const failed = source;
      const keepGoing = await handlers.probe();
      // The tab may be hidden now, or a newer connection may work already.
      if (stopped || paused || !keepGoing || source !== failed) return;
      open();
    }, delay);
    delay = Math.min(delay * 2, MAX_DELAY_MS);
  }

  function pause() {
    clearTimeout(hide);
    hide = undefined;
    if (paused || stopped) return;
    paused = true;
    close();
    handlers.onPause();
  }

  function resume() {
    clearTimeout(hide);
    hide = undefined;
    if (stopped || !paused) return;
    delay = FIRST_DELAY_MS;
    open();
    welcome = setTimeout(() => {
      if (!greeted) handlers.onLost();
    }, RESUME_WITHIN_MS);
  }

  function onVisibility() {
    if (visible()) resume();
    else if (!paused) hide ??= setTimeout(pause, HIDE_AFTER_MS);
  }

  function onShown() {
    if (visible()) resume();
  }

  function onOnline() {
    if (paused) return;
    delay = FIRST_DELAY_MS;
    open();
  }

  // A clock and not a single timer: after a laptop sleep this sees the gap at once.
  const watchdog = setInterval(() => {
    if (paused || Date.now() - heardAt <= SILENT_AFTER_MS) return;
    handlers.onLost();
    open();
  }, CHECK_EVERY_MS);

  window.addEventListener('online', onOnline);
  document.addEventListener('visibilitychange', onVisibility);
  // Leaving the page: the browser may keep it in memory for the Back button.
  window.addEventListener('pagehide', pause);
  window.addEventListener('pageshow', onShown);
  onShown();

  return () => {
    stopped = true;
    clearTimeout(hide);
    clearInterval(watchdog);
    close();
    window.removeEventListener('online', onOnline);
    document.removeEventListener('visibilitychange', onVisibility);
    window.removeEventListener('pagehide', pause);
    window.removeEventListener('pageshow', onShown);
  };
}
