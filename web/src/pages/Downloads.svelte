<script lang="ts">
  import EmptyState from '../lib/components/EmptyState.svelte';
  import ErrorState from '../lib/components/ErrorState.svelte';
  import FirstRun from '../lib/components/FirstRun.svelte';
  import JobHero from '../lib/components/JobHero.svelte';
  import JobRow from '../lib/components/JobRow.svelte';
  import Sparkline from '../lib/components/Sparkline.svelte';
  import { bytes, duration, speed } from '../lib/format';
  import { live } from '../lib/state/live.svelte';
  import { href, router } from '../lib/state/router.svelte';
  import { S } from '../lib/strings';

  // A link to one job: bring it into view. Once, so that later events do not move the page.
  let shownJob = '';
  $effect(() => {
    const id = router.route.params.get('job') ?? '';
    if (id === shownJob || !live.loaded) return;
    shownJob = id;
    // After the router scrolled the new page to its top.
    if (id) setTimeout(() => mark(id));
  });

  function mark(id: string) {
    const card = document.getElementById(`job-${id}`);
    if (!card) return;
    card.focus();
    card.classList.add('marked');
    card.addEventListener('blur', () => card.classList.remove('marked'), { once: true });
  }

  const sections = $derived([
    { key: 'failed' as const, jobs: live.failed },
    { key: 'queued' as const, jobs: live.queued },
    { key: 'paused' as const, jobs: live.paused },
    { key: 'cancelled' as const, jobs: live.cancelled },
  ]);
  const nothing = $derived(live.running.length + sections.reduce((sum, section) => sum + section.jobs.length, 0) === 0);
  const eta = $derived(live.totalSpeed > 0 ? duration(live.remaining / live.totalSpeed) : null);
  const stats = $derived([
    { label: S.downloads.active, value: String(live.running.length) },
    { label: S.downloads.waiting, value: String(live.queued.length) },
    { label: S.downloads.left, value: bytes(live.remaining) },
  ]);
</script>

<div class="page pt-7 pb-16">
  <h1 tabindex="-1" class="text-2xl font-semibold tracking-tight">{S.downloads.title}</h1>
  <div class="mt-5 empty:hidden"><FirstRun /></div>

  {#if !live.loaded && live.error}
    <div class="card mt-5"><ErrorState error={live.error} onretry={() => live.refresh()} /></div>
  {:else if !live.loaded}
    <div class="mt-5 space-y-4" role="status" aria-label={S.common.loading} data-testid="skeletons">
      <div class="skeleton h-20"></div>
      <div class="skeleton h-72"></div>
      <div class="skeleton h-18"></div>
    </div>
  {:else if nothing}
    <div class="card mt-5">
      <EmptyState title={S.downloads.emptyTitle} text={S.downloads.emptyText}>
        <a class="btn btn-primary" href={href.discover()}>{S.downloads.emptyAction}</a>
      </EmptyState>
    </div>
  {:else}
    {#if live.running.length || live.queued.length}
      <section class="card mt-5 grid grid-cols-1 items-center gap-x-8 gap-y-3 px-5 py-4 md:grid-cols-[auto_minmax(8rem,1fr)_auto]" aria-label={S.downloads.totalSpeed}>
        <div class="md:w-44">
          <p class="eyebrow">{S.downloads.totalSpeed}</p>
          <p class="nums text-3xl leading-tight font-semibold whitespace-nowrap" data-testid="total-speed">{speed(live.totalSpeed)}</p>
        </div>
        <Sparkline values={live.speeds} label={S.downloads.speedChart} />
        <div>
          <dl class="flex gap-6">
            {#each stats as stat (stat.label)}
              <div><dt class="eyebrow">{stat.label}</dt><dd class="nums text-lg font-semibold whitespace-nowrap">{stat.value}</dd></div>
            {/each}
          </dl>
          {#if eta}<p class="nums text-sm text-ink-2">{S.downloads.allDone(eta)}</p>{/if}
        </div>
      </section>
    {/if}

    {#if live.running.length}
      <section class="mt-8" aria-labelledby="sec-running">
        <h2 id="sec-running" class="mb-3 text-lg font-semibold">{S.downloads.sections.running}</h2>
        <ul class="space-y-4">{#each live.running as job (job.id)}<li><JobHero {job} /></li>{/each}</ul>
      </section>
    {/if}

    {#each sections as section (section.key)}
      {#if section.jobs.length}
        <section class="mt-8" aria-labelledby="sec-{section.key}">
          <h2 id="sec-{section.key}" class="mb-3 flex items-baseline gap-2 text-lg font-semibold">
            {S.downloads.sections[section.key]}<span class="nums text-base font-normal text-ink-3">{section.jobs.length}</span>
          </h2>
          <ul class="space-y-3">
            {#each section.jobs as job, i (job.id)}<li><JobRow {job} position={section.key === 'queued' ? i + 1 : null} /></li>{/each}
          </ul>
        </section>
      {/if}
    {/each}
  {/if}
</div>
