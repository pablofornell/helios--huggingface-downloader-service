<script lang="ts">
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import { tick, untrack } from 'svelte';
  import { toAnswers, type Answer } from '../access';
  import { ApiError, api } from '../api/client';
  import type { Access, AccessStatus, RepoKind } from '../api/types';
  import { hubUrl, repoKey } from '../modelref';
  import { href } from '../state/router.svelte';
  import { toasts } from '../state/toasts.svelte';
  import { explain, repoLabel, S } from '../strings';
  import { safeUrl } from '../untrusted';
  import AccessDialog from './AccessDialog.svelte';
  import Notice from './Notice.svelte';
  import Spinner from './Spinner.svelte';

  let { kind, id, status = $bindable(null) }: { kind: RepoKind; id: string; status?: AccessStatus | null } = $props();

  const T = S.access;
  let access = $state.raw<Access | null>(null);
  let error = $state.raw<ApiError | null>(null);
  let checking = $state(false);
  /** The form on the screen. It stays the same until the user or the server asks for a new one. */
  let form = $state.raw<Access | null>(null);
  const open = $derived(form !== null);
  /** A check was stopped for the form. */
  let unchecked = false;
  // Kept here, so that closing the dialog does not lose what was written, or that something must be read first.
  let answers = $state<Answer[]>([]);
  let read = $state(false);
  let renewed = $state(false);
  let unsure = $state(false);
  /** The user saw a form. */
  let seen = false;
  let gone = false;
  const own = untrack(() => repoKey(kind, id));
  let wentToHub = false;
  let abort: AbortController | null = null;
  let panel: HTMLElement;

  const page = $derived(safeUrl(access?.page_url)?.href ?? hubUrl(kind, id));
  const tones = { open: 'info', granted: 'ok', none: 'info', pending: 'info', rejected: 'danger', no_token: 'warn', unknown: 'warn' } as const;
  const title = $derived(unsure ? T.maybeTitle : access ? T.title(kind, access.status) : error ? T.failedTitle : T.checkingTitle(kind));
  const text = $derived.by(() => {
    if (unsure) return T.maybeText;
    if (!access) return error ? `${explain(error.code).title}.` : T.checkingText;
    if (access.status === 'none' && access.gated) return access.gated === 'auto' ? T.noneAuto : T.noneManual;
    return T.text[access.status];
  });
  /** States that can change on Hugging Face. */
  const canCheck = $derived(unsure || error !== null || (access !== null && ['pending', 'rejected', 'unknown'].includes(access.status)));

  function use(found: Access, changed = false) {
    const same = !access || (!changed && access.form_id === found.form_id);
    answers = toAnswers(found.fields, answers, same);
    if (!same && seen) {
      renewed = true;
      read = false;
    }
    unsure = false;
    access = found;
    error = null;
    status = found.status;
  }

  /** Asks again. Until the answer is there, the old state stays. */
  async function check(announce = false): Promise<void> {
    abort?.abort();
    const mine = new AbortController();
    abort = mine;
    checking = true;
    try {
      const found = await api.access(kind, id, mine.signal);
      if (mine !== abort) return;
      use(found);
      if (announce) toasts.announce(T.checked(T.title(kind, found.status)));
    } catch (cause) {
      if (mine !== abort || !(cause instanceof ApiError)) return;
      if (access) toasts.show({ kind: 'error', ...explain(cause.code) });
      else error = cause;
    }
    checking = false;
  }

  $effect(() => {
    untrack(() => void check());
    return () => {
      gone = true;
      abort?.abort();
      abort = null;
      status = null;
    };
  });

  async function keepFocus() {
    await tick();
    if (document.activeElement && document.activeElement !== document.body) return;
    panel?.focus({ preventScroll: true });
  }

  async function checkAgain() {
    await check(true);
    await keepFocus();
  }

  // Back from Hugging Face: the answer may be different now.
  function onfocus() {
    if (!wentToHub || open || document.visibilityState !== 'visible') return;
    wentToHub = false;
    if (access?.status !== 'granted') void check();
  }

  function show() {
    // An answer that comes late must not change the form that the user reads.
    unchecked = checking;
    abort?.abort();
    abort = null;
    checking = false;
    form = access;
    seen = true;
  }

  async function hide() {
    form = null;
    if (unsure) void checkAgain();
    else if (unchecked) void check();
    unchecked = false;
    if (unsure) await keepFocus();
  }

  async function sent(found: Access) {
    const left = gone || own !== repoKey(kind, id);
    toasts.show({
      kind: 'ok',
      title: found.status === 'granted' ? T.sentGranted : found.status === 'pending' ? T.sentPending : T.sentOther,
      text: left ? repoLabel(found.kind, found.id) : undefined,
    });
    // The page now shows another repository.
    if (left) return;
    use(found);
    form = null;
    await keepFocus();
  }

  /** The dialog asked again and the form is not needed any more. */
  async function reloaded(found: Access, changed: boolean) {
    use(found, changed);
    form = found.status === 'none' ? found : null;
    if (form) return;
    await keepFocus();
  }
</script>

<svelte:window {onfocus} />

<section bind:this={panel} tabindex="-1" class="rounded-card focus:outline-none" aria-label={T.region(kind)} aria-busy={checking} data-testid="access" data-status={access?.status ?? (error ? 'error' : 'checking')}>
  <Notice tone={unsure ? 'warn' : access ? tones[access.status] : error ? 'warn' : 'info'} {title}>
    <!-- The place for two lines on a phone, so the page does not move when the answer comes. -->
    <p class="max-sm:min-h-12" role="status">{text}</p>
    {#snippet actions()}
      {#if access?.status === 'none' && !unsure}
        <button type="button" class="btn btn-primary btn-sm" aria-haspopup="dialog" onclick={show}>{T.request}</button>
      {:else if access?.status === 'no_token'}
        <a class="btn btn-primary btn-sm" href={href.settings('token')}>{T.addToken}</a>
      {:else if canCheck}
        <button type="button" class="btn btn-sm" disabled={checking} onclick={checkAgain}>{#if checking}<Spinner size={15} />{/if}{T.again}</button>
      {:else if !access}
        <span class="skeleton h-8 w-32" aria-hidden="true"></span>
      {/if}
      <a class="btn btn-sm" href={page} target="_blank" rel="noopener noreferrer" aria-label={S.common.opensHub} onclick={() => (wentToHub = true)}>{S.common.hub}<ExternalLink size={14} aria-hidden="true" /></a>
    {/snippet}
  </Notice>
  {#if form}
    <AccessDialog {kind} access={form} {page} bind:answers bind:read bind:unsure {renewed} onclose={hide} onsent={sent} onreload={reloaded} />
  {/if}
</section>
