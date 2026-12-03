<script lang="ts">
  import { readUntrusted } from '../untrusted';
  import { S } from '../strings';

  // Text of strangers. Only text nodes and https links come out of it.
  let { text }: { text: string } = $props();
  const blocks = $derived(readUntrusted(text));
</script>

{#snippet inline(parts: (typeof blocks)[number]['parts'])}{#each parts as part, i (i)}{#if part.href}<a class="link" href={part.href} target="_blank" rel="noopener noreferrer nofollow">{part.text}<span class="sr-only">{' '}{S.common.newTab}</span></a>{#if part.host}<span class="text-ink-3">{' '}({part.host})</span>{/if}{:else}{part.text}{/if}{/each}{/snippet}

<div class="space-y-2.5 whitespace-pre-line [overflow-wrap:anywhere]">
  {#each blocks as block, i (i)}
    {#if block.kind === 'heading'}<p class="pt-1 font-semibold text-ink">{@render inline(block.parts)}</p>
    {:else if block.kind === 'item'}<p class="flex gap-2"><span class="shrink-0 text-ink-3" aria-hidden={block.marker === '•' ? 'true' : undefined}>{block.marker}</span><span class="min-w-0">{@render inline(block.parts)}</span></p>
    {:else}<p>{@render inline(block.parts)}</p>{/if}
  {/each}
</div>
