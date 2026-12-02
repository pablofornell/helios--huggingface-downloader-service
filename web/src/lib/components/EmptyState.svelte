<script lang="ts">
  import type { Snippet } from 'svelte';

  // The horizon: a sun that has not risen yet, or an eclipse for errors.
  let {
    title,
    text,
    detail = null,
    tone = 'calm',
    level = 2,
    children,
  }: {
    title: string;
    text: string;
    detail?: string | null;
    tone?: 'calm' | 'error';
    level?: 2 | 3;
    children?: Snippet;
  } = $props();
</script>

<div class="flex flex-col items-center px-4 py-12 text-center sm:py-16">
  <svg width="168" height="84" viewBox="0 0 168 84" fill="none" aria-hidden="true">
    {#if tone === 'calm'}
      <g stroke="var(--sun-strong)" stroke-width="2.2" stroke-linecap="round">
        {#each [-72, -48, -24, 0, 24, 48, 72] as angle (angle)}
          <line x1="84" y1="26" x2="84" y2="16" transform="rotate({angle} 84 72)" />
        {/each}
      </g>
      <path d="M50 72a34 34 0 0 1 68 0Z" fill="var(--sun)" />
    {:else}
      <g stroke="var(--danger)" stroke-width="2.2" stroke-linecap="round" opacity="0.75">
        {#each [-72, -48, -24, 0, 24, 48, 72] as angle (angle)}
          <line x1="84" y1="26" x2="84" y2="19" stroke-dasharray="3 4" transform="rotate({angle} 84 72)" />
        {/each}
      </g>
      <path d="M51 72a33 33 0 0 1 66 0" stroke="var(--danger)" stroke-width="2.2" fill="var(--danger-soft)" />
    {/if}
    <line x1="4" y1="72" x2="164" y2="72" stroke="var(--line-strong)" stroke-width="2" stroke-linecap="round" />
    <line x1="40" y1="79" x2="128" y2="79" stroke="var(--line)" stroke-width="2" stroke-linecap="round" />
  </svg>
  <svelte:element this={`h${level}`} class="mt-5 text-xl font-semibold text-balance">{title}</svelte:element>
  <p class="mt-1.5 max-w-md text-ink-2 text-pretty">{text}</p>
  {#if detail}<p class="mt-2 max-w-md font-mono text-xs text-ink-3 [overflow-wrap:anywhere]">{detail}</p>{/if}
  {#if children}<div class="mt-5 flex flex-wrap justify-center gap-2">{@render children()}</div>{/if}
</div>
