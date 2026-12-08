<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right';
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';
  import { onDestroy, untrack } from 'svelte';
  import FirstRun from '../lib/components/FirstRun.svelte';
  import HeroArc from '../lib/components/HeroArc.svelte';
  import KindTabs from '../lib/components/KindTabs.svelte';
  import RepoResults from '../lib/components/RepoResults.svelte';
  import { droppedLink, isAuthorName, isRepo, parseInput, pastedRepo } from '../lib/modelref';
  import { discover, readQuery, type DiscoverQuery } from '../lib/state/discover.svelte';
  import { href, router } from '../lib/state/router.svelte';
  import { S } from '../lib/strings';

  const query = $derived(readQuery(router.route.params));
  let text = $state(readQuery(router.route.params).q);
  let typed = readQuery(router.route.params).q;
  let input = $state<HTMLInputElement>();
  let timer: ReturnType<typeof setTimeout>;

  const kind = $derived(query.kind);
  const parsed = $derived(parseInput(text, kind));
  /** A single word can be the name of a publisher. */
  const author = $derived(parsed.kind === 'text' && isAuthorName(text) ? text.trim() : null);
  /** A link is no search, so the other list does not search for it. */
  const words = $derived(parsed.kind === 'unsupported' || (isRepo(parsed) && parsed.explicit) ? '' : text.trim());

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
          {:else if author && query.q === author}
            <a class="link [overflow-wrap:anywhere]" href={href.author(author, { kind })}>{S.author.open(author)}</a>
          {/if}
        </p>
      </form>
    </div>
  </div>
  <KindTabs current={kind} link={(to) => address({ ...query, kind: to, q: to === kind ? query.q : words, task: to === kind ? query.task : '', library: to === kind ? query.library : '' })} onclick={() => clearTimeout(timer)} />
</div>

<div class="page pt-6 pb-16">
  <div class="mb-6 empty:hidden"><FirstRun /></div>
  <RepoResults listing={discover} {query} onchange={change} heading={query.q ? S.discover.resultsFor(query.q) : S.kinds.many[kind]} emptyTitle={S.discover.emptyTitle[kind]} emptyText={S.discover.emptyText} />
</div>

<style>
  .search:focus-within {
    outline: 2px solid var(--sun-strong);
    outline-offset: 2px;
  }
  .search {
    box-shadow: 0 8px 28px -12px rgb(16 21 31 / 0.22);
  }
</style>
