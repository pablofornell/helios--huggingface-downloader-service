<script lang="ts">
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Eye from '@lucide/svelte/icons/eye';
  import EyeOff from '@lucide/svelte/icons/eye-off';
  import KeyRound from '@lucide/svelte/icons/key-round';
  import { tick, untrack } from 'svelte';
  import { ApiError } from '../api/client';
  import type { Settings } from '../api/types';
  import { confirm } from '../state/confirm.svelte';
  import { session } from '../state/session.svelte';
  import { toasts } from '../state/toasts.svelte';
  import { explain, S } from '../strings';
  import Spinner from './Spinner.svelte';

  let { settings }: { settings: Settings } = $props();

  const T = S.settings;
  const id = $props.id();
  let token = $state('');
  let visible = $state(false);
  let replacing = $state(false);
  let working = $state<'save' | 'remove' | null>(null);
  let problem = $state.raw<ApiError | null>(null);
  let input = $state<HTMLInputElement>();
  let opener = $state<HTMLButtonElement>();

  const source = $derived(settings.hf_token_set ? (settings.hf_token_source ?? null) : null);
  const open = $derived(replacing || !settings.hf_token_set);

  function forget() {
    token = '';
    visible = false;
    problem = null;
    replacing = false;
  }

  // A hidden field never keeps a token. The answer to a save can be lost, and the settings show it later.
  $effect(() => {
    if (!open && untrack(() => token)) forget();
  });

  async function replace() {
    replacing = true;
    await tick();
    input?.focus();
  }

  async function stop() {
    forget();
    await tick();
    opener?.focus();
  }

  const told = () => session.settings && JSON.stringify([session.settings.hf_token_set, session.settings.hf_token_source, session.settings.hf_user]);

  function tellSaved() {
    const name = session.settings?.hf_user;
    toasts.show({ kind: 'ok', title: name ? T.tokenSavedUser(name) : T.tokenSaved });
  }

  async function run(kind: 'save' | 'remove', task: () => Promise<void>) {
    const before = told();
    working = kind;
    problem = null;
    try {
      await task();
      working = null;
      await tick();
      // The control that had the focus may be gone.
      if (!document.activeElement || document.activeElement === document.body) (opener ?? input)?.focus();
    } catch (error) {
      working = null;
      if (!(error instanceof ApiError)) throw error;
      problem = error;
      // The server may have done it after all.
      const lost = error.status === 0 || error.code === 'bad_response';
      if (lost) await session.loadSettings();
      await tick();
      if (lost && kind === 'save' && session.settings?.hf_token_set && told() !== before) {
        forget();
        tellSaved();
        await tick();
        opener?.focus();
      } else if (kind === 'save') input?.focus();
    }
  }

  function save(event: SubmitEvent) {
    event.preventDefault();
    const typed = token.trim();
    if (!typed || working) return;
    void run('save', async () => {
      await session.saveToken(typed);
      forget();
      tellSaved();
    });
  }

  async function remove() {
    const ok = await confirm.ask({
      title: T.tokenRemoveTitle,
      paragraphs: [T.tokenRemoveText, T.tokenRemoveEnv, T.tokenRemoveHub],
      confirmLabel: T.tokenRemoveConfirm,
      danger: true,
    });
    if (!ok) return;
    await run('remove', async () => {
      await session.removeToken();
      forget();
      toasts.show({ kind: 'ok', title: T.tokenRemoved });
    });
  }
</script>

<section class="card mt-5 p-5 sm:p-6" aria-labelledby="set-token" data-testid="token">
  <div class="flex flex-wrap items-start gap-x-4 gap-y-3">
    <span class={['flex size-10 shrink-0 items-center justify-center rounded-full', settings.hf_token_set ? 'bg-ok-soft text-ok' : 'bg-raised text-ink-3']} aria-hidden="true"><KeyRound size={19} /></span>
    <div class="min-w-0 flex-1 basis-56">
      <h2 id="set-token" tabindex="-1" class="text-lg font-semibold">{T.token}</h2>
      <p class="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-1" data-testid="token-state">
        <span class={['min-w-0 font-semibold [overflow-wrap:anywhere]', settings.hf_token_set && 'text-ok']}>{!settings.hf_token_set ? T.tokenMissing : settings.hf_user ? T.tokenUser(settings.hf_user) : T.tokenSet}</span>
        {#if source}<span class="chip">{source === 'ui' ? T.tokenFromUi : T.tokenFromEnv}</span>{/if}
      </p>
      <p class="mt-0.5 text-ink-2">{!settings.hf_token_set ? T.tokenMissingText : source === 'env' ? T.tokenEnvText : T.tokenSetText}</p>
    </div>
    {#if settings.hf_token_set}
      <div class="flex gap-2 max-sm:w-full">
        <button bind:this={opener} type="button" class="btn max-sm:flex-1" aria-expanded={replacing} aria-controls="{id}-form" disabled={working !== null} onclick={() => (replacing ? void stop() : void replace())}>{source === 'env' ? T.tokenUseOther : T.tokenReplace}</button>
        {#if source === 'ui'}
          <button type="button" class="btn btn-danger max-sm:flex-1" disabled={working !== null} onclick={remove}>{#if working === 'remove'}<Spinner size={16} />{T.tokenRemoving}{:else}{T.tokenRemove}{/if}</button>
        {/if}
      </div>
    {/if}
  </div>

  <form id="{id}-form" class="mt-5 border-t border-line pt-4" hidden={!open} onsubmit={save} autocomplete="off" novalidate>
    <label class="font-semibold" for="{id}-token">{settings.hf_token_set ? T.tokenNewReplace : T.tokenNew}</label>
    <div class="mt-1.5 flex flex-wrap gap-2">
      <div class="relative min-w-0 flex-1 basis-64">
        <input
          bind:this={input}
          bind:value={token}
          id="{id}-token"
          type={visible ? 'text' : 'password'}
          class="input pr-11 font-mono text-sm!"
          placeholder={T.tokenPlaceholder}
          autocomplete="off"
          autocapitalize="off"
          spellcheck="false"
          data-1p-ignore
          data-lpignore="true"
          readonly={working === 'save'}
          aria-invalid={problem ? 'true' : undefined}
          aria-describedby="{id}-hint {id}-problem"
          oninput={() => (problem = null)}
        />
        <button type="button" class="btn btn-ghost btn-icon btn-sm absolute top-1 right-1" aria-label={visible ? T.tokenHide : T.tokenShow} aria-pressed={visible} onclick={() => (visible = !visible)}>
          {#if visible}<EyeOff size={17} aria-hidden="true" />{:else}<Eye size={17} aria-hidden="true" />{/if}
        </button>
      </div>
      <div class="flex gap-2 max-sm:w-full">
        {#if settings.hf_token_set}<button type="button" class="btn min-h-10 max-sm:flex-1" disabled={working !== null} onclick={stop}>{S.common.cancel}</button>{/if}
        <button type="submit" class={['btn min-h-10 max-sm:flex-1', token.trim() && 'btn-primary']} disabled={!token.trim() || working !== null}>{#if working === 'save'}<Spinner size={16} />{T.tokenSaving}{:else}{T.tokenSave}{/if}</button>
      </div>
    </div>
    <p id="{id}-hint" class="mt-2 text-sm text-ink-2">
      {T.tokenHint} <a class="link whitespace-nowrap" href={T.tokenHintUrl} target="_blank" rel="noopener noreferrer">{T.tokenHintLink}<ExternalLink size={13} class="ml-1 inline align-[-1px]" aria-hidden="true" /><span class="sr-only"> {S.common.newTab}</span></a>.
      {T.tokenStored}
    </p>
  </form>

  <div id="{id}-problem" role="alert">
    {#if problem}
      {@const known = explain(problem.code)}
      <p class="mt-2 text-danger"><span class="font-semibold">{known.title}.</span> {known.text}{#if problem.status !== 0 && problem.code !== 'invalid_token' && open}{' '}{T.tokenNotSaved}{/if}</p>
      {#if problem.status !== 0 && problem.message}<p class="mt-1 font-mono text-xs text-ink-2 [overflow-wrap:anywhere]">{problem.message}</p>{/if}
    {/if}
  </div>
</section>
