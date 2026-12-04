<script lang="ts">
  import AudioLines from '@lucide/svelte/icons/audio-lines';
  import Binary from '@lucide/svelte/icons/binary';
  import Check from '@lucide/svelte/icons/check';
  import Image from '@lucide/svelte/icons/image';
  import Minus from '@lucide/svelte/icons/minus';
  import X from '@lucide/svelte/icons/x';
  import type { Cell, PreviewColumn } from '../api/types';
  import { bytes } from '../format';
  import { copyText, family, isAudio, isBytes, isImage, isList, isText, itemCount, mimeLabel, OMITTED, pretty } from '../preview';
  import { S } from '../strings';
  import ColumnType from './ColumnType.svelte';
  import CopyButton from './CopyButton.svelte';

  // The whole value of one cell: in a side panel on wide screens, in a dialog on small ones.
  let {
    column,
    cell,
    row,
    headingId,
    onclose,
  }: { column: PreviewColumn; cell: Cell; row: number; headingId: string; onclose: () => void } = $props();

  const kind = $derived(family(column.type));
  const items = $derived(itemCount(cell));
  const nested = $derived(cell !== null && typeof cell === 'object' && !isText(cell) && !isBytes(cell));
  const length = $derived(typeof cell === 'string' && cell !== OMITTED ? cell.length : isText(cell) ? cell.length : null);
</script>

<div class="flex items-start gap-2 border-b border-line px-4 py-3">
  <div class="min-w-0 flex-1">
    <p class="eyebrow">{S.preview.inspector}</p>
    <h2 id={headingId} class="mt-0.5 font-mono text-sm font-medium [overflow-wrap:anywhere]">{column.name}</h2>
    <p class="nums mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-ink-2">
      <span>{S.preview.rowNumber} {row.toLocaleString('en')}</span>
      <span aria-hidden="true" class="text-ink-3">·</span>
      <ColumnType type={column.type} label />
      {#if length !== null}<span aria-hidden="true" class="text-ink-3">·</span><span>{S.preview.chars(length)}</span>{/if}
      {#if items !== null}<span aria-hidden="true" class="text-ink-3">·</span><span>{S.preview.items(items)}</span>{/if}
    </p>
  </div>
  <button type="button" class="btn btn-ghost btn-icon btn-sm -mt-0.5 -mr-2" aria-label={S.preview.close} title={S.preview.close} onclick={onclose}><X size={17} aria-hidden="true" /></button>
</div>

<div class="min-h-0 flex-1 overflow-auto px-4 py-3" data-testid="inspector-value">
  {#if cell === OMITTED}
    <p class="text-sm text-ink-2">{S.preview.omitted}</p>
  {:else if cell === null}
    <span class="inline-flex h-6 items-center rounded-full border border-dashed border-line-strong px-2 font-mono text-xs text-ink-3 italic">{S.preview.null}</span>
  {:else if typeof cell === 'boolean'}
    <span class="inline-flex items-center gap-1.5 font-mono">
      {#if cell}<Check size={16} class="text-ok" aria-hidden="true" />{:else}<Minus size={16} class="text-ink-3" aria-hidden="true" />{/if}{cell ? S.preview.true : S.preview.false}
    </span>
  {:else if typeof cell === 'number' || (typeof cell === 'string' && (kind === 'number' || kind === 'time'))}
    <p class="nums font-mono text-base [overflow-wrap:anywhere]">{cell}</p>
  {:else if typeof cell === 'string'}
    <p class="text-sm leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]">{cell}</p>
  {:else if isText(cell)}
    <p class="text-sm leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]">{cell.$text}<span class="text-ink-3">…</span></p>
  {:else if isBytes(cell)}
    <p class="flex items-start gap-2 text-sm text-ink-2">
      {#if isImage(cell)}<Image size={18} class="mt-0.5 shrink-0 text-tag-vision" aria-hidden="true" />{:else if isAudio(cell)}<AudioLines size={18} class="mt-0.5 shrink-0 text-tag-audio" aria-hidden="true" />{:else}<Binary size={18} class="mt-0.5 shrink-0 text-ink-3" aria-hidden="true" />{/if}
      <span>{S.preview.binaryText(mimeLabel(cell.mime) ?? S.preview.binary, bytes(cell.$bytes))}</span>
    </p>
    {#if cell.mime}<p class="mt-2 font-mono text-xs text-ink-3">{cell.mime}</p>{/if}
  {:else if nested}
    <pre class="font-mono text-xs leading-5 whitespace-pre-wrap text-ink-2 [overflow-wrap:anywhere]">{pretty(cell, S.preview.binary)}</pre>
  {/if}
</div>

{#if isText(cell) || isList(cell)}
  <p class="nums border-t border-line bg-sun-soft px-4 py-2 text-xs text-ink-2" role="note">
    {isText(cell) ? S.preview.textCut(cell.$text.length, cell.length) : isList(cell) ? S.preview.listCut(cell.$list.length, cell.length) : ''}
  </p>
{/if}

{#if !isBytes(cell)}
  <div class="flex justify-end border-t border-line px-2 py-1.5">
    <CopyButton text={copyText(cell, S.preview.binary)} label={S.common.copyOf(S.preview.copyValue)} visible={S.common.copyOf(S.preview.copyValue)} />
  </div>
{/if}
