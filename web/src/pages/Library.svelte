<script lang="ts">
  import Box from '@lucide/svelte/icons/box';
  import Database from '@lucide/svelte/icons/database';
  import FolderCheck from '@lucide/svelte/icons/folder-check';
  import ListFilter from '@lucide/svelte/icons/list-filter';
  import ArrowDownUp from '@lucide/svelte/icons/arrow-down-up';
  import MonitorDown from '@lucide/svelte/icons/monitor-down';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Search from '@lucide/svelte/icons/search';
  import Table2 from '@lucide/svelte/icons/table-2';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import { onDestroy, untrack } from 'svelte';
  import { removeFromLibrary } from '../lib/actions';
  import { ApiError } from '../lib/api/client';
  import type { Job, RepoKind } from '../lib/api/types';
  import CopyButton from '../lib/components/CopyButton.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import ErrorState from '../lib/components/ErrorState.svelte';
  import FilterSelect from '../lib/components/FilterSelect.svelte';
  import FirstRun from '../lib/components/FirstRun.svelte';
  import KindTag from '../lib/components/KindTag.svelte';
  import LinkDialog from '../lib/components/LinkDialog.svelte';
  import ModelName from '../lib/components/ModelName.svelte';
  import Spinner from '../lib/components/Spinner.svelte';
  import { bytes, fullDate, relative, shortCommit } from '../lib/format';
  import {
    activeFilters,
    AGES,
    byFolder,
    filterJobs,
    folderSize,
    LIBRARY_SORTS,
    libraryParams,
    matches,
    NO_FILTERS,
    ownerCounts,
    readLibraryQuery,
    SIZES,
    type KindFilter,
    type LibraryQuery,
  } from '../lib/library';
  import { live } from '../lib/state/live.svelte';
  import { href, router } from '../lib/state/router.svelte';
  import { repoLabel, S } from '../lib/strings';

  /** The last filters of this tab, so the library looks the same when the user comes back. */
  const STORE = 'hgds.library';
  const KINDS: { kind: KindFilter; icon?: typeof Box }[] = [{ kind: '' }, { kind: 'model', icon: Box }, { kind: 'dataset', icon: Database }];

  const saved = (() => {
    try {
      return sessionStorage.getItem(STORE) ?? '';
    } catch {
      return '';
    }
  })();
  if (router.route.params.size === 0 && saved) router.replace(`#/library?${saved}`);

  const query = $derived(readLibraryQuery(router.route.params));
  let text = $state(readLibraryQuery(router.route.params).q);
  let typed = readLibraryQuery(router.route.params).q;
  let open = $state(false);
  /** The download that the dialog makes a link for. */
  let linked = $state.raw<Job | null>(null);
  let input = $state<HTMLInputElement>();
  let timer: ReturnType<typeof setTimeout>;

  // The words filter at once; the address follows a moment later.
  const view = $derived<LibraryQuery>({ ...query, q: text });
  // The time is read with each change; a minute timer here would run for nothing.
  const shown = $derived(filterJobs(live.done, view, Date.now()));
  const active = $derived(activeFilters(view));
  /** A short list needs no tools. Filters in use stay visible, so they can be reset. */
  const tools = $derived(live.done.length > 3 || active > 0 || query.sort !== 'newest');

  // Each count leaves out its own filter: it says what choosing that option would show.
  const kindCounts = $derived.by(() => {
    const rest = live.done.filter((job) => matches(job, view, Date.now(), 'kind'));
    return { '': rest.length, model: rest.filter((job) => job.kind === 'model').length, dataset: rest.filter((job) => job.kind === 'dataset').length };
  });
  const hasBothKinds = $derived(live.done.some((job) => job.kind === 'dataset') && live.done.some((job) => job.kind === 'model'));
  const owners = $derived(ownerCounts(live.done).map(([owner]) => owner));
  const ownerFacet = $derived(new Map(ownerCounts(live.done.filter((job) => matches(job, view, Date.now(), 'owner')))));
  const ownerOptions = $derived([
    { value: '', label: S.library.anyOwnerLong, short: S.library.anyOwner },
    ...[...new Set([...owners, ...(query.owner ? [query.owner] : [])])].map((owner) => ({
      value: owner,
      label: owner,
      count: ownerFacet.get(owner) ?? 0,
    })),
  ]);
  const hasPreview = $derived(live.done.some((job) => job.parquet_count > 0));
  /** The filters behind the button on a phone: all but the words. */
  const hidden = $derived(active - (text.trim() ? 1 : 0));

  // Back and Forward change the address; the box follows.
  $effect(() => {
    if (query.q !== typed) {
      typed = query.q;
      text = query.q;
    }
  });

  $effect(() => {
    const search = new URLSearchParams();
    for (const [key, value] of Object.entries(libraryParams(query))) if (value) search.set(key, value);
    try {
      if (search.size) sessionStorage.setItem(STORE, search.toString());
      else sessionStorage.removeItem(STORE);
    } catch {
      // Storage can be off. The address still holds the filters.
    }
  });

  onDestroy(() => clearTimeout(timer));

  function change(patch: Partial<LibraryQuery>) {
    clearTimeout(timer);
    const next = { ...query, q: text.trim() ? text : '', ...patch };
    typed = next.q;
    router.replace(href.library(libraryParams(next)));
  }

  function oninput() {
    clearTimeout(timer);
    timer = setTimeout(() => change({}), 300);
  }

  function reset() {
    text = '';
    change({ ...NO_FILTERS, sort: query.sort });
    input?.focus();
  }

  function onkeydown(event: KeyboardEvent) {
    const target = event.target as HTMLElement;
    if (event.key !== '/' || event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || !input) return;
    // Not while the user types or chooses elsewhere, for example in an open menu.
    if (target.closest('input, textarea, select, dialog, [contenteditable], [role="listbox"], [role="combobox"], [role="grid"]')) return;
    event.preventDefault();
    input.focus();
  }

  // Two downloads of one model or dataset write to the same folder, so they count once.
  const folders = $derived(byFolder(live.done));
  const counts = $derived({
    model: folders.filter(([job]) => job!.kind === 'model').length,
    dataset: folders.filter(([job]) => job!.kind === 'dataset').length,
  });
  const total = $derived(folders.reduce((sum, jobs) => sum + folderSize(jobs, live.files), 0));

  // Only the file lists say which files two downloads share.
  const asked = new Set<string>();
  $effect(() => {
    for (const jobs of folders) {
      if (jobs.length < 2) continue;
      for (const { id } of jobs) {
        if (asked.has(id) || untrack(() => live.files[id])) continue;
        asked.add(id);
        live.loadFiles(id).catch((error) => {
          if (!(error instanceof ApiError)) throw error;
        });
      }
    }
  });

  const kindLabel = (kind: KindFilter) => (kind ? S.kinds.many[kind as RepoKind] : S.library.allKinds);
</script>

<svelte:window {onkeydown} />

<div class="page pt-7 pb-16">
  <div>
    <h1 tabindex="-1" class="text-2xl font-semibold tracking-tight">{S.library.title}</h1>
    {#if live.done.length}<p class="nums mt-0.5 text-ink-2">{S.library.intro(counts, bytes(total))}</p>{/if}
  </div>

  {#if live.loaded && tools}
    <div class="mt-5 flex flex-wrap items-center gap-2 md:gap-y-1.5" role="search" aria-label={S.library.filtersLabel} data-testid="library-filters">
      <div class="relative min-w-0 flex-1 md:max-w-xs lg:max-w-sm">
        <Search size={16} class="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-ink-3" aria-hidden="true" />
        <input
          bind:this={input}
          bind:value={text}
          {oninput}
          type="search"
          class="input min-h-9! py-1! pl-9! text-[0.9375rem]!"
          placeholder={S.library.filterPlaceholder}
          aria-label={S.library.filter}
          aria-keyshortcuts="/"
          autocomplete="off"
          autocapitalize="off"
          spellcheck="false"
        />
      </div>
      <button type="button" class="btn min-h-9 md:hidden" aria-expanded={open} aria-controls="library-filters" aria-label={hidden ? S.library.filtersCount(hidden) : S.library.filters} onclick={() => (open = !open)}>
        <ListFilter size={16} aria-hidden="true" />{S.library.filters}
        {#if hidden}<span class="nums inline-flex size-5 items-center justify-center rounded-full bg-sun text-2xs font-bold text-on-sun">{hidden}</span>{/if}
      </button>

      <!-- One set of controls: a panel on a phone, two rows of the toolbar on a wider screen. -->
      <div id="library-filters" class={['max-md:grid max-md:w-full max-md:grid-cols-2 max-md:gap-2 max-md:pt-1 md:contents', !open && 'max-md:hidden']}>
        {#if hasBothKinds || query.kind}
          <fieldset class="max-md:col-span-2">
            <legend class="sr-only">{S.library.kind}</legend>
            <div class="grid grid-cols-3 rounded-ctl border border-line bg-sunk p-0.5">
              {#each KINDS as item (item.kind)}
                {@const Icon = item.icon}
                <label class="seg flex min-h-7.5 items-center justify-center gap-1.5 rounded-md px-2.5 text-sm font-semibold text-ink-2">
                  <input class="proxy-input" type="radio" name="library-kind" value={item.kind} checked={query.kind === item.kind} onchange={() => change({ kind: item.kind })} />
                  {#if Icon}<Icon size={14} class="shrink-0" aria-hidden="true" />{/if}{kindLabel(item.kind)}
                  <span class="nums min-w-[1.5ch] text-xs font-normal text-ink-3">{kindCounts[item.kind]}</span>
                </label>
              {/each}
            </div>
          </fieldset>
        {/if}
        <FilterSelect
          label={S.library.sort}
          icon={ArrowDownUp}
          value={query.sort}
          options={LIBRARY_SORTS.map((key) => ({ value: key, label: S.library.sorts[key], short: S.library.sortsShort[key] }))}
          onchange={(sort) => change({ sort })}
          align="end"
          class="max-md:order-last max-md:col-span-2 md:ml-auto"
        />
        <div class="hidden h-0 basis-full md:block" aria-hidden="true"></div>
        {#if owners.length > 1 || query.owner}
          <FilterSelect label={S.library.owner} value={query.owner} options={ownerOptions} onchange={(owner) => change({ owner })} active={Boolean(query.owner)} class="max-md:col-span-2 md:max-w-64" />
        {/if}
        <FilterSelect
          label={S.library.age}
          value={query.age}
          options={(['', ...AGES] as const).map((key) => ({ value: key, label: S.library.ages[key] }))}
          onchange={(age) => change({ age })}
          active={Boolean(query.age)}
        />
        <FilterSelect
          label={S.library.size}
          value={query.size}
          options={(['', ...SIZES] as const).map((key) => ({ value: key, label: S.library.sizes[key], short: S.library.sizesShort[key] }))}
          onchange={(size) => change({ size })}
          active={Boolean(query.size)}
        />
        {#if hasPreview || query.preview}
          <button type="button" class="toggle max-md:col-span-2" aria-pressed={query.preview} title={S.library.previewOnlyHint} onclick={() => change({ preview: !query.preview })}>
            <Table2 size={15} class="shrink-0" aria-hidden="true" />{S.library.previewOnly}
          </button>
        {/if}
      </div>

      <div class="flex min-h-9 w-full items-center gap-3 md:ml-auto md:w-auto">
        <p class="nums text-sm text-ink-2" role="status">{S.library.shown(shown.length, live.done.length)}</p>
        <button type="button" class={['btn btn-ghost btn-sm -mr-2 max-md:ml-auto', !active && 'invisible']} onclick={reset}>
          <RotateCcw size={15} aria-hidden="true" />{S.library.reset}
        </button>
      </div>
    </div>
  {/if}

  {#if !live.loaded && live.error}
    <div class="card mt-5"><ErrorState error={live.error} onretry={() => live.refresh()} /></div>
  {:else if !live.loaded}
    <div class="mt-5 space-y-3" role="status" aria-label={S.common.loading} data-testid="skeletons">
      {#each [1, 2, 3, 4] as i (i)}<div class="skeleton h-18"></div>{/each}
    </div>
  {:else if live.done.length === 0}
    <div class="mt-5 empty:hidden"><FirstRun /></div>
    <div class="card mt-5">
      <EmptyState title={S.library.emptyTitle} text={S.library.emptyText}><a class="btn btn-primary" href={href.discover()}>{S.library.emptyAction}</a></EmptyState>
    </div>
  {:else if shown.length === 0}
    <div class="card mt-3" data-testid="no-match">
      <EmptyState title={S.library.noMatchTitle} text={S.library.noMatch}>
        <button type="button" class="btn" onclick={reset}><RotateCcw size={16} aria-hidden="true" />{S.library.reset}</button>
      </EmptyState>
    </div>
  {:else}
    <ul class={['card divide-y divide-line', tools ? 'mt-3' : 'mt-5']} data-testid="library">
      {#each shown as job (job.id)}
        {@const name = repoLabel(job.kind, job.model_id)}
        {@const deleting = live.busy.has(job.id)}
        <li class="grid items-center gap-x-6 gap-y-1.5 px-4 py-3 sm:grid-cols-[minmax(0,1fr)_auto] lg:grid-cols-[minmax(0,1fr)_7rem_7rem_auto]" aria-busy={deleting}>
          <div class={['fade min-w-0', deleting && 'opacity-55']}>
            <h2 class="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[0.95rem] leading-snug [overflow-wrap:anywhere]"><a class="min-w-0 rounded hover:underline" href={href.repo(job.kind, job.model_id, job.revision)}><ModelName id={job.model_id} /></a><KindTag kind={job.kind} class="min-h-5.5! text-xs!" /></h2>
            <p class="mt-0.5 flex items-start gap-1.5 text-ink-2">
              <FolderCheck size={15} class="mt-0.5 shrink-0 text-ok" aria-hidden="true" />
              <span class="sr-only">{S.library.location}: </span><span class="font-mono text-xs [overflow-wrap:anywhere]">{job.destination}</span>
            </p>
          </div>
          <div class={['fade nums flex flex-wrap gap-x-3 text-sm text-ink-2 sm:max-lg:row-start-2 lg:contents', deleting && 'opacity-55']}>
            <p class={['fade max-lg:flex max-lg:gap-3', deleting && 'lg:opacity-55']}><span class="block font-semibold text-ink">{bytes(job.total_bytes)}</span><span class="block">{S.library.files(job.file_count)}</span></p>
            <p class={['fade max-lg:flex max-lg:gap-3', deleting && 'lg:opacity-55']}><span class="block font-mono text-xs leading-5" title="{job.revision}@{job.commit}"><span class="sr-only">{S.library.commit} </span>{shortCommit(job.commit)}</span><span class="block" title={fullDate(job.finished_at)}>{relative(job.finished_at)}</span></p>
          </div>
          <div class="relative flex items-center gap-1 max-sm:-mx-2.5 sm:max-lg:row-span-2 sm:max-lg:row-start-1 sm:max-lg:col-start-2" data-testid="row-actions">
            <!-- Hidden while the files are deleted, so the row keeps its size. -->
            <div class={['flex items-center gap-1', deleting && 'invisible']}>
              {#if job.parquet_count > 0}<a class="btn btn-ghost btn-icon btn-sm max-sm:size-10" href={href.data(job.id)} aria-label={S.library.preview(name)} title={S.library.previewTitle}><Table2 size={17} aria-hidden="true" /></a>
              {:else}<span class="hidden w-8 shrink-0 sm:block" aria-hidden="true"></span>{/if}
              <button type="button" class="btn btn-ghost btn-icon btn-sm max-sm:size-10" aria-label={S.library.link(name)} title={S.library.linkHint} onclick={() => (linked = job)}><MonitorDown size={17} aria-hidden="true" /></button>
              <CopyButton text={job.destination} label={S.library.copyPathOf(name)} class="max-sm:size-10" />
            </div>
            {#if deleting}<p class="absolute inset-y-0 right-11 flex items-center text-sm font-semibold text-ink-2 max-sm:right-12" aria-hidden="true">{S.library.removing}</p>{/if}
            <!-- Not `disabled`: the keyboard focus stays here while the server works. -->
            <button
              type="button"
              class="btn btn-ghost btn-icon btn-sm max-sm:ml-auto max-sm:size-10 hover:not-aria-disabled:text-danger aria-disabled:opacity-100!"
              aria-disabled={deleting}
              aria-label={deleting ? S.library.removingOf(name) : S.library.remove(name)}
              title={deleting ? S.library.removing : S.library.removeHint}
              onclick={() => !deleting && removeFromLibrary(job)}
            >{#if deleting}<Spinner size={17} />{:else}<Trash2 size={17} aria-hidden="true" />{/if}</button>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</div>

{#if linked}<LinkDialog job={linked} onclose={() => (linked = null)} />{/if}

<style>
  .fade {
    transition: opacity 120ms;
  }
  .seg:hover {
    color: var(--ink);
  }
  .seg:has(:checked) {
    background: var(--surface);
    color: var(--ink);
    box-shadow:
      0 0 0 1px var(--line-strong),
      inset 0 -2px 0 var(--sun-strong);
  }
  .toggle {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    min-height: 2.25rem;
    padding: 0 0.75rem;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-ctl);
    background: var(--surface);
    color: var(--ink-2);
    font-size: 0.875rem;
    font-weight: 600;
    white-space: nowrap;
    transition:
      background-color 120ms,
      border-color 120ms;
  }
  .toggle:hover {
    background: var(--raised);
    color: var(--ink);
  }
  .toggle[aria-pressed='true'] {
    border-color: var(--sun-strong);
    background: var(--sun-soft);
    color: var(--ink);
  }
  @media (forced-colors: active) {
    .seg:has(:checked),
    .toggle[aria-pressed='true'] {
      outline: 2px solid Highlight;
    }
  }
</style>
