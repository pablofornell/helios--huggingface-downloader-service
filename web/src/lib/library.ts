import type { Job, JobFile } from './api/types';

/** Downloads with the same destination, newest first as they came. */
export function byFolder(jobs: Job[]): Job[][] {
  const folders = new Map<string, Job[]>();
  for (const job of jobs) folders.set(job.destination, [...(folders.get(job.destination) ?? []), job]);
  return [...folders.values()];
}

/** The size of one folder. A file that several downloads have counts once. */
export function folderSize(jobs: Job[], files: Readonly<Record<string, JobFile[]>>): number {
  const sizes = new Map<string, number>();
  // Until every list is here: the largest download is certainly on the disk.
  const least = Math.max(...jobs.map((job) => job.total_bytes));
  if (jobs.length === 1 || jobs.some((job) => !files[job.id])) return least;
  for (const job of jobs) {
    // Newest first, so its size of a changed file stays.
    for (const file of files[job.id] ?? []) if (!sizes.has(file.path)) sizes.set(file.path, file.size);
  }
  return [...sizes.values()].reduce((sum, size) => sum + size, 0);
}
