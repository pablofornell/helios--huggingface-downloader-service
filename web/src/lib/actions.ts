import { tick } from 'svelte';
import { ApiError } from './api/client';
import type { Job } from './api/types';
import { bytes } from './format';
import { confirm } from './state/confirm.svelte';
import { live } from './state/live.svelte';
import { router } from './state/router.svelte';
import { session } from './state/session.svelte';
import { toasts } from './state/toasts.svelte';
import { explain, repoLabel, S } from './strings';

export function showError(error: unknown): void {
  if (!(error instanceof ApiError)) throw error;
  if (error.code === 'unauthorized') return; // The login screen explains it.
  toasts.show({ kind: 'error', ...explain(error.code) });
}

/** The button that had the focus left with its row. Give keyboard users a place to go on. */
async function keepFocus(): Promise<void> {
  await tick();
  if (document.activeElement && document.activeElement !== document.body) return;
  document.querySelector<HTMLElement>('main h1')?.focus({ preventScroll: true });
}

export async function signOut(): Promise<void> {
  try {
    await session.logout();
  } catch (error) {
    showError(error);
  }
}

export async function cancelJob(job: Job): Promise<void> {
  const ok = await confirm.ask({
    title: S.downloads.cancelTitle,
    paragraphs: [
      S.downloads.cancelText(repoLabel(job.kind, job.model_id)),
      ...(job.done_bytes > 0
        ? [S.downloads.cancelProgress(bytes(job.done_bytes), bytes(job.total_bytes))]
        : []),
      ...(job.files_done > 0 ? [S.downloads.cancelKept(job.files_done)] : []),
    ],
    code: job.files_done > 0 ? job.destination : undefined,
    confirmLabel: S.downloads.cancelConfirm,
    cancelLabel: S.downloads.cancelKeep,
    danger: true,
  });
  if (!ok) return;
  await live.act(job, 'cancel');
  await keepFocus();
}

export async function removeJob(job: Job): Promise<void> {
  const ok = await confirm.ask({
    title: S.downloads.removeTitle,
    paragraphs: [S.downloads.removeText(repoLabel(job.kind, job.model_id))],
    confirmLabel: S.downloads.removeConfirm,
    danger: true,
  });
  if (ok && (await live.remove(job))) {
    toasts.show({ kind: 'ok', title: S.downloads.removed });
    await keepFocus();
  }
}

/** Deletes the files on the server too. */
export async function removeFromLibrary(job: Job): Promise<void> {
  const name = repoLabel(job.kind, job.model_id);
  const ok = await confirm.ask({
    title: S.library.removeTitle,
    paragraphs: [
      S.library.removeText(name, job.file_count, bytes(job.total_bytes)),
      ...(live.jobs.some((other) => other.id !== job.id && other.destination === job.destination && other.state !== 'cancelled') ? [S.library.removeShared] : []),
      S.library.removeFolder,
    ],
    code: job.destination,
    confirmLabel: S.library.removeConfirm,
    danger: true,
  });
  if (!ok) return;
  toasts.announce(S.library.removingOf(name));
  let reason: string | undefined;
  const result = await live.deleteFiles(job, (message) => (reason = message));
  if (result) {
    toasts.show({
      kind: 'ok',
      title: S.library.removed(name),
      text: S.library.removedText(result.removed_files, result.freed_bytes, result.kept_files),
    });
  }
  // It can take minutes. The user may be on another page by now, or in another dialog.
  const here = router.route.name === 'library';
  if (here) await keepFocus();
  if (reason === undefined) return;
  const failed = { title: S.library.removeFailed, text: S.library.removeFailedText(name, reason) };
  if (!here || document.querySelector('dialog[open]')) {
    toasts.show({ kind: 'error', ...failed });
    return;
  }
  const entryOnly = await confirm.ask({
    title: failed.title,
    paragraphs: [failed.text, S.library.removeEntryText],
    code: job.destination,
    confirmLabel: S.library.removeEntry,
    cancelLabel: S.library.removeKeep,
    danger: true,
  });
  if (entryOnly && (await live.remove(job))) {
    toasts.show({ kind: 'ok', title: S.library.removedEntry(name) });
    await keepFocus();
  }
}
