<script lang="ts">
  import ListFilter from '@lucide/svelte/icons/list-filter';
  import X from '@lucide/svelte/icons/x';
  import type { Snippet } from 'svelte';
  import type { SortKey } from '../api/types';
  import type { DiscoverQuery, Listing } from '../state/discover.svelte';
  import { libraryName, S, taskName } from '../strings';
  import EmptyState from './EmptyState.svelte';
  import ErrorState from './ErrorState.svelte';
  import FilterPanel from './FilterPanel.svelte';
  import ModelCard from './ModelCard.svelte';
  import Spinner from './Spinner.svelte';

  // The filters, the sort and the cards of a list of models or datasets: Discover and the page of a publisher.
  let {
    listing,
    query,
    onchange,
    heading,
    emptyTitle,
    emptyText,
    owner = true,
    search,
    empty,
  }: {
    listing: Listing;
    query: DiscoverQuery;
    onchange: (patch: Partial<DiscoverQuery>) => void;
    heading: string;
    emptyTitle: string;
    emptyText: string;
    /** Show the publisher on each card. */
    owner?: boolean;
    /** A search box above the list. */
    search?: Snippet;
    /** More buttons for an empty list. */
    empty?: Snippet;
  } = $props();

  const SORTS: SortKey[] = ['trending', 'downloads', 'likes', 'modified'];
  const kind = $derived(query.kind);
  const active = $derived([query.task, query.library].filter(Boolean).length);
  let showFilters = $state(false);
</script>

<div class="lg:grid lg:grid-cols-[16.5rem_minmax(0,1fr)] lg:gap-8">
  <aside class="max-lg:hidden" aria-label={S.discover.filters}><FilterPanel {kind} task={query.task} library={query.library} {onchange} /></aside>

  <section aria-labelledby="results-title" aria-busy={listing.status === 'loading'}>
    {#if search}{@render search()}{/if}
    <div class="mb-3 flex flex-wrap items-center gap-x-4 gap-y-2.5">
      <h2 id="results-title" class="min-w-0 text-xl font-semibold [overflow-wrap:anywhere]">{heading}</h2>
      <button type="button" class="btn btn-sm ml-auto lg:hidden" aria-expanded={showFilters} aria-controls="filters-narrow" aria-label={active ? S.discover.filtersCount(active) : S.discover.filters} onclick={() => (showFilters = !showFilters)}>
        <ListFilter size={16} aria-hidden="true" />{S.discover.filters}
        {#if active}<span class="nums inline-flex size-5 items-center justify-center rounded-full bg-sun text-2xs font-bold text-on-sun">{active}</span>{/if}
      </button>
      <fieldset class="max-sm:w-full lg:ml-auto">
        <legend class="sr-only">{S.discover.sort}</legend>
        <div class="grid grid-cols-4 rounded-ctl border border-line bg-sunk p-0.5">
          {#each SORTS as key (key)}
            <label class="sort rounded-md px-2.5 py-1 text-center text-sm font-semibold text-ink-2">
              <input class="proxy-input" type="radio" name="sort" value={key} checked={query.sort === key} onchange={() => onchange({ sort: key })} />
              {S.discover.sorts[key]}
            </label>
          {/each}
        </div>
      </fieldset>
    </div>

    <div id="filters-narrow" class="card mb-4 p-4 lg:hidden" hidden={!showFilters}>{#if showFilters}<FilterPanel {kind} task={query.task} library={query.library} {onchange} />{/if}</div>

    {#if active}
      <div class="mb-3 flex flex-wrap items-center gap-2">
        {#if query.library}
          <button type="button" class="chip" aria-label={S.discover.removeFilter(libraryName(query.library))} onclick={() => onchange({ library: '' })}>{libraryName(query.library)}<X size={14} aria-hidden="true" /></button>
        {/if}
        {#if query.task}
          <button type="button" class="chip" aria-label={S.discover.removeFilter(taskName(query.task))} onclick={() => onchange({ task: '' })}>{taskName(query.task)}<X size={14} aria-hidden="true" /></button>
        {/if}
        <button type="button" class="btn btn-ghost btn-sm" onclick={() => onchange({ task: '', library: '' })}>{S.discover.clearFilters}</button>
      </div>
    {/if}

    <p class="sr-only" role="status">{listing.status === 'ready' ? S.discover.shown(kind, listing.items.length) : listing.status === 'loading' ? S.common.loading : ''}</p>

    {#if listing.status === 'error' && listing.error}
      <div class="card"><ErrorState error={listing.error} onretry={() => listing.load({ ...query }, true)} /></div>
    {:else if listing.status !== 'ready' && listing.items.length === 0}
      <ul class="grid gap-3 xl:grid-cols-2" aria-hidden="true" data-testid="skeletons">
        {#each { length: 10 } as _, i (i)}
          <li class="card space-y-3 px-4 py-3.5"><div class="skeleton h-5 w-3/4"></div><div class="skeleton h-4 w-1/2"></div><div class="skeleton h-4 w-full"></div></li>
        {/each}
      </ul>
    {:else if listing.items.length === 0}
      <div class="card">
        <EmptyState title={emptyTitle} text={emptyText}>
          {#if active}<button type="button" class="btn" onclick={() => onchange({ task: '', library: '' })}>{S.discover.clearFilters}</button>{/if}
          {#if query.q}<button type="button" class="btn" onclick={() => onchange({ q: '' })}>{S.discover.clearSearch}</button>{/if}
          {@render empty?.()}
        </EmptyState>
      </div>
    {:else}
      <ul class={['grid gap-3 transition-opacity xl:grid-cols-2', listing.status === 'loading' && 'opacity-50']} data-testid="models">
        {#each listing.items as model (model.kind + model.id)}<li class="min-w-0"><ModelCard {model} {owner} /></li>{/each}
      </ul>
      {#if listing.cursor}
        <div class="mt-6 flex flex-col items-center gap-2">
          {#if listing.more === 'error'}<p role="alert" class="text-danger">{S.discover.moreFailed[kind]}</p>{/if}
          <button type="button" class="btn" disabled={listing.more === 'loading'} onclick={() => listing.loadMore()}>
            {#if listing.more === 'loading'}<Spinner />{S.discover.loadingMore}{:else}{listing.more === 'error' ? S.common.retry : S.discover.loadMore}{/if}
          </button>
        </div>
      {:else if listing.items.length > 8}
        <p class="mt-6 text-center text-sm text-ink-3">{S.discover.end}</p>
      {/if}
    {/if}
  </section>
</div>

<style>
  .sort:has(:checked) {
    background: var(--surface);
    color: var(--ink);
    box-shadow:
      0 0 0 1px var(--line-strong),
      inset 0 -2px 0 var(--sun-strong);
  }
</style>
