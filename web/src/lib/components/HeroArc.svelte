<script lang="ts">
  // The sun's path over the search box. Decoration only.
  const CX = 480;
  const CY = 262;
  const RX = 440;
  const RY = 224;
  const TICKS = 60;

  let width = $state(1024);
  // On a phone only the top of the path is in view, so the sun stands at noon.
  const t = $derived(width < 900 ? 0.5 : 0.27);

  function at(share: number, out = 0) {
    const a = Math.PI * (1 - share);
    const nx = Math.cos(a) / RX;
    const ny = Math.sin(a) / RY;
    const n = Math.hypot(nx, ny);
    return { x: CX + RX * Math.cos(a) + (out * nx) / n, y: CY - RY * Math.sin(a) - (out * ny) / n };
  }
  const path = Array.from({ length: 121 }, (_, i) => at(i / 120));
  const d = (points: { x: number; y: number }[]) =>
    points.map((p, i) => `${i ? 'L' : 'M'}${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join('');
  const sun = $derived(at(t));
</script>

<div class="pointer-events-none absolute inset-0 overflow-hidden" bind:clientWidth={width} aria-hidden="true">
  <svg class="absolute left-1/2 max-md:top-0 md:bottom-0 h-[262px] w-[960px] max-w-none -translate-x-1/2" viewBox="0 0 960 262" fill="none">
    <path d={d(path)} stroke="var(--line-strong)" stroke-width="1.5" />
    <path d={d(path.slice(0, Math.round(t * 120) + 1))} stroke="var(--sun-strong)" stroke-width="2" />
    {#each { length: TICKS + 1 } as _, i (i)}
      {@const long = i % 5 === 0}
      {@const a = at(i / TICKS, 8)}
      {@const b = at(i / TICKS, long ? 17 : 12)}
      <line
        x1={a.x}
        y1={a.y}
        x2={b.x}
        y2={b.y}
        stroke={i / TICKS <= t ? 'var(--sun-strong)' : 'var(--line-strong)'}
        stroke-width={long ? 2 : 1.4}
        stroke-linecap="round"
      />
    {/each}
    <g transform="translate({sun.x} {sun.y})">
      <circle r="25" fill="var(--sunk)" />
      {#each { length: 12 } as _, i (i)}
        <line y1="-16" y2="-21" stroke="var(--sun-strong)" stroke-width="2.3" stroke-linecap="round" transform="rotate({i * 30})" />
      {/each}
      <circle r="11.5" fill="var(--sun)" />
    </g>
  </svg>
</div>
