<script lang="ts">
  import { tick } from 'svelte';
  import type { SvelteMap } from 'svelte/reactivity';
  import type { Cell, PreviewColumn } from '../api/types';
  import { defaultWidth, family, MAX_WIDTH, MIN_WIDTH } from '../preview';
  import { S } from '../strings';
  import CellValue from './CellValue.svelte';
  import ColumnType from './ColumnType.svelte';

  // The rows of one page. One cell is in the tab order (roving tabindex); arrow keys move it.
  let {
    columns,
    rows,
    offset,
    total,
    label,
    busy = false,
    inspecting = false,
    widths,
    active = $bindable(),
    oninspect,
    onpage,
  }: {
    columns: PreviewColumn[];
    rows: Cell[][];
    /** Row number of the first row, from 0. */
    offset: number;
    total: number;
    label: string;
    busy?: boolean;
    /** The inspector shows the active cell: mark it also when the grid has no focus. */
    inspecting?: boolean;
    /** By column name. A Map, because names like `constructor` must not find inherited values. */
    widths: SvelteMap<string, number>;
    active: { row: number; col: number };
    oninspect: () => void;
    onpage: (step: 1 | -1) => void;
  } = $props();

  let scroller = $state<HTMLDivElement>();
  let table = $state<HTMLTableElement>();
  let resizing = $state<string | null>(null);

  const kinds = $derived(columns.map((column) => family(column.type)));
  const widthOf = (column: PreviewColumn): number => widths.get(column.name) ?? defaultWidth(column);
  const numberWidth = $derived(Math.max(52, String(offset + rows.length).length * 8 + 30));

  /* Column window. A file can have thousands of columns: only those in view (and a few more) are drawn. */
  const WINDOW_FROM = 40;
  const OVERSCAN = 3;
  let scrollLeft = $state(0);
  let viewWidth = $state(1600);
  /** `lefts[i]`: where column i starts, from the end of the row numbers. `lefts[n]` is the width of all. */
  const lefts = $derived.by(() => {
    const out = new Float64Array(columns.length + 1);
    columns.forEach((column, i) => (out[i + 1] = out[i]! + widthOf(column)));
    return out;
  });
  const tableWidth = $derived(numberWidth + lefts[columns.length]!);
  /** The last column that starts at or before x. */
  function columnAt(x: number): number {
    let low = 0;
    let high = columns.length - 1;
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if (lefts[mid]! <= x) low = mid;
      else high = mid - 1;
    }
    return low;
  }
  const span = $derived.by(() => {
    const n = columns.length;
    if (n <= WINDOW_FROM) return { first: 0, last: n - 1 };
    const first = Math.max(0, columnAt(scrollLeft) - OVERSCAN);
    const last = Math.min(n - 1, columnAt(scrollLeft + viewWidth) + OVERSCAN);
    return { first, last };
  });
  const shown = $derived(columns.slice(span.first, span.last + 1).map((column, i) => ({ column, c: span.first + i })));
  const padLeft = $derived(lefts[span.first] ?? 0);
  const padRight = $derived(lefts[columns.length]! - (lefts[span.last + 1] ?? 0));
  /** The cell in the tab order: the active one, or the first drawn one of its row. */
  const tabCol = $derived(active.col >= span.first && active.col <= span.last ? active.col : span.first);

  let frame = 0;
  function onscroll() {
    if (columns.length <= WINDOW_FROM || frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (scroller) scrollLeft = scroller.scrollLeft;
    });
  }
  $effect(() => {
    if (!scroller) return;
    const box = scroller;
    const observer = new ResizeObserver(() => (viewWidth = Math.max(0, box.clientWidth - numberWidth)));
    observer.observe(box);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      frame = 0;
    };
  });
  const helpId = `grid-help-${Math.random().toString(36).slice(2, 8)}`;

  // A new page starts at its top. A new set of columns also starts at the left.
  let seenColumns = '';
  let seenOffset = -1;
  $effect(() => {
    const names = columns.map((column) => column.name).join('\u0000');
    if (!scroller) return;
    if (names !== seenColumns) {
      scroller.scrollTo({ top: 0, left: 0 });
      scrollLeft = 0;
    }
    else if (offset !== seenOffset) scroller.scrollTop = 0;
    seenColumns = names;
    seenOffset = offset;
  });

  /** Scrolls so that the column is drawn and in view. */
  function reveal(col: number): void {
    if (!scroller || columns.length <= WINDOW_FROM) return;
    const view = scroller.clientWidth - numberWidth;
    const left = lefts[col]!;
    const right = lefts[col + 1]!;
    if (left < scroller.scrollLeft) scroller.scrollLeft = left;
    else if (right > scroller.scrollLeft + view) scroller.scrollLeft = Math.min(left, right - view);
    scrollLeft = scroller.scrollLeft;
  }

  /** Moves the focus to the active cell and brings it into view. */
  export async function focusActive(): Promise<void> {
    reveal(active.col);
    await tick();
    const cell = table?.querySelector<HTMLElement>(`[data-cell="${active.row}:${active.col}"]`);
    if (!cell) return;
    cell.focus({ preventScroll: true });
    cell.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }

  function move(row: number, col: number): void {
    active = {
      row: Math.max(0, Math.min(rows.length - 1, row)),
      col: Math.max(0, Math.min(columns.length - 1, col)),
    };
    void focusActive();
  }

  /** Tab can land on another cell than the active one. That cell becomes the active one. */
  function onfocusin(event: FocusEvent): void {
    const cell = (event.target as HTMLElement).closest<HTMLElement>('[data-cell]');
    if (!cell) return;
    const [row = 0, col = 0] = cell.dataset.cell!.split(':').map(Number);
    if (row !== active.row || col !== active.col) active = { row, col };
  }

  function onkeydown(event: KeyboardEvent): void {
    if (!(event.target as HTMLElement).closest('[data-cell]')) return;
    const { row, col } = active;
    const ctrl = event.ctrlKey || event.metaKey;
    switch (event.key) {
      case 'ArrowUp':
        move(row - 1, col);
        break;
      case 'ArrowDown':
        move(row + 1, col);
        break;
      case 'ArrowLeft':
        move(row, col - 1);
        break;
      case 'ArrowRight':
        move(row, col + 1);
        break;
      case 'Home':
        move(ctrl ? 0 : row, 0);
        break;
      case 'End':
        move(ctrl ? rows.length - 1 : row, columns.length - 1);
        break;
      case 'PageDown':
        onpage(1);
        break;
      case 'PageUp':
        onpage(-1);
        break;
      case 'Enter':
      case ' ':
      case 'F2':
        oninspect();
        break;
      default:
        return;
    }
    event.preventDefault();
  }

  function onclick(event: MouseEvent): void {
    const cell = (event.target as HTMLElement).closest<HTMLElement>('[data-cell]');
    if (!cell) return;
    const [row = 0, col = 0] = cell.dataset.cell!.split(':').map(Number);
    active = { row, col };
    cell.focus({ preventScroll: true });
    oninspect();
  }

  function startResize(event: PointerEvent, column: PreviewColumn): void {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    const start = event.clientX;
    const from = widthOf(column);
    resizing = column.name;
    const onmove = (next: PointerEvent) => {
      widths.set(column.name, Math.round(Math.max(MIN_WIDTH, Math.min(MAX_WIDTH, from + next.clientX - start))));
    };
    const stop = () => {
      resizing = null;
      handle.removeEventListener('pointermove', onmove);
      handle.removeEventListener('pointerup', stop);
      handle.removeEventListener('pointercancel', stop);
    };
    handle.addEventListener('pointermove', onmove);
    handle.addEventListener('pointerup', stop);
    handle.addEventListener('pointercancel', stop);
  }

  function resetWidth(column: PreviewColumn): void {
    widths.delete(column.name);
  }
</script>

<div class="relative">
  {#if busy}<div class="progress" aria-hidden="true"><span></span></div>{/if}
  <div bind:this={scroller} class="scroller h-[clamp(17rem,calc(100dvh-24.5rem),46rem)] overflow-auto" class:resizing style:scroll-padding-left="{numberWidth}px" {onscroll}>
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <table
      bind:this={table}
      role="grid"
      aria-label={label}
      aria-describedby={helpId}
      aria-rowcount={total + 1}
      aria-colcount={columns.length + 1}
      aria-readonly="true"
      aria-busy={busy}
      style:width="{tableWidth}px"
      {onkeydown}
      {onclick}
      {onfocusin}
      data-testid="data-grid"
    >
      <colgroup>
        <col style:width="{numberWidth}px" />
        {#if padLeft}<col style:width="{padLeft}px" />{/if}
        {#each shown as { column, c } (c)}<col style:width="{widthOf(column)}px" />{/each}
        {#if padRight}<col style:width="{padRight}px" />{/if}
      </colgroup>
      <thead>
        <tr aria-rowindex={1}>
          <th role="columnheader" aria-colindex={1} class="corner"><span aria-hidden="true">#</span><span class="sr-only">{S.preview.rowNumber}</span></th>
          {#if padLeft}<th class="pad" aria-hidden="true"></th>{/if}
          {#each shown as { column, c } (c)}
            <th role="columnheader" aria-colindex={c + 2} class:num={kinds[c] === 'number'} title="{column.name} · {column.type}">
              <span class="head">
                <span class="flex min-w-0 items-center gap-1.5">
                  <ColumnType type={column.type} />
                  <span class="truncate text-sm font-semibold text-ink">{column.name}</span>
                </span>
                <span class="block truncate font-mono text-2xs font-normal text-ink-3">{column.type}</span>
              </span>
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <span
                class="resize"
                class:on={resizing === column.name}
                aria-hidden="true"
                title={S.preview.resize(column.name)}
                onpointerdown={(event) => startResize(event, column)}
                ondblclick={() => resetWidth(column)}
              ></span>
            </th>
          {/each}
          {#if padRight}<th class="pad" aria-hidden="true"></th>{/if}
        </tr>
      </thead>
      <tbody class:dim={busy}>
        {#each rows as row, r}
          <tr aria-rowindex={offset + r + 2} class:current={inspecting && r === active.row}>
            <th role="rowheader" scope="row" aria-colindex={1} class="rownum nums">{offset + r + 1}</th>
            {#if padLeft}<td class="pad" aria-hidden="true"></td>{/if}
            {#each shown as { c } (c)}
              <td
                role="gridcell"
                aria-colindex={c + 2}
                data-cell="{r}:{c}"
                tabindex={r === active.row && c === tabCol ? 0 : -1}
                class:num={kinds[c] === 'number'}
                class:inspected={inspecting && r === active.row && c === active.col}
              ><span class="cell"><CellValue cell={row[c] ?? null} kind={kinds[c]!} /></span></td>
            {/each}
            {#if padRight}<td class="pad" aria-hidden="true"></td>{/if}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  <p id={helpId} class="sr-only">{S.preview.gridHelp}</p>
</div>

<style>
  .scroller {
    position: relative;
    scroll-padding-top: 3.25rem;
  }
  .scroller.resizing {
    cursor: col-resize;
    user-select: none;
  }
  table {
    table-layout: fixed;
    border-collapse: separate;
    border-spacing: 0;
    font-size: 0.875rem;
    line-height: 1.25rem;
  }
  th,
  td {
    height: 2.25rem;
    padding: 0 0.75rem;
    overflow: hidden;
    border-right: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
    text-align: left;
    white-space: nowrap;
    vertical-align: middle;
  }
  thead th {
    position: sticky;
    top: 0;
    z-index: 2;
    height: 3.25rem;
    padding-block: 0.375rem;
    border-bottom-color: var(--line-strong);
    background: var(--sunk);
    font-weight: 600;
  }
  thead th.num .head {
    align-items: flex-end;
  }
  .head {
    display: flex;
    flex-direction: column;
    gap: 0.125rem;
    min-width: 0;
  }
  .corner {
    left: 0;
    z-index: 3 !important;
    color: var(--ink-3);
    font-family: var(--font-mono);
    font-size: 0.75rem;
    font-weight: 400;
    text-align: right;
  }
  .pad {
    padding: 0;
    border-right: 0;
  }
  .rownum {
    position: sticky;
    left: 0;
    z-index: 1;
    padding-inline: 0.5rem 0.625rem;
    background: var(--sunk);
    color: var(--ink-3);
    font-family: var(--font-mono);
    font-size: 0.75rem;
    font-weight: 400;
    text-align: right;
  }
  .corner,
  .rownum {
    border-right-color: var(--line-strong);
  }
  tbody tr:hover td {
    background: color-mix(in oklab, var(--raised) 55%, var(--surface));
  }
  tbody tr:hover .rownum {
    background: var(--raised);
  }
  tr.current .rownum {
    background: var(--sun-soft);
    color: var(--sun-ink);
    box-shadow: inset 3px 0 0 var(--sun-strong);
  }
  td {
    cursor: default;
  }
  td.num {
    text-align: right;
  }
  .cell {
    display: flex;
    align-items: center;
    gap: 0.375rem;
    min-width: 0;
  }
  td.num .cell {
    justify-content: flex-end;
  }
  .cell > :global(*) {
    min-width: 0;
  }
  td.inspected,
  tbody tr:hover td.inspected {
    background: var(--sun-soft);
  }
  td:focus,
  td:focus-visible {
    outline: 2px solid var(--sun-strong);
    outline-offset: -2px;
  }
  tbody {
    transition: opacity 150ms ease 150ms;
  }
  tbody.dim {
    opacity: 0.45;
  }

  .resize {
    position: absolute;
    top: 0;
    right: -1px;
    bottom: 0;
    width: 0.625rem;
    cursor: col-resize;
    touch-action: none;
  }
  .resize::after {
    content: '';
    position: absolute;
    top: 25%;
    bottom: 25%;
    right: 3px;
    width: 2px;
    border-radius: 2px;
    background: transparent;
    transition: background-color 120ms;
  }
  th:hover .resize::after {
    background: var(--line-strong);
  }
  .resize:hover::after,
  .resize.on::after {
    top: 0;
    bottom: 0;
    background: var(--sun-strong);
  }

  .progress {
    position: absolute;
    inset: 0 0 auto;
    z-index: 5;
    height: 2px;
    overflow: hidden;
    background: color-mix(in oklab, var(--sun-strong) 18%, transparent);
  }
  .progress span {
    position: absolute;
    inset: 0 auto 0 0;
    width: 40%;
    background: var(--sun-strong);
    animation: slide 1.1s ease-in-out infinite;
  }
  @keyframes slide {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(250%);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .progress span {
      width: 100%;
      animation: none;
      opacity: 0.7;
    }
  }
</style>
