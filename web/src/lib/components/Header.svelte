<script lang="ts">
  import Compass from '@lucide/svelte/icons/compass';
  import Download from '@lucide/svelte/icons/download';
  import Library from '@lucide/svelte/icons/library';
  import LogOut from '@lucide/svelte/icons/log-out';
  import Moon from '@lucide/svelte/icons/moon';
  import Search from '@lucide/svelte/icons/search';
  import SettingsIcon from '@lucide/svelte/icons/settings';
  import Sun from '@lucide/svelte/icons/sun';
  import { signOut } from '../actions';
  import { live } from '../state/live.svelte';
  import { href, router } from '../state/router.svelte';
  import { theme } from '../state/theme.svelte';
  import { S } from '../strings';
  import Logo from './Logo.svelte';
  import StoragePill from './StoragePill.svelte';

  let { onpalette }: { onpalette: () => void } = $props();

  const mac = /mac|iphone|ipad/i.test(navigator.platform);
  const items = [
    { name: 'discover', label: S.nav.discover, href: href.discover(), icon: Compass },
    { name: 'downloads', label: S.nav.downloads, href: href.downloads(), icon: Download },
    { name: 'library', label: S.nav.library, href: href.library(), icon: Library },
    { name: 'settings', label: S.nav.settings, href: href.settings(), icon: SettingsIcon },
  ];
  const current = $derived(router.route.name === 'repo' || router.route.name === 'author' ? 'discover' : router.route.name === 'data' ? 'library' : router.route.name);
  const busy = $derived(live.running.length + live.queued.length);
</script>

{#snippet badge()}
  {#if busy > 0}
    <span class="nums inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-sun px-1 text-2xs font-bold text-on-sun" aria-hidden="true">{busy}</span>
    <span class="sr-only">, {S.nav.activeCount(busy)}</span>
  {/if}
{/snippet}

<header class="sticky top-0 z-30 border-b border-line bg-bg">
  <div class="page flex h-15 items-center gap-2 xl:gap-4">
    <a href={href.discover()} class="flex items-center gap-2 rounded-ctl pr-1" aria-label={S.nav.home}>
      <Logo size={30} />
      <span class="text-xl leading-none font-bold tracking-wide">{S.app.name}</span>
    </a>

    <button
      type="button"
      onclick={onpalette}
      class="ml-auto flex h-9 items-center gap-2 rounded-ctl border border-line px-2.5 text-sm text-ink-3 hover:border-line-strong hover:text-ink-2 md:ml-2 lg:w-52 xl:w-60"
      aria-keyshortcuts={mac ? 'Meta+K' : 'Control+K'}
      aria-label={S.nav.openPalette}
    >
      <Search size={16} aria-hidden="true" />
      <span class="hidden lg:inline">{S.nav.openPalette}</span>
      <kbd class="ml-auto hidden rounded border border-line bg-sunk px-1.5 font-sans text-2xs lg:inline" aria-hidden="true">{mac ? S.palette.keys.command : S.palette.keys.ctrl} {S.palette.keys.k}</kbd>
    </button>

    <nav aria-label={S.nav.label} class="hidden md:ml-auto md:block">
      <ul class="flex items-center gap-0.5">
        {#each items as item (item.name)}
          {@const Icon = item.icon}
          <li>
            <a
              href={item.href}
              aria-current={current === item.name ? 'page' : undefined}
              class="nav-link flex h-9 items-center gap-1.5 rounded-ctl px-2.5 font-semibold text-ink-2 hover:bg-raised hover:text-ink aria-[current=page]:text-ink lg:px-3"
            >
              <span class="hidden lg:block"><Icon size={17} aria-hidden="true" /></span>
              {item.label}
              {#if item.name === 'downloads'}{@render badge()}{/if}
            </a>
          </li>
        {/each}
      </ul>
    </nav>

    <StoragePill />
    <button type="button" class="btn btn-ghost btn-icon" onclick={() => theme.toggle()} aria-label={theme.dark ? S.nav.toLight : S.nav.toDark} title={theme.dark ? S.nav.toLight : S.nav.toDark}>
      {#if theme.dark}<Sun size={18} aria-hidden="true" />{:else}<Moon size={18} aria-hidden="true" />{/if}
    </button>
    <button type="button" class="btn btn-ghost btn-icon hidden md:inline-flex" onclick={signOut} aria-label={S.nav.signOut} title={S.nav.signOut}>
      <LogOut size={18} aria-hidden="true" />
    </button>
  </div>
</header>

<nav aria-label={S.nav.label} class="pb-safe fixed inset-x-0 bottom-0 z-30 border-t border-line bg-bg md:hidden">
  <ul class="grid grid-cols-4">
    {#each items as item (item.name)}
      {@const Icon = item.icon}
      <li>
        <a
          href={item.href}
          aria-current={current === item.name ? 'page' : undefined}
          class="tab-link relative flex h-15 flex-col items-center justify-center gap-0.5 text-2xs font-semibold text-ink-3 aria-[current=page]:text-ink"
        >
          <span class="relative">
            <Icon size={21} aria-hidden="true" />
            {#if item.name === 'downloads' && busy > 0}
              <span class="absolute -top-2 left-3">{@render badge()}</span>
            {/if}
          </span>
          {item.label}
        </a>
      </li>
    {/each}
  </ul>
</nav>

<style>
  .nav-link,
  .tab-link {
    position: relative;
  }
  .nav-link[aria-current='page']::after,
  .tab-link[aria-current='page']::after {
    content: '';
    position: absolute;
    height: 3px;
    border-radius: 3px 3px 0 0;
    background: var(--sun-strong);
  }
  .nav-link[aria-current='page']::after {
    inset: auto 0.75rem -0.8125rem;
  }
  .tab-link[aria-current='page']::after {
    inset: 0 30% auto;
    border-radius: 0 0 3px 3px;
  }
</style>
