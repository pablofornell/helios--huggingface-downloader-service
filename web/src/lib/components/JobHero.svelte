<script lang="ts">
  import type { Job } from '../api/types';
  import { bytes, duration, fraction, percent, shortCommit, speed } from '../format';
  import { href } from '../state/router.svelte';
  import { repoLabel, S } from '../strings';
  import JobActions from './JobActions.svelte';
  import JobFiles from './JobFiles.svelte';
  import KindTag from './KindTag.svelte';
  import ModelName from './ModelName.svelte';
  import Notice from './Notice.svelte';
  import SunArc from './SunArc.svelte';

  let { job }: { job: Job } = $props();

  const value = $derived(fraction(job.done_bytes, job.total_bytes));
  const pct = $derived(percent(job.done_bytes, job.total_bytes));
  const eta = $derived(duration(job.eta_seconds));
  const wait = $derived(job.wait_reason ? S.wait[job.wait_reason] : null);
  const line = $derived(wait ? wait.title : eta ? S.downloads.etaLeft(eta) : S.downloads.etaUnknown);
</script>

<article id="job-{job.id}" tabindex="-1" class="card overflow-hidden" data-testid="job-hero" aria-label={repoLabel(job.kind, job.model_id)}>
  <div class="grid items-center gap-x-8 gap-y-5 p-5 md:grid-cols-[17.5rem_minmax(0,1fr)] md:p-6">
    <SunArc {value} active={!wait} label={S.downloads.progressOf(repoLabel(job.kind, job.model_id))} valueText="{pct}%, {line}">
      <span class="nums text-5xl leading-none font-semibold tracking-tight">{pct}<span class="text-2xl font-medium text-ink-3">%</span></span>
      <span class="nums mt-1.5 text-sm text-ink-2">{line}</span>
    </SunArc>

    <div class="min-w-0">
      <h3 class="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-lg leading-snug [overflow-wrap:anywhere]">
        <a class="min-w-0 rounded hover:underline" href={href.repo(job.kind, job.model_id, job.revision)}><ModelName id={job.model_id} /></a><KindTag kind={job.kind} class="min-h-5.5! text-xs!" />
      </h3>
      <p class="mt-1 text-sm text-ink-3 [overflow-wrap:anywhere]">
        <span class="font-mono text-xs">{job.revision}@{shortCommit(job.commit)}</span><span class="mx-1.5">{S.downloads.to}</span><span class="font-mono text-xs">{job.destination}</span>
      </p>
      <dl class="mt-4 grid grid-cols-2 gap-x-6 gap-y-3 sm:grid-cols-4">
        <div><dt class="eyebrow">{S.downloads.speed}</dt><dd class="nums text-lg font-semibold whitespace-nowrap">{wait ? '–' : speed(job.speed_bps)}</dd></div>
        <div><dt class="eyebrow">{S.downloads.eta}</dt><dd class="nums text-lg font-semibold whitespace-nowrap">{wait ? '–' : (eta ?? '–')}</dd></div>
        <div><dt class="eyebrow">{S.downloads.downloaded}</dt><dd class="nums text-lg font-semibold whitespace-nowrap">{bytes(job.done_bytes)} <span class="block text-sm font-normal text-ink-3">{S.downloads.ofTotal('', bytes(job.total_bytes)).trim()}</span></dd></div>
        <div><dt class="eyebrow">{S.downloads.files}</dt><dd class="nums text-lg font-semibold whitespace-nowrap">{job.files_done.toLocaleString('en')} <span class="block text-sm font-normal text-ink-3">{S.downloads.ofTotal('', job.file_count.toLocaleString('en')).trim()}</span></dd></div>
      </dl>
      <div class="mt-4"><JobActions {job} /></div>
    </div>
  </div>
  {#if wait}
    <div class="px-5 pb-5 md:px-6"><Notice tone="warn" title={wait.title}><p>{wait.text}</p></Notice></div>
  {/if}
  <div class="border-t border-line bg-sunk px-5 py-2 md:px-6"><JobFiles {job} /></div>
</article>
