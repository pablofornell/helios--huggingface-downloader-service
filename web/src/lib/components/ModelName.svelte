<script lang="ts">
  import type { Snippet } from 'svelte';
  import { splitId } from '../modelref';

  // `owner/name`, with the owner lighter. `bare`: the owner shows elsewhere, so it is hidden here, but still part of the text.
  // `ownerPart`: draws the owner, for example as a link.
  let { id, class: extra = '', bare = false, ownerPart }: { id: string; class?: string; bare?: boolean; ownerPart?: Snippet<[string]> } = $props();
  const parts = $derived(splitId(id));
</script>

<span class="font-mono {extra}">{#if bare}<span class="sr-only">{parts[0]}</span>{:else if ownerPart && parts[0]}{@render ownerPart(parts[0].slice(0, -1))}<span class="font-normal text-ink-3">/</span>{:else}<span class="font-normal text-ink-3">{parts[0]}</span>{/if}<span class="font-medium">{parts[1]}</span></span>
