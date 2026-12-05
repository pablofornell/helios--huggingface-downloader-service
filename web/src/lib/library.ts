import type { Job, JobFile, RepoKind } from './api/types';

/** Downloads with the same destination, newest first as they came. */
export function byFolder(jobs: Job[]): Job[][] {
  const folders = new Map<string, Job[]>();
  for (const job of jobs) folders.set(job.destination, [...(folders.get(job.destination) ?? []), job]);
  return [...folders.values()];
}

const known = new Map<string, { lists: JobFile[][]; size: number }>();

/** The size of one folder. A file that several downloads have counts once. */
export function folderSize(jobs: Job[], files: Readonly<Record<string, JobFile[]>>): number {
  // Until every list is here: the largest download is certainly on the disk.
  const least = Math.max(...jobs.map((job) => job.total_bytes));
  if (jobs.length === 1 || jobs.some((job) => !files[job.id])) return least;
  // Events come twice a second for other jobs. The lists of these did not change.
  const lists = jobs.map((job) => files[job.id] ?? []);
  const folder = jobs[0]!.destination;
  const before = known.get(folder);
  if (before && before.lists.length === lists.length && before.lists.every((list, i) => list === lists[i])) return before.size;
  const sizes = new Map<string, number>();
  for (const job of jobs) {
    // Newest first, so its size of a changed file stays.
    for (const file of files[job.id] ?? []) if (!sizes.has(file.path)) sizes.set(file.path, file.size);
  }
  const size = [...sizes.values()].reduce((sum, one) => sum + one, 0);
  known.set(folder, { lists, size });
  return size;
}

/* ------------------------------------------------------------ filters */

export type KindFilter = RepoKind | '';
export type Age = '' | '7d' | '30d' | '1y';
export type SizeBucket = '' | 'lt1' | '1-10' | '10-100' | 'gt100';
export type LibrarySort = 'newest' | 'oldest' | 'name' | 'largest' | 'smallest';

/** What the library shows. It lives in the address, so Back and a reload keep it. */
export interface LibraryQuery {
  q: string;
  kind: KindFilter;
  owner: string;
  /** Only downloads with Parquet files, which the data preview can open. */
  preview: boolean;
  age: Age;
  size: SizeBucket;
  sort: LibrarySort;
}

export const AGES: Exclude<Age, ''>[] = ['7d', '30d', '1y'];
export const SIZES: Exclude<SizeBucket, ''>[] = ['lt1', '1-10', '10-100', 'gt100'];
export const LIBRARY_SORTS: LibrarySort[] = ['newest', 'oldest', 'name', 'largest', 'smallest'];
export const NO_FILTERS: LibraryQuery = { q: '', kind: '', owner: '', preview: false, age: '', size: '', sort: 'newest' };

const DAY = 86_400_000;
const AGE_MS: Record<Exclude<Age, ''>, number> = { '7d': 7 * DAY, '30d': 30 * DAY, '1y': 365 * DAY };
const GB = 1e9;
/** Decimal gigabytes, as `bytes()` shows them. The lower bound is in, the upper one out. */
const SIZE_RANGE: Record<Exclude<SizeBucket, ''>, [number, number]> = {
  lt1: [0, GB],
  '1-10': [GB, 10 * GB],
  '10-100': [10 * GB, 100 * GB],
  gt100: [100 * GB, Infinity],
};

const pick = <T extends string>(value: string | null, allowed: readonly T[], fallback: T): T =>
  allowed.includes(value as T) ? (value as T) : fallback;

export function readLibraryQuery(params: URLSearchParams): LibraryQuery {
  return {
    q: params.get('q') ?? '',
    kind: pick<KindFilter>(params.get('kind'), ['model', 'dataset'], ''),
    owner: params.get('owner') ?? '',
    preview: params.get('preview') === '1',
    age: pick<Age>(params.get('age'), AGES, ''),
    size: pick<SizeBucket>(params.get('size'), SIZES, ''),
    sort: pick<LibrarySort>(params.get('sort'), LIBRARY_SORTS, 'newest'),
  };
}

/** The address parameters of a query. Defaults are left out, so a plain list has a plain address. */
export function libraryParams(query: LibraryQuery): Record<string, string | null> {
  return {
    q: query.q || null,
    kind: query.kind || null,
    owner: query.owner || null,
    preview: query.preview ? '1' : null,
    age: query.age || null,
    size: query.size || null,
    sort: query.sort === 'newest' ? null : query.sort,
  };
}

/** The filters in use. The sort is not a filter: it hides nothing. */
export function activeFilters(query: LibraryQuery): number {
  return [query.q.trim(), query.kind, query.owner, query.preview, query.age, query.size].filter(Boolean).length;
}

/** The user or organization of a repository id. Old ids such as `gpt2` have none. */
export function ownerOf(id: string): string {
  const slash = id.indexOf('/');
  return slash > 0 ? id.slice(0, slash) : '';
}

/** Every word must be in the id, the folder, the revision or at the start of the commit. */
export function matchesText(job: Job, text: string): boolean {
  const words = text.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return true;
  const fields = [job.model_id, job.destination, job.revision].map((field) => field.toLowerCase());
  const commit = job.commit.toLowerCase();
  return words.every((word) => fields.some((field) => field.includes(word)) || (word.length >= 4 && commit.startsWith(word)));
}

export function inAge(job: Job, age: Age, now: number): boolean {
  if (!age) return true;
  const time = Date.parse(job.finished_at ?? '');
  return !Number.isNaN(time) && now - time <= AGE_MS[age];
}

export function inSize(bytes: number, size: SizeBucket): boolean {
  if (!size) return true;
  const [low, high] = SIZE_RANGE[size];
  return bytes >= low && bytes < high;
}

/** Whether a job passes every filter, except the one named in `skip` (for the counts next to that filter). */
export function matches(job: Job, query: LibraryQuery, now: number, skip?: 'kind' | 'owner'): boolean {
  return (
    (skip === 'kind' || !query.kind || job.kind === query.kind) &&
    (skip === 'owner' || !query.owner || ownerOf(job.model_id) === query.owner) &&
    (!query.preview || job.parquet_count > 0) &&
    inAge(job, query.age, now) &&
    inSize(job.total_bytes, query.size) &&
    matchesText(job, query.q)
  );
}

const time = (job: Job) => Date.parse(job.finished_at ?? '') || 0;
const byName = (a: Job, b: Job) => a.model_id.localeCompare(b.model_id, 'en', { sensitivity: 'base', numeric: true });

/** A sorted copy. Ties keep the newest first. */
export function sortJobs(jobs: readonly Job[], sort: LibrarySort): Job[] {
  const newest = (a: Job, b: Job) => time(b) - time(a);
  const compare: Record<LibrarySort, (a: Job, b: Job) => number> = {
    newest,
    oldest: (a, b) => time(a) - time(b),
    name: (a, b) => byName(a, b) || newest(a, b),
    largest: (a, b) => b.total_bytes - a.total_bytes || newest(a, b),
    smallest: (a, b) => a.total_bytes - b.total_bytes || newest(a, b),
  };
  return [...jobs].sort(compare[sort]);
}

export function filterJobs(jobs: readonly Job[], query: LibraryQuery, now: number): Job[] {
  return sortJobs(
    jobs.filter((job) => matches(job, query, now)),
    query.sort,
  );
}

/** Owners with the number of their downloads, by name. */
export function ownerCounts(jobs: readonly Job[]): [string, number][] {
  const counts = new Map<string, number>();
  for (const job of jobs) {
    const owner = ownerOf(job.model_id);
    if (owner) counts.set(owner, (counts.get(owner) ?? 0) + 1);
  }
  return [...counts].sort(([a], [b]) => a.localeCompare(b, 'en', { sensitivity: 'base' }));
}
