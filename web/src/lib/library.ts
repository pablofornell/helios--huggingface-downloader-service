import type { Job, JobFile } from './api/types';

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
