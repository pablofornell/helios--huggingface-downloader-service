<script lang="ts">
  import AudioLines from '@lucide/svelte/icons/audio-lines';
  import Binary from '@lucide/svelte/icons/binary';
  import Check from '@lucide/svelte/icons/check';
  import Image from '@lucide/svelte/icons/image';
  import Minus from '@lucide/svelte/icons/minus';
  import type { Cell } from '../api/types';
  import { bytesLabel, isAudio, isBytes, isImage, isList, isText, itemCount, OMITTED, summary, type Family } from '../preview';
  import { S } from '../strings';

  // One cell of the grid, on one line. The inspector shows the whole value.
  let { cell, kind }: { cell: Cell; kind: Family } = $props();

  const quiet = (text: string) => /^(?:-?inf(?:inity)?|nan)$/i.test(text);
</script>

{#if cell === null}
  <span class="null">{S.preview.null}</span>
{:else if typeof cell === 'boolean'}
  <span class="inline-flex items-center gap-1 font-mono text-xs {cell ? 'text-ink' : 'text-ink-3'}">
    {#if cell}<Check size={14} class="shrink-0 text-ok" aria-hidden="true" />{:else}<Minus size={14} class="shrink-0" aria-hidden="true" />{/if}{cell ? S.preview.true : S.preview.false}
  </span>
{:else if typeof cell === 'number'}
  <span class="truncate font-mono text-xs">{cell}</span>
{:else if typeof cell === 'string'}
  {#if cell === OMITTED}
    <span class="text-ink-3" title={S.preview.omitted}>{OMITTED}</span>
  {:else if kind === 'number' || kind === 'time'}
    <span class="truncate font-mono text-xs {quiet(cell) ? 'text-ink-3 italic' : ''}">{cell}</span>
  {:else if cell === ''}
    <span class="font-mono text-xs text-ink-3">""</span>
  {:else}
    <span class="truncate">{cell}</span>
  {/if}
{:else if isText(cell)}
  <span class="min-w-0 truncate">{cell.$text}</span>
  <span class="cut nums" title={S.preview.chars(cell.length)}>{S.preview.chars(cell.length)}</span>
{:else if isBytes(cell)}
  <span class="chip min-h-6! gap-1! px-2! font-mono text-2xs!">
    {#if isImage(cell)}<Image size={13} class="shrink-0 text-tag-vision" aria-hidden="true" />{:else if isAudio(cell)}<AudioLines size={13} class="shrink-0 text-tag-audio" aria-hidden="true" />{:else}<Binary size={13} class="shrink-0 text-ink-3" aria-hidden="true" />{/if}
    <span class="nums truncate">{bytesLabel(cell, S.preview.binary)}</span>
  </span>
{:else}
  {@const items = itemCount(cell)}
  <span class="min-w-0 truncate font-mono text-xs text-ink-2">{summary(cell, S.preview.binary)}</span>
  {#if items !== null && (isList(cell) || items > 3)}<span class="cut nums">{S.preview.items(items)}</span>{/if}
{/if}

<style>
  .null {
    display: inline-flex;
    align-items: center;
    height: 1.25rem;
    padding: 0 0.4rem;
    border: 1px dashed var(--line-strong);
    border-radius: 999px;
    color: var(--ink-3);
    font-family: var(--font-mono);
    font-size: 0.75rem;
    font-style: italic;
    line-height: 1;
  }
  .cut {
    flex-shrink: 0;
    margin-left: auto;
    padding: 0 0.35rem;
    border-radius: 0.25rem;
    background: var(--raised);
    color: var(--ink-3);
    font-size: 0.75rem;
    line-height: 1.125rem;
    white-space: nowrap;
  }
</style>
