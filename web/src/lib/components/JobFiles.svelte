<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleDashed from '@lucide/svelte/icons/circle-dashed';
  import { ApiError } from '../api/client';
  import type { FileState, Job } from '../api/types';
  import { bytes, fraction, percent } from '../format';
  import { live } from '../state/live.svelte';
  import { S } from '../strings';
  import Bar from './Bar.svelte';
  import RayDial from './RayDial.svelte';
  import Spinner from './Spinner.svelte';

  let { job, compact = 6 }: { job: Job; compact?: number } = $props();

  let failed = $state(false);
  let all = $state(false);
  let loadedEpoch = -1;

  async function load(id: string) {
    failed = false;
    try {
      await live.loadFiles(id);
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      failed = true;
    }
  }

  // A snapshot has no file lists, so load the list again after each one.
  $effect(() => {
    if (live.epoch === loadedEpoch) return;
    loadedEpoch = live.epoch;
    void load(job.id);
  });

  const ORDER: Record<FileState, number> = { failed: 0, downloading: 1, verifying: 2, pending: 3, done: 4, skipped: 5 };
  const files = $derived(live.files[job.id]);
  const sorted = $derived(
    files ? [...files].sort((a, b) => ORDER[a.state] - ORDER[b.state] || a.path.localeCompare(b.path, 'en', { numeric: true })) : [],
  );
  const shown = $derived(all ? sorted : sorted.slice(0, compact));
</script>

{#if failed && !files}
  <p class="flex flex-wrap items-center gap-3 py-2 text-sm text-ink-2" role="alert">
    {S.downloads.filesFailed}
    <button type="button" class="btn btn-sm" onclick={() => load(job.id)}>{S.common.retry}</button>
  </p>
{:else if !files}
  <div class="space-y-3 py-2" aria-label={S.downloads.filesLoading} role="status">
    {#each [1, 2, 3] as i (i)}<div class="skeleton h-5"></div>{/each}
  </div>
{:else}
  <ul class="divide-y divide-line" data-testid="job-files">
    {#each shown as file (file.path)}
      {@const open = file.state === 'downloading' || file.state === 'verifying'}
      <li class="grid grid-cols-[1.25rem_minmax(0,1fr)_auto] items-center gap-x-2.5 py-2 text-sm sm:grid-cols-[1.25rem_minmax(0,3fr)_minmax(6rem,2fr)_9.5rem]">
        <span class="flex justify-center">
          {#if file.state === 'done' || file.state === 'skipped'}
            <Check size={16} class="text-ok" aria-hidden="true" />
          {:else if file.state === 'failed'}
            <CircleAlert size={16} class="text-danger" aria-hidden="true" />
          {:else if open}
            <RayDial size={20} value={fraction(file.done_bytes, file.size)} tone={job.state === 'running' && !job.wait_reason ? 'sun' : 'muted'} />
          {:else}
            <CircleDashed size={15} class="text-ink-3" aria-hidden="true" />
          {/if}
        </span>
        <span class="min-w-0 font-mono text-xs [overflow-wrap:anywhere] {open || file.state === 'failed' ? '' : 'text-ink-2'}">{file.path}</span>
        <span class="nums text-right text-xs text-ink-2 sm:order-last">
          {#if file.state === 'done' || file.state === 'skipped' || file.state === 'pending'}
            {#if file.state !== 'done'}<span class={file.state === 'pending' ? 'max-sm:sr-only' : ''}>{S.fileState[file.state]}{', '}</span>{:else}<span class="sr-only">{S.fileState.done}{', '}</span>{/if}{bytes(file.size)}
          {:else if file.state === 'verifying'}
            {S.fileState.verifying}
          {:else if file.state === 'failed'}
            <span class="font-semibold text-danger">{S.fileState.failed}</span>
          {:else}
            <span class="max-sm:hidden">{S.downloads.ofTotal(bytes(file.done_bytes), bytes(file.size))}</span>
            <span class="sm:hidden">{percent(file.done_bytes, file.size)}%</span>
          {/if}
        </span>
        <span class="max-sm:col-span-2 max-sm:col-start-2">
          {#if open}
            <span class="block max-sm:pt-1.5"><Bar thin value={fraction(file.done_bytes, file.size)} label={S.downloads.progressOf(file.path)} tone={file.state === 'verifying' ? 'ok' : job.state === 'running' && !job.wait_reason ? 'sun' : 'muted'} /></span>
          {:else if file.error}
            <span class="block text-xs text-danger [overflow-wrap:anywhere]">{file.error}</span>
          {/if}
        </span>
      </li>
    {/each}
  </ul>
  {#if sorted.length > compact}
    <button type="button" class="btn btn-ghost btn-sm mt-1 -ml-2.5" aria-expanded={all} onclick={() => (all = !all)}>
      {all ? S.downloads.showFewerFiles : S.downloads.showAllFiles(sorted.length)}
    </button>
  {/if}
{/if}
