<script lang="ts">
  import ArrowDownToLine from '@lucide/svelte/icons/arrow-down-to-line';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Heart from '@lucide/svelte/icons/heart';
  import Lock from '@lucide/svelte/icons/lock';
  import type { ModelSummary } from '../api/types';
  import { rowsOf, tagValues } from '../datasets';
  import { count, fullDate, percent, relative } from '../format';
  import { repoKey } from '../modelref';
  import { live } from '../state/live.svelte';
  import { href } from '../state/router.svelte';
  import { S } from '../strings';
  import FormatTag from './FormatTag.svelte';
  import ModelName from './ModelName.svelte';
  import RayDial from './RayDial.svelte';
  import TaskTag from './TaskTag.svelte';

  let { model }: { model: ModelSummary } = $props();

  const FORMATS = ['gguf', 'safetensors', 'onnx', 'mlx', 'pytorch'];
  const dataset = $derived(model.kind === 'dataset');
  const task = $derived(dataset ? (tagValues(model.tags, 'task_categories')[0] ?? null) : model.pipeline_tag);
  const format = $derived(dataset ? (tagValues(model.tags, 'format')[0] ?? null) : (FORMATS.find((tag) => model.tags.includes(tag) || model.library_name === tag) ?? null));
  const rows = $derived(dataset ? rowsOf(model.tags) : null);
  const mine = $derived(live.byRepo.get(repoKey(model.kind, model.id)));
  const active = $derived(mine?.active ?? null);
  const badge = $derived.by(() => {
    if (!active) return null;
    switch (active.state) {
      case 'running':
        return S.model.badgeActive(percent(active.done_bytes, active.total_bytes));
      case 'queued':
        return S.model.badgeQueued;
      case 'paused':
        return S.model.badgePaused;
      default:
        return S.model.badgeFailed;
    }
  });
</script>

<article class="card model-card relative flex h-full flex-col gap-2.5 px-4 py-3">
  <div class="flex items-start gap-2">
    <h3 class="line-clamp-2 min-w-0 flex-1 text-[0.95rem] leading-snug [overflow-wrap:anywhere]">
      <a class="stretch" href={href.repo(model.kind, model.id)}><ModelName id={model.id} /></a>
    </h3>
    {#if model.gated || model.private}
      <span class="mt-0.5 inline-flex shrink-0 items-center gap-1 text-xs text-ink-3">
        <Lock size={13} aria-hidden="true" />{model.gated ? S.model.gated : S.model.private}
      </span>
    {/if}
  </div>
  <div class="mt-auto flex flex-wrap items-center gap-x-3.5 gap-y-1 text-sm text-ink-2">
    {#if task}<TaskTag tag={task} bare />{/if}
    {#if format}<FormatTag tag={format} bare />{/if}
    {#if rows}<span class="nums">{S.model.rowCount(rows)}</span>{/if}
    {#if badge && active}
      <span class="nums inline-flex items-center gap-1.5 font-semibold {active.state === 'failed' ? 'text-danger' : 'text-sun-ink'}">
        <RayDial size={18} value={active.done_bytes / Math.max(1, active.total_bytes)} tone={active.state === 'failed' ? 'danger' : active.state === 'paused' ? 'muted' : 'sun'} />{badge}
      </span>
    {:else if mine?.done}
      <span class="inline-flex items-center gap-1 font-semibold text-ok"><CircleCheck size={15} aria-hidden="true" />{S.model.badgeInLibrary}</span>
    {/if}
  </div>
  <div class="nums flex items-center gap-x-3.5 text-sm text-ink-3">
    <span title={fullDate(model.last_modified)}>{relative(model.last_modified)}</span>
    <span class="ml-auto inline-flex items-center gap-1"><ArrowDownToLine size={14} aria-hidden="true" /><span class="sr-only">{S.model.downloads}: </span>{count(model.downloads)}</span>
    <span class="inline-flex items-center gap-1"><Heart size={14} aria-hidden="true" /><span class="sr-only">{S.model.likes}: </span>{count(model.likes)}</span>
  </div>
</article>

<style>
  .model-card {
    transition:
      border-color 120ms,
      background-color 120ms;
  }
  .model-card:hover {
    border-color: var(--sun-strong);
    background: color-mix(in oklab, var(--sun-soft) 45%, var(--surface));
  }
  .model-card:focus-within:has(:focus-visible) {
    outline: 2px solid var(--sun-strong);
    outline-offset: 2px;
  }
  /* The whole card is one link with one tab stop. */
  .stretch::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: inherit;
  }
  .stretch:focus-visible {
    outline: none;
  }
</style>
