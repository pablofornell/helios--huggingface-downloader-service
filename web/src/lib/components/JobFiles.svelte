<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleDashed from '@lucide/svelte/icons/circle-dashed';
  import { tick, untrack } from 'svelte';
  import { ApiError } from '../api/client';
  import type { FileState, Job, JobFile } from '../api/types';
  import { byPath } from '../files';
  import { bytes, fraction, percent } from '../format';
  import { live } from '../state/live.svelte';
  import { S } from '../strings';
  import Bar from './Bar.svelte';
  import RayDial from './RayDial.svelte';
  import Spinner from './Spinner.svelte';

  let { job, compact = 6 }: { job: Job; compact?: number } = $props();

  let failed = $state(false);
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

  const STEP = 100;
  // The default until the user asks for more.
  let more = $state(0);
  const limit = $derived(compact + more);
  let moreButton = $state<HTMLButtonElement>();
  let fewerButton = $state<HTMLButtonElement>();

  /** If the clicked button is gone, the focus goes to the one that is left. */
  async function show(count: number) {
    const grows = count > more;
    more = count;
    await tick();
    // After `fewer` the list ends higher up, so scroll there. After `more` the new files stay in view.
    if (document.activeElement === document.body) (moreButton ?? fewerButton)?.focus({ preventScroll: grows });
  }

  const ORDER: Record<FileState, number> = { failed: 0, downloading: 1, verifying: 2, pending: 3, done: 4, skipped: 5 };
  // A `verifying` file that is read whole for its check has `checked_bytes`: its rows show that read.
  const files = $derived(live.files[job.id]);
  // The list of a job never changes, so sorting it once is enough. Events come twice a second.
  const total = $derived(files?.length ?? 0);
  const order = $derived.by(() => {
    void total;
    const list = untrack(() => files) ?? [];
    return list.map((_, i) => i).sort((a, b) => byPath.compare(list[a]!.path, list[b]!.path));
  });
  let before = new Map<string, JobFile>();
  const shown = $derived.by(() => {
    const groups: JobFile[][] = [[], [], [], [], [], []];
    for (const i of order) {
      const file = files?.[i];
      const group = file && groups[ORDER[file.state]];
      if (group && group.length < limit) group.push(file);
    }
    // A row whose file did not change keeps its object, so it is not drawn again.
    const rows = groups.flat().slice(0, limit).map((file) => {
      const old = before.get(file.path);
      return old && old.state === file.state && old.done_bytes === file.done_bytes && old.checked_bytes === file.checked_bytes && old.error === file.error && old.size === file.size ? old : file;
    });
    before = new Map(rows.map((file) => [file.path, file]));
    return rows;
  });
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
      {@const checked = file.state === 'verifying' ? file.checked_bytes : undefined}
      {@const shownBytes = checked ?? file.done_bytes}
      <li class="grid grid-cols-[1.25rem_minmax(0,1fr)_auto] items-center gap-x-2.5 py-2 text-sm sm:grid-cols-[1.25rem_minmax(0,3fr)_minmax(6rem,2fr)_9.5rem]">
        <span class="flex justify-center">
          {#if file.state === 'done' || file.state === 'skipped'}
            <Check size={16} class="text-ok" aria-hidden="true" />
          {:else if file.state === 'failed'}
            <CircleAlert size={16} class="text-danger" aria-hidden="true" />
          {:else if open}
            <RayDial size={20} value={fraction(shownBytes, file.size)} tone={job.state === 'running' && !job.wait_reason ? 'sun' : 'muted'} />
          {:else}
            <CircleDashed size={15} class="text-ink-3" aria-hidden="true" />
          {/if}
        </span>
        <span class="min-w-0 font-mono text-xs [overflow-wrap:anywhere] {open || file.state === 'failed' ? '' : 'text-ink-2'}">{file.path}</span>
        <span class="nums text-right text-xs text-ink-2 sm:order-last">
          {#if file.state === 'done' || file.state === 'skipped' || file.state === 'pending'}
            {#if file.state !== 'done'}<span class={file.state === 'pending' ? 'max-sm:sr-only' : ''}>{S.fileState[file.state]}{', '}</span>{:else}<span class="sr-only">{S.fileState.done}{', '}</span>{/if}{bytes(file.size)}
          {:else if file.state === 'verifying'}
            {S.fileState.verifying}{#if checked !== undefined}{', '}<span class="nums">{percent(checked, file.size)}%</span>{/if}
          {:else if file.state === 'failed'}
            <span class="font-semibold text-danger">{S.fileState.failed}</span>
          {:else}
            <span class="max-sm:hidden">{S.downloads.ofTotal(bytes(file.done_bytes), bytes(file.size))}</span>
            <span class="sm:hidden">{percent(file.done_bytes, file.size)}%</span>
          {/if}
        </span>
        <span class="max-sm:col-span-2 max-sm:col-start-2">
          {#if open}
            <span class="block max-sm:pt-1.5"><Bar thin value={fraction(shownBytes, file.size)} label={checked === undefined ? S.downloads.progressOf(file.path) : S.downloads.checkOf(file.path)} tone={file.state === 'verifying' ? 'ok' : job.state === 'running' && !job.wait_reason ? 'sun' : 'muted'} /></span>
          {:else if file.error}
            <span class="block text-xs text-danger [overflow-wrap:anywhere]">{file.error}</span>
          {/if}
        </span>
      </li>
    {/each}
  </ul>
  {#if total > compact}
    <div class="mt-1 -ml-2.5 flex flex-wrap items-center gap-x-1">
      {#if total > limit}
        <button type="button" bind:this={moreButton} class="btn btn-ghost btn-sm" onclick={() => show(more + STEP)}>
          {total - limit > STEP ? S.downloads.showMoreFiles(STEP) : S.downloads.showAllFiles(total)}
        </button>
      {/if}
      {#if more}
        <button type="button" bind:this={fewerButton} class="btn btn-ghost btn-sm" onclick={() => show(0)}>{S.downloads.showFewerFiles}</button>
      {/if}
      {#if total > compact + STEP}<span class="nums px-2.5 text-xs text-ink-3">{S.downloads.filesShown(shown.length, total)}</span>{/if}
    </div>
  {/if}
{/if}
