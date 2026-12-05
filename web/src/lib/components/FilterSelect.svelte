<script lang="ts" generics="T extends string">
  import Check from '@lucide/svelte/icons/check';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import { tick, type Component } from 'svelte';

  // A compact pill, "Label  Value ⌄", that opens a list of choices. Its name is the visible text (WCAG 2.5.3). A button and a listbox,
  // like the file picker of the data preview: the keyboard works as in a native select.
  let {
    label,
    value,
    options,
    onchange,
    active = false,
    icon: Icon,
    align = 'start',
    class: extra = '',
  }: {
    label: string;
    value: T;
    /** `short` is the text in the pill; `label` the text in the list. `count` stands at the right of the list. */
    options: { value: T; label: string; short?: string; count?: number }[];
    onchange: (value: T) => void;
    /** Marks a filter in use. */
    active?: boolean;
    icon?: Component<{ size?: number; class?: string; 'aria-hidden'?: 'true' }>;
    /** The side of the pill where the list lines up. */
    align?: 'start' | 'end';
    class?: string;
  } = $props();

  const id = `pick-${Math.random().toString(36).slice(2, 8)}`;
  let open = $state(false);
  let index = $state(0);
  let button = $state<HTMLButtonElement>();
  let list = $state<HTMLUListElement>();
  let typed = '';
  let typedAt = 0;

  const current = $derived(options.find((option) => option.value === value) ?? options[0]);

  async function show() {
    index = Math.max(0, options.findIndex((option) => option.value === value));
    open = true;
    await tick();
    list?.focus();
    scrollToActive();
  }

  function close(focusButton = true) {
    open = false;
    if (focusButton) button?.focus();
  }

  function choose(i: number) {
    const option = options[i];
    close();
    if (option && option.value !== value) onchange(option.value);
  }

  function scrollToActive() {
    list?.querySelector(`#${id}-${index}`)?.scrollIntoView({ block: 'nearest' });
  }

  function onbuttonkey(event: KeyboardEvent) {
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    event.preventDefault();
    void show();
  }

  async function onlistkey(event: KeyboardEvent) {
    const last = options.length - 1;
    if (event.key === 'ArrowDown') index = Math.min(last, index + 1);
    else if (event.key === 'ArrowUp') index = Math.max(0, index - 1);
    else if (event.key === 'Home' || event.key === 'PageUp') index = 0;
    else if (event.key === 'End' || event.key === 'PageDown') index = last;
    else if (event.key === 'Enter' || event.key === ' ') choose(index);
    else if (event.key === 'Escape') close();
    else if (event.key === 'Tab') return close(false);
    else if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
      // Type the first letters to jump, as in a native select.
      typed = event.timeStamp - typedAt < 700 ? typed + event.key.toLowerCase() : event.key.toLowerCase();
      typedAt = event.timeStamp;
      const find = (text: string) => options.findIndex((option) => option.label.toLowerCase().startsWith(text));
      let found = find(typed);
      // No match for the letters so far: start again from this one.
      if (found < 0 && typed.length > 1) found = find((typed = event.key.toLowerCase()));
      if (found >= 0) index = found;
    } else return;
    event.preventDefault();
    await tick();
    scrollToActive();
  }

  function onfocusout(event: FocusEvent) {
    const next = event.relatedTarget as Node | null;
    if (open && !(event.currentTarget as HTMLElement).contains(next)) close(false);
  }
</script>

<div class="relative min-w-0 {extra}" {onfocusout}>
  <button
    bind:this={button}
    type="button"
    class="pill w-full"
    data-active={active || undefined}
    aria-haspopup="listbox"
    aria-expanded={open}
    aria-controls={open ? `${id}-list` : undefined}
    aria-label="{label}: {current?.short ?? current?.label}"
    onclick={() => (open ? close() : show())}
    onkeydown={onbuttonkey}
  >
    {#if Icon}<Icon size={15} class="shrink-0 text-ink-3" aria-hidden="true" />{/if}
    <span class="shrink-0 font-normal text-ink-3">{label}</span>
    <!-- All values in one cell: the pill is as wide as the longest, so a choice moves nothing. -->
    <span class="grid min-w-0 flex-1 text-left">
      {#each options as option (option.value)}
        <span class={['col-start-1 row-start-1 truncate', option !== current && 'invisible']}>{option.short ?? option.label}</span>
      {/each}
    </span>
    <ChevronDown size={15} class="shrink-0 text-ink-3 transition-transform {open ? 'rotate-180' : ''}" aria-hidden="true" />
  </button>

  {#if open}
    <ul
      bind:this={list}
      id="{id}-list"
      role="listbox"
      tabindex="-1"
      aria-label={label}
      aria-activedescendant="{id}-{index}"
      class={['pop card absolute top-full z-20 mt-1.5 max-h-[min(20rem,60dvh)] min-w-full overflow-y-auto p-1 outline-none', align === 'end' ? 'right-0' : 'left-0']}
      onkeydown={onlistkey}
      onmousedown={(event) => event.preventDefault()}
    >
      {#each options as option, i (option.value)}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li
          id="{id}-{i}"
          role="option"
          aria-selected={option.value === value}
          class={['flex min-h-9 cursor-pointer items-center gap-2 rounded-md px-2.5 text-sm whitespace-nowrap', i === index && 'bg-raised', option.value === value ? 'font-semibold text-ink' : option.count === 0 ? 'text-ink-3' : 'text-ink-2']}
          onclick={() => choose(i)}
          onpointermove={() => (index = i)}
        >
          <Check size={15} class={['shrink-0 text-sun-strong', option.value !== value && 'invisible']} aria-hidden="true" />
          <span class="min-w-0 flex-1 truncate">{option.label}</span>
          {#if option.count !== undefined}<span class="nums ml-4 shrink-0 text-xs font-normal text-ink-3">{option.count.toLocaleString('en')}</span>{/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    min-width: 0;
    min-height: 2.25rem;
    padding: 0 0.6rem 0 0.7rem;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-ctl);
    background: var(--surface);
    color: var(--ink);
    font-size: 0.875rem;
    font-weight: 600;
    line-height: 1.25rem;
    white-space: nowrap;
    transition:
      background-color 120ms,
      border-color 120ms;
  }
  .pill:hover {
    background: var(--raised);
  }
  .pill[data-active] {
    border-color: var(--sun-strong);
    background: var(--sun-soft);
  }
  .pop {
    box-shadow: var(--shadow-pop);
  }
  @media (forced-colors: active) {
    .pill[data-active] {
      outline: 2px solid Highlight;
    }
    li.bg-raised {
      outline: 2px solid Highlight;
    }
  }
</style>
