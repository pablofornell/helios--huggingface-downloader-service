<script lang="ts">
  import type { RepoKind } from '../api/types';
  import type { DiscoverQuery } from '../state/discover.svelte';
  import { libraryName, S, taskName } from '../strings';
  import { DATA_FORMATS, DATA_TASK_GROUPS, FORMAT_DOTS, LIBRARIES, TASK_GROUPS, taskIcon, taskTone } from '../tasks';

  // The task and format filters of a list of models or datasets.
  let {
    kind,
    task,
    library,
    onchange,
  }: { kind: RepoKind; task: string; library: string; onchange: (patch: Partial<DiscoverQuery>) => void } = $props();

  const libraries = $derived(kind === 'dataset' ? DATA_FORMATS : LIBRARIES);
  const groups = $derived(kind === 'dataset' ? DATA_TASK_GROUPS : TASK_GROUPS);
</script>

<div class="space-y-5">
  <fieldset>
    <legend class="eyebrow mb-2">{S.discover.libraries[kind]}</legend>
    <div class="flex flex-wrap gap-1.5">
      {#each libraries as tag (tag)}
        <button type="button" class="chip" aria-pressed={library === tag} onclick={() => onchange({ library: library === tag ? '' : tag })}>
          <span class="size-2 rounded-[3px] {FORMAT_DOTS[tag] ?? 'bg-tag-other'}" aria-hidden="true"></span>{libraryName(tag)}
        </button>
      {/each}
    </div>
  </fieldset>
  {#each groups as { group, tasks } (group)}
    <fieldset>
      <legend class="eyebrow mb-2"><span class="sr-only">{S.discover.tasks}: </span>{S.taskGroups[group]}</legend>
      <div class="flex flex-wrap gap-1.5">
        {#each tasks as tag (tag)}
          {@const Icon = taskIcon(tag)}
          <button type="button" class="chip" aria-pressed={task === tag} onclick={() => onchange({ task: task === tag ? '' : tag })}>
            <Icon size={14} class={taskTone(tag)} aria-hidden="true" />{taskName(tag)}
          </button>
        {/each}
      </div>
    </fieldset>
  {/each}
</div>
