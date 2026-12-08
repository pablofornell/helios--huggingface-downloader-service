<script lang="ts" module>
  import type { AuthorProfile } from '../lib/api/types';

  /** Back from a model shows the header at once. */
  const known = new Map<string, AuthorProfile>();
</script>

<script lang="ts">
  import BadgeCheck from '@lucide/svelte/icons/badge-check';
  import Building2 from '@lucide/svelte/icons/building-2';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Search from '@lucide/svelte/icons/search';
  import User from '@lucide/svelte/icons/user';
  import Users from '@lucide/svelte/icons/users';
  import X from '@lucide/svelte/icons/x';
  import { onDestroy, untrack } from 'svelte';
  import { ApiError, api } from '../lib/api/client';
  import type { RepoKind } from '../lib/api/types';
  import ErrorState from '../lib/components/ErrorState.svelte';
  import KindTabs from '../lib/components/KindTabs.svelte';
  import Monogram from '../lib/components/Monogram.svelte';
  import RepoResults from '../lib/components/RepoResults.svelte';
  import { hubAuthorUrl } from '../lib/modelref';
  import { authorListing, readQuery, type DiscoverQuery } from '../lib/state/discover.svelte';
  import { href, router } from '../lib/state/router.svelte';
  import { S } from '../lib/strings';

  // The page of a user or an organization: who it is, and its models and datasets. A new name makes a new page.
  let { name }: { name: string } = $props();

  const query = $derived<DiscoverQuery>({ ...readQuery(router.route.params), author: name });
  const kind = $derived(query.kind);
  const other = $derived<RepoKind>(kind === 'model' ? 'dataset' : 'model');
  let text = $state(readQuery(router.route.params).q);
  let typed = readQuery(router.route.params).q;
  let input = $state<HTMLInputElement>();
  let timer: ReturnType<typeof setTimeout>;

  let profile = $state.raw<AuthorProfile | null>(untrack(() => known.get(name) ?? null));
  let profileError = $state.raw<ApiError | null>(null);
  let profileLoading = $state(untrack(() => !known.has(name)));
  let abort: AbortController | null = null;

  /** The Hub does not know the name, or the name is not valid: there is nothing to show. */
  const missing = $derived(profileError?.code === 'hf_not_found' || profileError?.code === 'invalid_request' ? profileError : null);
  /** An older server has no such route. The page works without the details. */
  const failed = $derived(profileError && !missing && profileError.code !== 'not_found' ? profileError : null);
  const title = $derived(profile?.fullname?.trim() || name);
  const filtered = $derived(Boolean(query.q || query.task || query.library));

  async function loadProfile() {
    abort?.abort();
    const mine = new AbortController();
    abort = mine;
    profileLoading = !profile;
    profileError = null;
    try {
      const found = await api.author(name, mine.signal);
      if (mine !== abort) return;
      known.set(name, found);
      known.set(found.name, found);
      // The Hub finds a name in any case, but lists repositories only for the right case.
      if (found.name !== name) {
        router.replace(address(query, found.name));
        return;
      }
      profile = found;
    } catch (cause) {
      if (mine !== abort || !(cause instanceof ApiError)) return;
      profileError = cause;
    }
    profileLoading = false;
  }

  $effect(() => {
    untrack(() => void loadProfile());
    return () => abort?.abort();
  });

  // Back, Forward and the palette change the address; the box follows.
  $effect(() => {
    if (query.q !== typed) {
      typed = query.q;
      text = query.q;
    }
  });

  $effect(() => {
    const current = { ...query };
    untrack(() => void authorListing.load(current));
  });

  onDestroy(() => clearTimeout(timer));

  const address = (to: DiscoverQuery, who = name) =>
    href.author(who, { kind: to.kind, q: to.q, sort: to.sort === 'trending' ? '' : to.sort, task: to.task, library: to.library });

  function change(patch: Partial<DiscoverQuery>) {
    const next = { ...query, ...patch };
    typed = next.q;
    if (patch.q === '' && text) text = '';
    router.replace(address(next));
  }

  function oninput() {
    clearTimeout(timer);
    timer = setTimeout(() => change({ q: text.trim() }), 350);
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    clearTimeout(timer);
    change({ q: text.trim() });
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

{#snippet searchBox()}
  <form role="search" class="mb-4" onsubmit={submit}>
    <div class="relative flex items-center">
      <Search size={18} class="pointer-events-none absolute left-3 text-ink-3" aria-hidden="true" />
      <input
        bind:this={input}
        bind:value={text}
        {oninput}
        type="text"
        inputmode="search"
        enterkeyhint="search"
        class="input h-11 pr-11 pl-10"
        placeholder={S.author.searchPlaceholder(kind)}
        aria-label={S.author.searchLabel(kind, name)}
        aria-keyshortcuts="/"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
      />
      {#if text}
        <button type="button" class="btn btn-ghost btn-icon btn-sm absolute right-1.5" aria-label={S.discover.clearSearch} onclick={() => { text = ''; clearTimeout(timer); change({ q: '' }); input?.focus(); }}>
          <X size={17} aria-hidden="true" />
        </button>
      {/if}
    </div>
  </form>
{/snippet}

<div class="border-b border-line bg-sunk">
  <div class="page pt-5 pb-5">
    <a class="inline-flex items-center gap-1 rounded text-sm text-ink-2 hover:text-ink" href={href.discover({ kind })}>
      <ChevronRight size={15} class="rotate-180" aria-hidden="true" />{S.model.back[kind]}
    </a>
    <div class="mt-4 grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3.5 max-sm:[--monogram-size:3rem] sm:gap-x-5" data-testid="author-header">
      <Monogram {name} label={profile?.fullname} size={64} round={profile?.kind === 'user'} class="sm:row-span-2" />
      <h1 tabindex="-1" class="text-xl leading-7 font-semibold tracking-tight [overflow-wrap:anywhere] sm:self-end sm:text-2xl sm:leading-8">{title}</h1>
      {#if !missing}
        <a class="btn col-start-3 row-start-1 shrink-0 max-sm:btn-icon sm:row-span-2" href={hubAuthorUrl(name)} target="_blank" rel="noopener noreferrer"><span class="max-sm:sr-only">{S.common.openHub}</span><ExternalLink size={15} aria-hidden="true" /><span class="sr-only">{S.common.newTab}</span></a>
      {/if}
      <div class="col-span-3 mt-3 flex min-h-6.5 flex-wrap items-center gap-x-2 gap-y-1.5 text-sm text-ink-2 sm:col-span-1 sm:col-start-2 sm:mt-1 sm:self-start">
        <span class="mr-1 font-mono text-xs [overflow-wrap:anywhere] text-ink-3">{S.author.handle(name)}</span>
        {#if profile}
          <span class="chip">
            {#if profile.kind === 'org'}<Building2 size={13} class="shrink-0 text-ink-3" aria-hidden="true" />{:else}<User size={13} class="shrink-0 text-ink-3" aria-hidden="true" />{/if}{S.author.kinds[profile.kind]}
          </span>
          {#if profile.verified}<span class="chip border-info-line! bg-info-soft! text-ink!"><BadgeCheck size={14} class="shrink-0 text-info" aria-hidden="true" />{S.author.verified}</span>{/if}
          {#if profile.pro}<span class="chip border-sun-line! bg-sun-soft! text-2xs! font-bold tracking-wide text-sun-ink!">{S.author.pro}</span>{/if}
          {#if profile.num_followers != null}
            <span class="nums ml-1 inline-flex items-center gap-1"><Users size={14} class="shrink-0 text-ink-3" aria-hidden="true" />{S.author.followers(profile.num_followers)}</span>
          {/if}
        {:else if profileLoading}
          <span class="skeleton h-6.5 w-28 rounded-full!" aria-hidden="true"></span>
          <span class="skeleton h-4 w-24" aria-hidden="true"></span>
        {:else if failed}
          <span class="inline-flex items-center gap-1.5">{S.author.detailsFailed}<button type="button" class="link text-sm" onclick={loadProfile}>{S.common.retry}</button></span>
        {/if}
      </div>
    </div>
  </div>
  {#if !missing}
    <KindTabs
      current={kind}
      label={S.author.tabs(name)}
      link={(to) => address({ ...query, kind: to, task: to === kind ? query.task : '', library: to === kind ? query.library : '' })}
      counts={profile ? { model: profile.num_models, dataset: profile.num_datasets } : null}
      loading={profileLoading}
      onclick={() => clearTimeout(timer)}
    />
  {/if}
</div>

<div class="page pt-6 pb-16">
  {#if missing}
    <div class="card">
      <ErrorState
        error={missing}
        title={missing.code === 'invalid_request' ? S.author.invalidTitle : S.author.notFoundTitle}
        text={missing.code === 'invalid_request' ? S.author.invalidText : S.author.notFoundText(name)}
      >
        <a class="btn" href={href.discover({ kind, q: name })}>{S.author.searchFor(name)}</a>
      </ErrorState>
    </div>
  {:else}
    <RepoResults
      listing={authorListing}
      {query}
      onchange={change}
      owner={false}
      heading={query.q ? S.discover.resultsFor(query.q) : S.kinds.many[kind]}
      emptyTitle={filtered ? S.author.emptyTitle(kind, title) : S.author.noneTitle(kind, title)}
      emptyText={filtered ? S.discover.emptyText : S.author.noneText(kind)}
      search={searchBox}
    >
      {#snippet empty()}
        {#if !filtered && profile?.[other === 'model' ? 'num_models' : 'num_datasets'] !== 0}
          <a class="btn" href={address({ ...query, kind: other, task: '', library: '' })}>{S.author.showOther(other)}</a>
        {/if}
      {/snippet}
    </RepoResults>
  {/if}
</div>
