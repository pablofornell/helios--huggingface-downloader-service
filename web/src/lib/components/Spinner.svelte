<script lang="ts">
  import LoaderCircle from '@lucide/svelte/icons/loader-circle';
  let { size = 18 }: { size?: number } = $props();
</script>

<LoaderCircle {size} class="animate-[spin_900ms_linear_infinite]" aria-hidden="true" />
