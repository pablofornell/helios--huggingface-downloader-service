import { api, ApiError } from '../api/client';
import type { ModelSummary, SortKey } from '../api/types';

export interface DiscoverQuery {
  q: string;
  sort: SortKey;
  task: string;
  library: string;
}

const SORTS: SortKey[] = ['trending', 'downloads', 'likes', 'modified'];

export function readQuery(params: URLSearchParams): DiscoverQuery {
  const sort = params.get('sort') as SortKey | null;
  return {
    q: params.get('q') ?? '',
    sort: sort && SORTS.includes(sort) ? sort : 'trending',
    task: params.get('task') ?? '',
    library: params.get('library') ?? '',
  };
}

/** Lives outside the page, so Back from a model shows the same list at once. */
class Discover {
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
    this.#query = query;
    this.status = 'loading';
    this.more = 'idle';
    this.error = null;
    try {
      const page = await api.models(query, abort.signal);
      if (abort !== this.#abort) return;
      this.items = page.items;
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

  async loadMore(): Promise<void> {
    if (!this.cursor || !this.#query || this.more === 'loading') return;
    const abort = this.#abort;
    this.more = 'loading';
    try {
      const page = await api.models({ ...this.#query, cursor: this.cursor }, abort?.signal);
      if (abort !== this.#abort) return;
      const known = new Set(this.items.map((item) => item.id));
      // The Hub list can move between two pages.
      this.items = [...this.items, ...page.items.filter((item) => !known.has(item.id))];
      this.cursor = page.next_cursor;
      this.more = 'idle';
    } catch (error) {
      if (abort !== this.#abort || !(error instanceof ApiError)) return;
      this.more = 'error';
    }
  }
}

export const discover = new Discover();
