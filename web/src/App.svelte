<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import Banners from './lib/components/Banners.svelte';
  import ConfirmDialog from './lib/components/ConfirmDialog.svelte';
  import EmptyState from './lib/components/EmptyState.svelte';
  import Header from './lib/components/Header.svelte';
  import Logo from './lib/components/Logo.svelte';
  import Palette from './lib/components/Palette.svelte';
  import Toasts from './lib/components/Toasts.svelte';
  import { percent } from './lib/format';
  import { confirm } from './lib/state/confirm.svelte';
  import { live } from './lib/state/live.svelte';
  import { router } from './lib/state/router.svelte';
  import { session } from './lib/state/session.svelte';
  import { toasts } from './lib/state/toasts.svelte';
  import { repoLabel, S } from './lib/strings';
  import DataPreview from './pages/DataPreview.svelte';
  import Author from './pages/Author.svelte';
  import Discover from './pages/Discover.svelte';
  import Downloads from './pages/Downloads.svelte';
  import Library from './pages/Library.svelte';
  import Login from './pages/Login.svelte';
  import Model from './pages/Model.svelte';
  import NotFound from './pages/NotFound.svelte';
  import Settings from './pages/Settings.svelte';

  let palette = $state(false);
  const route = $derived(router.route);

  onMount(() => {
    void session.start();
  });

  // Keep knocking while the server is away.
  $effect(() => {
    if (session.phase !== 'unreachable') return;
    const timer = setInterval(() => void session.start(), 4000);
    return () => clearInterval(timer);
  });

  $effect(() => {
    if (session.phase === 'signed_in') return;
    untrack(() => {
      palette = false;
      confirm.answer(false);
    });
  });

  const pageName = $derived.by(() => {
    if (session.phase === 'signed_out') return S.login.pageTitle;
    switch (route.name) {
      case 'repo':
        return repoLabel(route.kind, route.id);
      case 'author':
        return route.author;
      case 'not_found':
        return S.notFound.title;
      case 'data':
        return S.preview.title;
      default:
        return S.nav[route.name];
    }
  });
  // The tab shows the progress. A hidden tab gets no news, so it shows none instead of an old number.
  const first = $derived(live.asleep ? undefined : live.running[0]);
  const progress = $derived(first ? `${percent(first.done_bytes, first.total_bytes)}% · ` : '');

  function onkeydown(event: KeyboardEvent) {
    if (event.key.toLowerCase() !== 'k' || !(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey) return;
    if (session.phase !== 'signed_in') return;
    event.preventDefault();
    if (!confirm.request) palette = !palette;
  }
</script>

<svelte:head><title>{progress}{S.app.titleOf(pageName)}</title></svelte:head>
<svelte:window {onkeydown} />

{#if session.phase === 'checking'}
  <div class="flex min-h-dvh flex-col items-center justify-center gap-4" role="status">
    <span class="animate-pulse"><Logo size={56} /></span>
    <span class="text-ink-3">{S.app.checking}</span>
  </div>
{:else if session.phase === 'unreachable'}
  <main class="flex min-h-dvh items-center justify-center" role="alert">
    <EmptyState tone="error" title={S.app.unreachableTitle} text={S.app.unreachableText}>
      <button type="button" class="btn btn-primary" onclick={() => session.start()}>{S.app.retryNow}</button>
    </EmptyState>
  </main>
{:else if session.phase === 'signed_out'}
  <Login />
{:else}
  <a href="#main" class="skip btn btn-primary" onclick={(event) => { event.preventDefault(); document.getElementById('main')?.focus(); }}>{S.app.skip}</a>
  <Header onpalette={() => (palette = true)} />
  <main id="main" tabindex="-1" class="pb-15 md:pb-0">
    <Banners />
    {#if route.name === 'discover'}
      <Discover />
    {:else if route.name === 'repo'}
      {#key route.kind}<Model kind={route.kind} id={route.id} revision={route.params.get('revision') ?? 'main'} />{/key}
    {:else if route.name === 'author'}
      {#key route.author}<Author name={route.author} />{/key}
    {:else if route.name === 'downloads'}
      <Downloads />
    {:else if route.name === 'library'}
      <Library />
    {:else if route.name === 'data'}
      {#key route.job}<DataPreview job={route.job} />{/key}
    {:else if route.name === 'settings'}
      <Settings />
    {:else}
      <NotFound />
    {/if}
  </main>
  {#if palette}<Palette onclose={() => (palette = false)} />{/if}
{/if}

<ConfirmDialog />
<Toasts />
<div class="sr-only" aria-live="polite" aria-atomic="true" data-testid="announcer">{toasts.announcement}</div>

<style>
  .skip {
    position: fixed;
    top: 0.75rem;
    left: 0.75rem;
    z-index: 60;
  }
  .skip:not(:focus) {
    transform: translateY(-200%);
  }
</style>
