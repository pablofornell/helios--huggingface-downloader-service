<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right';
  import Box from '@lucide/svelte/icons/box';
  import Database from '@lucide/svelte/icons/database';
  import ListFilter from '@lucide/svelte/icons/list-filter';
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';
  import { onDestroy, untrack } from 'svelte';
  import type { RepoKind, SortKey } from '../lib/api/types';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import ErrorState from '../lib/components/ErrorState.svelte';
  import HeroArc from '../lib/components/HeroArc.svelte';
  import FirstRun from '../lib/components/FirstRun.svelte';
  import ModelCard from '../lib/components/ModelCard.svelte';
  import Spinner from '../lib/components/Spinner.svelte';
  import { droppedLink, isRepo, parseInput, pastedRepo } from '../lib/modelref';
  import { discover, readQuery, type DiscoverQuery } from '../lib/state/discover.svelte';
  import { href, router } from '../lib/state/router.svelte';
  import { libraryName, S, taskName } from '../lib/strings';
  import { DATA_FORMATS, DATA_TASK_GROUPS, FORMAT_DOTS, LIBRARIES, TASK_GROUPS, taskIcon, taskTone } from '../lib/tasks';

  const SORTS: SortKey[] = ['trending', 'downloads', 'likes', 'modified'];
  const KINDS: { kind: RepoKind; icon: typeof Box }[] = [
    { kind: 'model', icon: Box },
    { kind: 'dataset', icon: Database },
  ];

  const query = $derived(readQuery(router.route.params));
  let text = $state(readQuery(router.route.params).q);
  let typed = readQuery(router.route.params).q;
  let showFilters = $state(false);
  let input = $state<HTMLInputElement>();
  let timer: ReturnType<typeof setTimeout>;

  const kind = $derived(query.kind);
  const parsed = $derived(parseInput(text, kind));
  const libraries = $derived(kind === 'dataset' ? DATA_FORMATS : LIBRARIES);
  const groups = $derived(kind === 'dataset' ? DATA_TASK_GROUPS : TASK_GROUPS);
  /** A link is no search, so the other list does not search for it. */
  const words = $derived(parsed.kind === 'unsupported' || (isRepo(parsed) && parsed.explicit) ? '' : text.trim());
  const active = $derived([query.task, query.library].filter(Boolean).length);

  // Back, Forward and the palette change the address; the box follows.
  $effect(() => {
    if (query.q !== typed) {
      typed = query.q;
      text = query.q;
    }
  });

  $effect(() => {
    const current = { ...query };
    untrack(() => void discover.load(current));
  });

  onDestroy(() => clearTimeout(timer));

  function change(patch: Partial<DiscoverQuery>) {
    const next = { ...query, ...patch };
    typed = next.q;
    router.replace(address(next));
  }

  const address = (to: DiscoverQuery) =>
    href.discover({ kind: to.kind, q: to.q, sort: to.sort === 'trending' ? '' : to.sort, task: to.task, library: to.library });

  function oninput() {
    clearTimeout(timer);
    // A link is not a search. It opens on Enter or with the button.
    if (parsed.kind === 'unsupported' || (isRepo(parsed) && parsed.explicit)) return;
    timer = setTimeout(() => change({ q: text.trim() }), 350);
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    clearTimeout(timer);
    if (isRepo(parsed)) router.go(href.repo(parsed.kind, parsed.id, parsed.revision));
    else if (parsed.kind !== 'unsupported') change({ q: text.trim() });
  }

  function onpaste(event: ClipboardEvent) {
    const repo = pastedRepo(event, kind);
    if (!repo) return;
    event.preventDefault();
    clearTimeout(timer);
    router.go(href.repo(repo.kind, repo.id, repo.revision));
  }

  function ondrop(event: DragEvent) {
    const link = droppedLink(event);
    if (!link) return;
    event.preventDefault();
    clearTimeout(timer);
    text = link;
    input?.focus();
  }

  function onkeydown(event: KeyboardEvent) {
    const target = event.target as HTMLElement;
    if (event.key !== '/' || event.ctrlKey || event.metaKey || event.altKey) return;
    if (target.closest('input, textarea, select, dialog, [contenteditable]')) return;
    event.preventDefault();
    input?.focus();
  }
</script>

<svelte:window {onkeydown} />

{#snippet filterPanel()}
  <div class="space-y-5">
    <fieldset>
      <legend class="eyebrow mb-2">{S.discover.libraries[kind]}</legend>
      <div class="flex flex-wrap gap-1.5">
        {#each libraries as tag (tag)}
          <button type="button" class="chip" aria-pressed={query.library === tag} onclick={() => change({ library: query.library === tag ? '' : tag })}>
            <span class="size-2 rounded-[3px] {FORMAT_DOTS[tag] ?? 'bg-tag-other'}" aria-hidden="true"></span>{libraryName(tag)}
          </button>
        {/each}
      </div>
    </fieldset>
    {#each groups as { group, tasks } (group)}
      <fieldset>
        <legend class="eyebrow mb-2"><span class="sr-only">{S.discover.tasks}: </span>{S.taskGroups[group]}</legend>
        <div class="flex flex-wrap gap-1.5">
          {#each tasks as tag (tag)}
            {@const Icon = taskIcon(tag)}
            <button type="button" class="chip" aria-pressed={query.task === tag} onclick={() => change({ task: query.task === tag ? '' : tag })}>
              <Icon size={14} class={taskTone(tag)} aria-hidden="true" />{taskName(tag)}
            </button>
          {/each}
        </div>
      </fieldset>
    {/each}
  </div>
{/snippet}

<div class="hero relative border-b border-line bg-sunk">
  <HeroArc />
  <div class="page relative pt-20 md:pt-19 md:pb-2">
    <div class="relative mx-auto max-w-2xl text-center">
      <h1 tabindex="-1" class="text-2xl font-semibold tracking-tight text-balance sm:text-[2rem] sm:leading-tight">{S.discover.heading[kind]}</h1>
      <form role="search" class="mt-5" onsubmit={submit}>
        <div class="search relative flex items-center rounded-2xl border border-control bg-surface shadow-pop">
          <Search size={20} class="pointer-events-none absolute left-4 text-ink-3" aria-hidden="true" />
          <input
            bind:this={input}
            bind:value={text}
            {oninput}
            {onpaste}
            {ondrop}
            type="text"
            inputmode="search"
            enterkeyhint="search"
            class="h-14 w-full min-w-0 rounded-2xl bg-transparent pr-2 pl-12 text-lg outline-none"
            placeholder={S.discover.searchPlaceholder}
            aria-label={S.discover.searchLabel[kind]}
            aria-keyshortcuts="/"
            aria-describedby="search-hint"
            autocomplete="off"
            autocapitalize="off"
            spellcheck="false"
          />
          {#if text}
            <button type="button" class="btn btn-ghost btn-icon mr-1" aria-label={S.discover.clearSearch} onclick={() => { text = ''; clearTimeout(timer); change({ q: '' }); input?.focus(); }}>
              <X size={18} aria-hidden="true" />
            </button>
          {/if}
          <button type="submit" class="btn btn-primary mr-2 min-h-10" disabled={parsed.kind === 'unsupported'}>
            {#if isRepo(parsed) && parsed.explicit}
              <ArrowRight size={18} aria-hidden="true" /><span class="max-sm:sr-only">{S.discover.open}</span>
            {:else}
              <span class="max-sm:sr-only">{S.discover.submit}</span><Search size={18} class="sm:hidden" aria-hidden="true" />
            {/if}
          </button>
        </div>
        <p id="search-hint" class="mt-3 min-h-6 text-sm" aria-live="polite">
          {#if parsed.kind === 'unsupported'}
            <span class="font-semibold text-danger">{S.discover.unsupported[parsed.what]}</span>
          {:else if isRepo(parsed)}
            <a class="link [overflow-wrap:anywhere]" href={href.repo(parsed.kind, parsed.id, parsed.revision)}>{S.discover.openRepo(parsed.kind, parsed.id)}</a>
            <span class="text-ink-3 max-sm:hidden"> · {S.discover.openHint}</span>
          {/if}
        </p>
      </form>
    </div>
  </div>
  <nav class="page relative" aria-label={S.kinds.label}>
    <ul class="-ml-3 flex gap-1">
      {#each KINDS as item (item.kind)}
        {@const Icon = item.icon}
        <li>
          <a class="kind relative flex h-11 items-center gap-2 rounded-ctl px-3 font-semibold text-ink-2 hover:text-ink aria-[current=page]:text-ink" href={address({ ...query, kind: item.kind, q: item.kind === kind ? query.q : words, task: item.kind === kind ? query.task : '', library: item.kind === kind ? query.library : '' })} aria-current={item.kind === kind ? 'page' : undefined} onclick={() => clearTimeout(timer)}>
            <Icon size={17} aria-hidden="true" />{S.kinds.many[item.kind]}
          </a>
        </li>
      {/each}
    </ul>
  </nav>
</div>

<div class="page pt-6 pb-16">
  <div class="mb-6 empty:hidden"><FirstRun /></div>
  <div class="lg:grid lg:grid-cols-[16.5rem_minmax(0,1fr)] lg:gap-8">
    <aside class="max-lg:hidden" aria-label={S.discover.filters}>{@render filterPanel()}</aside>

    <section aria-labelledby="results-title" aria-busy={discover.status === 'loading'}>
      <div class="mb-3 flex flex-wrap items-center gap-x-4 gap-y-2.5">
        <h2 id="results-title" class="min-w-0 text-xl font-semibold [overflow-wrap:anywhere]">{query.q ? S.discover.resultsFor(query.q) : S.kinds.many[kind]}</h2>
        <button type="button" class="btn btn-sm ml-auto lg:hidden" aria-expanded={showFilters} aria-controls="filters-narrow" aria-label={active ? S.discover.filtersCount(active) : S.discover.filters} onclick={() => (showFilters = !showFilters)}>
          <ListFilter size={16} aria-hidden="true" />{S.discover.filters}
          {#if active}<span class="nums inline-flex size-5 items-center justify-center rounded-full bg-sun text-2xs font-bold text-on-sun">{active}</span>{/if}
        </button>
        <fieldset class="max-sm:w-full lg:ml-auto">
          <legend class="sr-only">{S.discover.sort}</legend>
          <div class="grid grid-cols-4 rounded-ctl border border-line bg-sunk p-0.5">
            {#each SORTS as key (key)}
              <label class="sort rounded-md px-2.5 py-1 text-center text-sm font-semibold text-ink-2">
                <input class="proxy-input" type="radio" name="sort" value={key} checked={query.sort === key} onchange={() => change({ sort: key })} />
                {S.discover.sorts[key]}
              </label>
            {/each}
          </div>
        </fieldset>
      </div>

      <div id="filters-narrow" class="card mb-4 p-4 lg:hidden" hidden={!showFilters}>{#if showFilters}{@render filterPanel()}{/if}</div>

      {#if active}
        <div class="mb-3 flex flex-wrap items-center gap-2">
          {#if query.library}
            <button type="button" class="chip" aria-label={S.discover.removeFilter(libraryName(query.library))} onclick={() => change({ library: '' })}>{libraryName(query.library)}<X size={14} aria-hidden="true" /></button>
          {/if}
          {#if query.task}
            <button type="button" class="chip" aria-label={S.discover.removeFilter(taskName(query.task))} onclick={() => change({ task: '' })}>{taskName(query.task)}<X size={14} aria-hidden="true" /></button>
          {/if}
          <button type="button" class="btn btn-ghost btn-sm" onclick={() => change({ task: '', library: '' })}>{S.discover.clearFilters}</button>
        </div>
      {/if}

      <p class="sr-only" role="status">{discover.status === 'ready' ? S.discover.shown(kind, discover.items.length) : discover.status === 'loading' ? S.common.loading : ''}</p>

      {#if discover.status === 'error' && discover.error}
        <div class="card"><ErrorState error={discover.error} onretry={() => discover.load({ ...query }, true)} /></div>
      {:else if discover.status !== 'ready' && discover.items.length === 0}
        <ul class="grid gap-3 xl:grid-cols-2" aria-hidden="true" data-testid="skeletons">
          {#each { length: 10 } as _, i (i)}
            <li class="card space-y-3 px-4 py-3.5"><div class="skeleton h-5 w-3/4"></div><div class="skeleton h-4 w-1/2"></div><div class="skeleton h-4 w-full"></div></li>
          {/each}
        </ul>
      {:else if discover.items.length === 0}
        <div class="card">
          <EmptyState title={S.discover.emptyTitle[kind]} text={S.discover.emptyText}>
            {#if active}<button type="button" class="btn" onclick={() => change({ task: '', library: '' })}>{S.discover.clearFilters}</button>{/if}
            {#if query.q}<button type="button" class="btn" onclick={() => change({ q: '' })}>{S.discover.clearSearch}</button>{/if}
          </EmptyState>
        </div>
      {:else}
        <ul class={['grid gap-3 transition-opacity xl:grid-cols-2', discover.status === 'loading' && 'opacity-50']} data-testid="models">
          {#each discover.items as model (model.kind + model.id)}<li class="min-w-0"><ModelCard {model} /></li>{/each}
        </ul>
        {#if discover.cursor}
          <div class="mt-6 flex flex-col items-center gap-2">
            {#if discover.more === 'error'}<p role="alert" class="text-danger">{S.discover.moreFailed[kind]}</p>{/if}
            <button type="button" class="btn" disabled={discover.more === 'loading'} onclick={() => discover.loadMore()}>
              {#if discover.more === 'loading'}<Spinner />{S.discover.loadingMore}{:else}{discover.more === 'error' ? S.common.retry : S.discover.loadMore}{/if}
            </button>
          </div>
        {:else if discover.items.length > 8}
          <p class="mt-6 text-center text-sm text-ink-3">{S.discover.end}</p>
        {/if}
      {/if}
    </section>
  </div>
</div>

<style>
  .search:focus-within {
    outline: 2px solid var(--sun-strong);
    outline-offset: 2px;
  }
  .search {
    box-shadow: 0 8px 28px -12px rgb(16 21 31 / 0.22);
  }
  .kind[aria-current='page']::after {
    content: '';
    position: absolute;
    inset: auto 0.75rem 0;
    height: 3px;
    border-radius: 3px 3px 0 0;
    background: var(--sun-strong);
  }
  .sort:has(:checked) {
    background: var(--surface);
    color: var(--ink);
    box-shadow:
      0 0 0 1px var(--line-strong),
      inset 0 -2px 0 var(--sun-strong);
  }
</style>
