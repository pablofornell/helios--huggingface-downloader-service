<script lang="ts">
  import Download from '@lucide/svelte/icons/download';
  import File from '@lucide/svelte/icons/file';
  import LockOpen from '@lucide/svelte/icons/lock-open';
  import Package from '@lucide/svelte/icons/package';
  import PackageOpen from '@lucide/svelte/icons/package-open';
  import X from '@lucide/svelte/icons/x';
  import Zap from '@lucide/svelte/icons/zap';
  import { api, ApiError } from '../api/client';
  import type { DownloadLink, Job } from '../api/types';
  import { bytes, fullDate } from '../format';
  import { commands, fullLink } from '../link';
  import { S } from '../strings';
  import CopyField from './CopyField.svelte';
  import Dialog from './Dialog.svelte';
  import ErrorState from './ErrorState.svelte';
  import KindTag from './KindTag.svelte';
  import ModelName from './ModelName.svelte';
  import Spinner from './Spinner.svelte';

  // Asks the server for a link to a finished download, and shows the ways to use it.
  let { job, onclose }: { job: Job; onclose: () => void } = $props();

  const L = S.link;
  const id = $props.id();

  let link = $state.raw<DownloadLink | null>(null);
  let error = $state.raw<ApiError | null>(null);
  let control: AbortController | undefined;
  let start = $state<HTMLElement>();

  const url = $derived(link && fullLink(link.path, location.origin));
  const command = $derived(link && commands(link, location.origin));
  /** Before the answer: what it will most likely be, so the dialog keeps its size. */
  const archive = $derived(link?.archive ?? job.file_count !== 1);
  const expectedName = $derived(archive ? `${job.model_id.replace('/', '--')}.tar` : S.link.single);
  const expectedEnd = fullDate(new Date(Date.now() + 86_400_000).toISOString());
  const until = $derived(fullDate(link?.expires_at ?? null) || expectedEnd);
  /** These codes have more than one cause here. The message of the server, which is always shown, tells which. */
  const words = $derived(
    error?.code === 'not_found' ? [L.goneTitle, L.goneText] : error?.code === 'storage_unavailable' ? [L.failedTitle, L.failedText] : null,
  );

  async function load() {
    control?.abort();
    const mine = (control = new AbortController());
    link = null;
    error = null;
    try {
      const answer = await api.downloadLink(job.id, mine.signal);
      if (!fullLink(answer.path, location.origin)) throw new ApiError('bad_response', 'The link is not valid.', 200);
      link = answer;
    } catch (cause) {
      if (mine.signal.aborted) return;
      if (!(cause instanceof ApiError)) throw cause;
      error = cause;
    }
  }

  $effect(() => {
    void load();
    return () => control?.abort();
  });

  function retry() {
    // The button leaves with the error.
    start?.focus();
    void load();
  }
</script>

<Dialog labelledby="{id}-title" describedby="{id}-of" class="link-dialog" {onclose}>
  <header class="flex items-start gap-3 border-b border-line px-5 py-3.5 sm:px-6">
    <div class="min-w-0 flex-1">
      <h2 bind:this={start} id="{id}-title" tabindex="-1" class="text-xl font-semibold">{L.title}</h2>
      <p id="{id}-of" class="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-sm [overflow-wrap:anywhere]"><ModelName id={job.model_id} /><KindTag kind={job.kind} class="min-h-5.5! text-xs!" /></p>
    </div>
    <button type="button" class="btn btn-ghost btn-icon -mr-2" aria-label={L.close} title={L.close} onclick={onclose}><X size={19} aria-hidden="true" /></button>
  </header>
  <p class="sr-only" role="status">{link ? L.ready : error ? '' : L.preparing}</p>

  <!-- The error takes the place of the content, which keeps its size behind it. -->
  <div class="grid *:col-start-1 *:row-start-1">
    {#if error}
      <div class="self-center" data-testid="link-error">
        <ErrorState
          {error}
          title={words?.[0]}
          text={words?.[1]}
          onretry={retry}
        />
      </div>
    {/if}
    <div class={['min-w-0', error && 'invisible']} data-testid="link-body" aria-busy={!link && !error}>
      <div class="space-y-4 px-5 py-5 sm:px-6">
        <div class="flex items-center gap-3">
          <span class="flex size-10 shrink-0 items-center justify-center rounded-ctl border border-line bg-sunk text-ink-2" aria-hidden="true">{#if archive}<Package size={20} />{:else}<File size={20} />{/if}</span>
          <div class="min-w-0 flex-1">
            {#if link}<p class="font-mono text-sm font-medium [overflow-wrap:anywhere]" data-testid="link-name">{link.name}</p>
            {:else}<p class="font-mono text-sm font-medium text-transparent [overflow-wrap:anywhere]" aria-hidden="true"><span class="skeleton box-decoration-clone">{expectedName}</span></p>{/if}
            <p class="nums text-sm text-ink-2">{bytes(link?.size ?? job.total_bytes)} · {archive ? L.archive(job.file_count) : L.single}</p>
          </div>
        </div>

        {#if url}
          <a class="btn btn-primary btn-lg w-full" href={url} download><Download size={18} aria-hidden="true" />{L.download}</a>
        {:else}
          <button type="button" class="btn btn-primary btn-lg w-full" disabled><Spinner size={18} />{L.preparing}</button>
        {/if}

        <div>
          <label for="{id}-url" class="text-sm font-semibold">{L.field}</label>
          <div class="mt-1"><CopyField id="{id}-url" text={url} label={L.field} copyLabel={L.copyWhat(L.copyLink)} describedby="{id}-who" /></div>
          <p id="{id}-who" class="mt-2 flex items-start gap-1.5 text-sm text-ink-2">
            <LockOpen size={15} class="mt-0.5 shrink-0 text-sun-ink" aria-hidden="true" />
            <span>{L.anyone(until)} {L.restart}</span>
          </p>
        </div>
      </div>

      <div class="space-y-4 border-t border-line px-5 py-5 sm:px-6">
        {#if link && !command}
          <p class="text-sm text-ink-2">{L.noCommand}</p>
        {:else}
          <section aria-labelledby="{id}-fast">
            <h3 id="{id}-fast" class="flex items-center gap-1.5 font-semibold"><Zap size={16} class="text-sun-ink" aria-hidden="true" />{L.fastest}</h3>
            <p id="{id}-fast-text" class="text-sm text-ink-2">{L.fastestText}</p>
            <div class="mt-2"><CopyField id="{id}-aria" text={command?.fastest ?? null} label={L.fastestField} copyLabel={L.copyWhat(L.fastestField)} describedby="{id}-fast-text" /></div>
          </section>
          {#if archive}
            <section aria-labelledby="{id}-unpack">
              <h3 id="{id}-unpack" class="flex items-center gap-1.5 font-semibold"><PackageOpen size={16} class="text-ink-3" aria-hidden="true" />{L.unpack}</h3>
              <div class="mt-2"><CopyField id="{id}-tar" text={command?.unpack ?? null} label={L.unpackField} copyLabel={L.copyWhat(L.unpackField)} /></div>
            </section>
          {/if}
        {/if}
      </div>
    </div>
  </div>
</Dialog>

<style>
  :global(dialog.modal.link-dialog) {
    width: min(35rem, calc(100vw - 2rem));
  }
</style>
