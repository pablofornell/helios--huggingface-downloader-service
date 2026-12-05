<script lang="ts">
  import Database from '@lucide/svelte/icons/database';
  import FolderInput from '@lucide/svelte/icons/folder-input';
  import { tick } from 'svelte';
  import { ApiError, api } from '../api/client';
  import type { MoveDatasetsResult, Settings } from '../api/types';
  import { confirm } from '../state/confirm.svelte';
  import { session } from '../state/session.svelte';
  import { toasts } from '../state/toasts.svelte';
  import { S } from '../strings';
  import FolderSetup, { apartFrom, folderProblem } from './FolderSetup.svelte';
  import Notice from './Notice.svelte';
  import Spinner from './Spinner.svelte';

  // The optional folder for datasets. Without it, datasets go to `datasets/` in the download folder.
  let { settings }: { settings: Settings } = $props();

  const T = S.settings;
  const D = T.datasets;
  const id = $props.id();

  let open = $state(false);
  let working = $state<'clear' | 'move' | null>(null);
  let opener = $state<HTMLButtonElement>();
  let heading = $state<HTMLHeadingElement>();
  let input = $state<HTMLInputElement>();

  const saved = $derived(settings.datasets_path ?? null);
  const fallback = $derived(settings.download_path ? `${settings.download_path.replace(/(.)\/+$/, '$1')}/datasets` : null);
  const where = $derived(saved ?? fallback);
  const elsewhere = $derived(saved ? (settings.datasets_elsewhere ?? 0) : 0);

  async function show(value: boolean) {
    open = value;
    await tick();
    (value ? input : opener)?.focus();
  }

  async function use(path: string) {
    await session.saveSettings({ datasets_path: path });
    const left = session.settings?.datasets_elsewhere ?? 0;
    toasts.show({ kind: 'ok', title: D.saved, text: left ? `${D.elsewhere(left)}.` : D.goNow(path) });
    await show(false);
  }

  async function clear() {
    if (!saved) return;
    const ok = await confirm.ask({
      title: D.clearTitle,
      paragraphs: [D.clearText(fallback), D.clearKeep(saved)],
      confirmLabel: D.clearConfirm,
    });
    if (!ok) return;
    working = 'clear';
    try {
      await session.saveSettings({ datasets_path: '' });
      toasts.show({ kind: 'ok', title: D.cleared, text: fallback ? D.goNow(fallback) : undefined });
      working = null;
      await show(false);
    } catch (error) {
      fail(error);
    } finally {
      working = null;
    }
  }

  function fail(error: unknown) {
    if (!(error instanceof ApiError)) throw error;
    if (error.code === 'unauthorized') return;
    toasts.show({ kind: 'error', ...(error.code === 'not_initialized' ? D.notSetError : folderProblem(error)) });
  }

  function tell({ moved, skipped, failed }: MoveDatasetsResult) {
    const parts = [skipped ? D.skipped(skipped) : ''];
    if (!failed.length) {
      toasts.show({ kind: 'ok', title: D.moved(moved), text: parts.join('') || undefined });
      return;
    }
    const named = failed.slice(0, 3).map((item) => `${item.model_id}: ${item.message}.`);
    if (failed.length > 3) named.push(D.failedMore(failed.length - 3));
    toasts.show({
      kind: 'error',
      title: D.failed(failed.length),
      text: [moved ? `${D.moved(moved)}.` : '', ...named, ...parts].filter(Boolean).join(' '),
    });
  }

  async function move() {
    if (!saved || !elsewhere) return;
    const ok = await confirm.ask({
      title: D.moveTitle(elsewhere),
      paragraphs: [D.moveText(elsewhere), D.moveStay, D.moveSlow],
      code: saved,
      confirmLabel: D.moveConfirm,
    });
    if (!ok) return;
    working = 'move';
    try {
      tell(await api.moveDatasets());
    } catch (error) {
      fail(error);
    } finally {
      // Some may have moved, even after an error.
      await session.loadSettings();
      working = null;
      await tick();
      // The button leaves with the notice. Keyboard users go on from the heading.
      if (!document.activeElement || document.activeElement === document.body) heading?.focus();
    }
  }
</script>

<section class="card mt-5" aria-labelledby="set-datasets" data-testid="datasets-folder">
  <div class="p-5 sm:p-6">
    <div class="flex flex-wrap items-start gap-x-4 gap-y-3">
      <span class={['flex size-10 shrink-0 items-center justify-center rounded-full', saved ? 'bg-ok-soft text-ok' : 'bg-raised text-ink-3']} aria-hidden="true"><Database size={19} /></span>
      <div class="min-w-0 flex-1 basis-56">
        <h2 bind:this={heading} id="set-datasets" tabindex="-1" class="text-lg font-semibold">{D.title}</h2>
        <p class="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-1" data-testid="datasets-where">
          <span class="text-ink-2">{D.goTo}</span>
          {#if where}<span class="min-w-0 font-mono text-[0.8125rem] font-semibold [overflow-wrap:anywhere]">{where}</span>{:else}<span class="font-semibold">{D.noDownload}</span>{/if}
          {#if where}<span class="chip">{saved ? D.own : D.inDownload}</span>{/if}
        </p>
        <p class="mt-1 text-ink-2">{saved ? D.textSet : D.textDefault}</p>
      </div>
      <div class="flex gap-2 max-sm:w-full">
        <button bind:this={opener} type="button" class="btn max-sm:flex-1" aria-expanded={open} aria-controls="{id}-form" disabled={working !== null} onclick={() => show(!open)}>{saved ? D.change : D.choose}</button>
        {#if saved}
          <button type="button" class="btn max-sm:flex-1" disabled={working !== null} onclick={clear}>{#if working === 'clear'}<Spinner size={16} />{D.clearing}{:else}{D.clear}{/if}</button>
        {/if}
      </div>
    </div>

    {#if elsewhere > 0}
      <div class="mt-4" data-testid="datasets-elsewhere">
        <Notice tone="info" title={D.elsewhere(elsewhere)}>
          <p>{D.elsewhereText(elsewhere)}</p>
          {#snippet actions()}
            <button type="button" class="btn" disabled={working !== null} onclick={move}>{#if working === 'move'}<Spinner size={16} />{D.moving}{:else}<FolderInput size={17} aria-hidden="true" />{D.move(elsewhere)}{/if}</button>
          {/snippet}
        </Notice>
      </div>
    {/if}

    <div id="{id}-form" class="mt-5 border-t border-line pt-4" hidden={!open}>
      {#if open}
        <FolderSetup
          name="datasets-path"
          label={D.path}
          {saved}
          placeholder={settings.allowed_roots[0] ?? '/mnt/datasets'}
          hint={T.pathHint(settings.allowed_roots)}
          testid="datasets-test-result"
          testWhat={D.testWhat}
          check={apartFrom(settings.download_path)}
          onuse={use}
          oncancel={() => show(false)}
          bind:input
        />
      {/if}
    </div>
  </div>
  <p class="border-t border-line bg-sunk px-5 py-2.5 text-sm text-ink-2 sm:px-6">{D.newJobsOnly}</p>
</section>
