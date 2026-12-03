<script lang="ts">
  // The sun's path over the search box, for the local time. At night the moon takes it. Decoration only.
  import { here, MOON, pointAt, skyAt, skyColor, sunPath } from '../sun';
  import { minuteClock } from '../state/minute.svelte';

  const GAP = 27; // free space around the sun

  let width = $state(1024);
  const clock = minuteClock();
  const sky = $derived(skyAt(clock.now, here(new Date(clock.now))));

  const curve = $derived(sunPath(width));
  const total = $derived(curve.at(-1)!.s);
  const at = (length: number, out = 0) => pointAt(curve, length, out);

  function line(from: number, to: number) {
    if (to - from < 4) return '';
    const inner = curve.filter((point) => point.s > from && point.s < to);
    return [at(from), ...inner, at(to)].map((p, i) => `${i ? 'L' : 'M'}${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join('');
  }

  const reached = $derived(sky.share * total);
  const spot = $derived(at(reached));
  const ticks = $derived.by(() => {
    const count = 10 * Math.max(2, Math.round(total / 210));
    return Array.from({ length: count + 1 }, (_, i) => ({ s: (i / count) * total, long: i % 5 === 0 })).filter(
      (tick) => Math.abs(tick.s - reached) > GAP,
    );
  });
</script>

<div
  class="pointer-events-none absolute inset-0 overflow-hidden"
  bind:clientWidth={width}
  aria-hidden="true"
  data-testid="hero-arc"
  data-sky={sky.day ? 'day' : 'night'}
  data-share={sky.share.toFixed(3)}
  style:--tone={skyColor(sky)}
  style:--tone-line={skyColor(sky, '-line')}
>
  <svg class="absolute inset-0 size-full" fill="none">
    <radialGradient id="hero-glow">
      <stop offset="0.15" stop-color="var(--tone)" stop-opacity={sky.day ? 0.24 : 0.12} />
      <stop offset="1" stop-color="var(--tone)" stop-opacity="0" />
    </radialGradient>
    <circle cx={spot.x} cy={spot.y} r={width < 768 ? 46 : 64} fill="url(#hero-glow)" />
    <path d={line(reached + GAP, total)} stroke="var(--line-strong)" stroke-width="1.5" stroke-linecap="round" />
    <path d={line(0, reached - GAP)} stroke="var(--tone-line)" stroke-width={sky.day ? 2 : 1.5} stroke-linecap="round" />
    {#each ticks as { s, long } (s)}
      {@const a = at(s, 8)}
      {@const b = at(s, long ? 17 : 12)}
      {@const color = s <= reached ? 'var(--tone-line)' : 'var(--line-strong)'}
      {#if sky.day}
        <line x1={a.x} y1={a.y} x2={b.x} y2={b.y} stroke={color} stroke-width={long ? 2 : 1.4} stroke-linecap="round" />
      {:else}
        {@const star = at(s, 11)}
        <circle cx={star.x} cy={star.y} r={long ? 1.9 : 1.1} fill={color} />
      {/if}
    {/each}
    <g transform="translate({spot.x} {spot.y})" data-testid="hero-sun">
      {#if sky.day}
        {#each { length: 12 } as _, i (i)}
          <line y1="-16" y2="-21" stroke="var(--tone-line)" stroke-width="2.3" stroke-linecap="round" transform="rotate({i * 30})" />
        {/each}
        <circle r="11.5" fill="var(--tone)" />
      {:else}
        <path d={MOON} fill="var(--tone)" />
      {/if}
    </g>
  </svg>
</div>
