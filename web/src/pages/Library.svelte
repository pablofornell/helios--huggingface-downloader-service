<script lang="ts">
  import FolderCheck from '@lucide/svelte/icons/folder-check';
  import Table2 from '@lucide/svelte/icons/table-2';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import { untrack } from 'svelte';
  import { removeFromLibrary } from '../lib/actions';
  import { ApiError } from '../lib/api/client';
  import CopyButton from '../lib/components/CopyButton.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import ErrorState from '../lib/components/ErrorState.svelte';
  import FirstRun from '../lib/components/FirstRun.svelte';
  import KindTag from '../lib/components/KindTag.svelte';
  import ModelName from '../lib/components/ModelName.svelte';
  import { bytes, fullDate, relative, shortCommit } from '../lib/format';
  import { byFolder, folderSize } from '../lib/library';
  import { live } from '../lib/state/live.svelte';
  import { href } from '../lib/state/router.svelte';
  import { repoLabel, S } from '../lib/strings';

  let filter = $state('');
  const needle = $derived(filter.trim().toLowerCase());
  const shown = $derived(live.done.filter((job) => repoLabel(job.kind, job.model_id).toLowerCase().includes(needle)));

  // Two downloads of one model or dataset write to the same folder, so they count once.
  const folders = $derived(byFolder(live.done));
  const counts = $derived({
    model: folders.filter(([job]) => job!.kind === 'model').length,
    dataset: folders.filter(([job]) => job!.kind === 'dataset').length,
  });
  const total = $derived(folders.reduce((sum, jobs) => sum + folderSize(jobs, live.files), 0));

  // Only the file lists say which files two downloads share.
  const asked = new Set<string>();
  $effect(() => {
    for (const jobs of folders) {
      if (jobs.length < 2) continue;
      for (const { id } of jobs) {
        if (asked.has(id) || untrack(() => live.files[id])) continue;
        asked.add(id);
        live.loadFiles(id).catch((error) => {
          if (!(error instanceof ApiError)) throw error;
        });
      }
    }
  });
</script>

<div class="page pt-7 pb-16">
  <div class="flex flex-wrap items-end justify-between gap-3">
    <div>
      <h1 tabindex="-1" class="text-2xl font-semibold tracking-tight">{S.library.title}</h1>
      {#if live.done.length}<p class="nums mt-0.5 text-ink-2">{S.library.intro(counts, bytes(total))}</p>{/if}
    </div>
    {#if live.done.length > 3}
      <input type="search" class="input sm:w-72!" bind:value={filter} placeholder={S.library.filter} aria-label={S.library.filter} />
    {/if}
  </div>

  {#if !live.loaded && live.error}
    <div class="card mt-5"><ErrorState error={live.error} onretry={() => live.refresh()} /></div>
  {:else if !live.loaded}
    <div class="mt-5 space-y-3" role="status" aria-label={S.common.loading} data-testid="skeletons">
      {#each [1, 2, 3, 4] as i (i)}<div class="skeleton h-18"></div>{/each}
    </div>
  {:else if live.done.length === 0}
    <div class="mt-5 empty:hidden"><FirstRun /></div>
    <div class="card mt-5">
      <EmptyState title={S.library.emptyTitle} text={S.library.emptyText}><a class="btn btn-primary" href={href.discover()}>{S.library.emptyAction}</a></EmptyState>
    </div>
  {:else if shown.length === 0}
    <p class="card mt-5 px-4 py-10 text-center text-ink-2" role="status">{S.library.noMatch}</p>
  {:else}
    <ul class="card mt-5 divide-y divide-line" data-testid="library">
      {#each shown as job (job.id)}
        <li class="grid items-center gap-x-6 gap-y-2 px-4 py-3 lg:grid-cols-[minmax(0,1fr)_7rem_7rem_auto]">
          <div class="min-w-0">
            <h2 class="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[0.95rem] leading-snug [overflow-wrap:anywhere]"><a class="min-w-0 rounded hover:underline" href={href.repo(job.kind, job.model_id, job.revision)}><ModelName id={job.model_id} /></a><KindTag kind={job.kind} class="min-h-5.5! text-xs!" /></h2>
            <p class="mt-0.5 flex items-start gap-1.5 text-ink-2">
              <FolderCheck size={15} class="mt-0.5 shrink-0 text-ok" aria-hidden="true" />
              <span class="sr-only">{S.library.location}: </span><span class="font-mono text-xs [overflow-wrap:anywhere]">{job.destination}</span>
            </p>
          </div>
          <div class="nums flex flex-wrap gap-x-3 text-sm text-ink-2 lg:contents">
          <p class="max-lg:flex max-lg:gap-3 lg:text-sm"><span class="block font-semibold text-ink">{bytes(job.total_bytes)}</span><span class="block">{S.library.files(job.file_count)}</span></p>
          <p class="max-lg:flex max-lg:gap-3 lg:text-sm lg:text-ink-2"><span class="block font-mono text-xs leading-5" title="{job.revision}@{job.commit}"><span class="sr-only">{S.library.commit} </span>{shortCommit(job.commit)}</span><span class="block" title={fullDate(job.finished_at)}>{relative(job.finished_at)}</span></p>
          </div>
          <div class="flex items-center gap-1 max-lg:-ml-2.5">
            {#if job.parquet_count > 0}<a class="btn btn-ghost btn-icon btn-sm" href={href.data(job.id)} aria-label={S.library.preview(repoLabel(job.kind, job.model_id))} title={S.library.previewTitle}><Table2 size={16} aria-hidden="true" /></a>
            {:else}<span class="hidden w-8 shrink-0 lg:block" aria-hidden="true"></span>{/if}
            <CopyButton text={job.destination} label={S.library.copyPathOf(repoLabel(job.kind, job.model_id))} visible={S.common.copyOf(S.library.copyPath)} />
            <button type="button" class="btn btn-ghost btn-icon btn-sm" disabled={live.busy.has(job.id)} aria-label={S.library.remove(repoLabel(job.kind, job.model_id))} title={S.library.removeConfirm} onclick={() => removeFromLibrary(job)}><Trash2 size={16} aria-hidden="true" /></button>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</div>
