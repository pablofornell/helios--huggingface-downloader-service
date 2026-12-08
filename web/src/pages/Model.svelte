<script lang="ts">
  import ArrowDownToLine from '@lucide/svelte/icons/arrow-down-to-line';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Download from '@lucide/svelte/icons/download';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Heart from '@lucide/svelte/icons/heart';
  import Lock from '@lucide/svelte/icons/lock';
  import { untrack } from 'svelte';
  import { ApiError, api } from '../lib/api/client';
  import type { AccessStatus, ModelDetail, RepoKind } from '../lib/api/types';
  import AccessPanel from '../lib/components/AccessPanel.svelte';
  import CopyButton from '../lib/components/CopyButton.svelte';
  import ErrorState from '../lib/components/ErrorState.svelte';
  import FileTree from '../lib/components/FileTree.svelte';
  import FirstRun from '../lib/components/FirstRun.svelte';
  import FormatTag from '../lib/components/FormatTag.svelte';
  import KindTag from '../lib/components/KindTag.svelte';
  import ModelName from '../lib/components/ModelName.svelte';
  import Notice from '../lib/components/Notice.svelte';
  import Presets from '../lib/components/Presets.svelte';
  import RayDial from '../lib/components/RayDial.svelte';
  import SpaceMeter from '../lib/components/SpaceMeter.svelte';
  import Spinner from '../lib/components/Spinner.svelte';
  import TaskTag from '../lib/components/TaskTag.svelte';
  import { dataPresets, rowsOf, tagValues } from '../lib/datasets';
  import { buildPresets, defaultPreset, quantSets, samePaths, type Preset } from '../lib/files';
  import { bytes, count, fullDate, percent, relative, shortCommit } from '../lib/format';
  import { folderOf, hubUrl, repoKey } from '../lib/modelref';
  import { live } from '../lib/state/live.svelte';
  import { href, router } from '../lib/state/router.svelte';
  import { session } from '../lib/state/session.svelte';
  import { toasts } from '../lib/state/toasts.svelte';
  import { explain, libraryName, repoLabel, S, stateText } from '../lib/strings';

  // The page of a model or a dataset. A new kind makes a new page.
  let { kind, id, revision }: { kind: RepoKind; id: string; revision: string } = $props();

  let model = $state.raw<ModelDetail | null>(null);
  let error = $state.raw<ApiError | null>(null);
  let loading = $state(true);
  let sending = $state(false);
  let sendError = $state.raw<ApiError | null>(null);
  let revisionText = $state('');
  let abort: AbortController | null = null;
  let selected = $state.raw<ReadonlySet<string>>(new Set());
  let barHeight = $state(0);
  let access = $state<AccessStatus | null>(null);

  $effect(() => {
    toasts.lift = model?.files.length ? barHeight : 0;
    return () => (toasts.lift = 0);
  });

  async function load(forId: string, forRevision: string) {
    abort?.abort();
    const mine = new AbortController();
    abort = mine;
    if (model?.id !== forId) model = null;
    loading = true;
    error = null;
    sendError = null;
    try {
      const found = await api.model(kind, forId, forRevision, mine.signal);
      if (mine !== abort) return;
      model = found;
      pick(defaultPreset(presets));
    } catch (cause) {
      if (mine !== abort || !(cause instanceof ApiError)) return;
      error = cause;
      model = null;
    }
    loading = false;
  }

  $effect(() => {
    const [forId, forRevision] = [id, revision];
    revisionText = forRevision;
    untrack(() => void load(forId, forRevision));
    return () => abort?.abort();
  });

  const presets = $derived(!model ? [] : kind === 'dataset' ? dataPresets(model.files) : buildPresets(model.files));
  const noStart = $derived(presets.length > 0 && !defaultPreset(presets) && selected.size === 0);
  const helpers = $derived(Boolean(model && presets.some((preset) => preset.quant) && quantSets(model.files).some((set) => set.helper && !presets.some((preset) => preset.quant?.key === set.key))));
  const current = $derived(presets.find((preset) => samePaths(preset.paths, selected))?.id ?? null);
  const size = $derived(
    model ? model.files.reduce((sum, file) => sum + (selected.has(file.path) ? file.size : 0), 0) : 0,
  );
  // The Hub redirects old names. Jobs and folders use the name that it answers with.
  const realId = $derived(model?.id ?? id);
  const mine = $derived(live.byRepo.get(repoKey(kind, realId)));
  const active = $derived(mine?.active && mine.active.state !== 'failed' ? mine.active : null);
  const owned = $derived(mine?.done ?? null);
  const storage = $derived(live.storage);
  const needsSetup = $derived(storage?.state === 'not_configured');
  const over = $derived(live.available != null && size > live.available ? size - live.available : 0);
  // The storage comes with the live events, so it also follows a change in another tab.
  const folder = $derived(storage ? storage.path : (session.settings?.download_path ?? null));
  /** The next step is at the top of the page, not in the bar. */
  const locked = $derived(Boolean(model?.gated) && (access === 'none' || access === 'no_token'));
  // A dataset folder of its own holds `<owner>/<name>` directly, without the `datasets/` part.
  const datasetsFolder = $derived(kind === 'dataset' ? (session.settings?.datasets_path ?? null) : null);
  const destination = $derived(
    datasetsFolder
      ? `${datasetsFolder.replace(/\/$/, '')}/${realId}`
      : folder
        ? `${folder.replace(/\/$/, '')}/${folderOf(kind, realId)}`
        : null,
  );
  /** The unfinished job that a new one would clash with. The server refuses the new one. */
  const blocking = $derived(
    live.jobs.find((job) => job.kind === kind && job.model_id === realId && job.destination === destination && job.state !== 'done' && job.state !== 'cancelled') ?? null,
  );
  const failedBefore = $derived(blocking?.state === 'failed' ? blocking : null);
  const formats = $derived(
    !model ? [] : kind === 'dataset' ? tagValues(model.tags, 'format') : ['gguf', 'safetensors', 'onnx', 'mlx', 'pytorch'].filter((tag) => model!.tags.includes(tag) || model!.library_name === tag),
  );

  const tasks = $derived(!model ? [] : kind === 'dataset' ? tagValues(model.tags, 'task_categories') : model.pipeline_tag ? [model.pipeline_tag] : []);
  const rows = $derived(model && kind === 'dataset' ? rowsOf(model.tags) : null);
  const other = $derived<RepoKind>(kind === 'model' ? 'dataset' : 'model');

  function pick(preset: Preset | undefined) {
    selected = preset?.paths ?? new Set();
    sendError = null;
  }

  function applyRevision(event: SubmitEvent) {
    event.preventDefault();
    router.go(href.repo(kind, id, revisionText.trim() || 'main'));
  }

  async function download() {
    if (!model || sending || selected.size === 0) return;
    sending = true;
    sendError = null;
    try {
      const all = selected.size === model.files.length;
      const job = await api.createJob({
        kind,
        model_id: model.id,
        revision: model.revision,
        commit: model.commit,
        files: all ? null : model.files.map((file) => file.path).filter((path) => selected.has(path)),
      });
      live.add(job);
      toasts.show({
        kind: 'ok',
        title: S.model.added(repoLabel(kind, model.id)),
        action: { label: S.model.viewDownloads, href: href.downloads() },
      });
    } catch (cause) {
      if (!(cause instanceof ApiError)) throw cause;
      sendError = cause;
    } finally {
      sending = false;
    }
  }
</script>

{#snippet fact(label: string, value: string)}
  <div class="flex items-baseline justify-between gap-4 py-2"><dt class="text-ink-2">{label}</dt><dd class="nums min-w-0 text-right font-semibold [overflow-wrap:anywhere]">{value}</dd></div>
{/snippet}

<div class="border-b border-line bg-sunk">
  <div class="page pt-5 pb-6">
    <a class="inline-flex items-center gap-1 rounded text-sm text-ink-2 hover:text-ink" href={href.discover({ kind })}>
      <ChevronRight size={15} class="rotate-180" aria-hidden="true" />{S.model.back[kind]}
    </a>
    <div class="mt-3 flex items-start gap-x-2">
      <h1 tabindex="-1" class="min-w-0 text-xl leading-snug [overflow-wrap:anywhere] sm:text-2xl">
        <ModelName id={realId}>
          {#snippet ownerPart(owner)}<a class="owner font-normal text-ink-3" href={href.author(owner, { kind })} title={S.author.linkHint}>{owner}</a>{/snippet}
        </ModelName>
      </h1>
      <CopyButton text={realId} label={S.common.copyOf(S.model.copyId)} />
    </div>
    {#if model}
      <div class="mt-3 flex flex-wrap items-center gap-2">
        <KindTag {kind} />
        {#each tasks.slice(0, 3) as tag (tag)}<TaskTag {tag} />{/each}
        {#each formats as tag (tag)}<FormatTag {tag} />{/each}
        {#if model.library_name && !formats.includes(model.library_name)}<FormatTag tag={model.library_name} />{/if}
        {#if model.license}<span class="chip"><span class="text-ink-3">{S.model.license}:</span><span class="truncate">{model.license}</span></span>{/if}
        {#if model.gated}<span class="chip border-sun-line! bg-sun-soft!"><Lock size={13} class="text-sun-ink" aria-hidden="true" />{S.model.gated}</span>{/if}
        {#if model.private}<span class="chip"><Lock size={13} aria-hidden="true" />{S.model.private}</span>{/if}
      </div>
      <p class="nums mt-3 flex flex-wrap gap-x-4 gap-y-1 text-sm text-ink-2 lg:hidden">
        <span class="inline-flex items-center gap-1"><ArrowDownToLine size={14} aria-hidden="true" /><span class="sr-only">{S.model.downloads}: </span>{count(model.downloads)}</span>
        <span class="inline-flex items-center gap-1"><Heart size={14} aria-hidden="true" /><span class="sr-only">{S.model.likes}: </span>{count(model.likes)}</span>
        <span>{bytes(model.total_size)}</span>
        <span>{relative(model.last_modified)}</span>
      </p>
    {:else if loading}
      <div class="mt-3 flex gap-2" aria-hidden="true"><div class="skeleton h-6 w-36"></div><div class="skeleton h-6 w-24"></div><div class="skeleton h-6 w-24"></div></div>
    {/if}
  </div>
</div>

<div class={['page pt-6', model ? 'pb-40' : 'pb-16']}>
  <p class="sr-only" role="status">{loading ? S.common.loading : ''}</p>
  {#if error}
    <div class="card">
      <ErrorState
        {error}
        title={error.code === 'hf_not_found' ? S.model.notFoundTitle(kind) : error.code === 'hf_forbidden' ? S.model.forbiddenTitle : undefined}
        text={error.code === 'hf_not_found' ? S.model.notFoundText(kind) : error.code === 'hf_forbidden' ? S.model.forbiddenText(kind) : undefined}
        onretry={() => load(id, revision)}
      >
        {#if error.code === 'hf_forbidden' && session.settings?.hf_token_set === false}<a class="btn" href={href.settings('token')}>{S.access.addToken}</a>{/if}
        {#if revision !== 'main'}<a class="btn" href={href.repo(kind, id)}>{S.model.resetRevision}</a>{/if}
        {#if (error.code === 'hf_not_found' || error.code === 'hf_forbidden') && revision === 'main'}<a class="btn" href={href.repo(other, id)}>{S.model.otherKind(other)}</a>{/if}
        <a class="btn" href={hubUrl(kind, id)} target="_blank" rel="noopener noreferrer" aria-label={S.common.opensHub}>{S.common.hub}<ExternalLink size={15} aria-hidden="true" /></a>
      </ErrorState>
    </div>
  {:else if !model}
    <div class="grid gap-8 lg:grid-cols-[minmax(0,1fr)_19rem]" aria-hidden="true" data-testid="skeletons">
      <div class="space-y-4"><div class="skeleton h-7 w-48"></div><div class="grid gap-2.5 sm:grid-cols-2"><div class="skeleton h-16"></div><div class="skeleton h-16"></div></div><div class="skeleton h-96"></div></div>
      <div class="skeleton h-72"></div>
    </div>
  {:else}
    <div class="grid gap-x-8 gap-y-6 lg:grid-cols-[minmax(0,1fr)_19rem]">
      <div class="min-w-0 space-y-6">
        <FirstRun />
        {#if model.gated}
          {#key realId}<AccessPanel {kind} id={realId} bind:status={access} />{/key}
        {/if}
        {#if active}
          <a href={href.downloads(active.id)} class="card flex items-center gap-3.5 px-4 py-3 hover:bg-raised">
            <RayDial size={36} value={active.done_bytes / Math.max(1, active.total_bytes)} tone={active.state === 'paused' ? 'muted' : 'sun'} />
            <span class="min-w-0 flex-1"><span class="block font-semibold">{S.model.alreadyActive(kind)}</span><span class="nums block text-sm text-ink-2">{S.model.alreadyActiveText(stateText(active), percent(active.done_bytes, active.total_bytes))}</span></span>
            <ChevronRight size={18} class="text-ink-3" aria-hidden="true" />
          </a>
        {:else if failedBefore}
          <Notice tone="danger" title={S.model.lastFailed(kind)}>
            <p>{S.model.lastFailedText}</p>
            {#snippet actions()}<a class="btn btn-sm" href={href.downloads(failedBefore.id)}>{S.model.viewJob}</a>{/snippet}
          </Notice>
        {:else if owned}
          <a href={href.library()} class="card flex items-center gap-3.5 px-4 py-3 hover:bg-raised">
            <CircleCheck size={26} class="shrink-0 text-ok" aria-hidden="true" />
            <span class="min-w-0 flex-1"><span class="block font-semibold">{S.model.inLibrary(kind)}</span><span class="block text-sm text-ink-2">{owned.commit === model.commit ? S.model.inLibrarySame : S.model.inLibraryOther(shortCommit(owned.commit))}</span></span>
            <ChevronRight size={18} class="text-ink-3" aria-hidden="true" />
          </a>
        {/if}

        <form onsubmit={applyRevision} class="flex flex-wrap items-center gap-x-3 gap-y-1.5">
          <label class="font-semibold" for="revision">{S.model.revision}</label>
          <div class="flex min-w-0 flex-1 basis-52 gap-2 sm:max-w-80">
            <input id="revision" class="input min-h-9! min-w-0 font-mono text-xs!" bind:value={revisionText} placeholder="main" aria-describedby="revision-hint" autocomplete="off" autocapitalize="off" spellcheck="false" />
            <button type="submit" class="btn" disabled={loading || (revisionText.trim() || 'main') === revision}>{#if loading}<Spinner size={16} />{/if}{S.model.revisionApply}</button>
          </div>
          <p id="revision-hint" class="text-sm text-ink-3">{S.model.revisionHint}</p>
        </form>

        {#if model.files.length}
          {#if noStart}<Notice tone="info" title={S.model.noStartTitle}><p>{S.model.noStartText}</p></Notice>{/if}
          <Presets {presets} {current} {helpers} available={live.available} onpick={pick} />
        {/if}

        <section aria-labelledby="files-title">
          <div class="mb-2.5 flex flex-wrap items-end justify-between gap-x-4 gap-y-1">
            <h2 id="files-title" class="text-lg font-semibold">{S.model.filesTitle}</h2>
            <p class="nums text-sm text-ink-2">{S.model.selected(selected.size, model.files.length)}{#if current === null && selected.size} · {S.model.presetCustom}{/if}</p>
          </div>
          {#key `${model.id} ${model.commit}`}<FileTree files={model.files} {kind} {selected} onselect={(next) => (selected = next)} />{/key}
        </section>
      </div>

      <aside class="space-y-4" aria-label={S.model.details}>
        <div class="card divide-y divide-line px-4 py-1 text-sm">
          <dl class="grid grid-cols-2 gap-4 py-3 text-base">
            <div title={S.model.downloadsMonth}><dt class="eyebrow flex items-center gap-1"><ArrowDownToLine size={14} aria-hidden="true" />{S.model.downloads}</dt><dd class="nums text-xl font-semibold">{count(model.downloads)}</dd></div>
            <div><dt class="eyebrow flex items-center gap-1"><Heart size={14} aria-hidden="true" />{S.model.likes}</dt><dd class="nums text-xl font-semibold">{count(model.likes)}</dd></div>
          </dl>
          <dl class="divide-y divide-line">
            {@render fact(S.model.size, bytes(model.total_size))}
            {#if rows}{@render fact(S.model.rows, rows)}{/if}
            {#if kind === 'dataset' && formats.length}{@render fact(S.model.formats, [...new Set(formats.map(libraryName))].join(', '))}{/if}
            {@render fact(S.model.license, model.license ?? S.model.noLicense)}
            <div class="flex items-baseline justify-between gap-4 py-2"><dt class="text-ink-2">{S.model.updated}</dt><dd class="font-semibold" title={fullDate(model.last_modified)}>{relative(model.last_modified)}</dd></div>
            <div class="flex items-center justify-between gap-2 py-1"><dt class="text-ink-2">{S.model.commit}</dt><dd class="flex items-center"><span class="font-mono text-xs font-medium">{shortCommit(model.commit)}</span><CopyButton text={model.commit} label={S.common.copyOf(S.model.copyCommit)} class="-mr-2" /></dd></div>
          </dl>
          <p class="py-3 text-ink-2">{S.model.commitNote}</p>
        </div>
        <a class="btn w-full" href={hubUrl(kind, realId, revision)} target="_blank" rel="noopener noreferrer">{S.common.openHub}<ExternalLink size={15} aria-hidden="true" /><span class="sr-only">{S.common.newTab}</span></a>
      </aside>
    </div>
  {/if}
</div>

{#if model && model.files.length}
  <section bind:clientHeight={barHeight} class="bar fixed inset-x-0 bottom-15 z-20 border-t border-line bg-bg md:bottom-0" aria-label={S.model.barLabel} data-testid="download-bar">
    <div class="page py-2.5">
      {#if sendError}
        {@const known = explain(sendError.code)}
        <p role="alert" class="mb-2 text-sm text-danger">
          <span class="font-semibold">{known.title}.</span>
          {#if sendError.code === 'duplicate_job'}
            {failedBefore ? S.model.duplicateFailed(kind) : S.model.duplicate}
            <a class="link whitespace-nowrap" href={href.downloads(blocking?.id)}>{blocking ? S.model.viewJob : S.model.viewDownloads}</a>
          {:else}
            {sendError.code === 'invalid_request' ? sendError.message : known.text}
          {/if}
        </p>
      {/if}
      <div class="flex items-center gap-4">
        <div class="min-w-0 flex-1 lg:flex lg:items-center lg:gap-8">
          <div class="nums min-w-0 lg:w-80 xl:w-md">
            <p class="truncate leading-tight"><span class="text-lg font-semibold">{bytes(size)}</span> <span class="text-sm text-ink-2 max-sm:hidden">· {selected.size ? S.model.selected(selected.size, model.files.length) : S.model.nothingSelected}</span></p>
            {#if destination}<p class="truncate text-xs text-ink-3 max-sm:hidden" title={destination}>{S.model.to} <span class="font-mono">{destination}</span></p>{/if}
          </div>
          <div class="min-w-0 flex-1 lg:max-w-sm" title={storage ? S.model.reserveNote(bytes(storage.reserve_bytes)) : undefined}>
            {#if storage?.free_bytes != null}
              <div class="max-lg:mt-1.5 max-sm:hidden"><SpaceMeter {storage} reserved={live.reserved} {size} /></div>
              <p class={['nums mt-0.5 text-xs', over ? 'font-semibold text-danger' : 'text-ink-2']} data-testid="space-text">
                {#if over}<span class="sr-only" role="status">{S.model.tooBig}</span>{/if}{over ? S.model.doesNotFit(bytes(over)) : S.model.freeAfter(bytes(Math.max(0, storage.free_bytes - live.reserved - size)))}
              </p>
            {:else if !needsSetup}
              <p class="truncate text-xs text-ink-2" data-testid="space-text">{S.model.freeUnknown}</p>
            {/if}
          </div>
        </div>
        {#if needsSetup}
          <a class="btn btn-primary btn-lg" href={href.settings()}>{S.model.setUpFirst}</a>
        {:else}
          <button type="button" class="btn btn-lg {over || locked ? '' : 'btn-primary'}" disabled={sending || selected.size === 0 || loading} onclick={download}>
            {#if sending}<Spinner />{S.model.starting}{:else}<Download size={19} aria-hidden="true" />{over ? S.model.downloadAnyway : S.model.download}{/if}
          </button>
        {/if}
      </div>
    </div>
  </section>
{/if}

<style>
  .owner {
    border-radius: 2px;
    text-decoration: underline;
    text-decoration-color: var(--line-strong);
    text-decoration-thickness: 1px;
    text-underline-offset: 4px;
  }
  .owner:hover {
    color: var(--ink);
    text-decoration-color: var(--sun-strong);
    text-decoration-thickness: 2px;
  }
  .bar {
    box-shadow: 0 -8px 24px -16px rgb(16 21 31 / 0.25);
  }
</style>
