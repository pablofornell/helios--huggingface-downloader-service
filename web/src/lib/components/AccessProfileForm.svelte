<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text';
  import Plus from '@lucide/svelte/icons/plus';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import { onMount, tick } from 'svelte';
  import type { FullAutoFill } from 'svelte/elements';
  import { labelKey } from '../access';
  import { ApiError, api } from '../api/client';
  import type { AccessProfile } from '../api/types';
  import { countries, isCountry } from '../countries';
  import { toasts } from '../state/toasts.svelte';
  import { explain, S } from '../strings';
  import ErrorState from './ErrorState.svelte';
  import Spinner from './Spinner.svelte';

  const T = S.profile;
  const MAX_TEXT = 500;
  const MAX_ROWS = 50;
  const id = $props.id();

  type TextKey = keyof typeof T.fields;
  interface Row {
    key: number;
    label: string;
    value: string;
  }

  const EMPTY: AccessProfile = {
    first_name: '', last_name: '', email: '', date_of_birth: '', country: '', affiliation: '', job_title: '', website: '',
    intended_use: '', accept_terms: false, custom: [],
  };

  /** The order for comparing. */
  const KEYS = [...Object.keys(EMPTY), 'label', 'value'];

  let saved = $state.raw<AccessProfile | null>(null);
  let form = $state<Omit<AccessProfile, 'custom'>>({ ...EMPTY });
  let rows = $state<Row[]>([]);
  let loadError = $state.raw<ApiError | null>(null);
  let problem = $state.raw<ApiError | null>(null);
  let saving = $state(false);
  let checked = $state(false);
  let badDate = $state(false);
  let element: HTMLElement;
  let dateInput = $state<HTMLInputElement>();
  let nextKey = 1;

  const today = new Date().toISOString().slice(0, 10);

  const people: { key: TextKey; complete: FullAutoFill; mode?: 'email' | 'url' }[] = [
    { key: 'first_name', complete: 'given-name' },
    { key: 'last_name', complete: 'family-name' },
    { key: 'email', complete: 'email', mode: 'email' },
  ];
  const work: typeof people = [
    { key: 'affiliation', complete: 'organization' },
    { key: 'job_title', complete: 'organization-title' },
  ];

  const website: (typeof people)[number] = { key: 'website', complete: 'url', mode: 'url' };

  function show(profile: AccessProfile) {
    const { custom, ...rest } = profile;
    saved = profile;
    form = { ...rest };
    rows = custom.map((row) => ({ key: nextKey++, ...row }));
    checked = false;
    badDate = false;
    problem = null;
  }

  async function load() {
    loadError = null;
    try {
      show(await api.accessProfile());
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      loadError = error;
    }
  }

  onMount(() => void load());

  const filledRows = $derived(rows.filter((row) => row.label.trim() || row.value.trim()));
  const wanted = $derived<AccessProfile>({
    ...form,
    custom: filledRows.map(({ label, value }) => ({ label: label.trim(), value: value.trim() })),
  });
  // The date field can hold half a date, which its value does not tell.
  const dirty = $derived(saved !== null && (badDate || JSON.stringify(wanted, KEYS) !== JSON.stringify(saved, KEYS)));

  /** Only the second of two equal names is wrong. */
  function rowProblem(row: Row): string | null {
    const label = row.label.trim();
    if (!label && !row.value.trim()) return null;
    if (!/[\p{L}\p{N}]/u.test(label)) return T.rowLabelMissing;
    if (!row.value.trim()) return T.rowValueMissing;
    const twin = rows.find((other) => other.label.trim() && labelKey(other.label) === labelKey(label));
    return twin && twin.key !== row.key ? T.rowTwice : null;
  }
  const rowProblems = $derived(new Map(rows.map((row) => [row.key, rowProblem(row)])));
  const problems = $derived([...rowProblems.values()].filter(Boolean).length + (badDate ? 1 : 0));

  async function addRow() {
    rows.push({ key: nextKey++, label: '', value: '' });
    await tick();
    document.getElementById(`${id}-label-${rows.at(-1)!.key}`)?.focus();
  }

  async function removeRow(key: number) {
    const at = rows.findIndex((row) => row.key === key);
    rows.splice(at, 1);
    await tick();
    const next = rows[Math.min(at, rows.length - 1)];
    document.getElementById(next ? `${id}-remove-${next.key}` : `${id}-add`)?.focus();
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!dirty || saving) return;
    checked = true;
    if (problems) {
      await tick();
      element.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus();
      return;
    }
    // Disabled fields lose the focus.
    const focused = document.activeElement as HTMLElement | null;
    saving = true;
    problem = null;
    try {
      const answer = await api.saveAccessProfile(wanted);
      show(answer);
      toasts.show({ kind: 'ok', title: T.saved });
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      problem = error;
    } finally {
      saving = false;
      await tick();
      if (focused?.isConnected) focused.focus({ preventScroll: true });
      if (document.activeElement === document.body) element.querySelector<HTMLElement>('h2')?.focus({ preventScroll: true });
    }
  }

  function discard() {
    if (!saved) return;
    show(saved);
    // Also removes half a date.
    if (dateInput) dateInput.value = saved.date_of_birth;
    element.querySelector<HTMLElement>('h2')?.focus({ preventScroll: true });
  }
</script>

{#snippet text(field: (typeof people)[number])}
  <div>
    <label class="text-sm font-semibold" for="{id}-{field.key}">{T.fields[field.key]}</label>
    <input id="{id}-{field.key}" class="input mt-1" type="text" inputmode={field.mode} autocomplete={field.complete} maxlength={MAX_TEXT} autocapitalize={field.mode ? 'off' : undefined} spellcheck="false" bind:value={form[field.key]} />
  </div>
{/snippet}

<section bind:this={element} class="card mt-5" aria-labelledby="set-access" aria-busy={!saved && !loadError} data-testid="access-profile">
  <div class="flex gap-4 p-5 pb-0 sm:p-6 sm:pb-0">
    <span class="flex size-10 shrink-0 items-center justify-center rounded-full bg-raised text-ink-3" aria-hidden="true"><FileText size={19} /></span>
    <div class="min-w-0">
      <h2 id="set-access" tabindex="-1" class="text-lg font-semibold">{T.title}</h2>
      <p class="text-ink-2">{T.text}</p>
    </div>
  </div>

  {#if loadError && !saved}
    <ErrorState error={loadError} title={T.failedTitle} onretry={load} />
  {:else}
    <form onsubmit={save} novalidate>
      <!-- The empty form keeps the place while the answers load. -->
      <fieldset class="px-5 pt-5 pb-6 sm:px-6" disabled={!saved || saving}>
        <legend class="sr-only">{T.title}</legend>
        <h3 class="eyebrow">{T.groups.person}</h3>
        <div class="mt-2 grid gap-x-4 gap-y-3.5 sm:grid-cols-2">
          {#each people as field (field.key)}{@render text(field)}{/each}
          <div>
            <label class="text-sm font-semibold" for="{id}-date_of_birth">{T.fields.date_of_birth}</label>
            <input id="{id}-date_of_birth" bind:this={dateInput} class="input mt-1" type="date" autocomplete="bday" min="1900-01-01" max={today} bind:value={form.date_of_birth} oninput={(event) => (badDate = event.currentTarget.validity.badInput)} onblur={(event) => (badDate = event.currentTarget.validity.badInput)} aria-invalid={checked && badDate ? 'true' : undefined} aria-describedby="{id}-date-problem" />
            <p id="{id}-date-problem" class="text-sm text-danger">{checked && badDate ? T.badDate : ''}</p>
          </div>
          <div>
            <label class="text-sm font-semibold" for="{id}-country">{T.fields.country}</label>
            <select id="{id}-country" class="input mt-1" autocomplete="country" bind:value={form.country}>
              <option value="">{T.noCountry}</option>
              {#if form.country && !isCountry(form.country)}<option value={form.country}>{form.country}</option>{/if}
              {#each countries as country (country.code)}<option value={country.code}>{country.name}</option>{/each}
            </select>
          </div>
          {@render text(website)}
        </div>

        <h3 class="eyebrow mt-6">{T.groups.work}</h3>
        <div class="mt-2 grid gap-x-4 gap-y-3.5 sm:grid-cols-2">
          {#each work as field (field.key)}{@render text(field)}{/each}
          <div class="sm:col-span-2">
            <label class="text-sm font-semibold" for="{id}-intended_use">{T.fields.intended_use}</label>
            <textarea id="{id}-intended_use" class="input mt-1 block min-h-18" rows="2" maxlength={MAX_TEXT} bind:value={form.intended_use}></textarea>
          </div>
        </div>

        <h3 id="{id}-custom" class="eyebrow mt-6">{T.custom}</h3>
        <p class="text-sm text-ink-2">{T.customText}</p>
        {#if rows.length}
          <ul class="mt-3 space-y-3" aria-labelledby="{id}-custom" data-testid="custom-rows">
            {#each rows as row, i (row.key)}
              {@const wrong = checked ? rowProblems.get(row.key) : null}
              <li>
                <div class="grid grid-cols-[minmax(0,1fr)_2.5rem] gap-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_2.5rem]">
                  <input id="{id}-label-{row.key}" class="input" aria-label={T.customLabelOf(i + 1)} placeholder={T.customLabel} maxlength={MAX_TEXT} autocomplete="off" bind:value={row.label} aria-invalid={wrong && wrong !== T.rowValueMissing ? 'true' : undefined} aria-describedby={wrong ? `${id}-wrong-${row.key}` : undefined} />
                  <input class="input max-sm:order-3" aria-label={T.customValueOf(i + 1)} placeholder={T.customValue} maxlength={MAX_TEXT} autocomplete="off" bind:value={row.value} aria-invalid={wrong === T.rowValueMissing ? 'true' : undefined} aria-describedby={wrong ? `${id}-wrong-${row.key}` : undefined} />
                  <button id="{id}-remove-{row.key}" type="button" class="btn btn-ghost btn-icon size-10! max-sm:order-2" aria-label={T.removeRow(row.label.trim() || T.rowFallback(i + 1))} onclick={() => removeRow(row.key)}><Trash2 size={17} aria-hidden="true" /></button>
                </div>
                {#if wrong}<p id="{id}-wrong-{row.key}" class="mt-1 text-sm text-danger">{wrong}</p>{/if}
              </li>
            {/each}
          </ul>
        {/if}
        <button id="{id}-add" type="button" class="btn mt-3" disabled={!saved || saving || rows.length >= MAX_ROWS} onclick={addRow}><Plus size={17} aria-hidden="true" />{T.add}</button>

        <label class="mt-6 flex items-start gap-3.5 rounded-card border border-line px-4 py-3.5">
          <span class="relative mt-0.5 inline-flex shrink-0">
            <input class="switch" type="checkbox" role="switch" bind:checked={form.accept_terms} aria-describedby="{id}-accept" aria-labelledby="{id}-accept-title" />
          </span>
          <span class="min-w-0">
            <span id="{id}-accept-title" class="block font-semibold">{T.accept}</span>
            <span id="{id}-accept" class="block text-sm text-ink-2">{T.acceptText} <strong class="font-semibold text-ink">{T.acceptNever}</strong></span>
          </span>
        </label>
      </fieldset>

      <div class="flex min-h-15 flex-wrap items-center justify-between gap-x-4 gap-y-2 rounded-b-card border-t border-line bg-sunk px-5 py-2.5 sm:px-6">
        <div class="min-w-0 flex-1 basis-60 text-sm">
          <div role="alert">
            {#if problem}
              {@const known = explain(problem.code)}
              <p class="text-danger"><span class="font-semibold">{known.title}.</span> {problem.code === 'invalid_request' ? problem.message : known.text}</p>
            {:else if checked && problems}
              <p class="text-danger">{T.problems(problems)}</p>
            {/if}
          </div>
          {#if !problem && !(checked && problems)}<p class="text-ink-2" role="status">{dirty ? T.unsaved : T.stored}</p>{/if}
        </div>
        <div class="flex gap-2 max-sm:w-full">
          <button type="button" class="btn btn-ghost max-sm:flex-1" disabled={!dirty || saving} onclick={discard}>{T.discard}</button>
          <button type="submit" class={['btn max-sm:flex-1', dirty && 'btn-primary']} disabled={!dirty || saving}>{#if saving}<Spinner size={16} />{T.saving}{:else}{T.save}{/if}</button>
        </div>
      </div>
    </form>
  {/if}
</section>

<style>
  .switch {
    appearance: none;
    width: 2.5rem;
    height: 1.4rem;
    border: 1px solid var(--control);
    border-radius: 999px;
    background: var(--raised);
    cursor: inherit;
    transition:
      background-color 120ms,
      border-color 120ms;
  }
  .switch::before {
    content: '';
    display: block;
    width: 1rem;
    height: 1rem;
    margin: 0.125rem;
    border-radius: 50%;
    background: var(--control);
    transition: translate 120ms;
  }
  .switch:checked {
    border-color: var(--sun-strong);
    background: var(--sun);
  }
  .switch:checked::before {
    background: var(--on-sun);
    translate: 1.1rem;
  }
  @media (forced-colors: active) {
    .switch {
      forced-color-adjust: none;
      background: Canvas;
      border-color: ButtonText;
    }
    .switch::before {
      background: ButtonText;
    }
    .switch:checked {
      background: Highlight;
    }
  }
</style>
