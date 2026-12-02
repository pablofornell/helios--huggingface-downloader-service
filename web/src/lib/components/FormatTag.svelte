<script lang="ts">
  import { FORMAT_DOTS } from '../tasks';
  import { libraryName } from '../strings';

  let { tag, bare = false }: { tag: string; bare?: boolean } = $props();
</script>

<span class={bare ? 'inline-flex items-center gap-1.5' : 'chip'}>
  <span class="size-2 shrink-0 rounded-[3px] {FORMAT_DOTS[tag] ?? 'bg-tag-other'}" aria-hidden="true"></span>
  <span class="truncate">{libraryName(tag)}</span>
</span>
