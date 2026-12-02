<script lang="ts">
  import { taskIcon, taskTone } from '../tasks';
  import { taskName } from '../strings';

  let { tag, bare = false }: { tag: string; bare?: boolean } = $props();
  const Icon = $derived(taskIcon(tag));
  const tone = $derived(taskTone(tag));
</script>

<span class={bare ? 'inline-flex items-center gap-1.5' : 'chip'}>
  <Icon size={14} class={tone} aria-hidden="true" />
  <span class="truncate">{taskName(tag)}</span>
</span>
