<script lang="ts">
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import type { Job } from '../api/types';
  import { bytes, fraction, fullDate, percent, relative } from '../format';
  import { href } from '../state/router.svelte';
  import { explain, repoLabel, S, stateText } from '../strings';
  import JobActions from './JobActions.svelte';
  import JobFiles from './JobFiles.svelte';
  import KindTag from './KindTag.svelte';
  import ModelName from './ModelName.svelte';
  import Notice from './Notice.svelte';
  import RayDial from './RayDial.svelte';

  let { job, position = null }: { job: Job; position?: number | null } = $props();

  let open = $state(false);
  const value = $derived(fraction(job.done_bytes, job.total_bytes));
  const tone = $derived(job.state === 'failed' ? 'danger' : job.state === 'queued' ? 'sun' : 'muted');
  const problem = $derived(job.error ? explain(job.error.code) : null);
  const wait = $derived(job.wait_reason ? S.wait[job.wait_reason] : null);
  const id = $props.id();
</script>

{#snippet seeAccess()}
  <a class="btn btn-sm" href={href.repo(job.kind, job.model_id, job.revision)}>{S.model.seeAccess}</a>
{/snippet}

<article id="job-{job.id}" tabindex="-1" class="card px-4 py-3" data-testid="job-{job.state}" aria-label={repoLabel(job.kind, job.model_id)}>
  <div class="flex flex-wrap items-center gap-x-4 gap-y-2.5">
    <div class="flex min-w-0 flex-1 basis-72 items-center gap-3.5">
      <RayDial size={38} {value} {tone} />
      <div class="min-w-0">
        <h3 class="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[0.95rem] leading-snug [overflow-wrap:anywhere]">
          <a class="min-w-0 rounded hover:underline" href={href.repo(job.kind, job.model_id, job.revision)}><ModelName id={job.model_id} /></a><KindTag kind={job.kind} class="min-h-5.5! text-xs!" />
        </h3>
        <p class="nums mt-0.5 flex flex-wrap gap-x-2 text-sm text-ink-2">
          <span data-testid="job-state" class="font-semibold {job.state === 'failed' ? 'text-danger' : wait ? 'text-sun-ink' : 'text-ink'}">{position && !wait ? S.downloads.position(position) : stateText(job)}</span>
          <span>{job.done_bytes > 0 ? `${percent(job.done_bytes, job.total_bytes)}%, ${S.downloads.ofTotal(bytes(job.done_bytes), bytes(job.total_bytes))}` : bytes(job.total_bytes)}</span>
          <span class="text-ink-3" title={fullDate(job.created_at)}>{S.downloads.added(relative(job.created_at))}</span>
        </p>
      </div>
    </div>
    <div class="flex flex-wrap items-center gap-2 max-sm:w-full">
      <JobActions {job} />
      <button type="button" class="btn btn-ghost btn-sm max-sm:ml-auto" aria-expanded={open} aria-controls="{id}-files" onclick={() => (open = !open)}>
        {open ? S.downloads.hideFiles : S.downloads.showFiles(job.file_count)}
        <ChevronDown size={15} class="transition-transform {open ? 'rotate-180' : ''}" aria-hidden="true" />
      </button>
    </div>
  </div>
  {#if problem && job.error}
    <div class="mt-3">
      <Notice tone="danger" title={problem.title} actions={job.error.code === 'hf_forbidden' ? seeAccess : undefined}>
        <p>{problem.text}</p>
        <p class="mt-1 font-mono text-xs [overflow-wrap:anywhere]">{job.error.message}</p>
      </Notice>
    </div>
  {:else if wait}
    <div class="mt-3"><Notice tone="warn" title={wait.title}><p>{wait.text}</p></Notice></div>
  {/if}
  <div id="{id}-files" hidden={!open} class="mt-3 border-t border-line pt-1">
    {#if open}
      <p class="pt-2 font-mono text-xs text-ink-3 [overflow-wrap:anywhere]">{job.destination}</p>
      <JobFiles {job} compact={10} />
    {/if}
  </div>
</article>
