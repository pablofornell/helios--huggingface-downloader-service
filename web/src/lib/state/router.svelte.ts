import { tick } from 'svelte';
import type { RepoKind } from '../api/types';

// Hash routes work behind any static file server and need no server fallback.
export type Route =
  | { name: 'discover'; params: URLSearchParams }
  | { name: 'repo'; kind: RepoKind; id: string; params: URLSearchParams }
  /** A user or an organization on the Hub, with its models and datasets: `#/author/<name>?kind=…&q=…`. */
  | { name: 'author'; author: string; params: URLSearchParams }
  | { name: 'downloads'; params: URLSearchParams }
  | { name: 'library'; params: URLSearchParams }
  /** The rows of the Parquet files of one job: `#/library/<job>/data?file=…&row=…`. */
  | { name: 'data'; job: string; params: URLSearchParams }
  | { name: 'settings'; params: URLSearchParams }
  | { name: 'not_found'; params: URLSearchParams };

function decode(part: string): string {
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
}

function parse(hash: string): Route {
  const raw = hash.replace(/^#/, '') || '/';
  const [path = '/', search = ''] = raw.split('?', 2);
  const params = new URLSearchParams(search);
  const parts = path.split('/').filter(Boolean).map(decode);
  if (parts.length === 0) return { name: 'discover', params };
  const [kind] = parts;
  if ((kind === 'model' || kind === 'dataset') && (parts.length === 2 || parts.length === 3)) {
    return { name: 'repo', kind, id: parts.slice(1).join('/'), params };
  }
  const name = parts[0];
  if (parts.length === 2 && name === 'author') return { name: 'author', author: parts[1]!, params };
  if (parts.length === 3 && name === 'library' && parts[2] === 'data') return { name: 'data', job: parts[1]!, params };
  if (parts.length === 1 && (name === 'downloads' || name === 'library' || name === 'settings')) {
    return { name, params };
  }
  return { name: 'not_found', params };
}

function buildQuery(params?: Record<string, string | null | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params ?? {})) if (value) search.set(key, value);
  const text = search.toString();
  return text ? `?${text}` : '';
}

type ListParams = { kind?: RepoKind; q?: string; sort?: string; task?: string; library?: string };

export const href = {
  discover: (params?: ListParams) => `#/${buildQuery({ ...params, kind: params?.kind === 'model' ? null : params?.kind })}`,
  /** The page of a user or an organization, with the same filters as Discover. */
  author: (name: string, params?: ListParams) =>
    `#/author/${encodeURIComponent(name)}${buildQuery({ ...params, kind: params?.kind === 'model' ? null : params?.kind })}`,
  /** The page of a model or a dataset. */
  repo: (kind: RepoKind, id: string, revision?: string | null) =>
    `#/${kind}/${id.split('/').map(encodeURIComponent).join('/')}${buildQuery({
      revision: revision === 'main' ? null : revision,
    })}`,
  /** With a job id, the page shows that job and moves the focus to it. */
  downloads: (job?: string) => `#/downloads${buildQuery({ job })}`,
  /** The parameters are the filters of the list: see `libraryParams`. */
  library: (params?: Record<string, string | null | undefined>) => `#/library${buildQuery(params)}`,
  /** The data preview of a job. `row` is the first row of the page (from 0); `rows` is the page size. */
  data: (job: string, params?: { file?: string | null; row?: number; rows?: number; view?: 'data' | 'schema' }) =>
    `#/library/${encodeURIComponent(job)}/data${buildQuery({
      file: params?.file,
      row: params?.row ? String(params.row) : null,
      rows: params?.rows && params.rows !== 50 ? String(params.rows) : null,
      view: params?.view === 'schema' ? 'schema' : null,
    })}`,
  /** With a section, the page goes to it and moves the focus there. */
  settings: (section?: 'token' | 'access') => `#/settings${buildQuery({ section })}`,
};

class Router {
  route = $state.raw<Route>(parse(location.hash));
  #key = location.hash;
  #scroll = new Map<string, number>();
  #viaLink = false;

  constructor() {
    history.scrollRestoration = 'manual';
    window.addEventListener('hashchange', () => void this.#sync());
  }

  /** Replaces the address without a history entry, for example while the user types. */
  replace(target: string): void {
    if (target === location.hash) return;
    history.replaceState(history.state, '', location.pathname + location.search + target);
    this.#key = target;
    this.route = parse(target);
  }

  go(target: string): void {
    this.#viaLink = true;
    if (target === location.hash) return;
    location.hash = target;
  }

  /** Links call this, so a new visit starts at the top and Back returns to the old place. */
  markLink(): void {
    this.#viaLink = true;
  }

  async #sync(): Promise<void> {
    const previous = this.route;
    this.#scroll.set(this.#key, window.scrollY);
    this.#key = location.hash;
    this.route = parse(location.hash);
    const restore = this.#viaLink ? 0 : (this.#scroll.get(this.#key) ?? 0);
    this.#viaLink = false;
    await tick();
    const samePage =
      previous.name === this.route.name &&
      !(
        (previous.name === 'repo' &&
          this.route.name === 'repo' &&
          (previous.id !== this.route.id || previous.kind !== this.route.kind)) ||
        (previous.name === 'data' && this.route.name === 'data' && previous.job !== this.route.job) ||
        (previous.name === 'author' && this.route.name === 'author' && previous.author !== this.route.author)
      );
    if (samePage) return;
    window.scrollTo(0, restore);
    // Screen readers then start at the new page, not at the link in the old one.
    document.querySelector<HTMLElement>('main h1')?.focus({ preventScroll: true });
  }
}

export const router = new Router();

document.addEventListener('click', (event) => {
  const link = (event.target as Element | null)?.closest?.('a[href^="#/"]');
  if (link && link.getAttribute('href') !== location.hash && !event.metaKey && !event.ctrlKey && !event.shiftKey) router.markLink();
});
