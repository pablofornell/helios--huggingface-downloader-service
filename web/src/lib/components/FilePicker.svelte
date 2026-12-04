<script lang="ts">
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import FileIcon from '@lucide/svelte/icons/file';
  import Search from '@lucide/svelte/icons/search';
  import { tick } from 'svelte';
  import { S } from '../strings';

  // Chooses one file from many (a dataset can have thousands). The list draws at most CAP rows.
  let { files, value, onchoose }: { files: string[]; value: string; onchoose: (path: string) => void } = $props();

  const CAP = 150;
  const id = `files-${Math.random().toString(36).slice(2, 8)}`;
  let open = $state(false);
  let query = $state('');
  let index = $state(0);
  let button = $state<HTMLButtonElement>();
  let input = $state<HTMLInputElement>();
  let list = $state<HTMLUListElement>();

  const lower = $derived(files.map((path) => path.toLowerCase()));
  const found = $derived.by(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) {
      // Without a search: the files around the current one.
      const at = Math.max(0, files.indexOf(value));
      const start = Math.max(0, Math.min(at - Math.floor(CAP / 2), files.length - CAP));
      return { paths: files.slice(start, start + CAP), total: files.length };
    }
    const words = needle.split(/\s+/);
    const paths: string[] = [];
    let total = 0;
    lower.forEach((path, i) => {
      if (!words.every((word) => path.includes(word))) return;
      total += 1;
      if (paths.length < CAP) paths.push(files[i]!);
    });
    return { paths, total };
  });

  async function show() {
    query = '';
    open = true;
    index = Math.max(0, found.paths.indexOf(value));
    await tick();
    input?.focus();
    scrollToActive('center');
  }

  function close(focusButton = true) {
    open = false;
    if (focusButton) button?.focus();
  }

  function choose(path: string) {
    close();
    if (path !== value) onchoose(path);
  }

  function scrollToActive(block: ScrollLogicalPosition = 'nearest') {
    list?.querySelector(`#${id}-${index}`)?.scrollIntoView({ block });
  }

  async function onkeydown(event: KeyboardEvent) {
    const last = found.paths.length - 1;
    if (event.key === 'ArrowDown') index = Math.min(last, index + 1);
    else if (event.key === 'ArrowUp') index = Math.max(0, index - 1);
    else if (event.key === 'PageDown') index = Math.min(last, index + 10);
    else if (event.key === 'PageUp') index = Math.max(0, index - 10);
    else if (event.key === 'Enter') {
      const path = found.paths[index];
      if (path) choose(path);
    } else if (event.key === 'Escape') close();
    else return;
    event.preventDefault();
    await tick();
    scrollToActive();
  }

  function onfocusout(event: FocusEvent) {
    const next = event.relatedTarget as Node | null;
    if (open && !(event.currentTarget as HTMLElement).contains(next)) close(false);
  }

  /** The folder quiet, the name strong. */
  const split = (path: string): [string, string] => {
    const cut = path.lastIndexOf('/') + 1;
    return [path.slice(0, cut), path.slice(cut)];
  };
</script>

<!-- On small screens the list takes the width of the whole row, buttons included. -->
<div class="relative min-w-0 flex-1 max-sm:static" {onfocusout}>
  <button
    bind:this={button}
    type="button"
    class="input flex items-center gap-2 text-left hover:border-ink-3"
    aria-haspopup="listbox"
    aria-expanded={open}
    aria-label={S.preview.chooseFile(value, files.indexOf(value) + 1, files.length)}
    onclick={() => (open ? close() : show())}
    data-testid="file-picker"
  >
    <FileIcon size={16} class="shrink-0 text-ink-3" aria-hidden="true" />
    <span class="min-w-0 flex-1 py-0.5 font-mono text-sm [overflow-wrap:anywhere]"><span class="text-ink-3 max-sm:block max-sm:text-xs">{split(value)[0]}</span><span class="font-medium">{split(value)[1]}</span></span>
    {#if files.length > 1}<span class="nums shrink-0 text-xs text-ink-3 max-sm:hidden" aria-hidden="true">{S.preview.position(files.indexOf(value) + 1, files.length)}</span>{/if}
    <ChevronDown size={17} class="shrink-0 text-ink-3 transition-transform {open ? 'rotate-180' : ''}" aria-hidden="true" />
  </button>

  {#if open}
    <div class="pop card absolute inset-x-0 top-full z-20 mt-1.5 overflow-hidden">
      <div class="relative border-b border-line p-2">
        <Search size={16} class="pointer-events-none absolute top-1/2 left-4.5 -translate-y-1/2 text-ink-3" aria-hidden="true" />
        <input
          bind:this={input}
          bind:value={query}
          oninput={() => (index = 0)}
          {onkeydown}
          type="search"
          class="input min-h-9! pl-8! text-sm!"
          role="combobox"
          aria-expanded="true"
          aria-controls="{id}-list"
          aria-activedescendant={found.paths.length ? `${id}-${index}` : undefined}
          aria-autocomplete="list"
          aria-label={S.preview.findFile}
          placeholder={S.preview.findFile}
          autocomplete="off"
          spellcheck="false"
        />
      </div>
      <!-- The input keeps the focus while the pointer chooses. -->
      <ul bind:this={list} onmousedown={(event) => event.preventDefault()} id="{id}-list" role="listbox" aria-label={S.preview.file} class="max-h-[min(22rem,50dvh)] overflow-y-auto py-1">
        {#each found.paths as path, i (path)}
          {@const [folder, name] = split(path)}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <li
            id="{id}-{i}"
            role="option"
            aria-selected={path === value}
            class="mx-1 flex cursor-pointer items-center gap-2 rounded-md px-2.5 py-1.5 font-mono text-xs [overflow-wrap:anywhere] {i === index ? 'bg-raised' : ''} {path === value ? 'font-medium' : ''}"
            onclick={() => choose(path)}
            onpointermove={() => (index = i)}
          >
            <span class="min-w-0 flex-1"><span class="text-ink-3">{folder}</span><span class={path === value ? 'text-ink' : 'text-ink-2'}>{name}</span></span>
            {#if path === value}<span class="size-1.5 shrink-0 rounded-full bg-sun-strong" aria-hidden="true"></span>{/if}
          </li>
        {:else}
          <li class="px-3 py-4 text-center font-sans text-sm text-ink-2" role="presentation">{S.preview.noFileMatch}</li>
        {/each}
      </ul>
      {#if found.total > found.paths.length}
        <p class="nums border-t border-line bg-sunk px-3 py-1.5 text-xs text-ink-3" role="status">{S.preview.filesShown(found.paths.length, found.total)}</p>
      {/if}
    </div>
  {/if}
</div>

<style>
  .pop {
    box-shadow: var(--shadow-pop);
  }
</style>
