<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right';
  import { live } from '../state/live.svelte';
  import { href } from '../state/router.svelte';
  import { S } from '../strings';
</script>

{#if live.storage?.state === 'not_configured'}
  <section class="card overflow-hidden" aria-labelledby="first-run-title">
    <div class="flex flex-col gap-4 p-5 sm:flex-row sm:items-center sm:justify-between">
      <div>
        <h2 id="first-run-title" class="text-xl font-semibold">{S.firstRun.title}</h2>
        <p class="mt-0.5 text-ink-2">{S.firstRun.text}</p>
      </div>
      <a class="btn btn-primary btn-lg" href={href.settings()}>{S.firstRun.action}<ArrowRight size={18} aria-hidden="true" /></a>
    </div>
    <ol class="grid border-t border-line bg-sunk sm:grid-cols-3">
      {#each S.firstRun.steps as step, i (step.title)}
        <li class="flex gap-3 border-line px-5 py-3 max-sm:not-first:border-t sm:not-first:border-l">
          <span class="nums mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-full bg-sun text-sm font-bold text-on-sun" aria-hidden="true">{i + 1}</span>
          <span><span class="block font-semibold">{step.title}</span><span class="block text-sm text-ink-2">{step.text}</span></span>
        </li>
      {/each}
    </ol>
  </section>
{/if}
