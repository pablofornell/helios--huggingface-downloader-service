<script lang="ts">
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import LogOut from '@lucide/svelte/icons/log-out';
  import Monitor from '@lucide/svelte/icons/monitor';
  import Moon from '@lucide/svelte/icons/moon';
  import Sun from '@lucide/svelte/icons/sun';
  import { untrack } from 'svelte';
  import { showError, signOut } from '../lib/actions';
  import AccessProfileForm from '../lib/components/AccessProfileForm.svelte';
  import DatasetFolder from '../lib/components/DatasetFolder.svelte';
  import ErrorState from '../lib/components/ErrorState.svelte';
  import FolderSetup, { apartFrom } from '../lib/components/FolderSetup.svelte';
  import MeasureButton from '../lib/components/MeasureButton.svelte';
  import Logo from '../lib/components/Logo.svelte';
  import TokenSettings from '../lib/components/TokenSettings.svelte';
  import { bytes } from '../lib/format';
  import { live } from '../lib/state/live.svelte';
  import { router } from '../lib/state/router.svelte';
  import { session } from '../lib/state/session.svelte';
  import { theme, type ThemeChoice } from '../lib/state/theme.svelte';
  import { toasts } from '../lib/state/toasts.svelte';
  import { S } from '../lib/strings';

  const T = S.settings;
  const settings = $derived(session.settings);

  let savingParallel = $state<number | null>(null);

  // The settings can be old after a reconnect or a change in another tab.
  $effect(() => {
    untrack(() => void session.loadSettings());
  });

  // A link to one section. Once, so that later changes do not move the page.
  let shownSection = '';
  $effect(() => {
    const section = router.route.params.get('section') ?? '';
    if (!settings || section === shownSection) return;
    shownSection = section;
    if (!['token', 'access', 'datasets'].includes(section)) return;
    // After the router scrolled the new page to its top.
    setTimeout(() => {
      const heading = document.getElementById(`set-${section}`);
      heading?.focus({ preventScroll: true });
      heading?.closest('section')?.scrollIntoView();
    });
  });

  async function useDownloadFolder(path: string) {
    await session.saveSettings({ download_path: path });
    toasts.show({ kind: 'ok', title: T.saved });
  }

  async function setParallel(n: number) {
    if (n === session.settings?.parallel_files) return;
    savingParallel = n;
    try {
      await session.saveSettings({ parallel_files: n });
      toasts.show({ kind: 'ok', title: T.parallelSaved(n) });
    } catch (error) {
      showError(error);
    } finally {
      savingParallel = null;
    }
  }

  const themeChoices: { key: ThemeChoice; icon: typeof Sun }[] = [
    { key: 'system', icon: Monitor },
    { key: 'light', icon: Sun },
    { key: 'dark', icon: Moon },
  ];
</script>

<div class="page max-w-4xl pt-7 pb-16">
  <h1 tabindex="-1" class="text-2xl font-semibold tracking-tight">{T.title}</h1>

  {#if session.settingsError && !settings}
    <div class="card mt-5"><ErrorState error={session.settingsError} onretry={() => session.loadSettings()} /></div>
  {:else if !settings}
    <div class="mt-5 space-y-4" role="status" aria-label={S.common.loading} data-testid="skeletons"><div class="skeleton h-64"></div><div class="skeleton h-32"></div><div class="skeleton h-32"></div></div>
  {:else}
    <section class="card mt-5" aria-labelledby="set-storage">
      <div class="p-5 sm:p-6">
        <div class="flex flex-wrap items-start justify-between gap-x-6 gap-y-3">
          <div class="min-w-0 flex-1 basis-64">
            <h2 id="set-storage" class="text-lg font-semibold">{T.storage}</h2>
            <p class="text-ink-2">{settings.datasets_path ? T.storageTextApart : T.storageText}</p>
          </div>
          <div class="min-w-0 text-sm">
            <p class="eyebrow">{T.current}</p>
            <p class="flex items-center gap-1.5 font-semibold">
              <HardDrive size={15} class="shrink-0 {live.storage?.state === 'ok' ? 'text-ok' : 'text-sun-ink'}" aria-hidden="true" />
              <span class={settings.download_path ? 'font-mono text-xs [overflow-wrap:anywhere]' : ''}>{settings.download_path ?? T.notSet}</span>
            </p>
            {#if live.storage}
              <div class="flex items-center gap-1">
                <p class="nums text-ink-2">{S.storage.states[live.storage.state]}{#if live.storage.free_bytes != null}, {T.freeOf(bytes(live.storage.free_bytes), bytes(live.storage.total_bytes))}{/if}</p>
                {#if live.storage.state !== 'not_configured'}<MeasureButton class="btn btn-ghost btn-icon btn-sm -my-1.5" size={15} />{/if}
              </div>
            {/if}
          </div>
        </div>

        <FolderSetup
          name="path"
          label={T.path}
          saved={settings.download_path}
          placeholder={settings.allowed_roots[0] ?? '/mnt/models'}
          hint={T.pathHint(settings.allowed_roots)}
          testid="test-result"
          steps
          stale={live.storage?.state === 'not_configured'}
          check={apartFrom(settings.datasets_path)}
          onuse={useDownloadFolder}
        />
      </div>
      <p class="border-t border-line bg-sunk px-5 py-2.5 text-sm text-ink-2 sm:px-6">{T.newJobsOnly}</p>
    </section>

    {#if settings.datasets_path !== undefined}<DatasetFolder {settings} />{/if}

    <section class="card mt-5 p-5 sm:p-6" aria-labelledby="set-downloads">
      <h2 id="set-downloads" class="text-lg font-semibold">{T.downloads}</h2>
      <fieldset class="mt-3" disabled={savingParallel !== null}>
        <legend class="font-semibold">{T.parallel}</legend>
        <p class="text-ink-2">{T.parallelText}</p>
        <div class="mt-3 grid max-w-md grid-cols-8 gap-1.5">
          {#each [1, 2, 3, 4, 5, 6, 7, 8] as n (n)}
            <label class="pick nums flex h-10 items-center justify-center rounded-ctl border border-line font-semibold">
              <input class="proxy-input" type="radio" name="parallel" value={n} checked={settings.parallel_files === n} onchange={() => setParallel(n)} />{n}
            </label>
          {/each}
        </div>
      </fieldset>
    </section>

    <TokenSettings {settings} />

    <AccessProfileForm />

    <section class="card mt-5 p-5 sm:p-6" aria-labelledby="set-look">
      <h2 id="set-look" class="text-lg font-semibold">{T.appearance}</h2>
      <fieldset class="mt-3">
        <legend class="sr-only">{T.theme}</legend>
        <div class="grid gap-2.5 sm:grid-cols-3">
          {#each themeChoices as { key, icon: Icon } (key)}
            <label class="pick flex items-center gap-3 rounded-card border border-line px-4 py-3">
              <input class="proxy-input" type="radio" name="theme" value={key} checked={theme.choice === key} onchange={() => theme.set(key)} />
              <Icon size={20} class="shrink-0 text-ink-2" aria-hidden="true" />
              <span><span class="block leading-tight font-semibold">{T.themes[key]}</span><span class="block text-sm text-ink-2">{T.themeText[key]}</span></span>
            </label>
          {/each}
        </div>
      </fieldset>
    </section>

    <section class="card mt-5 flex flex-wrap items-center justify-between gap-4 p-5 sm:px-6" aria-labelledby="set-session">
      <div><h2 id="set-session" class="text-lg font-semibold">{T.session}</h2><p class="text-ink-2">{T.sessionText}</p></div>
      <button type="button" class="btn" onclick={signOut}><LogOut size={17} aria-hidden="true" />{S.nav.signOut}</button>
    </section>

    <footer class="mt-8 flex items-center gap-3 text-sm text-ink-3">
      <Logo size={26} />
      <p><span class="font-semibold text-ink-2">{S.app.name}</span> · {S.app.fullName} · {T.version(settings.version)}</p>
    </footer>
  {/if}
</div>

<style>
  .pick {
    transition: border-color 120ms;
  }
  .pick:hover {
    border-color: var(--line-strong);
  }
  .pick:has(:checked) {
    border-color: var(--sun-strong);
    background: var(--sun-soft);
  }
</style>
