<script lang="ts">
  // Twelve rays, lit clockwise with progress. The small form of the sun motif.
  let {
    value,
    size = 40,
    tone = 'sun',
  }: { value: number; size?: number; tone?: 'sun' | 'muted' | 'ok' | 'danger' } = $props();
  // Fewer, thicker rays stay readable at text size.
  const RAYS = $derived(size < 26 ? 8 : 12);
  const small = $derived(size < 26);
  const lit = $derived(Math.max(value > 0 ? 1 : 0, Math.floor(value * RAYS)));
  const color = $derived(
    { sun: 'var(--sun-strong)', muted: 'var(--ink-3)', ok: 'var(--ok)', danger: 'var(--danger)' }[tone],
  );
</script>

<svg width={size} height={size} viewBox="0 0 40 40" aria-hidden="true" class="shrink-0">
  {#each { length: RAYS } as _, i (i)}
    <line
      x1="20"
      y1="3"
      x2="20"
      y2={small ? 7.5 : 8.5}
      stroke-width={small ? 4.2 : 2.6}
      stroke-linecap="round"
      stroke={i < lit ? color : 'var(--line-strong)'}
      transform="rotate({(i * 360) / RAYS} 20 20)"
    />
  {/each}
  <circle
    cx="20"
    cy="20"
    r={small ? 8 : 6.5}
    fill={tone === 'sun' ? 'var(--sun)' : tone === 'muted' ? 'none' : color}
    stroke={tone === 'muted' ? 'var(--ink-3)' : 'none'}
    stroke-width={small ? 3 : 2}
  />
</svg>
