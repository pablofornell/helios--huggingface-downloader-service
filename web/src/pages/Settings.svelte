<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import KeyRound from '@lucide/svelte/icons/key-round';
  import LogOut from '@lucide/svelte/icons/log-out';
  import Minus from '@lucide/svelte/icons/minus';
  import Monitor from '@lucide/svelte/icons/monitor';
  import Moon from '@lucide/svelte/icons/moon';
  import Sun from '@lucide/svelte/icons/sun';
  import X from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';
  import { showError, signOut } from '../lib/actions';
  import { ApiError, api } from '../lib/api/client';
  import type { StorageTest } from '../lib/api/types';
  import ErrorState from '../lib/components/ErrorState.svelte';
  import Logo from '../lib/components/Logo.svelte';
  import Notice from '../lib/components/Notice.svelte';
  import Spinner from '../lib/components/Spinner.svelte';
  import { bytes } from '../lib/format';
  import { confirm } from '../lib/state/confirm.svelte';
  import { live } from '../lib/state/live.svelte';
  import { session } from '../lib/state/session.svelte';
  import { theme, type ThemeChoice } from '../lib/state/theme.svelte';
  import { toasts } from '../lib/state/toasts.svelte';
  import { explain, S } from '../lib/strings';

  const T = S.settings;
  const settings = $derived(session.settings);

  let path = $state('');
  let edited = false;
  let result = $state.raw<StorageTest | null>(null);
  let problem = $state.raw<ApiError | null>(null);
  let working = $state<'test' | 'initialize' | 'use' | null>(null);
  let savingParallel = $state<number | null>(null);

  $effect(() => {
    if (settings && !edited) path = settings.download_path ?? '';
  });

  // The settings can be old after a reconnect or a change in another tab.
  $effect(() => {
    untrack(() => void session.loadSettings());
  });

  const trimmed = $derived(path.trim().replace(/(.)\/+$/, '$1'));
  const tested = $derived(result && result.path.replace(/(.)\/+$/, '$1') === trimmed ? result : null);
  const inUse = $derived(Boolean(settings?.download_path) && trimmed === settings?.download_path);
  const usable = $derived(Boolean(tested?.exists && tested.writable));
  const step = $derived(!trimmed ? 0 : !usable ? 1 : !tested?.initialized ? 2 : inUse ? 4 : 3);

  async function run(kind: 'test' | 'initialize' | 'use', task: () => Promise<void>) {
    working = kind;
    problem = null;
    try {
      await task();
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      problem = error;
    } finally {
      working = null;
    }
  }

  const test = (event?: SubmitEvent) => {
    event?.preventDefault();
    if (!trimmed || working) return;
    void run('test', async () => {
      result = null;
      const asked = trimmed;
      result = await api.testStorage(asked);
      // The server answers with the path in its short form, without `//` or `/./`.
      if (trimmed === asked && asked !== result.path) path = result.path;
    });
  };

  async function initialize() {
    if (!tested) return;
    const target = trimmed;
    const ok = await confirm.ask({
      title: T.initTitle,
      paragraphs: [T.initText, T.initWhy, T.initSafe],
      code: target,
      warning: tested.is_network ? undefined : T.initLocal,
      confirmLabel: T.initConfirm,
    });
    if (!ok) return;
    await run('initialize', async () => {
      result = await api.initializeStorage(target);
      toasts.show({ kind: 'ok', title: T.initDone });
    });
  }

  const use = () =>
    run('use', async () => {
      session.settings = await api.saveSettings({ download_path: trimmed });
      edited = false;
      toasts.show({ kind: 'ok', title: T.saved });
    });

  async function setParallel(n: number) {
    const before = session.settings;
    if (!before || n === before.parallel_files) return;
    session.settings = { ...before, parallel_files: n };
    savingParallel = n;
    try {
      session.settings = await api.saveSettings({ parallel_files: n });
      toasts.show({ kind: 'ok', title: T.parallelSaved(n) });
    } catch (error) {
      session.settings = before;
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

{#snippet check(good: boolean, texts: [string, string], soft = false)}
  <li class="flex items-center gap-2">
    {#if good}<Check size={17} strokeWidth={2.6} class="shrink-0 text-ok" aria-hidden="true" />
    {:else if soft}<Minus size={17} strokeWidth={2.6} class="shrink-0 text-sun-ink" aria-hidden="true" />
    {:else}<X size={17} strokeWidth={2.6} class="shrink-0 text-danger" aria-hidden="true" />{/if}
    <span class={good ? '' : 'font-semibold'}>{texts[good ? 0 : 1]}</span>
  </li>
{/snippet}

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
            <p class="text-ink-2">{T.storageText}</p>
          </div>
          <div class="min-w-0 text-sm">
            <p class="eyebrow">{T.current}</p>
            <p class="flex items-center gap-1.5 font-semibold">
              <HardDrive size={15} class="shrink-0 {live.storage?.state === 'ok' ? 'text-ok' : 'text-sun-ink'}" aria-hidden="true" />
              <span class={settings.download_path ? 'font-mono text-xs [overflow-wrap:anywhere]' : ''}>{settings.download_path ?? T.notSet}</span>
            </p>
            {#if live.storage}
              <p class="nums text-ink-2">{S.storage.states[live.storage.state]}{#if live.storage.free_bytes != null}, {T.freeOf(bytes(live.storage.free_bytes), bytes(live.storage.total_bytes))}{/if}</p>
            {/if}
          </div>
        </div>

        <ol class="mt-6 grid grid-cols-4 gap-1.5" aria-label={T.stepsLabel} data-testid="steps">
          {#each T.steps as label, i (label)}
            <li aria-current={step === i ? 'step' : undefined} class={['border-t-3 pt-1.5 text-sm', i < step ? 'border-ok text-ink-2' : i === step ? 'border-sun-strong font-semibold' : 'border-line text-ink-3']}>
              {label}{#if i < step}<span class="sr-only"> {T.stepDone}</span>{/if}
            </li>
          {/each}
        </ol>

        <form class="mt-4" onsubmit={test}>
          <label class="font-semibold" for="path">{T.path}</label>
          <div class="mt-1.5 flex flex-wrap gap-2">
            <input id="path" class="input min-w-0 flex-1 basis-60 font-mono text-sm!" bind:value={path} oninput={() => { edited = true; problem = null; }} placeholder="{settings.allowed_roots[0] ?? '/mnt'}/models" aria-describedby="path-hint path-problem" aria-invalid={problem ? 'true' : undefined} autocomplete="off" autocapitalize="off" spellcheck="false" />
            <button type="submit" class="btn min-h-10 max-sm:w-full {step === 1 ? 'btn-primary' : ''}" disabled={!trimmed || working !== null}>{#if working === 'test'}<Spinner size={16} />{T.testing}{:else}{T.test}{/if}</button>
          </div>
          <p id="path-hint" class="mt-1.5 text-sm text-ink-3">{T.pathHint(settings.allowed_roots)}</p>
          <div id="path-problem" role="alert">
            {#if problem}
              {@const known = explain(problem.code)}
              <p class="mt-2 text-danger"><span class="font-semibold">{known.title}.</span> {known.text}</p>
              {#if problem.message && problem.code !== 'offline' && problem.code !== 'path_not_allowed'}<p class="mt-1 font-mono text-xs text-ink-2 [overflow-wrap:anywhere]">{problem.message}</p>{/if}
            {/if}
          </div>
        </form>

        <div aria-live="polite">
          {#if tested}
            <div class="mt-4 rounded-card border border-line bg-sunk px-4 py-3.5" data-testid="test-result">
              <h3 class="sr-only">{T.resultFor(tested.path)}</h3>
              <div class="grid gap-x-8 gap-y-3 sm:grid-cols-2">
                <ul class="space-y-1.5">
                  {@render check(tested.exists, T.checks.exists)}
                  {#if tested.exists}
                    {@render check(tested.writable, T.checks.writable)}
                    {@render check(tested.is_network, T.checks.network, true)}
                    {@render check(tested.initialized, T.checks.initialized, true)}
                  {/if}
                </ul>
                {#if tested.exists}
                  <dl class="nums space-y-1.5 text-sm">
                    <div class="flex justify-between gap-4"><dt class="text-ink-2">{T.filesystem}</dt><dd class="font-mono text-xs leading-5">{tested.filesystem ?? T.unknown}</dd></div>
                    <div class="flex justify-between gap-4"><dt class="text-ink-2">{T.space}</dt><dd class="text-right">{tested.free_bytes != null && tested.total_bytes != null ? T.freeOf(bytes(tested.free_bytes), bytes(tested.total_bytes)) : T.unknown}</dd></div>
                  </dl>
                {:else}
                  <p class="text-sm text-ink-2">{T.missingHint}</p>
                {/if}
              </div>
              {#if tested.message}<p class="mt-3 border-t border-line pt-2.5 font-mono text-xs text-ink-2 [overflow-wrap:anywhere]">{tested.message}</p>{/if}
            </div>
            {#if tested.exists && !tested.is_network}
              <div class="mt-3"><Notice tone="warn" title={T.localTitle}><p>{T.localText}</p></Notice></div>
            {/if}
          {/if}
        </div>

        {#if tested && usable}
          <div class="mt-4 flex flex-wrap items-center gap-3">
            {#if !tested.initialized}
              <button type="button" class="btn btn-primary" disabled={working !== null} onclick={initialize}>{#if working === 'initialize'}<Spinner size={16} />{/if}{T.initialize}</button>
            {:else if !inUse || live.storage?.state === 'not_configured'}
              <button type="button" class="btn btn-primary" disabled={working !== null} onclick={use}>{#if working === 'use'}<Spinner size={16} />{T.using}{:else}{T.use}{/if}</button>
            {:else}
              <p class="flex items-center gap-2 font-semibold text-ok"><CircleCheck size={18} aria-hidden="true" />{T.inUse}</p>
            {/if}
          </div>
        {/if}
      </div>
      <p class="border-t border-line bg-sunk px-5 py-2.5 text-sm text-ink-2 sm:px-6">{T.newJobsOnly}</p>
    </section>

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

    <section class="card mt-5 flex items-start gap-4 p-5 sm:p-6" aria-labelledby="set-token">
      <span class={['flex size-10 shrink-0 items-center justify-center rounded-full', settings.hf_token_set ? 'bg-ok-soft text-ok' : 'bg-raised text-ink-3']} aria-hidden="true"><KeyRound size={19} /></span>
      <div>
        <h2 id="set-token" class="text-lg font-semibold">{T.token}</h2>
        <p class="mt-0.5 font-semibold {settings.hf_token_set ? 'text-ok' : ''}">{settings.hf_token_set ? T.tokenSet : T.tokenMissing}</p>
        <p class="text-ink-2">{settings.hf_token_set ? T.tokenSetText : T.tokenMissingText}</p>
      </div>
    </section>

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
