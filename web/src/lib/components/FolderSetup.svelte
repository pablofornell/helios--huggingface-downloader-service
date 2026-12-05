<script lang="ts" module>
  import { ApiError } from '../api/client';
  import { explain, S } from '../strings';

  const overlaps = (a: string, b: string) => a === b || a.startsWith(`${b}/`) || b.startsWith(`${a}/`);

  /** Finds before the test a folder that the server would refuse because it overlaps `other`. */
  export const apartFrom =
    (other: string | null | undefined) =>
    (path: string): ApiError | null =>
      other && overlaps(path, other) ? new ApiError('invalid_request', '', 400) : null;

  /** A refusal of the server comes with its reason. The page's own check has none. */
  export function folderProblem(error: ApiError): { title: string; text: string } {
    if (error.code === 'invalid_request') return error.message ? S.settings.datasets.refused : S.settings.datasets.overlap;
    if (error.code === 'invalid_state') return S.settings.datasets.busy;
    return explain(error.code);
  }
</script>

<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Minus from '@lucide/svelte/icons/minus';
  import X from '@lucide/svelte/icons/x';
  import { api } from '../api/client';
  import type { StorageTest } from '../api/types';
  import { bytes } from '../format';
  import { confirm } from '../state/confirm.svelte';
  import { toasts } from '../state/toasts.svelte';
  import Notice from './Notice.svelte';
  import Spinner from './Spinner.svelte';

  // Choose, test, initialize and use a folder on the server. The settings use it for each folder.
  let {
    name,
    label,
    saved,
    placeholder,
    hint,
    testid,
    steps = false,
    testWhat,
    stale = false,
    check,
    describe = folderProblem,
    onuse,
    oncancel,
    input = $bindable(),
  }: {
    /** The id of the field. The hint and the problem use it too. */
    name: string;
    label: string;
    /** The folder that the server uses now. */
    saved: string | null;
    placeholder: string;
    hint: string;
    testid: string;
    /** Show the four steps above the field. */
    steps?: boolean;
    /** Read after “Test” by screen readers, when the page has more than one Test button. */
    testWhat?: string;
    /** The folder in use must be saved again. */
    stale?: boolean;
    /** A problem that the page finds before it asks the server. */
    check?: (path: string) => ApiError | null;
    describe?: (error: ApiError) => { title: string; text: string };
    onuse: (path: string) => Promise<void>;
    /** Shows a Cancel button next to Test. */
    oncancel?: () => void;
    input?: HTMLInputElement;
  } = $props();

  const T = S.settings;

  let path = $state('');
  let edited = false;
  let result = $state.raw<StorageTest | null>(null);
  let problem = $state.raw<ApiError | null>(null);
  let working = $state<'test' | 'initialize' | 'use' | null>(null);

  $effect(() => {
    const value = saved;
    if (!edited) path = value ?? '';
  });

  const trimmed = $derived(path.trim().replace(/(.)\/+$/, '$1'));
  const tested = $derived(result && result.path.replace(/(.)\/+$/, '$1') === trimmed ? result : null);
  const inUse = $derived(Boolean(saved) && trimmed === saved);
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
    const early = check?.(trimmed);
    if (early) {
      result = null;
      problem = early;
      return;
    }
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
      await onuse(trimmed);
      edited = false;
    });

</script>

{#snippet mark(good: boolean, texts: [string, string], soft = false)}
  <li class="flex items-center gap-2">
    {#if good}<Check size={17} strokeWidth={2.6} class="shrink-0 text-ok" aria-hidden="true" />
    {:else if soft}<Minus size={17} strokeWidth={2.6} class="shrink-0 text-sun-ink" aria-hidden="true" />
    {:else}<X size={17} strokeWidth={2.6} class="shrink-0 text-danger" aria-hidden="true" />{/if}
    <span class={good ? '' : 'font-semibold'}>{texts[good ? 0 : 1]}</span>
  </li>
{/snippet}

{#if steps}
  <ol class="mt-6 grid grid-cols-4 gap-1.5" aria-label={T.stepsLabel} data-testid="steps">
    {#each T.steps as label, i (label)}
      <li aria-current={step === i ? 'step' : undefined} class={['border-t-3 pt-1.5 text-sm', i < step ? 'border-ok text-ink-2' : i === step ? 'border-sun-strong font-semibold' : 'border-line text-ink-3']}>
        {label}{#if i < step}<span class="sr-only"> {T.stepDone}</span>{/if}
      </li>
    {/each}
  </ol>
{/if}

<form class={steps ? 'mt-4' : ''} onsubmit={test}>
  <label class="font-semibold" for={name}>{label}</label>
  <div class="mt-1.5 flex flex-wrap gap-2">
    <input bind:this={input} id={name} class="input min-w-0 flex-1 basis-60 font-mono text-sm!" bind:value={path} oninput={() => { edited = true; problem = null; }} {placeholder} aria-describedby="{name}-hint {name}-problem" aria-invalid={problem ? 'true' : undefined} autocomplete="off" autocapitalize="off" spellcheck="false" />
    <div class="flex gap-2 max-sm:w-full">
      {#if oncancel}<button type="button" class="btn min-h-10 max-sm:flex-1" disabled={working !== null} onclick={oncancel}>{S.common.cancel}</button>{/if}
      <button type="submit" class="btn min-h-10 max-sm:flex-1 {step === 1 ? 'btn-primary' : ''}" disabled={!trimmed || working !== null}>{#if working === 'test'}<Spinner size={16} />{T.testing}{:else}{T.test}{/if}{#if testWhat}<span class="sr-only"> {testWhat}</span>{/if}</button>
    </div>
  </div>
  <p id="{name}-hint" class="mt-1.5 text-sm text-ink-3">{hint}</p>
  <div id="{name}-problem" role="alert">
    {#if problem}
      {@const known = describe(problem)}
      <p class="mt-2 text-danger"><span class="font-semibold">{known.title}.</span> {known.text}</p>
      {#if problem.message && problem.code !== 'offline' && problem.code !== 'path_not_allowed'}<p class="mt-1 font-mono text-xs text-ink-2 [overflow-wrap:anywhere]">{problem.message}</p>{/if}
    {/if}
  </div>
</form>

<div aria-live="polite">
  {#if tested}
    <div class="mt-4 rounded-card border border-line bg-sunk px-4 py-3.5" data-testid={testid}>
      <h3 class="sr-only">{T.resultFor(tested.path)}</h3>
      <div class="grid gap-x-8 gap-y-3 sm:grid-cols-2">
        <ul class="space-y-1.5">
          {@render mark(tested.exists, T.checks.exists)}
          {#if tested.exists}
            {@render mark(tested.writable, T.checks.writable)}
            {@render mark(tested.is_network, T.checks.network, true)}
            {@render mark(tested.initialized, T.checks.initialized, true)}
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
    {:else if !inUse || stale}
      <button type="button" class="btn btn-primary" disabled={working !== null} onclick={use}>{#if working === 'use'}<Spinner size={16} />{T.using}{:else}{T.use}{/if}</button>
    {:else}
      <p class="flex items-center gap-2 font-semibold text-ok"><CircleCheck size={18} aria-hidden="true" />{T.inUse}</p>
    {/if}
  </div>
{/if}
