<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import { onDestroy } from 'svelte';
  import { bytes } from '../format';
  import { live } from '../state/live.svelte';
  import { toasts } from '../state/toasts.svelte';
  import { S } from '../strings';
  import Spinner from './Spinner.svelte';

  // Measures the free space now. All of these buttons show the same work.
  let { class: extra = '', size = 16 }: { class?: string; size?: number } = $props();

  let done = $state(false);
  let timer: ReturnType<typeof setTimeout>;
  onDestroy(() => clearTimeout(timer));

  async function measure() {
    if (live.measuring) return;
    clearTimeout(timer);
    done = false;
    const storage = await live.measureStorage();
    if (!storage) return;
    if (storage.state !== 'ok') {
      toasts.announce(S.storage.refreshedState(S.storage.states[storage.state]));
      return;
    }
    toasts.announce(S.storage.refreshed(bytes(storage.free_bytes), bytes(storage.total_bytes)));
    // The number is often the same as before. This says that the work is done.
    done = true;
    timer = setTimeout(() => (done = false), 1600);
  }

  const label = $derived(live.measuring ? S.storage.refreshing : S.storage.refresh);
</script>

<!-- Not `disabled` while it runs: the keyboard focus would be lost. -->
<button type="button" class="aria-disabled:opacity-100! {extra}" aria-label={label} title={label} aria-disabled={live.measuring} onclick={measure}>
  {#if live.measuring}<Spinner {size} />{:else if done}<Check {size} class="text-ok" aria-hidden="true" />{:else}<RefreshCw {size} aria-hidden="true" />{/if}
</button>
