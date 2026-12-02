<script lang="ts">
  import type { Storage } from '../api/types';

  let { storage, reserved, size }: { storage: Storage; reserved: number; size: number } = $props();

  const parts = $derived.by(() => {
    const total = storage.total_bytes ?? 0;
    const free = storage.free_bytes ?? 0;
    if (!total) return null;
    const used = (total - free) / total;
    const queued = Math.min(1 - used, reserved / total);
    const mine = Math.min(1 - used - queued, size / total);
    return { used, queued, mine };
  });
  const over = $derived((storage.free_bytes ?? 0) - storage.reserve_bytes - reserved < size);
</script>

{#if parts}
  <div class="flex h-2 gap-px overflow-hidden rounded-full bg-line" aria-hidden="true">
    <div class="h-full bg-ink-3" style:width="{parts.used * 100}%"></div>
    <div class="h-full bg-line-strong" style:width="{parts.queued * 100}%"></div>
    <div class="h-full min-w-1 {over ? 'bg-danger' : 'bg-sun-strong'}" style:width="{parts.mine * 100}%"></div>
  </div>
{/if}
