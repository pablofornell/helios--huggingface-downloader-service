<script lang="ts">
  import Pause from '@lucide/svelte/icons/pause';
  import Play from '@lucide/svelte/icons/play';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import { tick, untrack } from 'svelte';
  import { cancelJob, removeJob } from '../actions';
  import type { Job, JobAction } from '../api/types';
  import { jobFocus } from '../jobfocus';
  import { live } from '../state/live.svelte';
  import { repoLabel, S } from '../strings';

  let { job }: { job: Job } = $props();
  const A = S.downloads.actions;
  const name = (action: string) => S.downloads.actionOn(action, repoLabel(job.kind, job.model_id));
  const busy = $derived(live.busy.has(job.id));
  let box: HTMLElement | undefined;

  // A new state brings other buttons, often in another section of the page. Keep the focus with them.
  $effect(() => {
    void job.state;
    const id = untrack(() => job.id);
    untrack(() => void tick().then(() => jobFocus.restore(id, box)));
  });

  $effect(() => {
    const id = untrack(() => job.id);
    return () => jobFocus.gone(id);
  });

  // While a request runs, the buttons stay focusable: a disabled button would lose the focus.
  const act = (action: JobAction) => {
    if (!busy) void live.act(job, action);
  };
  const can = $derived({
    pause: job.state === 'running' || job.state === 'queued',
    resume: job.state === 'paused',
    retry: job.state === 'failed',
    cancel: ['queued', 'running', 'paused'].includes(job.state),
    remove: job.state === 'failed' || job.state === 'cancelled',
  });
</script>

<div bind:this={box} class="flex flex-wrap gap-2" role="group" aria-label={S.downloads.actionsOf(repoLabel(job.kind, job.model_id))} onfocusin={(event) => jobFocus.enter(job.id, event)} onfocusout={(event) => jobFocus.leave(event)}>
  {#if can.pause}
    <button type="button" class="btn btn-sm" aria-disabled={busy} data-action="pause" aria-label={name(A.pause)} onclick={() => act('pause')}><Pause size={15} aria-hidden="true" />{A.pause}</button>
  {/if}
  {#if can.resume}
    <button type="button" class="btn btn-sm" aria-disabled={busy} data-action="resume" aria-label={name(A.resume)} onclick={() => act('resume')}><Play size={15} aria-hidden="true" />{A.resume}</button>
  {/if}
  {#if can.retry}
    <button type="button" class="btn btn-sm btn-primary" aria-disabled={busy} data-action="retry" aria-label={name(A.retry)} onclick={() => act('retry')}><RotateCcw size={15} aria-hidden="true" />{A.retry}</button>
  {/if}
  {#if can.cancel}
    <button type="button" class="btn btn-sm" aria-disabled={busy} data-action="cancel" aria-label={name(A.cancel)} onclick={() => { if (!busy) void cancelJob(job); }}><X size={15} aria-hidden="true" />{A.cancel}</button>
  {/if}
  {#if can.remove}
    <button type="button" class="btn btn-sm" aria-disabled={busy} data-action="remove" aria-label={name(A.remove)} onclick={() => { if (!busy) void removeJob(job); }}><Trash2 size={15} aria-hidden="true" />{A.remove}</button>
  {/if}
</div>
