<script lang="ts">
  import Pause from '@lucide/svelte/icons/pause';
  import Play from '@lucide/svelte/icons/play';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import { cancelJob, removeJob } from '../actions';
  import type { Job } from '../api/types';
  import { live } from '../state/live.svelte';
  import { S } from '../strings';

  let { job }: { job: Job } = $props();
  const A = S.downloads.actions;
  const name = (action: string) => S.downloads.actionOn(action, job.model_id);
  const busy = $derived(live.busy.has(job.id));
  const can = $derived({
    pause: job.state === 'running' || job.state === 'queued',
    resume: job.state === 'paused',
    retry: job.state === 'failed',
    cancel: ['queued', 'running', 'paused'].includes(job.state),
    remove: job.state === 'failed' || job.state === 'cancelled',
  });
</script>

<div class="flex flex-wrap gap-2">
  {#if can.pause}
    <button type="button" class="btn btn-sm" disabled={busy} aria-label={name(A.pause)} onclick={() => live.act(job, 'pause')}><Pause size={15} aria-hidden="true" />{A.pause}</button>
  {/if}
  {#if can.resume}
    <button type="button" class="btn btn-sm" disabled={busy} aria-label={name(A.resume)} onclick={() => live.act(job, 'resume')}><Play size={15} aria-hidden="true" />{A.resume}</button>
  {/if}
  {#if can.retry}
    <button type="button" class="btn btn-sm btn-primary" disabled={busy} aria-label={name(A.retry)} onclick={() => live.act(job, 'retry')}><RotateCcw size={15} aria-hidden="true" />{A.retry}</button>
  {/if}
  {#if can.cancel}
    <button type="button" class="btn btn-sm" disabled={busy} aria-label={name(A.cancel)} onclick={() => cancelJob(job)}><X size={15} aria-hidden="true" />{A.cancel}</button>
  {/if}
  {#if can.remove}
    <button type="button" class="btn btn-sm" disabled={busy} aria-label={name(A.remove)} onclick={() => removeJob(job)}><Trash2 size={15} aria-hidden="true" />{A.remove}</button>
  {/if}
</div>
