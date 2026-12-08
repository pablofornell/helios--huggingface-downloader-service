import { api, ApiError } from '../api/client';
import type { ModelSummary, RepoKind, SortKey } from '../api/types';

export interface DiscoverQuery {
  kind: RepoKind;
  q: string;
  sort: SortKey;
  task: string;
  library: string;
  /** Only the repositories of this user or organization. */
  author?: string;
}

const SORTS: SortKey[] = ['trending', 'downloads', 'likes', 'modified'];

export function readQuery(params: URLSearchParams): DiscoverQuery {
  const sort = params.get('sort') as SortKey | null;
  return {
    kind: params.get('kind') === 'dataset' ? 'dataset' : 'model',
    q: params.get('q') ?? '',
    sort: sort && SORTS.includes(sort) ? sort : 'trending',
    task: params.get('task') ?? '',
    library: params.get('library') ?? '',
  };
}

/** Lives outside the page, so Back from a model shows the same list at once. */
export class Listing {
  items = $state.raw<ModelSummary[]>([]);
  cursor = $state<string | null>(null);
  status = $state<'idle' | 'loading' | 'ready' | 'error'>('idle');
  more = $state<'idle' | 'loading' | 'error'>('idle');
  error = $state.raw<ApiError | null>(null);

  #key = '';
  #loadedAt = 0;
  #abort: AbortController | null = null;
  #query: DiscoverQuery | null = null;

  async load(query: DiscoverQuery, force = false): Promise<void> {
    const key = JSON.stringify(query);
    const fresh = Date.now() - this.#loadedAt < 5 * 60_000;
    if (!force && key === this.#key && (this.status === 'loading' || (this.status === 'ready' && fresh))) {
      return;
    }
    this.#abort?.abort();
    const abort = new AbortController();
    this.#abort = abort;
    this.#key = key;
    // Models never stand under the title of datasets, not even while the new list loads.
    // The models of one publisher never stand under the name of another.
    if (this.#query?.kind !== query.kind || (this.#query?.author ?? '') !== (query.author ?? '')) {
      this.items = [];
      this.cursor = null;
    }
    this.#query = query;
    this.status = 'loading';
    this.more = 'idle';
    this.error = null;
    try {
      const page = await api.models(query, abort.signal);
      if (abort !== this.#abort) return;
      this.items = [];
      this.#add(page.items, query.kind);
      this.cursor = page.next_cursor;
      this.status = 'ready';
      this.#loadedAt = Date.now();
    } catch (error) {
      if (abort !== this.#abort || !(error instanceof ApiError)) return;
      this.error = error;
      this.items = [];
      this.cursor = null;
      this.status = 'error';
    }
  }

  /** Each repository once. The Hub list can move between two pages. */
  #add(found: ModelSummary[], kind: RepoKind): void {
    const known = new Map(this.items.map((item) => [item.id, item]));
    for (const item of found) if (!known.has(item.id)) known.set(item.id, { ...item, kind });
    this.items = [...known.values()];
  }

  async loadMore(): Promise<void> {
    if (!this.cursor || !this.#query || this.more === 'loading') return;
    const abort = this.#abort;
    const { kind } = this.#query;
    this.more = 'loading';
    try {
      const page = await api.models({ ...this.#query, cursor: this.cursor }, abort?.signal);
      if (abort !== this.#abort) return;
      this.#add(page.items, kind);
      this.cursor = page.next_cursor;
      this.more = 'idle';
    } catch (error) {
      if (abort !== this.#abort || !(error instanceof ApiError)) return;
      this.more = 'error';
    }
  }
}

export const discover = new Listing();
/** The list on the page of one publisher. Discover keeps its own list. */
export const authorListing = new Listing();
