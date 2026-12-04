<script lang="ts">
  import type { PreviewColumn } from '../api/types';
  import { bytes } from '../format';
  import { family, FAMILY_TONE, sizes } from '../preview';
  import { S } from '../strings';
  import ColumnType from './ColumnType.svelte';

  // The columns of a Parquet file: types, nulls, sizes and codecs.
  let { columns, rows }: { columns: PreviewColumn[]; rows: number } = $props();

  const total = $derived(sizes(columns));
  const share = (nulls: number) => {
    if (!rows || !nulls) return '';
    const value = (nulls / rows) * 100;
    return value < 0.1 ? '<0.1%' : `${value < 10 ? value.toFixed(1) : value.toFixed(0)}%`;
  };
  const dash = S.preview.unknown;
</script>

<div class="card overflow-x-auto" data-testid="schema">
  <table class="w-full min-w-[56rem] text-sm">
    <thead class="bg-sunk text-left text-xs text-ink-2">
      <tr class="border-b border-line-strong">
        <th scope="col" class="w-12 px-3 py-2.5 text-right font-semibold"><span aria-hidden="true">#</span><span class="sr-only">{S.preview.rowNumber}</span></th>
        <th scope="col" class="px-3 py-2.5 font-semibold">{S.preview.column}</th>
        <th scope="col" class="px-3 py-2.5 font-semibold">{S.preview.type}</th>
        <th scope="col" class="px-3 py-2.5 font-semibold">{S.preview.physical}</th>
        <th scope="col" class="px-3 py-2.5 font-semibold">{S.preview.logical}</th>
        <th scope="col" class="px-3 py-2.5 font-semibold">{S.preview.nullable}</th>
        <th scope="col" class="px-3 py-2.5 text-right font-semibold">{S.preview.nulls}</th>
        <th scope="col" class="px-3 py-2.5 text-right font-semibold">{S.preview.onDisk}</th>
        <th scope="col" class="px-3 py-2.5 text-right font-semibold">{S.preview.uncompressed}</th>
        <th scope="col" class="px-3 py-2.5 font-semibold">{S.preview.codec}</th>
      </tr>
    </thead>
    <tbody class="divide-y divide-line">
      {#each columns as column, i}
        <tr class="hover:bg-sunk">
          <td class="nums px-3 py-2 text-right font-mono text-xs text-ink-3">{i + 1}</td>
          <th scope="row" class="px-3 py-2 text-left font-normal">
            <span class="flex min-w-0 items-center gap-2"><ColumnType type={column.type} /><span class="font-mono text-[0.8125rem] font-medium whitespace-nowrap">{column.name}</span></span>
          </th>
          <td class="min-w-[9rem] max-w-[22rem] px-3 py-2 font-mono text-xs [overflow-wrap:anywhere] {FAMILY_TONE[family(column.type)]}">{column.type}</td>
          <td class="px-3 py-2 font-mono text-xs text-ink-2">{column.physical ?? dash}</td>
          <td class="px-3 py-2 font-mono text-xs text-ink-2">{column.logical ?? dash}</td>
          <td class="px-3 py-2 text-ink-2">{column.nullable ? S.preview.yes : S.preview.no}</td>
          <td class="nums px-3 py-2 text-right whitespace-nowrap">
            {#if column.null_count == null}<span class="text-ink-3">{dash}</span>
            {:else}{column.null_count.toLocaleString('en')}{#if share(column.null_count)}<span class="ml-1.5 text-xs text-ink-3">{share(column.null_count)}</span>{/if}{/if}
          </td>
          <td class="nums px-3 py-2 text-right whitespace-nowrap">{bytes(column.compressed_bytes)}</td>
          <td class="nums px-3 py-2 text-right whitespace-nowrap text-ink-2">{bytes(column.uncompressed_bytes)}</td>
          <td class="px-3 py-2 font-mono text-xs text-ink-2">{column.compression ?? dash}</td>
        </tr>
      {/each}
    </tbody>
    {#if total}
      <tfoot class="border-t border-line-strong bg-sunk">
        <tr>
          <td></td>
          <th scope="row" colspan="6" class="px-3 py-2 text-left text-xs font-semibold text-ink-2">{S.preview.columns}: {columns.length}</th>
          <td class="nums px-3 py-2 text-right font-semibold whitespace-nowrap">{bytes(total.disk)}</td>
          <td class="nums px-3 py-2 text-right whitespace-nowrap text-ink-2">{bytes(total.full)}</td>
          <td class="nums px-3 py-2 font-mono text-xs text-ink-2">{S.preview.ratio(total.full / total.disk)}</td>
        </tr>
      </tfoot>
    {/if}
  </table>
</div>
