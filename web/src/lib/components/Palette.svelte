<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right';
  import Box from '@lucide/svelte/icons/box';
  import Compass from '@lucide/svelte/icons/compass';
  import Copy from '@lucide/svelte/icons/copy';
  import Database from '@lucide/svelte/icons/database';
  import Download from '@lucide/svelte/icons/download';
  import LibraryIcon from '@lucide/svelte/icons/library';
  import LogOut from '@lucide/svelte/icons/log-out';
  import Monitor from '@lucide/svelte/icons/monitor';
  import Moon from '@lucide/svelte/icons/moon';
  import Pause from '@lucide/svelte/icons/pause';
  import Play from '@lucide/svelte/icons/play';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Search from '@lucide/svelte/icons/search';
  import SettingsIcon from '@lucide/svelte/icons/settings';
  import Sun from '@lucide/svelte/icons/sun';
  import { tick } from 'svelte';
  import { signOut } from '../actions';
  import type { RepoKind } from '../api/types';
  import { copyText } from '../clipboard';
  import { droppedLink, isRepo, parseInput, pastedRepo, repoKey } from '../modelref';
  import { live } from '../state/live.svelte';
  import { href, router } from '../state/router.svelte';
  import { theme } from '../state/theme.svelte';
  import { repoLabel, S } from '../strings';
  import Dialog from './Dialog.svelte';

  let { onclose }: { onclose: () => void } = $props();

  type Command = {
    id: string;
    group: string;
    label: string;
    icon: typeof Search;
    run: () => void;
    /** Shown only when the user typed something. */
    searchOnly?: boolean;
    /** Not filtered by the typed text. */
    always?: boolean;
  };

  let text = $state('');
  let index = $state(0);
  let list = $state<HTMLElement>();
  const groups = S.palette.groups;
  const go = (target: string) => () => router.go(target);

  const commands = $derived.by((): Command[] => {
    const parsed = parseInput(text);
    const out: Command[] = [];
    if (isRepo(parsed)) {
      // `owner/name` alone can be a model or a dataset. One that the server has comes first.
      const has = (kind: RepoKind) => live.byRepo.has(repoKey(kind, parsed.id));
      const both: RepoKind[] = has('dataset') && !has('model') ? ['dataset', 'model'] : ['model', 'dataset'];
      for (const kind of parsed.explicit ? [parsed.kind] : both) {
        out.push({ id: `open-${kind}`, group: groups.open, label: S.discover.openRepo(kind, parsed.id), icon: ArrowRight, run: go(href.repo(kind, parsed.id, parsed.revision)), always: true });
      }
    }
    if (parsed.kind === 'unsupported') return out;
    out.push(
      { id: 'discover', group: groups.go, label: S.palette.discover('model'), icon: Compass, run: go(href.discover()) },
      { id: 'datasets', group: groups.go, label: S.palette.discover('dataset'), icon: Compass, run: go(href.discover({ kind: 'dataset' })) },
      { id: 'downloads', group: groups.go, label: S.nav.downloads, icon: Download, run: go(href.downloads()) },
      { id: 'library', group: groups.go, label: S.nav.library, icon: LibraryIcon, run: go(href.library()) },
      { id: 'settings', group: groups.go, label: S.nav.settings, icon: SettingsIcon, run: go(href.settings()) },
    );
    for (const job of live.jobs) {
      const name = repoLabel(job.kind, job.model_id);
      if (job.state === 'running' || job.state === 'queued')
        out.push({ id: `pause-${job.id}`, group: groups.downloads, label: S.downloads.actionOn(S.downloads.actions.pause, name), icon: Pause, run: () => void live.act(job, 'pause') });
      if (job.state === 'paused')
        out.push({ id: `resume-${job.id}`, group: groups.downloads, label: S.downloads.actionOn(S.downloads.actions.resume, name), icon: Play, run: () => void live.act(job, 'resume') });
      if (job.state === 'failed')
        out.push({ id: `retry-${job.id}`, group: groups.downloads, label: S.downloads.actionOn(S.downloads.actions.retry, name), icon: RotateCcw, run: () => void live.act(job, 'retry') });
    }
    for (const job of live.done) {
      const offered = isRepo(parsed) && parsed.id === job.model_id && (!parsed.explicit || parsed.kind === job.kind);
      if (!offered)
        out.push({ id: `lib-${job.id}`, group: groups.library, label: S.discover.openRepo(job.kind, job.model_id), icon: job.kind === 'dataset' ? Database : Box, run: go(href.repo(job.kind, job.model_id, job.revision)), searchOnly: true });
      out.push(
        { id: `copy-${job.id}`, group: groups.library, label: S.palette.copyPath(repoLabel(job.kind, job.model_id)), icon: Copy, run: () => void copyText(job.destination), searchOnly: true },
      );
    }
    out.push(
      { id: 't-system', group: groups.actions, label: S.palette.themeTo(S.settings.themes.system), icon: Monitor, run: () => theme.set('system') },
      { id: 't-light', group: groups.actions, label: S.palette.themeTo(S.settings.themes.light), icon: Sun, run: () => theme.set('light') },
      { id: 't-dark', group: groups.actions, label: S.palette.themeTo(S.settings.themes.dark), icon: Moon, run: () => theme.set('dark') },
      { id: 'out', group: groups.actions, label: S.nav.signOut, icon: LogOut, run: () => void signOut() },
    );
    const needle = text.trim().toLowerCase();
    const words = needle.split(/\s+/).filter(Boolean);
    const found = out.filter((item) => {
      if (item.always) return true;
      if (!needle) return !item.searchOnly;
      const hay = item.label.toLowerCase();
      return words.every((word) => hay.includes(word));
    });
    if (needle) {
      if (isRepo(parsed) && parsed.explicit) return found;
      for (const kind of ['model', 'dataset'] as const) {
        found.push({ id: `hub-${kind}`, group: groups.search, label: S.palette.searchHub(kind, text.trim()), icon: Search, run: go(href.discover({ kind, q: text.trim() })), always: true });
      }
    }
    return found;
  });

  const notice = $derived.by(() => {
    const parsed = parseInput(text);
    return parsed.kind === 'unsupported' ? S.discover.unsupported[parsed.what] : null;
  });

  $effect(() => {
    void text;
    index = 0;
  });

  async function move(to: number) {
    const n = commands.length;
    if (!n) return;
    index = (to + n) % n;
    await tick();
    list?.querySelector(`#palette-${index}`)?.scrollIntoView({ block: 'nearest' });
  }

  function choose(command: Command | undefined) {
    if (!command) return;
    onclose();
    // After the dialog gave the focus back, so the new page can take it.
    setTimeout(command.run);
  }

  /** A pasted link opens at once, like in the search on Discover. */
  function onpaste(event: ClipboardEvent) {
    const repo = pastedRepo(event);
    if (!repo?.explicit) return;
    event.preventDefault();
    onclose();
    setTimeout(go(href.repo(repo.kind, repo.id, repo.revision)));
  }

  function ondrop(event: DragEvent) {
    const link = droppedLink(event);
    if (!link) return;
    event.preventDefault();
    text = link;
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (event.key === 'ArrowDown') void move(index + 1);
    else if (event.key === 'ArrowUp') void move(index - 1);
    else if (event.key === 'Home' && event.ctrlKey) void move(0);
    else if (event.key === 'End' && event.ctrlKey) void move(commands.length - 1);
    else if (event.key === 'Enter') choose(commands[index]);
    else return;
    event.preventDefault();
  }
</script>

<Dialog labelledby="palette-title" class="palette" {onclose}>
  <h2 id="palette-title" class="sr-only">{S.palette.title}</h2>
  <div class="flex items-center gap-3 border-b border-line px-4">
    <Search size={19} class="shrink-0 text-ink-3" aria-hidden="true" />
    <!-- svelte-ignore a11y_autofocus -->
    <input
      bind:value={text}
      {onkeydown}
      {onpaste}
      {ondrop}
      autofocus
      type="text"
      class="h-14 w-full min-w-0 bg-transparent text-lg outline-none"
      placeholder={S.palette.placeholder}
      aria-label={S.palette.title}
      role="combobox"
      aria-expanded="true"
      aria-controls="palette-list"
      aria-autocomplete="list"
      aria-activedescendant={commands.length ? `palette-${index}` : undefined}
      autocomplete="off"
      autocapitalize="off"
      spellcheck="false"
    />
  </div>
  <div bind:this={list} id="palette-list" role="listbox" aria-label={S.palette.title} class="max-h-[min(24rem,55dvh)] overflow-y-auto p-2">
    {#each commands as command, i (command.id)}
      {@const Icon = command.icon}
      {#if i === 0 || commands[i - 1]?.group !== command.group}
        <div class="eyebrow px-3 pt-2 pb-1" role="presentation">{command.group}</div>
      {/if}
      <!-- The input keeps the focus; arrow keys and Enter work there. -->
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <div
        id="palette-{i}"
        role="option"
        tabindex="-1"
        aria-selected={i === index}
        class={['flex min-h-10 cursor-pointer items-center gap-3 rounded-ctl px-3 py-1.5', i === index && 'bg-sun-soft']}
        onpointermove={() => (index = i)}
        onclick={() => choose(command)}
      >
        <Icon size={17} class={i === index ? 'shrink-0 text-sun-ink' : 'shrink-0 text-ink-3'} aria-hidden="true" />
        <span class="min-w-0 flex-1 truncate">{command.label}</span>
      </div>
    {:else}
      <p class="px-3 py-6 text-center text-ink-2">{notice ?? S.palette.empty}</p>
    {/each}
  </div>
  <div class="hidden gap-4 border-t border-line bg-sunk px-4 py-2 text-2xs text-ink-3 sm:flex" aria-hidden="true">
    <span><kbd class="key">{S.palette.keys.up}</kbd> <kbd class="key">{S.palette.keys.down}</kbd> {S.palette.hintMove}</span>
    <span><kbd class="key">{S.palette.keys.enter}</kbd> {S.palette.hintSelect}</span>
    <span><kbd class="key">{S.palette.keys.escape}</kbd> {S.palette.hintClose}</span>
  </div>
  <div class="sr-only" role="status">{notice ?? S.palette.count(commands.length)}</div>
</Dialog>

<style>
  :global(dialog.modal.palette) {
    margin-top: min(6rem, 8dvh);
    width: min(38rem, calc(100vw - 1.5rem));
    overflow: hidden;
  }
  .key {
    border: 1px solid var(--line);
    border-radius: 4px;
    background: var(--surface);
    padding: 0 0.3rem;
    margin-right: 0.15rem;
    font-family: var(--font-sans);
  }
</style>
