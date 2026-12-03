<script lang="ts">
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import UserRoundCheck from '@lucide/svelte/icons/user-round-check';
  import X from '@lucide/svelte/icons/x';
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import { isMissing, toRequest, type Answer } from '../access';
  import { ApiError, api } from '../api/client';
  import type { Access, RepoKind } from '../api/types';
  import { countries } from '../countries';
  import { href } from '../state/router.svelte';
  import { explain, S } from '../strings';
  import { untrustedLine } from '../untrusted';
  import Dialog from './Dialog.svelte';
  import KindTag from './KindTag.svelte';
  import ModelName from './ModelName.svelte';
  import PlainText from './PlainText.svelte';
  import Spinner from './Spinner.svelte';

  let {
    kind,
    access,
    page,
    answers = $bindable(),
    read = $bindable(),
    unsure = $bindable(),
    renewed,
    onclose,
    onsent,
    onreload,
  }: {
    kind: RepoKind;
    access: Access;
    /** The page on Hugging Face. */
    page: string;
    answers: Answer[];
    /** The user says that the new terms are read. */
    read: boolean;
    /** The answer to a request was lost. Nothing can be sent before the state is known. */
    unsure: boolean;
    /** The authors changed the form after the user saw it. */
    renewed: boolean;
    onclose: () => void;
    onsent: (access: Access) => void;
    onreload: (access: Access, changed: boolean) => void;
  } = $props();

  const T = S.access;
  const id = $props.id();
  let working = $state<'send' | 'reload' | null>(null);
  let problem = $state.raw<ApiError | null>(null);
  let long = $state(false);
  let whole = $state(false);
  /** Says that the authors changed the form. */
  let changed = $state(untrack(() => renewed && !read));
  /** The form on the screen is the old one. Nothing can be sent. */
  let outdated = $state(false);
  let title = $state<HTMLElement>();
  let body = $state<HTMLElement>();
  let terms = $state<HTMLElement>();

  const missing = $derived(answers.map((answer, i) => ({ answer, i })).filter(({ answer }) => isMissing(answer)));
  const unread = $derived(renewed && !read);
  const complete = $derived(missing.length === 0 && !unread);
  const ready = $derived(complete && !outdated && !unsure);
  const heading = $derived(untrustedLine(access.heading) || T.terms);
  const texts = $derived([access.description, access.prompt].filter((text): text is string => Boolean(text?.trim())));
  const button = $derived(untrustedLine(access.button) || T.send);
  const message = $derived.by(() => {
    if (!problem) return null;
    if (outdated) return { title: T.changedTitle, text: T.changedFailed };
    if (unsure) return { title: explain(problem.code).title, text: `${T.maybeTitle}. ${T.maybeText}` };
    if (problem.code === 'hf_forbidden') return { title: T.refusedTitle, text: T.refusedText };
    if (problem.code === 'invalid_request') return { title: T.formChangedTitle, text: T.formChangedText };
    return explain(problem.code);
  });

  // After the dialog opened. Else the focus goes to the first button.
  onMount(() => title?.focus());

  $effect(() => {
    if (texts.length && terms && !whole) long = terms.scrollHeight > terms.clientHeight + 4;
  });

  function goTo(i: number | 'read') {
    const control = document.getElementById(`${id}-${i}`);
    control?.focus({ preventScroll: true });
    control?.closest('[data-field]')?.scrollIntoView({ block: 'center' });
  }

  const close = () => {
    if (working !== 'send') onclose();
  };

  // Only the button calls this. There is no <form>, so Enter in a field never accepts terms.
  async function send() {
    if (working || outdated || unsure) return;
    if (unread) {
      goTo('read');
      return;
    }
    if (missing[0]) {
      goTo(missing[0].i);
      return;
    }
    working = 'send';
    problem = null;
    changed = false;
    try {
      onsent(await api.requestAccess(kind, access, toRequest(answers)));
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      if (error.code === 'form_changed') outdated = true;
      else problem = error;
      unsure = error.code !== 'hf_rate_limited' && (error.status === 0 || error.code === 'bad_response' || error.status >= 500);
    } finally {
      working = null;
    }
    // Shows the new form. Only a new click sends it.
    if (outdated) await reload();
  }

  const gone = new AbortController();
  onDestroy(() => gone.abort());

  async function reload() {
    working = 'reload';
    try {
      const found = await api.access(kind, access.id, gone.signal);
      if (gone.signal.aborted) return;
      changed = outdated || found.form_id !== access.form_id;
      problem = null;
      outdated = false;
      onreload(found, changed);
      await tick();
      if (changed) {
        whole = false;
        body?.scrollTo(0, 0);
        terms?.scrollTo(0, 0);
      }
      title?.focus();
    } catch (error) {
      if (gone.signal.aborted) return;
      if (!(error instanceof ApiError)) throw error;
      problem = error;
    } finally {
      working = null;
    }
  }
</script>

{#snippet mark(answer: Answer)}
  {#if answer.filled !== null && answer.value === answer.filled}
    <span class="inline-flex items-center gap-1 text-xs font-normal whitespace-nowrap text-ok" data-testid="filled"><UserRoundCheck size={13} aria-hidden="true" />{answer.field.type === 'checkbox' ? T.ticked : T.filled}</span>
  {/if}
{/snippet}

<Dialog labelledby="{id}-title" describedby="{id}-model" class="access-dialog" onclose={close}>
  <div class="sheet flex flex-col">
    <header class="flex items-start gap-3 border-b border-line px-5 py-3.5 sm:px-6">
      <div class="min-w-0 flex-1">
        <h2 bind:this={title} id="{id}-title" tabindex="-1" class="text-xl font-semibold">{T.dialogTitle}</h2>
        <p id="{id}-model" class="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-sm [overflow-wrap:anywhere]"><ModelName id={access.id} /><KindTag {kind} class="min-h-5.5! text-xs!" /></p>
      </div>
      <button type="button" class="btn btn-ghost btn-icon -mr-2" aria-label={T.close} disabled={working === 'send'} onclick={close}><X size={19} aria-hidden="true" /></button>
    </header>

    <div bind:this={body} class="body space-y-6 px-5 py-4 sm:px-6">
      <div role="alert" class="empty:hidden" data-testid="form-changed">
        {#if changed}<div class="rounded-ctl border border-sun-line bg-sun-soft px-3.5 py-2.5 text-sm text-ink-2"><p class="font-semibold text-sun-ink">{T.changedTitle}</p><p>{T.changedText}</p></div>{/if}
      </div>
      <section aria-labelledby="{id}-terms">
        <h3 id="{id}-terms" class="font-semibold [overflow-wrap:anywhere]">{heading}</h3>
        {#if texts.length}
          <p class="text-sm text-ink-3">{T.termsBy}</p>
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div bind:this={terms} class={['mt-2 overflow-y-auto rounded-ctl border border-line bg-sunk px-3.5 py-3 text-sm text-ink-2', whole ? '' : 'max-h-56']} role="region" aria-label={T.termsLabel} tabindex="0" data-testid="terms">
            <div class="space-y-3">{#each texts as text, i (i)}<PlainText {text} />{/each}</div>
          </div>
          {#if long}<button type="button" class="btn btn-ghost btn-sm mt-1 -ml-2.5" aria-expanded={whole} onclick={() => (whole = !whole)}>{whole ? T.less : T.more}</button>{/if}
        {:else}
          <p class="mt-1 text-ink-2">{T.noTerms}</p>
        {/if}
        {#if renewed}
          <label class={['mt-3 flex items-start gap-3 rounded-ctl border px-3.5 py-2.5', read ? 'border-line' : 'border-sun-line bg-sun-soft']} data-field>
            <input id="{id}-read" type="checkbox" class="mt-1 size-4.5 shrink-0" bind:checked={read} disabled={working !== null} aria-required="true" />
            <span class="min-w-0 font-semibold">{T.readNew}</span>
          </label>
        {/if}
        <p class="mt-1.5 text-sm"><a class="link" href={page} target="_blank" rel="noopener noreferrer">{T.onHub}<ExternalLink size={13} class="ml-1 inline align-[-1px]" aria-hidden="true" /><span class="sr-only"> {S.common.newTab}</span></a></p>
      </section>

      <section aria-labelledby="{id}-answers">
        <h3 id="{id}-answers" class="font-semibold">{T.answers}</h3>
        {#if answers.length}
          <p class="text-sm text-ink-2">{T.answersText} <a class="link" href={href.settings('access')}>{T.editProfile}</a></p>
          <div class="mt-3 grid gap-x-4 gap-y-3.5 sm:grid-cols-2" data-testid="answers">
            {#each answers as answer, i (i)}
              {@const field = answer.field}
              {#if field.type === 'checkbox'}
                <div class="sm:col-span-2" data-field>
                  <label class="flex items-start gap-3 rounded-ctl border border-line px-3.5 py-2.5">
                    <input id="{id}-{i}" type="checkbox" class="mt-1 size-4.5 shrink-0" checked={answer.value === true} onchange={(event) => (answers[i]!.value = event.currentTarget.checked)} disabled={working !== null} aria-required="true" />
                    <span class="min-w-0 [overflow-wrap:anywhere]">{field.name} {@render mark(answer)}</span>
                  </label>
                </div>
              {:else}
                <div class="flex flex-col justify-end" data-field>
                  <div class="flex flex-wrap items-baseline justify-between gap-x-2">
                    <label class="min-w-0 text-sm font-semibold [overflow-wrap:anywhere]" for="{id}-{i}">{field.name}</label>
                    {@render mark(answer)}
                  </div>
                  {#if field.type === 'country' || field.type === 'select'}
                    <select id="{id}-{i}" class="input mt-1" bind:value={answer.value} disabled={working !== null} aria-required="true">
                      <option value="">{T.choose}</option>
                      {#if field.type === 'country'}{#each countries as country (country.code)}<option value={country.code}>{country.name}</option>{/each}
                      {:else}{#each field.options as option, at (at)}<option value={option.value}>{option.label}</option>{/each}{/if}
                    </select>
                  {:else if field.type === 'date_picker'}
                    <input id="{id}-{i}" class="input mt-1" type="date" bind:value={answer.value} disabled={working !== null} aria-required="true" />
                  {:else}
                    <textarea id="{id}-{i}" class="input mt-1 block max-h-40 resize-none field-sizing-content" rows="1" autocomplete="off" bind:value={answer.value} disabled={working !== null} aria-required="true"></textarea>
                  {/if}
                </div>
              {/if}
            {/each}
          </div>
        {:else}
          <p class="text-sm text-ink-2">{T.noFields}</p>
        {/if}
      </section>
    </div>

    <footer class="border-t border-line bg-sunk px-5 py-3 sm:px-6">
      <div role="alert">
        {#if problem && message}
          <div class="mb-3 rounded-ctl border border-danger-line bg-danger-soft px-3.5 py-2.5 text-sm text-ink-2" data-testid="access-problem">
            <p><span class="font-semibold text-danger">{message.title}.</span> {message.text}</p>
            {#if problem.status !== 0 && problem.message}<p class="mt-1 font-mono text-xs [overflow-wrap:anywhere]">{problem.message}</p>{/if}
            <div class="mt-2 flex flex-wrap gap-2">
              {#if unsure}<button type="button" class="btn btn-sm" disabled={working !== null} onclick={reload}>{#if working === 'reload'}<Spinner size={15} />{/if}{T.again}</button>
              {:else if outdated || problem.code === 'invalid_request'}<button type="button" class="btn btn-sm" disabled={working !== null} onclick={reload}>{#if working === 'reload'}<Spinner size={15} />{/if}{T.reload}</button>{/if}
              <a class="btn btn-sm" href={page} target="_blank" rel="noopener noreferrer">{T.openHub}<ExternalLink size={14} aria-hidden="true" /><span class="sr-only"> {S.common.newTab}</span></a>
            </div>
          </div>
        {:else if outdated}
          <p class="mb-3 flex items-center gap-2 text-sm text-ink-2"><Spinner size={15} />{T.changedLoading}</p>
        {/if}
      </div>
      <div class="text-sm" data-testid="missing">
        {#if outdated || (complete && problem)}<!-- The problem has the place. -->{:else if complete}
          <p class="flex items-start gap-1.5"><CircleCheck size={16} class="mt-0.5 shrink-0 text-ok" aria-hidden="true" />{answers.length ? T.complete : T.nothingMissing}</p>
        {:else}
          <p class="font-semibold text-sun-ink">{T.missing(missing.length + (unread ? 1 : 0))}</p>
          <ul class="mt-1.5 flex max-h-20 flex-wrap gap-1.5 overflow-y-auto p-0.5">
            {#if unread}<li class="max-w-full"><button type="button" class="chip" aria-label={T.goTo(T.readNew)} onclick={() => goTo('read')}><span class="max-w-64 truncate">{T.readNew}</span></button></li>{/if}
            {#each missing as { answer, i } (i)}
              <li class="max-w-full"><button type="button" class="chip" aria-label={T.goTo(answer.field.name)} onclick={() => goTo(i)}><span class="max-w-64 truncate">{answer.field.name}</span></button></li>
            {/each}
          </ul>
        {/if}
        <p class="sr-only" role="status">{ready ? T.complete : ''}</p>
      </div>
      <p id="{id}-what" class="mt-2 text-sm text-ink-2">{T.sendText}</p>
      <div class="mt-3 flex gap-2 sm:justify-end">
        <button type="button" class="btn min-h-10" disabled={working === 'send'} onclick={close}>{S.common.cancel}</button>
        <button type="button" class="btn btn-primary min-h-10 min-w-0 whitespace-normal! [overflow-wrap:anywhere] max-sm:flex-1" aria-disabled={!ready || working !== null} aria-describedby="{id}-what" onclick={send}>
          {#if working === 'send'}<Spinner size={16} />{T.sending}{:else}<span class="line-clamp-2">{button}</span>{/if}
        </button>
      </div>
    </footer>
  </div>
</Dialog>

<style>
  :global(dialog.modal.access-dialog) {
    width: min(44rem, calc(100vw - 2rem));
    overflow: hidden;
  }
  .sheet {
    max-height: calc(100dvh - 2rem - 2px);
  }
  .body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  /* A very low window, like a phone on its side: everything scrolls together. */
  @media (height < 36rem) {
    :global(dialog.modal.access-dialog) {
      overflow-y: auto;
    }
    .sheet {
      max-height: none;
    }
    .body {
      overflow: visible;
    }
  }
</style>
