<script lang="ts">
  import ChevronLeft from '@lucide/svelte/icons/chevron-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import ChevronsLeft from '@lucide/svelte/icons/chevrons-left';
  import ChevronsRight from '@lucide/svelte/icons/chevrons-right';
  import Columns3 from '@lucide/svelte/icons/columns-3';
  import Table2 from '@lucide/svelte/icons/table-2';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import { tick, untrack } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import { api, ApiError } from '../lib/api/client';
  import type { Preview } from '../lib/api/types';
  import CellInspector from '../lib/components/CellInspector.svelte';
  import DataGrid from '../lib/components/DataGrid.svelte';
  import Dialog from '../lib/components/Dialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import ErrorState from '../lib/components/ErrorState.svelte';
  import FilePicker from '../lib/components/FilePicker.svelte';
  import KindTag from '../lib/components/KindTag.svelte';
  import ModelName from '../lib/components/ModelName.svelte';
  import SchemaTable from '../lib/components/SchemaTable.svelte';
  import { bytes } from '../lib/format';
  import { DEFAULT_PAGE_SIZE, PAGE_SIZES, pageStart, parquetFiles, sizes } from '../lib/preview';
  import { live } from '../lib/state/live.svelte';
  import { href, router } from '../lib/state/router.svelte';
  import { S } from '../lib/strings';

  // The rows and the schema of the Parquet files of one job. The address keeps file, page and view.
  let { job: jobId }: { job: string } = $props();

  /* ------------------------------------------------------------ address */

  type View = 'data' | 'schema';
  const params = $derived(router.route.name === 'data' ? router.route.params : new URLSearchParams());
  const job = $derived(live.jobs.find((one) => one.id === jobId) ?? null);
  const listed = $derived(live.files[jobId]);
  const parquet = $derived(listed ? parquetFiles(listed) : null);
  const known = $derived(new Set(parquet ?? []));
  const file = $derived.by(() => {
    const wanted = params.get('file');
    return wanted && known.has(wanted) ? wanted : (parquet?.[0] ?? null);
  });
  /** Only plain digits that make a safe integer. Anything else (1e21, -5, 2.5) is null. */
  const whole = (text: string | null): number | null => {
    if (!text || !/^\d{1,16}$/.test(text)) return null;
    const value = Number(text);
    return Number.isSafeInteger(value) ? value : null;
  };
  /** The page size that the user chose. */
  const limit = $derived.by(() => {
    const size = whole(params.get('rows'));
    return size !== null && (PAGE_SIZES as readonly number[]).includes(size) ? size : DEFAULT_PAGE_SIZE;
  });
  const offset = $derived(whole(params.get('row')) ?? 0);
  const view = $derived<View>(params.get('view') === 'schema' ? 'schema' : 'data');

  /** Pages do not add history entries: Back leaves the preview. */
  function nav(patch: { file?: string; row?: number; rows?: number; view?: View }) {
    router.replace(
      href.data(jobId, {
        file: patch.file ?? file,
        row: patch.row ?? offset,
        rows: patch.rows ?? limit,
        view: patch.view ?? view,
      }),
    );
  }

  /* -------------------------------------------------------------- files */

  let filesError = $state.raw<ApiError | null>(null);
  let filesAsked = false;

  async function loadFiles() {
    filesError = null;
    try {
      await live.loadFiles(jobId);
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      filesError = error;
    }
  }

  // A finished job keeps its list, so one request is enough.
  $effect(() => {
    if (filesAsked || !live.loaded || !job) return;
    filesAsked = true;
    if (!untrack(() => live.files[jobId])) void loadFiles();
  });

  /* --------------------------------------------------------------- rows */

  let data = $state.raw<Preview | null>(null);
  let error = $state.raw<ApiError | null>(null);
  let pending = $state(false);
  let attempt = $state(0);
  /** Recent pages, so Back and Next between them are at once. */
  const cache = new Map<string, Preview>();
  const CACHE_SIZE = 24;

  let grid = $state<ReturnType<typeof DataGrid>>();
  let active = $state({ row: 0, col: 0 });
  /** By column name. A Map, because a column can be named `constructor` or `__proto__`. */
  const widths = new SvelteMap<string, number>();
  let inspecting = $state(false);
  /** The row (from 0) that gets the focus when its page is here. */
  let focusRow: number | null = null;
  /** The grid had the focus when it asked for another page. */
  let refocus = false;

  /** A wide file keeps its page size: the grid draws only the columns in view. */
  const pageSize = $derived(limit);

  const keyOf = (target: string, from: number, size: number) => `${target}\u0000${from}\u0000${size}`;
  function remember(key: string, page: Preview) {
    cache.delete(key);
    cache.set(key, page);
    if (cache.size > CACHE_SIZE) cache.delete(cache.keys().next().value!);
  }

  $effect(() => {
    const target = file;
    const from = offset;
    const size = pageSize;
    void attempt;
    if (!target) return;
    const control = new AbortController();
    untrack(() => void fetchPage(target, from, size, control.signal));
    // A new choice cancels the request for the old one.
    return () => control.abort();
  });

  async function fetchPage(target: string, from: number, size: number, signal: AbortSignal) {
    const key = keyOf(target, from, size);
    const hit = cache.get(key);
    if (hit) {
      remember(key, hit);
      void show(hit, size);
      return;
    }
    pending = true;
    error = null;
    try {
      const page = await api.preview(jobId, target, from, size, signal);
      remember(key, page);
      if (!signal.aborted) void show(page, size);
    } catch (cause) {
      if (signal.aborted || (cause instanceof DOMException && cause.name === 'AbortError')) return;
      if (!(cause instanceof ApiError)) throw cause;
      error = cause;
      pending = false;
      // Nothing is shown, so nothing may take the focus later.
      focusRow = null;
      refocus = false;
    }
  }

  async function show(page: Preview, size: number) {
    // An old address can point past the end of the file.
    if (page.num_rows > 0 && page.rows.length === 0 && page.offset > 0) {
      nav({ row: pageStart(page.num_rows - 1, size) });
      return;
    }
    const newFile = data?.path !== page.path;
    if (newFile) {
      inspecting = false;
      refocus = false;
    }
    data = page;
    error = null;
    pending = false;
    const last = Math.max(0, page.rows.length - 1);
    const col = Math.min(active.col, Math.max(0, page.columns.length - 1));
    if (focusRow !== null) {
      const target = focusRow;
      if (target >= page.offset && target <= page.offset + last) {
        active = { row: target - page.offset, col };
        focusRow = null;
        refocus = true;
      } else if (page.truncated && target > page.offset + last && target < page.num_rows) {
        // The page stopped early before the row: its page starts at the row itself.
        active = { row: Math.min(active.row, last), col };
        nav({ row: target });
        return;
      } else {
        focusRow = null;
        active = { row: Math.min(active.row, last), col };
      }
    } else {
      active = { row: Math.min(active.row, last), col };
    }
    if (!refocus) return;
    refocus = false;
    await tick();
    grid?.focusActive();
  }

  /** Data of the file that is chosen now. While another file loads, `data` still holds the old one. */
  const facts = $derived(data && data.path === file ? data : null);
  const total = $derived(facts?.num_rows ?? null);
  const step = $derived(data && data.path === file && data.offset === offset && data.rows.length ? data.rows.length : pageSize);
  const canBack = $derived(offset > 0);
  const canOn = $derived(total !== null && offset + step < total);
  const lastStart = $derived(total ? pageStart(total - 1, pageSize) : 0);
  const disk = $derived(facts ? sizes(facts.columns) : null);

  function page(where: 'first' | 'back' | 'on' | 'last') {
    if (where === 'first') nav({ row: 0 });
    else if (where === 'back') nav({ row: Math.max(0, offset - pageSize) });
    else if (where === 'on' && canOn) nav({ row: offset + step });
    else if (where === 'last' && total) nav({ row: lastStart });
  }

  function fromGrid(direction: 1 | -1) {
    if (direction > 0 ? !canOn : !canBack) return;
    refocus = true;
    page(direction > 0 ? 'on' : 'back');
  }

  function chooseFile(path: string) {
    active = { row: 0, col: 0 };
    inspecting = false;
    focusRow = null;
    refocus = false;
    nav({ file: path, row: 0 });
  }

  const fileIndex = $derived(parquet && file ? parquet.indexOf(file) : -1);

  /* ---------------------------------------------------------- go to row */

  let goValue = $state('');
  let goError = $state('');

  function goTo(event: SubmitEvent) {
    event.preventDefault();
    const row = Number(goValue.replace(/[\s,._]/g, ''));
    if (!total || !Number.isInteger(row) || row < 1 || row > total) {
      goError = S.preview.rowInvalid(total ?? 0);
      return;
    }
    goError = '';
    const target = row - 1;
    focusRow = target;
    const start = pageStart(target, pageSize);
    // The page that holds the row is here already (`show` also goes on when it stopped early).
    if (facts && facts.offset === offset && (start === offset || (target >= offset && target < offset + facts.rows.length))) {
      void show(facts, pageSize);
      return;
    }
    nav({ row: start });
  }

  /* ---------------------------------------------------------- inspector */

  const wideQuery = window.matchMedia('(min-width: 64rem)');
  let wide = $state(wideQuery.matches);
  $effect(() => {
    const update = () => (wide = wideQuery.matches);
    wideQuery.addEventListener('change', update);
    return () => wideQuery.removeEventListener('change', update);
  });

  const inspected = $derived.by(() => {
    if (!inspecting || !data || view !== 'data') return null;
    const column = data.columns[active.col];
    const row = data.rows[active.row];
    if (!column || !row) return null;
    return { column, cell: row[active.col] ?? null, row: data.offset + active.row + 1 };
  });

  async function closeInspector() {
    inspecting = false;
    await tick();
    grid?.focusActive();
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape' || !inspecting || !wide) return;
    event.preventDefault();
    void closeInspector();
  }

  /* --------------------------------------------------------------- tabs */

  async function tabKeys(event: KeyboardEvent) {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight' && event.key !== 'Home' && event.key !== 'End') return;
    event.preventDefault();
    const next: View = event.key === 'Home' ? 'data' : event.key === 'End' ? 'schema' : view === 'data' ? 'schema' : 'data';
    nav({ view: next });
    await tick();
    document.getElementById(`tab-${next}`)?.focus();
  }

  const rowsText = $derived(
    data && data.rows.length ? S.preview.rowsOf(data.offset + 1, data.offset + data.rows.length, data.num_rows) : '',
  );
</script>

{#snippet fact(label: string, value: string, title?: string)}
  <div class="flex items-baseline gap-1.5" {title}><dt class="text-ink-3">{label}</dt><dd class="nums font-semibold">{value}</dd></div>
{/snippet}

{#snippet gridSkeleton()}
  <div class="card overflow-hidden" role="status" aria-label={S.preview.loading} data-testid="grid-skeleton">
    <div class="h-[clamp(17rem,calc(100dvh-24.5rem),46rem)] overflow-hidden">
      <div class="flex h-13 items-center gap-4 border-b border-line-strong bg-sunk px-3">
        {#each [1, 2, 3, 4, 5] as i (i)}<div class="skeleton h-4 {i === 1 ? 'w-8' : 'w-32'}"></div>{/each}
      </div>
      <div class="space-y-3 p-3">
        {#each [1, 2, 3, 4, 5, 6, 7, 8] as i (i)}<div class="skeleton h-5"></div>{/each}
      </div>
    </div>
    <div class="h-12 border-t border-line bg-sunk"></div>
  </div>
{/snippet}

<div class="border-b border-line bg-sunk">
  <div class="page pt-5 pb-5">
    <p class="flex items-center gap-1.5 text-sm text-ink-2">
      <a class="inline-flex items-center gap-1 rounded hover:text-ink" href={href.library()}><ChevronLeft size={15} aria-hidden="true" />{S.preview.back}</a>
      <span class="text-ink-3" aria-hidden="true">/</span>
      <span class="inline-flex items-center gap-1.5 text-ink-3"><Table2 size={14} aria-hidden="true" />{S.preview.eyebrow}</span>
    </p>
    <div class="mt-2 flex flex-wrap items-center gap-x-2.5 gap-y-1">
      <h1 tabindex="-1" class="min-w-0 text-xl leading-snug [overflow-wrap:anywhere] sm:text-2xl">
        {#if job}<ModelName id={job.model_id} />{:else if !live.loaded}<span class="sr-only">{S.preview.title}</span><span class="skeleton inline-block h-7 w-64 max-w-full align-middle" aria-hidden="true"></span>{:else}{S.preview.title}{/if}
      </h1>
      {#if job}<KindTag kind={job.kind} />{/if}
    </div>

    {#if parquet?.length && file}
      <div class="relative mt-4 flex max-w-4xl items-start gap-1.5">
        {#key jobId}<FilePicker files={parquet} value={file} onchoose={chooseFile} />{/key}
        {#if parquet.length > 1}
          <button type="button" class="btn btn-icon min-h-10! w-10!" disabled={fileIndex <= 0} aria-label={S.preview.previousFile} title={S.preview.previousFile} onclick={() => chooseFile(parquet[fileIndex - 1]!)}><ChevronLeft size={17} aria-hidden="true" /></button>
          <button type="button" class="btn btn-icon min-h-10! w-10!" disabled={fileIndex >= parquet.length - 1} aria-label={S.preview.nextFile} title={S.preview.nextFile} onclick={() => chooseFile(parquet[fileIndex + 1]!)}><ChevronRight size={17} aria-hidden="true" /></button>
        {/if}
      </div>
      <dl class="mt-3 flex min-h-6 flex-wrap items-baseline gap-x-5 gap-y-1 text-sm empty:hidden" aria-label={S.preview.facts} data-testid="file-facts">
        {#if facts}
          {@render fact(S.preview.rows, facts.num_rows.toLocaleString('en'))}
          {@render fact(S.preview.columns, facts.columns.length.toLocaleString('en'))}
          {@render fact(S.preview.rowGroups, facts.row_groups.toLocaleString('en'))}
          {@render fact(S.preview.size, bytes(facts.size))}
          {#if disk}{@render fact(S.preview.compression, S.preview.ratio(disk.full / disk.disk), S.preview.ratioTitle(bytes(disk.disk), bytes(disk.full)))}{/if}
          {#if facts.created_by}
            <div class="flex min-w-0 items-baseline gap-1.5"><dt class="text-ink-3">{S.preview.createdBy}</dt><dd class="min-w-0 font-mono text-xs text-ink-2 [overflow-wrap:anywhere]">{facts.created_by}</dd></div>
          {/if}
        {:else if !error}
          <div class="flex gap-4 self-center" aria-hidden="true">{#each [1, 2, 3, 4] as i (i)}<div class="skeleton h-4 w-20"></div>{/each}</div>
        {/if}
      </dl>
    {/if}
  </div>
</div>

<div class="page pt-5 pb-16">
  {#if !live.loaded && live.error}
    <div class="card"><ErrorState error={live.error} onretry={() => live.refresh()} /></div>
  {:else if !live.loaded}
    {@render gridSkeleton()}
  {:else if !job}
    <div class="card">
      <EmptyState title={S.preview.missingTitle} text={S.preview.missingText}><a class="btn btn-primary" href={href.library()}>{S.preview.toLibrary}</a></EmptyState>
    </div>
  {:else if !parquet && filesError}
    <div class="card"><ErrorState error={filesError} title={S.preview.filesFailed} onretry={loadFiles} /></div>
  {:else if !parquet}
    {@render gridSkeleton()}
  {:else if parquet.length === 0}
    <div class="card">
      <EmptyState title={S.preview.noParquetTitle} text={S.preview.noParquetText}><a class="btn btn-primary" href={href.library()}>{S.preview.toLibrary}</a></EmptyState>
    </div>
  {:else}
    <p class="sr-only" role="status">{pending ? S.preview.loading : data && data.rows.length ? S.preview.loaded(data.offset + 1, data.offset + data.rows.length, data.num_rows) : ''}</p>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div role="tablist" aria-label={S.preview.views} class="inline-flex rounded-ctl border border-line bg-sunk p-0.5">
        {#each [{ key: 'data' as const, label: S.preview.data, icon: Table2 }, { key: 'schema' as const, label: S.preview.schema, icon: Columns3 }] as tab (tab.key)}
          {@const Icon = tab.icon}
          <button
            type="button"
            role="tab"
            id="tab-{tab.key}"
            aria-selected={view === tab.key}
            aria-controls="preview-panel"
            tabindex={view === tab.key ? 0 : -1}
            class="tab flex h-8 items-center gap-1.5 rounded-md px-3 text-sm font-semibold text-ink-2 hover:text-ink"
            onclick={() => nav({ view: tab.key })}
            onkeydown={tabKeys}
          >
            <Icon size={15} aria-hidden="true" />{tab.label}
            {#if tab.key === 'schema' && facts}<span class="nums rounded-full bg-raised px-1.5 text-2xs text-ink-2">{facts.columns.length}</span>{/if}
          </button>
        {/each}
      </div>
      {#if view === 'data' && data?.rows.length && !inspected && !error}<p class="text-xs text-ink-3 max-lg:hidden">{S.preview.hint}</p>{/if}
    </div>

    <div id="preview-panel" role="tabpanel" aria-labelledby="tab-{view}" class="mt-3">
      {#if error}
        <div class="card"><ErrorState {error} onretry={() => (attempt += 1)} /></div>
      {:else if !data}
        {@render gridSkeleton()}
      {:else if view === 'schema'}
        <div class={pending ? 'opacity-60 transition-opacity delay-150' : ''}><SchemaTable columns={data.columns} rows={data.num_rows} /></div>
      {:else if data.num_rows === 0}
        <div class="card">
          <EmptyState title={S.preview.emptyTitle} text={S.preview.emptyText}><button type="button" class="btn" onclick={() => nav({ view: 'schema' })}>{S.preview.schema}</button></EmptyState>
        </div>
      {:else}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class={['gap-4', inspected && wide && 'grid grid-cols-[minmax(0,1fr)_22rem] xl:grid-cols-[minmax(0,1fr)_26rem]']} {onkeydown}>
          <div class="card min-w-0 overflow-hidden">
            <DataGrid
              bind:this={grid}
              {widths}
              bind:active
              columns={data.columns}
              rows={data.rows}
              offset={data.offset}
              total={data.num_rows}
              label={S.preview.grid(data.path)}
              busy={pending}
              inspecting={Boolean(inspected)}
              oninspect={() => (inspecting = true)}
              onpage={fromGrid}
            />
            <div class="flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-line bg-sunk px-3 py-2">
              <p class="nums mr-auto flex items-center gap-1.5 text-sm text-ink-2" data-testid="row-range">
                {rowsText}
                {#if data.truncated}<span class="inline-flex text-sun-ink" title={S.preview.shortPage}><TriangleAlert size={15} aria-hidden="true" /><span class="sr-only">{S.preview.shortPage}</span></span>{/if}
              </p>
              <label class="flex items-center gap-2 text-sm text-ink-2">
                <span class="max-sm:sr-only">{S.preview.pageSize}</span>
                <select class="input min-h-8! w-auto! py-0! pr-7! pl-2! text-sm!" value={limit} onchange={(event) => { const size = Number(event.currentTarget.value); nav({ rows: size, row: pageStart(offset, size) }); }} aria-label={S.preview.pageSize}>
                  {#each PAGE_SIZES as size (size)}<option value={size}>{size}</option>{/each}
                </select>
              </label>
              <form class="flex items-center gap-1.5" onsubmit={goTo} novalidate>
                <input
                  class="input nums min-h-8! w-28! px-2! py-0! text-sm!"
                  inputmode="numeric"
                  enterkeyhint="go"
                  autocomplete="off"
                  placeholder={S.preview.goTo}
                  aria-label={S.preview.goTo}
                  aria-invalid={goError ? 'true' : undefined}
                  aria-describedby={goError ? 'goto-error' : undefined}
                  bind:value={goValue}
                  oninput={() => (goError = '')}
                />
                <button type="submit" class="btn btn-sm">{S.preview.go}</button>
              </form>
              <nav class="-mr-1 flex items-center" aria-label={S.preview.pages}>
                <button type="button" class="btn btn-ghost btn-icon btn-sm" disabled={!canBack} aria-label={S.preview.firstPage} title={S.preview.firstPage} onclick={() => page('first')}><ChevronsLeft size={17} aria-hidden="true" /></button>
                <button type="button" class="btn btn-ghost btn-icon btn-sm" disabled={!canBack} aria-label={S.preview.previousPage} title={S.preview.previousPage} onclick={() => page('back')}><ChevronLeft size={17} aria-hidden="true" /></button>
                <button type="button" class="btn btn-ghost btn-icon btn-sm" disabled={!canOn} aria-label={S.preview.nextPage} title={S.preview.nextPage} onclick={() => page('on')}><ChevronRight size={17} aria-hidden="true" /></button>
                <button type="button" class="btn btn-ghost btn-icon btn-sm" disabled={!canOn || offset >= lastStart} aria-label={S.preview.lastPage} title={S.preview.lastPage} onclick={() => page('last')}><ChevronsRight size={17} aria-hidden="true" /></button>
              </nav>
            </div>
            {#if goError}<p id="goto-error" class="border-t border-line bg-danger-soft px-3 py-1.5 text-xs text-danger" role="alert">{goError}</p>{/if}
          </div>
          {#if inspected && wide}
            <aside class="card flex h-0 min-h-full min-w-0 flex-col overflow-hidden" aria-labelledby="inspector-title" data-testid="inspector">
              <CellInspector {...inspected} headingId="inspector-title" onclose={closeInspector} />
            </aside>
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</div>

{#if inspected && !wide}
  <Dialog labelledby="inspector-title" onclose={closeInspector} class="inspector">
    <div class="flex max-h-[calc(100dvh-2rem)] flex-col" data-testid="inspector">
      <CellInspector {...inspected} headingId="inspector-title" onclose={closeInspector} />
    </div>
  </Dialog>
{/if}

<style>
  .tab[aria-selected='true'] {
    background: var(--surface);
    color: var(--ink);
    box-shadow:
      0 0 0 1px var(--line),
      var(--shadow-card);
  }
  :global(dialog.modal.inspector) {
    width: min(40rem, calc(100vw - 2rem));
  }
</style>
