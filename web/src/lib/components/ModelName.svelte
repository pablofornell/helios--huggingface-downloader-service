<script lang="ts">
  import { splitId } from '../modelref';

  let { id, class: extra = '' }: { id: string; class?: string } = $props();
  const parts = $derived(splitId(id));
</script>

<span class="font-mono {extra}"><span class="font-normal text-ink-3">{parts[0]}</span><span class="font-medium">{parts[1]}</span></span>
