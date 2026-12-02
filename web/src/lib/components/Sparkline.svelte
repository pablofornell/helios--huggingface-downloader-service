<script lang="ts">
  let { values, label }: { values: number[]; label: string } = $props();
  const W = 240;
  const H = 44;
  const N = 60;
  const max = $derived(Math.max(1, ...values) * 1.15);
  const points = $derived(
    values.map((v, i) => [W - ((values.length - 1 - i) * W) / (N - 1), H - 2 - (v / max) * (H - 6)] as const),
  );
  const line = $derived(points.map(([x, y], i) => `${i ? 'L' : 'M'}${x.toFixed(1)} ${y.toFixed(1)}`).join(''));
  const area = $derived(points.length > 1 ? `${line}L${W} ${H}L${points[0]![0].toFixed(1)} ${H}Z` : '');
</script>

<svg viewBox="0 0 {W} {H}" preserveAspectRatio="none" class="h-11 w-full" role="img" aria-label={label}>
  <line x1="0" x2={W} y1={H - 1} y2={H - 1} stroke="var(--line)" stroke-width="1" vector-effect="non-scaling-stroke" />
  {#if area}
    <path d={area} fill="var(--sun)" opacity="0.22" />
    <path d={line} fill="none" stroke="var(--sun-strong)" stroke-width="2" stroke-linejoin="round" vector-effect="non-scaling-stroke" />
  {/if}
</svg>
