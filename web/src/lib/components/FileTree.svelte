<script lang="ts">
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import ArrowDown from '@lucide/svelte/icons/arrow-down';
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import FileIcon from '@lucide/svelte/icons/file';
  import FileBox from '@lucide/svelte/icons/file-box';
  import FileCog from '@lucide/svelte/icons/file-cog';
  import Folder from '@lucide/svelte/icons/folder';
  import FileArchive from '@lucide/svelte/icons/file-archive';
  import FileAudio from '@lucide/svelte/icons/file-headphone';
  import FileImage from '@lucide/svelte/icons/file-image';
  import FileTable from '@lucide/svelte/icons/file-spreadsheet';
  import FileText from '@lucide/svelte/icons/file-text';
  import FileVideo from '@lucide/svelte/icons/file-play';
  import { SvelteSet } from 'svelte/reactivity';
  import type { ModelFile, RepoKind } from '../api/types';
  import { dataKind } from '../datasets';
  import { buildTree, countSelected, fileKind, visibleRows, type FileSort } from '../files';
  import { bytes } from '../format';
  import { S } from '../strings';

  let {
    files,
    selected,
    kind,
    onselect,
  }: {
    files: ModelFile[];
    selected: ReadonlySet<string>;
    kind: RepoKind;
    /** Gets a new set. A set that tells its readers about every path is slow with thousands of files. */
    onselect: (selected: ReadonlySet<string>) => void;
  } = $props();

  const PAGE = 300;
  const MANY = 200;
  let filter = $state('');
  let sort = $state<FileSort>('name');
  let descending = $state(false);
  let limit = $state(PAGE);
  // Folders that the user switched from their default.
  const toggled = new SvelteSet<string>();

  const needle = $derived(filter.trim().toLowerCase());
  const shown = $derived(needle ? files.filter((file) => file.path.toLowerCase().includes(needle)) : files);
  const openByDefault = $derived(files.length <= MANY || needle !== '');
  const tree = $derived(buildTree(shown, sort, descending, files.length > MANY));
  const rows = $derived(visibleRows(tree, (path) => openByDefault !== toggled.has(path)));
  const chosen = $derived(countSelected(shown, selected));

  $effect(() => {
    void needle;
    limit = PAGE;
  });

  function coverage(path: string, total: number): 'all' | 'some' | 'none' {
    const n = chosen.get(path) ?? 0;
    return n === 0 ? 'none' : n === total ? 'all' : 'some';
  }

  function setAll(list: ModelFile[], on: boolean) {
    const next = new Set(selected);
    for (const file of list) {
      if (on) next.add(file.path);
      else next.delete(file.path);
    }
    onselect(next);
  }

  // Shift + click selects everything between two files.
  let anchor: string | null = null;
  let shift = false;
  function pick(path: string, on: boolean) {
    const flat = rows.flatMap((row) => (row.node.type === 'file' ? [row.node.file] : []));
    const from = anchor ? flat.findIndex((file) => file.path === anchor) : -1;
    const to = flat.findIndex((file) => file.path === path);
    if (shift && from >= 0) setAll(flat.slice(Math.min(from, to), Math.max(from, to) + 1), on);
    else setAll([flat[to]!], on);
    anchor = path;
  }

  function sortBy(column: FileSort) {
    if (sort === column) descending = !descending;
    else {
      sort = column;
      descending = column === 'size';
    }
  }

  const allState = $derived(coverage('', shown.length));
  const MODEL_ICONS = { safetensors: FileBox, gguf: FileBox, projector: FileBox, weights: FileBox, config: FileCog, tokenizer: FileCog, support: FileIcon, other: FileIcon };
  const DATA_ICONS = { parquet: FileTable, csv: FileTable, json: FileTable, arrow: FileTable, text: FileText, image: FileImage, audio: FileAudio, video: FileVideo, archive: FileArchive, doc: FileText, other: FileIcon };
  const TONES: Record<string, string> = {
    safetensors: 'text-ok', gguf: 'text-tag-multi', projector: 'text-tag-multi', weights: 'text-sun-ink', config: 'text-tag-text', tokenizer: 'text-tag-text',
    parquet: 'text-ok', csv: 'text-ok', json: 'text-ok', arrow: 'text-ok', text: 'text-tag-text', image: 'text-tag-vision', video: 'text-tag-vision', audio: 'text-tag-audio', archive: 'text-sun-ink',
  };
  function look(path: string, size: number) {
    const type = kind === 'dataset' ? dataKind(path) : fileKind(path, size);
    const Icon = kind === 'dataset' ? DATA_ICONS[type as keyof typeof DATA_ICONS] : MODEL_ICONS[type as keyof typeof MODEL_ICONS];
    return { Icon, tone: TONES[type] ?? 'text-ink-3' };
  }
</script>

{#snippet head(column: FileSort, label: string)}
  <button type="button" class="inline-flex items-center gap-1 rounded font-semibold hover:text-ink" aria-label={S.model.sortBy(label)} onclick={() => sortBy(column)}>
    {label}
    {#if sort === column}
      {#if descending}<ArrowDown size={13} aria-hidden="true" />{:else}<ArrowUp size={13} aria-hidden="true" />{/if}
    {/if}
  </button>
{/snippet}

<div class="card overflow-hidden">
  {#if files.length > 6}
    <div class="border-b border-line p-2.5">
      <input type="search" class="input min-h-9! text-sm!" bind:value={filter} placeholder={S.model.filterFiles} aria-label={S.model.filterFiles} />
    </div>
  {/if}
  <table class="w-full table-fixed border-collapse text-sm" data-testid="file-table">
    <thead class="bg-sunk text-left text-xs text-ink-2">
      <tr>
        <th scope="col" class="w-11 py-2 pl-4">
          <input
            type="checkbox"
            class="block size-4"
            aria-label={needle ? S.model.selectShown : S.model.selectAll}
            checked={allState === 'all'}
            indeterminate={allState === 'some'}
            disabled={shown.length === 0}
            onchange={(event) => setAll(shown, event.currentTarget.checked)}
          />
        </th>
        <th scope="col" class="py-2 font-normal" aria-sort={sort === 'name' ? (descending ? 'descending' : 'ascending') : 'none'}>{@render head('name', S.model.columnName)}</th>
        <th scope="col" class="w-21 py-2 pr-4 sm:w-24 text-right font-normal" aria-sort={sort === 'size' ? (descending ? 'descending' : 'ascending') : 'none'}>{@render head('size', S.model.columnSize)}</th>
      </tr>
    </thead>
    <tbody>
      {#each rows.slice(0, limit) as { node, depth } (node.type + node.path)}
        {@const folderState = node.type === 'folder' ? coverage(node.path, node.files.length) : null}
        <tr class={['row border-t border-line', node.type === 'file' && selected.has(node.path) && 'is-on']}>
          <td class="py-0 pl-4">
            {#if node.type === 'folder'}
              <input
                type="checkbox"
                class="block size-4"
                aria-label={S.model.selectFolder(node.path, node.files.length)}
                checked={folderState === 'all'}
                indeterminate={folderState === 'some'}
                onchange={(event) => setAll(node.files, event.currentTarget.checked)}
              />
            {:else}
              <input
                id="file-{node.path}"
                type="checkbox"
                class="block size-4"
                aria-label={S.model.selectFile(node.path)}
                checked={selected.has(node.path)}
                onclick={(event) => (shift = event.shiftKey)}
                onchange={(event) => pick(node.path, event.currentTarget.checked)}
              />
            {/if}
          </td>
          <th scope="row" class="p-0 text-left font-normal">
            <span class="flex" style:padding-left="calc({Math.min(depth, 6)} * clamp(0.6rem, 1.5vw, 1.1rem))">
              {#if node.type === 'folder'}
                {@const open = openByDefault !== toggled.has(node.path)}
                <button
                  type="button"
                  class="flex min-h-9 min-w-0 flex-1 items-center gap-1.5 rounded text-left"
                  aria-expanded={open}
                  aria-label={open ? S.model.closeFolder(node.path) : S.model.openFolder(node.path)}
                  onclick={() => (toggled.has(node.path) ? toggled.delete(node.path) : toggled.add(node.path))}
                >
                  <ChevronRight size={15} class="-ml-0.5 shrink-0 text-ink-3 transition-transform {open ? 'rotate-90' : ''}" aria-hidden="true" />
                  <Folder size={16} class="shrink-0 fill-sun-soft text-sun-ink" aria-hidden="true" />
                  <span class="truncate font-mono text-xs font-medium">{node.name}</span>
                  <span class="ml-1 shrink-0 text-xs text-ink-3 max-sm:hidden">{S.model.filesIn(node.files.length)}</span>
                </button>
              {:else}
                {@const { Icon, tone } = look(node.path, node.size)}
                <label for="file-{node.path}" class="flex min-h-9 min-w-0 flex-1 cursor-pointer items-center gap-1.5 pr-2">
                  <Icon size={16} class="shrink-0 {tone}" aria-hidden="true" />
                  <span class="min-w-0 py-1.5 font-mono text-xs [overflow-wrap:anywhere]">{node.name}</span>
                </label>
              {/if}
            </span>
          </th>
          <td class="nums py-0 pr-4 text-right whitespace-nowrap text-ink-2">{bytes(node.size)}</td>
        </tr>
      {:else}
        <tr class="border-t border-line"><td colspan="3" class="px-4 py-8 text-center text-ink-2">{files.length ? S.model.noFilesMatch : S.model.noFiles}</td></tr>
      {/each}
    </tbody>
  </table>
  {#if rows.length > limit}
    <div class="border-t border-line p-2 text-center">
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (limit += PAGE * 2)}>{S.model.showRows(Math.min(PAGE * 2, rows.length - limit))}</button>
    </div>
  {/if}
</div>

<style>
  .row:hover {
    background: var(--sunk);
  }
  .row.is-on {
    background: color-mix(in oklab, var(--sun-soft) 55%, var(--surface));
  }
</style>
